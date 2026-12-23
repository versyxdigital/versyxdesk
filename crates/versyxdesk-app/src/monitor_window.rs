//! Dedicated pop-out GPUI window entity for streaming a secondary remote monitor at 60 FPS
//! over VersyxDesk's single-TLS multi-monitor multiplexing channel (`0x2B` / `0x2C`).
//!
//! Design invariants:
//! - Isolated `DesktopFrameView` and `RemoteCursorView` entities keep 60 FPS video & cursor
//!   updates completely off the window chrome render path and release GPU textures via
//!   `window.drop_image(prev)` on every swap and on window close.
//! - Uses `TitlebarOptions { appears_transparent: true }` with `WindowControlArea::Drag` ONLY
//!   on empty flexible spacer siblings and flush-right `Min / Max / Close` caption buttons.
//! - Shares the application's single Win32 `WH_KEYBOARD_LL` hook via a dedicated lock-free HWND
//!   slot (`1..MAX_GRAB_WINDOWS`) and routes mouse/wheel directly to `MonitorMouseEvent` (`0x2C`).

use crate::assets::VersyxIcon;
use crate::keyboard_grab::{GrabEvent, KeyboardGrabSlotHandle, extract_win32_hwnd};
use crate::state::{
    DesktopFrameView, PhysicalKeyId, RemoteCursorView, VersyxDeskWorkbench,
    standard_cursor_to_gpui,
};
use crate::theme::{self, ScaleMode, keystroke_to_x11_keysym, rgba_bytes_to_render_image, rgba_to_render_image};
use crate::viewport::{compute_viewport_transform, map_canvas_point_to_remote};
use crate::{ViewportShiftTab, ViewportTab};
use gpui::{
    AppContext as _, Bounds, Context, CursorStyle, Entity, FocusHandle, InteractiveElement as _,
    IntoElement, KeyDownEvent, KeyUpEvent, Modifiers, ModifiersChangedEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels, Point, Render,
    RenderImage, ScrollEvent, StatefulInteractiveElement as _, Styled as _, Task, WeakEntity,
    Window, WindowControlArea, canvas, div, prelude::FluentBuilder as _, px, rgba,
};
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::tooltip::Tooltip;
use gpui_component::{Icon, IconName};
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use versyxdesk_core::desktop::keysyms::keysym;
use versyxdesk_core::desktop::session_manager::DesktopSession;
use versyxdesk_core::types::{ControlMode, KeyboardGrabEscapeChord, SessionInfo};

const POPOUT_TITLEBAR_HEIGHT: f32 = 34.0;

pub struct MonitorWindowView {
    pub session_id: String,
    pub session: Arc<DesktopSession>,
    pub monitor_index: u32,
    pub window_hwnd: isize,
    pub grab_slot: usize,
    grab_handle: KeyboardGrabSlotHandle,
    grab_enabled_flag: Arc<AtomicBool>,
    parent_wb: WeakEntity<VersyxDeskWorkbench>,

    frame_view: Entity<DesktopFrameView>,
    cursor_view: Entity<RemoteCursorView>,
    cursor_render_ctx: Rc<Cell<(bool, u32, u32)>>,
    cursor_local_pos: Rc<Cell<Option<Point<Pixels>>>>,
    canvas_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    stage_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    viewport_focus: FocusHandle,

    scale_mode: ScaleMode,
    remote_cursor_style: CursorStyle,
    remote_cursor_has_custom_image: bool,
    remote_cursor_hide_os: bool,
    canvas_hovered: bool,
    remote_cursor_sync: bool,

    is_fullscreen: bool,
    fullscreen_pill_visible: bool,
    fullscreen_pill_hovered: bool,
    fullscreen_pill_hide_at: Option<Instant>,
    keyboard_grab_enabled: bool,
    keyboard_grab_auto_engaged: bool,
    escape_chord: KeyboardGrabEscapeChord,
    auto_grab_in_fullscreen: bool,

    pressed_mouse_mask: u8,
    held_modifier_syms: HashSet<u32>,
    pressed_keys: HashMap<PhysicalKeyId, u32>,
    grabbed_pressed_keys: HashSet<u32>,
    suppressed_keyups: HashSet<String>,
    prev_mods: Modifiers,
    prev_capslock: bool,
    f11_key_held: bool,
    last_f11_event: Option<Instant>,
    last_hover_coords: Option<(i32, i32)>,
    last_hover_send: Instant,
    last_poll_state: (bool, bool, ControlMode, Option<(u32, u32)>),
    closed_notified: bool,

    _frame_task: Task<()>,
    _cursor_task: Task<()>,
    _poll_task: Task<()>,
}

impl MonitorWindowView {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        session: Arc<DesktopSession>,
        monitor_index: u32,
        grab_slot: usize,
        grab_handle: KeyboardGrabSlotHandle,
        grab_enabled_flag: Arc<AtomicBool>,
        remote_cursor_sync_rx: tokio::sync::watch::Receiver<bool>,
        tokio_rt: Arc<tokio::runtime::Runtime>,
        parent_wb: WeakEntity<VersyxDeskWorkbench>,
        remote_cursor_sync: bool,
        escape_chord: KeyboardGrabEscapeChord,
        auto_grab_in_fullscreen: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let session_id = session.id.clone();
        let window_hwnd = extract_win32_hwnd(window);
        let canvas_bounds = Rc::new(Cell::new(None));
        let stage_bounds = Rc::new(Cell::new(None));
        let cursor_render_ctx = Rc::new(Cell::new((false, 1280, 720)));
        let cursor_local_pos = Rc::new(Cell::new(None));
        let viewport_focus = cx.focus_handle();

        let frame_view = cx.new(|_| DesktopFrameView::new());
        let cursor_view = cx.new(|_| {
            RemoteCursorView::new(
                canvas_bounds.clone(),
                cursor_render_ctx.clone(),
                cursor_local_pos.clone(),
            )
        });

        let frame_task = Self::spawn_frame_watcher(
            tokio_rt.clone(),
            session.clone(),
            monitor_index,
            frame_view.clone(),
            cx,
        );
        let cursor_task = Self::spawn_cursor_watcher(
            tokio_rt.clone(),
            session.clone(),
            remote_cursor_sync_rx,
            cursor_view.clone(),
            cx,
        );
        let rt_poll = tokio_rt.clone();
        let poll_task = cx.spawn(async move |weak, cx| {
            loop {
                let _ = rt_poll
                    .spawn(async {
                        tokio::time::sleep(Duration::from_millis(250)).await;
                    })
                    .await;
                let alive = weak
                    .update(cx, |this, cx| {
                        this.poll_tick(cx);
                        true
                    })
                    .unwrap_or(false);
                if !alive {
                    break;
                }
            }
        });

        let initial_capslock = window.capslock().on;
        let init_info = session.get_info();
        let init_mon_dims = init_info
            .remote_monitors
            .iter()
            .find(|m| m.index == monitor_index)
            .map(|m| (m.width, m.height));
        let last_poll_state = (
            init_info.connected,
            init_info.reconnect.is_some(),
            init_info.control_mode,
            init_mon_dims,
        );
        let view = Self {
            session_id,
            session,
            monitor_index,
            window_hwnd,
            grab_slot,
            grab_handle,
            grab_enabled_flag,
            parent_wb,
            frame_view,
            cursor_view,
            cursor_render_ctx,
            cursor_local_pos,
            canvas_bounds,
            stage_bounds,
            viewport_focus,
            scale_mode: ScaleMode::Fit,
            remote_cursor_style: CursorStyle::Arrow,
            remote_cursor_has_custom_image: false,
            remote_cursor_hide_os: false,
            canvas_hovered: false,
            remote_cursor_sync,
            is_fullscreen: window.is_fullscreen(),
            fullscreen_pill_visible: false,
            fullscreen_pill_hovered: false,
            fullscreen_pill_hide_at: None,
            keyboard_grab_enabled: false,
            keyboard_grab_auto_engaged: false,
            escape_chord,
            auto_grab_in_fullscreen,
            pressed_mouse_mask: 0,
            held_modifier_syms: HashSet::new(),
            pressed_keys: HashMap::new(),
            grabbed_pressed_keys: HashSet::new(),
            suppressed_keyups: HashSet::new(),
            prev_mods: Modifiers::default(),
            prev_capslock: initial_capslock,
            f11_key_held: false,
            last_f11_event: None,
            last_hover_coords: None,
            last_hover_send: Instant::now(),
            last_poll_state,
            closed_notified: false,
            _frame_task: frame_task,
            _cursor_task: cursor_task,
            _poll_task: poll_task,
        };

        cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                this.grab_handle
                    .set_window_armed(this.grab_slot, this.window_hwnd, false);
                this.grab_handle.note_window_deactivated();
                this.f11_key_held = false;
                if this.fullscreen_pill_hovered {
                    this.fullscreen_pill_hovered = false;
                    if this.is_fullscreen && this.fullscreen_pill_visible {
                        this.fullscreen_pill_hide_at =
                            Some(Instant::now() + Duration::from_millis(1200));
                    }
                }
                this.release_held_modifiers(true, cx);
            } else {
                this.prev_capslock = window.capslock().on;
                this.grab_handle.note_window_activated();
                this.sync_grab_arming(window);
            }
        })
        .detach();

        cx.observe_window_bounds(window, |this, window, cx| {
            this.sync_fullscreen_transition(window, cx);
        })
        .detach();

        cx.on_focus(&view.viewport_focus, window, |this, window, cx| {
            this.sync_grab_arming(window);
            cx.notify();
        })
        .detach();

        cx.on_blur(&view.viewport_focus, window, |this, window, cx| {
            this.sync_grab_arming(window);
            this.release_held_modifiers(true, cx);
        })
        .detach();

        let weak_close = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            let _ = weak_close.update(cx, |this, cx| {
                this.cleanup_before_close(true, window, cx);
            });
            true
        });

        window.focus(&view.viewport_focus, cx);
        view
    }

    fn spawn_frame_watcher(
        rt: Arc<tokio::runtime::Runtime>,
        sess: Arc<DesktopSession>,
        monitor_index: u32,
        frame_view: Entity<DesktopFrameView>,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        let mut frame_rx = sess.subscribe_monitor_frames(monitor_index);
        let (img_tx, mut img_rx) =
            tokio::sync::watch::channel::<Option<(u64, u32, u32, Arc<RenderImage>)>>(None);

        let rt_handle = rt.spawn(async move {
            let mut last_seq = 0u64;
            let mut last_frame_ptr = 0usize;
            loop {
                if img_tx.is_closed() {
                    break;
                }
                let frame = frame_rx.borrow_and_update().clone();
                let frame_ptr = Arc::as_ptr(&frame) as usize;
                if frame.seq > 0
                    && (frame.seq != last_seq || frame_ptr != last_frame_ptr)
                    && frame.width > 1
                    && frame.height > 1
                {
                    let seq = frame.seq;
                    let fw = frame.width;
                    let fh = frame.height;
                    last_seq = seq;
                    last_frame_ptr = frame_ptr;
                    let img_opt = tokio::task::spawn_blocking(move || rgba_to_render_image(&frame))
                        .await
                        .ok()
                        .flatten();
                    if let Some(img) = img_opt {
                        img_tx.send_replace(Some((seq, fw, fh, img)));
                    }
                }
                tokio::select! {
                    changed = frame_rx.changed() => {
                        if changed.is_err() {
                            break;
                        }
                    }
                    _ = img_tx.closed() => {
                        break;
                    }
                }
            }
        });

        cx.spawn(async move |weak, cx| {
            let mut first_notified = false;
            let mut last_dims: Option<(u32, u32)> = None;
            while img_rx.changed().await.is_ok() {
                let next = img_rx.borrow_and_update().clone();
                let Some((seq, fw, fh, img)) = next else {
                    continue;
                };
                if weak.upgrade().is_none() {
                    break;
                }
                frame_view.update(cx, |fv, cx| fv.set_pending(seq, img, cx));
                let dims_changed = last_dims != Some((fw, fh));
                if !first_notified || dims_changed {
                    first_notified = true;
                    last_dims = Some((fw, fh));
                    let _ = weak.update(cx, |_, cx| cx.notify());
                }
            }
            drop(img_rx);
            rt_handle.abort();
        })
    }

    fn spawn_cursor_watcher(
        rt: Arc<tokio::runtime::Runtime>,
        sess: Arc<DesktopSession>,
        mut sync_rx: tokio::sync::watch::Receiver<bool>,
        cursor_view: Entity<RemoteCursorView>,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        let mut cursor_rx = sess.subscribe_cursor();
        enum ReadyCur {
            Reset,
            Hidden,
            Os(CursorStyle),
            Custom {
                img: Arc<RenderImage>,
                width: u16,
                height: u16,
                hotspot_x: u16,
                hotspot_y: u16,
            },
        }
        let (out_tx, mut out_rx) =
            tokio::sync::watch::channel::<(u64, ReadyCur)>((0, ReadyCur::Reset));

        let rt_handle = rt.spawn(async move {
            let mut gen_id = 0u64;
            let mut last_shape_id: Option<u64> = None;
            loop {
                if out_tx.is_closed() {
                    break;
                }
                if !*sync_rx.borrow_and_update() {
                    let _ = cursor_rx.borrow_and_update();
                    if last_shape_id.take().is_some() {
                        gen_id = gen_id.wrapping_add(1);
                        out_tx.send_replace((gen_id, ReadyCur::Reset));
                    }
                    tokio::select! {
                        changed = sync_rx.changed() => {
                            if changed.is_err() {
                                break;
                            }
                        }
                        changed = cursor_rx.changed() => {
                            if changed.is_err() {
                                break;
                            }
                        }
                        _ = out_tx.closed() => {
                            break;
                        }
                    }
                    continue;
                }
                let next_opt = cursor_rx.borrow_and_update().clone();
                match next_opt {
                    None => {
                        if last_shape_id.take().is_some() {
                            gen_id = gen_id.wrapping_add(1);
                            out_tx.send_replace((gen_id, ReadyCur::Reset));
                        }
                    }
                    Some(shape) => {
                        if last_shape_id != Some(shape.shape_id) {
                            let ready = if !shape.visible {
                                ReadyCur::Hidden
                            } else if let Some(os_style) = standard_cursor_to_gpui(shape.standard) {
                                ReadyCur::Os(os_style)
                            } else if let Some(ref rgba) = shape.rgba {
                                let w = u32::from(shape.width);
                                let h = u32::from(shape.height);
                                let rgba_c = rgba.clone();
                                let img_opt = tokio::task::spawn_blocking(move || {
                                    rgba_bytes_to_render_image(w, h, &rgba_c)
                                })
                                .await
                                .ok()
                                .flatten();
                                if !*sync_rx.borrow() {
                                    last_shape_id = None;
                                    continue;
                                }
                                if let Some(img) = img_opt {
                                    ReadyCur::Custom {
                                        img,
                                        width: shape.width,
                                        height: shape.height,
                                        hotspot_x: shape.hotspot_x,
                                        hotspot_y: shape.hotspot_y,
                                    }
                                } else {
                                    ReadyCur::Os(CursorStyle::Arrow)
                                }
                            } else {
                                ReadyCur::Os(CursorStyle::Arrow)
                            };
                            last_shape_id = Some(shape.shape_id);
                            gen_id = gen_id.wrapping_add(1);
                            out_tx.send_replace((gen_id, ready));
                        }
                    }
                }
                tokio::select! {
                    changed = sync_rx.changed() => {
                        if changed.is_err() {
                            break;
                        }
                    }
                    changed = cursor_rx.changed() => {
                        if changed.is_err() {
                            break;
                        }
                    }
                    _ = out_tx.closed() => {
                        break;
                    }
                }
            }
        });

        cx.spawn(async move |weak, cx| {
            let mut last_gen = 0u64;
            while out_rx.changed().await.is_ok() {
                let (gen_id, ready) = {
                    let guard = out_rx.borrow_and_update();
                    if guard.0 == last_gen {
                        continue;
                    }
                    let next = match &guard.1 {
                        ReadyCur::Reset => ReadyCur::Reset,
                        ReadyCur::Hidden => ReadyCur::Hidden,
                        ReadyCur::Os(s) => ReadyCur::Os(*s),
                        ReadyCur::Custom {
                            img,
                            width,
                            height,
                            hotspot_x,
                            hotspot_y,
                        } => ReadyCur::Custom {
                            img: img.clone(),
                            width: *width,
                            height: *height,
                            hotspot_x: *hotspot_x,
                            hotspot_y: *hotspot_y,
                        },
                    };
                    (guard.0, next)
                };
                last_gen = gen_id;
                let alive = weak
                    .update(cx, |this, cx| {
                        if !this.remote_cursor_sync {
                            cursor_view.update(cx, |cv, cx| cv.clear_custom_shape(cx));
                            this.remote_cursor_style = CursorStyle::Arrow;
                            this.remote_cursor_has_custom_image = false;
                            this.remote_cursor_hide_os = false;
                            crate::keyboard_grab::set_window_os_cursor_hidden(
                                this.window_hwnd,
                                false,
                            );
                            return true;
                        }
                        let (next_style, next_custom, next_hide_os) = match ready {
                            ReadyCur::Reset => {
                                cursor_view.update(cx, |cv, cx| cv.clear_custom_shape(cx));
                                (CursorStyle::Arrow, false, false)
                            }
                            ReadyCur::Hidden => {
                                cursor_view.update(cx, |cv, cx| cv.clear_custom_shape(cx));
                                (CursorStyle::Arrow, false, true)
                            }
                            ReadyCur::Os(s) => {
                                cursor_view.update(cx, |cv, cx| cv.clear_custom_shape(cx));
                                (s, false, false)
                            }
                            ReadyCur::Custom {
                                img,
                                width,
                                height,
                                hotspot_x,
                                hotspot_y,
                            } => {
                                cursor_view.update(cx, |cv, cx| {
                                    cv.set_custom_shape(img, width, height, hotspot_x, hotspot_y, cx);
                                });
                                (CursorStyle::Arrow, true, true)
                            }
                        };
                        if this.remote_cursor_style != next_style
                            || this.remote_cursor_has_custom_image != next_custom
                            || this.remote_cursor_hide_os != next_hide_os
                        {
                            this.remote_cursor_style = next_style;
                            this.remote_cursor_has_custom_image = next_custom;
                            this.remote_cursor_hide_os = next_hide_os;
                            crate::keyboard_grab::set_window_os_cursor_hidden(
                                this.window_hwnd,
                                this.canvas_hovered && next_hide_os && this.cursor_render_ctx.get().0,
                            );
                            cx.notify();
                        }
                        true
                    })
                    .unwrap_or(false);
                if !alive {
                    break;
                }
            }
            drop(out_rx);
            rt_handle.abort();
        })
    }

    pub fn sync_preferences(
        &mut self,
        remote_cursor_sync: bool,
        escape_chord: KeyboardGrabEscapeChord,
        auto_grab_in_fullscreen: bool,
        cx: &mut Context<Self>,
    ) {
        self.remote_cursor_sync = remote_cursor_sync;
        self.escape_chord = escape_chord;
        self.auto_grab_in_fullscreen = auto_grab_in_fullscreen;
        if !remote_cursor_sync {
            self.remote_cursor_style = CursorStyle::Arrow;
            self.remote_cursor_has_custom_image = false;
            self.remote_cursor_hide_os = false;
            crate::keyboard_grab::set_window_os_cursor_hidden(self.window_hwnd, false);
            self.cursor_view
                .update(cx, |cv, cx| cv.clear_custom_shape(cx));
        }
        cx.notify();
    }

    fn is_monitor_interactive(&self, info: &SessionInfo) -> bool {
        info.connected
            && VersyxDeskWorkbench::is_human_input_mode(info.control_mode)
            && info
                .remote_monitors
                .iter()
                .any(|m| m.index == self.monitor_index)
    }

    fn poll_tick(&mut self, cx: &mut Context<Self>) {
        let mut changed = false;
        let now = Instant::now();
        if let Some(hide_at) = self.fullscreen_pill_hide_at
            && now >= hide_at
        {
            self.fullscreen_pill_hide_at = None;
            if !self.fullscreen_pill_hovered {
                self.fullscreen_pill_visible = false;
                changed = true;
            }
        }
        let info = self.session.get_info();
        let mon_dims = info
            .remote_monitors
            .iter()
            .find(|m| m.index == self.monitor_index)
            .map(|m| (m.width, m.height));
        let poll_state = (
            info.connected,
            info.reconnect.is_some(),
            info.control_mode,
            mon_dims,
        );
        if poll_state != self.last_poll_state {
            self.last_poll_state = poll_state;
            changed = true;
        }
        if !self.is_monitor_interactive(&info) {
            self.grab_handle
                .set_window_armed(self.grab_slot, self.window_hwnd, false);
            if !self.held_modifier_syms.is_empty()
                || !self.grabbed_pressed_keys.is_empty()
                || !self.pressed_keys.is_empty()
                || self.pressed_mouse_mask != 0
            {
                self.remote_cursor_hide_os = false;
        self.canvas_hovered = false;
        crate::keyboard_grab::set_window_os_cursor_hidden(self.window_hwnd, false);
        self.release_held_modifiers(true, cx);
            }
        }
        if changed {
            cx.notify();
        }
    }

    fn is_grab_armed(&self, window: &Window) -> bool {
        let info = self.session.get_info();
        self.keyboard_grab_enabled
            && self.window_hwnd != 0
            && window.is_window_active()
            && self.viewport_focus.is_focused(window)
            && self.is_monitor_interactive(&info)
    }

    fn sync_grab_arming(&self, window: &Window) {
        let armed = self.is_grab_armed(window);
        self.grab_handle
            .set_window_armed(self.grab_slot, self.window_hwnd, armed);
    }

    fn set_grab_enabled(
        &mut self,
        enabled: bool,
        auto_engaged: bool,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        if enabled {
            let info = self.session.get_info();
            if !self.is_monitor_interactive(&info) {
                return;
            }
            let started = self
                .parent_wb
                .update(cx, |wb, _| wb.ensure_popout_grab_hook_running())
                .ok()
                .and_then(Result::ok)
                .is_some();
            if started {
                self.keyboard_grab_enabled = true;
                self.keyboard_grab_auto_engaged = auto_engaged;
                self.grab_enabled_flag.store(true, Ordering::Release);
                if let Some(w) = window {
                    w.focus(&self.viewport_focus, cx);
                    self.sync_grab_arming(w);
                }
            }
        } else {
            self.keyboard_grab_enabled = false;
            self.keyboard_grab_auto_engaged = false;
            self.grab_enabled_flag.store(false, Ordering::Release);
            self.grab_handle
                .set_window_armed(self.grab_slot, self.window_hwnd, false);
            let _ = self.parent_wb.update(cx, |wb, cx| {
                wb.maybe_stop_grab_hook_if_idle(cx);
            });
            self.remote_cursor_hide_os = false;
        self.canvas_hovered = false;
        crate::keyboard_grab::set_window_os_cursor_hidden(self.window_hwnd, false);
        self.release_held_modifiers(true, cx);
        }
        cx.notify();
    }

    fn sync_fullscreen_transition(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now_fs = window.is_fullscreen();
        if now_fs != self.is_fullscreen {
            self.is_fullscreen = now_fs;
            if now_fs {
                self.fullscreen_pill_visible = true;
                self.fullscreen_pill_hovered = false;
                self.fullscreen_pill_hide_at = Some(Instant::now() + Duration::from_millis(2500));
                if self.auto_grab_in_fullscreen && !self.keyboard_grab_enabled {
                    self.set_grab_enabled(true, true, Some(window), cx);
                } else {
                    window.focus(&self.viewport_focus, cx);
                }
            } else {
                self.fullscreen_pill_visible = false;
                self.fullscreen_pill_hovered = false;
                self.fullscreen_pill_hide_at = None;
                if self.keyboard_grab_auto_engaged {
                    self.set_grab_enabled(false, false, Some(window), cx);
                }
            }
            cx.notify();
        }
        self.sync_grab_arming(window);
    }

    /// Handles a `WH_KEYBOARD_LL` grab event routed by `VersyxDeskWorkbench`.
    /// Returns `true` when an Escape Chord disarmed grab so the parent workbench can call
    /// `maybe_stop_grab_hook_if_idle` AFTER this entity lease ends (avoiding GPUI double-lease panics).
    pub fn handle_grab_event(&mut self, ev: GrabEvent, cx: &mut Context<Self>) -> bool {
        match ev {
            GrabEvent::EscapeChord { hwnd, chord } => {
                if hwnd != self.window_hwnd {
                    return false;
                }
                self.keyboard_grab_enabled = false;
                self.keyboard_grab_auto_engaged = false;
                self.grab_enabled_flag.store(false, Ordering::Release);
                let esc_key = match chord {
                    KeyboardGrabEscapeChord::CtrlAltG => "g",
                    KeyboardGrabEscapeChord::CtrlAltHome => "home",
                    KeyboardGrabEscapeChord::CtrlAltF12 => "f12",
                    KeyboardGrabEscapeChord::ScrollLock => "scrolllock",
                };
                self.suppressed_keyups.insert(esc_key.to_string());
                self.grab_handle
                    .set_window_armed(self.grab_slot, self.window_hwnd, false);
                self.release_held_modifiers(false, cx);
                if self.is_fullscreen {
                    self.fullscreen_pill_visible = true;
                    self.fullscreen_pill_hide_at = Some(Instant::now() + Duration::from_secs(4));
                }
                cx.notify();
                true
            }
            GrabEvent::Key {
                hwnd,
                keysym: ks,
                pressed,
                required_mods,
            } => {
                if hwnd != self.window_hwnd {
                    return false;
                }
                let is_win_ks = ks == keysym::WIN || ks == keysym::SUPER_RIGHT;
                if !pressed {
                    let tracked = if is_win_ks {
                        self.held_modifier_syms.remove(&ks)
                    } else {
                        self.grabbed_pressed_keys.remove(&ks)
                    };
                    if tracked {
                        self.session.send_human_key(false, ks);
                    }
                    return false;
                }
                if !self.keyboard_grab_enabled {
                    return false;
                }
                let info = self.session.get_info();
                if !self.is_monitor_interactive(&info) {
                    return false;
                }
                if required_mods.ctrl && !self.held_modifier_syms.contains(&keysym::CTRL) {
                    self.session.send_human_key(true, keysym::CTRL);
                    self.held_modifier_syms.insert(keysym::CTRL);
                    self.prev_mods.control = true;
                }
                if required_mods.alt && !self.held_modifier_syms.contains(&keysym::ALT) {
                    self.session.send_human_key(true, keysym::ALT);
                    self.held_modifier_syms.insert(keysym::ALT);
                    self.prev_mods.alt = true;
                }
                if required_mods.shift && !self.held_modifier_syms.contains(&keysym::SHIFT) {
                    self.session.send_human_key(true, keysym::SHIFT);
                    self.held_modifier_syms.insert(keysym::SHIFT);
                    self.prev_mods.shift = true;
                }
                if required_mods.win
                    && !self.held_modifier_syms.contains(&keysym::WIN)
                    && !self.held_modifier_syms.contains(&keysym::SUPER_RIGHT)
                {
                    self.session.send_human_key(true, keysym::WIN);
                    self.held_modifier_syms.insert(keysym::WIN);
                }
                self.session.send_human_key(true, ks);
                if is_win_ks {
                    self.held_modifier_syms.insert(ks);
                } else {
                    self.grabbed_pressed_keys.insert(ks);
                }
                false
            }
        }
    }

    fn release_held_modifiers(&mut self, reset_prev_mods: bool, cx: &mut Context<Self>) {
        for (_, sym) in self.pressed_keys.drain() {
            self.session.send_human_key(false, sym);
        }
        for sym in self.grabbed_pressed_keys.drain() {
            self.session.send_human_key(false, sym);
        }
        for &sym in &self.held_modifier_syms {
            self.session.send_human_key(false, sym);
        }
        if self.pressed_mouse_mask != 0 {
            let (rx, ry) = self.last_hover_coords.unwrap_or((0, 0));
            self.session
                .send_human_mouse_on_monitor(self.monitor_index, rx, ry, 0);
            self.pressed_mouse_mask = 0;
        }
        self.held_modifier_syms.clear();
        if reset_prev_mods {
            self.prev_mods = Modifiers::default();
        }
        cx.notify();
    }

    pub fn cleanup_before_close(
        &mut self,
        notify_parent: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.closed_notified {
            return;
        }
        self.closed_notified = true;
        self.keyboard_grab_enabled = false;
        self.keyboard_grab_auto_engaged = false;
        self.grab_enabled_flag.store(false, Ordering::Release);
        self.grab_handle
            .set_window_armed(self.grab_slot, self.window_hwnd, false);
        self.remote_cursor_hide_os = false;
        self.canvas_hovered = false;
        crate::keyboard_grab::set_window_os_cursor_hidden(self.window_hwnd, false);
        self.release_held_modifiers(true, cx);
        self.frame_view.update(cx, |fv, cx| fv.clear(window, cx));
        self.cursor_view.update(cx, |cv, cx| cv.clear(window, cx));
        if notify_parent {
            let sid = self.session_id.clone();
            let mon_idx = self.monitor_index;
            let _ = self.parent_wb.update(cx, |wb, cx| {
                wb.on_monitor_window_closed(&sid, mon_idx, cx);
            });
        }
    }

    fn update_cursor_local_pos(&mut self, pos: Option<Point<Pixels>>, cx: &mut Context<Self>) {
        if self.cursor_local_pos.get() != pos {
            self.cursor_local_pos.set(pos);
            if self.remote_cursor_has_custom_image && self.cursor_render_ctx.get().0 {
                self.cursor_view.update(cx, |_, cx| cx.notify());
            }
        }
    }

    fn handle_key_down(&mut self, evt: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key_lower = evt.keystroke.key.to_ascii_lowercase();
        if key_lower == "f11"
            && !evt.keystroke.modifiers.control
            && !evt.keystroke.modifiers.alt
            && !evt.keystroke.modifiers.shift
            && !evt.keystroke.modifiers.platform
        {
            let now = Instant::now();
            if self.f11_key_held
                && self
                    .last_f11_event
                    .is_some_and(|t| now.duration_since(t) > Duration::from_millis(1100))
            {
                self.f11_key_held = false;
            }
            if self.f11_key_held {
                self.last_f11_event = Some(now);
                cx.stop_propagation();
                return;
            }
            if !self.is_grab_armed(window) {
                self.f11_key_held = true;
                self.last_f11_event = Some(now);
                self.suppressed_keyups.insert("f11".to_string());
                self.remote_cursor_hide_os = false;
        self.canvas_hovered = false;
        crate::keyboard_grab::set_window_os_cursor_hidden(self.window_hwnd, false);
        self.release_held_modifiers(true, cx);
                window.toggle_fullscreen();
                cx.stop_propagation();
                return;
            }
        }
        self.suppressed_keyups.remove(&key_lower);
        let info = self.session.get_info();
        if !self.is_monitor_interactive(&info) {
            return;
        }
        if let Some(sym) = keystroke_to_x11_keysym(&evt.keystroke, self.prev_capslock) {
            let phys = VersyxDeskWorkbench::physical_key_id(&evt.keystroke, Some(sym));
            if let Some(prev_sym) = self.pressed_keys.insert(phys, sym)
                && prev_sym != sym
            {
                self.session.send_human_key(false, prev_sym);
            }
            self.session.send_human_key(true, sym);
        }
        cx.stop_propagation();
    }

    fn handle_key_up(&mut self, evt: &KeyUpEvent, cx: &mut Context<Self>) {
        let key_lower = evt.keystroke.key.to_ascii_lowercase();
        if key_lower == "f11" {
            self.f11_key_held = false;
        }
        if self.suppressed_keyups.remove(&key_lower) {
            cx.stop_propagation();
            return;
        }
        let fallback_sym = keystroke_to_x11_keysym(&evt.keystroke, self.prev_capslock);
        let phys = VersyxDeskWorkbench::physical_key_id(&evt.keystroke, fallback_sym);
        let tracked = self.pressed_keys.remove(&phys).or_else(|| {
            self.pressed_keys
                .remove(&PhysicalKeyId::Named(evt.keystroke.key.to_lowercase()))
        });
        let sym = tracked.or_else(|| {
            let info = self.session.get_info();
            if self.is_monitor_interactive(&info) {
                fallback_sym
            } else {
                None
            }
        });
        if let Some(sym) = sym {
            self.session.send_human_key(false, sym);
        }
        cx.stop_propagation();
    }

    fn handle_modifiers_changed(&mut self, evt: &ModifiersChangedEvent, cx: &mut Context<Self>) {
        let next = evt.modifiers;
        let next_caps = evt.capslock.on;
        let info = self.session.get_info();
        if !self.is_monitor_interactive(&info) {
            self.prev_mods = next;
            self.prev_capslock = next_caps;
            return;
        }
        let checks = [
            (self.prev_mods.control, next.control, keysym::CTRL),
            (self.prev_mods.alt, next.alt, keysym::ALT),
            (self.prev_mods.shift, next.shift, keysym::SHIFT),
            (self.prev_mods.platform, next.platform, keysym::WIN),
        ];
        for (was, is_now, sym) in checks {
            if was != is_now {
                if is_now {
                    self.session.send_human_key(true, sym);
                    self.held_modifier_syms.insert(sym);
                } else if self.held_modifier_syms.remove(&sym) {
                    self.session.send_human_key(false, sym);
                }
            }
        }
        if next_caps != self.prev_capslock {
            self.session.send_human_key(true, keysym::CAPS_LOCK);
            self.session.send_human_key(false, keysym::CAPS_LOCK);
        }
        self.prev_mods = next;
        self.prev_capslock = next_caps;
        cx.stop_propagation();
    }

    fn handle_tab(&mut self, shift: bool, cx: &mut Context<Self>) {
        let info = self.session.get_info();
        if !self.is_monitor_interactive(&info) {
            return;
        }
        if shift {
            let need_shift = !self.held_modifier_syms.contains(&keysym::SHIFT);
            if need_shift {
                self.session.send_human_key(true, keysym::SHIFT);
            }
            self.session.send_human_key(true, keysym::TAB);
            self.session.send_human_key(false, keysym::TAB);
            if need_shift {
                self.session.send_human_key(false, keysym::SHIFT);
            }
        } else {
            self.session.send_human_key(true, keysym::TAB);
            self.session.send_human_key(false, keysym::TAB);
        }
        cx.stop_propagation();
    }
}

impl Render for MonitorWindowView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_grab_arming(window);
        if window.is_fullscreen() != self.is_fullscreen {
            let weak = cx.entity().downgrade();
            window.defer(cx, move |window, cx| {
                let _ = weak.update(cx, |this, cx| {
                    this.sync_fullscreen_transition(window, cx);
                });
            });
        }

        let info = self.session.get_info();
        let mon_info = info
            .remote_monitors
            .iter()
            .find(|m| m.index == self.monitor_index);
        let remote_w = mon_info.map(|m| m.width).unwrap_or(info.width).max(1);
        let remote_h = mon_info.map(|m| m.height).unwrap_or(info.height).max(1);
        let is_fs = window.is_fullscreen();
        let win_size = window.viewport_size();
        let stage_w = self
            .stage_bounds
            .get()
            .map(|b| b.size.width.into())
            .unwrap_or_else(|| {
                let w: f32 = win_size.width.into();
                w.max(320.0)
            });
        let stage_h = self
            .stage_bounds
            .get()
            .map(|b| b.size.height.into())
            .unwrap_or_else(|| {
                let h: f32 = win_size.height.into();
                let bar = if is_fs { 0.0 } else { POPOUT_TITLEBAR_HEIGHT };
                (h - bar).max(200.0)
            });

        let tf = compute_viewport_transform(stage_w, stage_h, remote_w, remote_h, self.scale_mode);
        let apply_cursor = self.remote_cursor_sync
            && info.connected
            && info.headless_ready
            && info.cursor_shape_supported
            && !matches!(info.control_mode, ControlMode::Watch);
        self.cursor_render_ctx.set((apply_cursor, remote_w, remote_h));
        crate::keyboard_grab::set_window_os_cursor_hidden(
            self.window_hwnd,
            self.canvas_hovered && apply_cursor && self.remote_cursor_hide_os,
        );
        let canvas_cursor = if apply_cursor {
            self.remote_cursor_style
        } else {
            CursorStyle::Arrow
        };

        let status_dot = if !info.connected {
            theme::rose_400()
        } else if !VersyxDeskWorkbench::is_human_input_mode(info.control_mode) {
            theme::amber_400()
        } else {
            theme::signal_live()
        };
        let grab_on = self.keyboard_grab_enabled;
        let grab_armed = self.is_grab_armed(window);
        let esc_label = self.escape_chord.label();
        let esc_badge = self.escape_chord.short_badge();
        let mon_num = self.monitor_index + 1;

        let cb_measure = self.canvas_bounds.clone();
        let cb_move = self.canvas_bounds.clone();
        let cb_down_l = self.canvas_bounds.clone();
        let cb_down_m = self.canvas_bounds.clone();
        let cb_down_r = self.canvas_bounds.clone();
        let cb_up_l = self.canvas_bounds.clone();
        let cb_up_m = self.canvas_bounds.clone();
        let cb_up_r = self.canvas_bounds.clone();
        let cb_scroll = self.canvas_bounds.clone();
        let sb_measure = self.stage_bounds.clone();
        let mon_idx = self.monitor_index;
        let can_interact = info.connected && mon_info.is_some();

        let frame_box = div()
            .id("popout-desktop-canvas")
            .relative()
            .flex()
            .bg(rgba(0x000000ff))
            .overflow_hidden()
            .cursor(canvas_cursor)
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                this.canvas_hovered = *hovered;
                let hide = *hovered
                    && this.remote_cursor_hide_os
                    && this.cursor_render_ctx.get().0;
                crate::keyboard_grab::set_window_os_cursor_hidden(this.window_hwnd, hide);
                if !hovered {
                    this.update_cursor_local_pos(None, cx);
                }
            }))
            .when(self.scale_mode == ScaleMode::Fill, |d| d.size_full())
            .when(self.scale_mode != ScaleMode::Fill, |d| {
                d.flex_none().w(px(tf.draw_w)).h(px(tf.draw_h)).rounded_lg()
            })
            .child(
                canvas(
                    move |bounds, _, _| cb_measure.set(Some(bounds)),
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .on_mouse_move(cx.listener(move |this, evt: &MouseMoveEvent, _, cx| {
                if !can_interact {
                    return;
                }
                let Some(cb) = cb_move.get() else {
                    return;
                };
                if let Some((rx, ry)) =
                    map_canvas_point_to_remote(evt.position, cb, remote_w, remote_h)
                {
                    this.update_cursor_local_pos(Some(evt.position), cx);
                    this.last_hover_coords = Some((rx, ry));
                    let now = Instant::now();
                    if this.pressed_mouse_mask != 0
                        || now.duration_since(this.last_hover_send) >= Duration::from_millis(16)
                    {
                        this.last_hover_send = now;
                        this.session.send_human_mouse_on_monitor(
                            mon_idx,
                            rx,
                            ry,
                            i32::from(this.pressed_mouse_mask),
                        );
                    }
                } else {
                    this.update_cursor_local_pos(None, cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, evt: &MouseDownEvent, window, cx| {
                    if !can_interact {
                        return;
                    }
                    window.focus(&this.viewport_focus, cx);
                    this.pressed_mouse_mask |=
                        VersyxDeskWorkbench::mouse_button_bit(MouseButton::Left);
                    if let Some(cb) = cb_down_l.get()
                        && let Some((rx, ry)) =
                            map_canvas_point_to_remote(evt.position, cb, remote_w, remote_h)
                    {
                        this.update_cursor_local_pos(Some(evt.position), cx);
                        this.last_hover_coords = Some((rx, ry));
                        this.session.send_human_mouse_on_monitor(
                            mon_idx,
                            rx,
                            ry,
                            i32::from(this.pressed_mouse_mask),
                        );
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(move |this, evt: &MouseDownEvent, window, cx| {
                    if !can_interact {
                        return;
                    }
                    window.focus(&this.viewport_focus, cx);
                    this.pressed_mouse_mask |=
                        VersyxDeskWorkbench::mouse_button_bit(MouseButton::Middle);
                    if let Some(cb) = cb_down_m.get()
                        && let Some((rx, ry)) =
                            map_canvas_point_to_remote(evt.position, cb, remote_w, remote_h)
                    {
                        this.update_cursor_local_pos(Some(evt.position), cx);
                        this.last_hover_coords = Some((rx, ry));
                        this.session.send_human_mouse_on_monitor(
                            mon_idx,
                            rx,
                            ry,
                            i32::from(this.pressed_mouse_mask),
                        );
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, evt: &MouseDownEvent, window, cx| {
                    if !can_interact {
                        return;
                    }
                    window.focus(&this.viewport_focus, cx);
                    this.pressed_mouse_mask |=
                        VersyxDeskWorkbench::mouse_button_bit(MouseButton::Right);
                    if let Some(cb) = cb_down_r.get()
                        && let Some((rx, ry)) =
                            map_canvas_point_to_remote(evt.position, cb, remote_w, remote_h)
                    {
                        this.update_cursor_local_pos(Some(evt.position), cx);
                        this.last_hover_coords = Some((rx, ry));
                        this.session.send_human_mouse_on_monitor(
                            mon_idx,
                            rx,
                            ry,
                            i32::from(this.pressed_mouse_mask),
                        );
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, evt: &MouseUpEvent, _, cx| {
                    this.pressed_mouse_mask &=
                        !VersyxDeskWorkbench::mouse_button_bit(MouseButton::Left);
                    if let Some(cb) = cb_up_l.get()
                        && let Some((rx, ry)) =
                            map_canvas_point_to_remote(evt.position, cb, remote_w, remote_h)
                    {
                        this.update_cursor_local_pos(Some(evt.position), cx);
                        this.session.send_human_mouse_on_monitor(
                            mon_idx,
                            rx,
                            ry,
                            i32::from(this.pressed_mouse_mask),
                        );
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Middle,
                cx.listener(move |this, evt: &MouseUpEvent, _, cx| {
                    this.pressed_mouse_mask &=
                        !VersyxDeskWorkbench::mouse_button_bit(MouseButton::Middle);
                    if let Some(cb) = cb_up_m.get()
                        && let Some((rx, ry)) =
                            map_canvas_point_to_remote(evt.position, cb, remote_w, remote_h)
                    {
                        this.update_cursor_local_pos(Some(evt.position), cx);
                        this.session.send_human_mouse_on_monitor(
                            mon_idx,
                            rx,
                            ry,
                            i32::from(this.pressed_mouse_mask),
                        );
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Right,
                cx.listener(move |this, evt: &MouseUpEvent, _, cx| {
                    this.pressed_mouse_mask &=
                        !VersyxDeskWorkbench::mouse_button_bit(MouseButton::Right);
                    if let Some(cb) = cb_up_r.get()
                        && let Some((rx, ry)) =
                            map_canvas_point_to_remote(evt.position, cb, remote_w, remote_h)
                    {
                        this.update_cursor_local_pos(Some(evt.position), cx);
                        this.session.send_human_mouse_on_monitor(
                            mon_idx,
                            rx,
                            ry,
                            i32::from(this.pressed_mouse_mask),
                        );
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(move |this, _, _, _| {
                    let bit = VersyxDeskWorkbench::mouse_button_bit(MouseButton::Left);
                    if this.pressed_mouse_mask & bit != 0 {
                        this.pressed_mouse_mask &= !bit;
                        let (rx, ry) = this.last_hover_coords.unwrap_or((0, 0));
                        this.session.send_human_mouse_on_monitor(
                            mon_idx,
                            rx,
                            ry,
                            i32::from(this.pressed_mouse_mask),
                        );
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Middle,
                cx.listener(move |this, _, _, _| {
                    let bit = VersyxDeskWorkbench::mouse_button_bit(MouseButton::Middle);
                    if this.pressed_mouse_mask & bit != 0 {
                        this.pressed_mouse_mask &= !bit;
                        let (rx, ry) = this.last_hover_coords.unwrap_or((0, 0));
                        this.session.send_human_mouse_on_monitor(
                            mon_idx,
                            rx,
                            ry,
                            i32::from(this.pressed_mouse_mask),
                        );
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Right,
                cx.listener(move |this, _, _, _| {
                    let bit = VersyxDeskWorkbench::mouse_button_bit(MouseButton::Right);
                    if this.pressed_mouse_mask & bit != 0 {
                        this.pressed_mouse_mask &= !bit;
                        let (rx, ry) = this.last_hover_coords.unwrap_or((0, 0));
                        this.session.send_human_mouse_on_monitor(
                            mon_idx,
                            rx,
                            ry,
                            i32::from(this.pressed_mouse_mask),
                        );
                    }
                }),
            )
            .on_scroll(cx.listener(move |this, evt: &ScrollEvent, _, cx| {
                if !can_interact {
                    return;
                }
                let Some(cb) = cb_scroll.get() else {
                    return;
                };
                let Some((rx, ry)) =
                    map_canvas_point_to_remote(evt.position, cb, remote_w, remote_h)
                else {
                    return;
                };
                this.update_cursor_local_pos(Some(evt.position), cx);
                let delta = evt.delta.pixel_delta(px(24.));
                let dy: f32 = delta.y.into();
                let dx: f32 = delta.x.into();
                if dy.abs() > 0.5 || dx.abs() > 0.5 {
                    let wy = if dy.abs() > 0.5 {
                        let scaled = (dy / 24.0 * 120.0).round().clamp(-600.0, 600.0) as i16;
                        if scaled == 0 {
                            if dy > 0.0 { 120 } else { -120 }
                        } else {
                            scaled
                        }
                    } else {
                        0
                    };
                    let wx = if dx.abs() > 0.5 {
                        (dx / 24.0 * 120.0).round().clamp(-600.0, 600.0) as i16
                    } else {
                        0
                    };
                    this.session.send_human_wheel_on_monitor(
                        mon_idx,
                        rx,
                        ry,
                        i32::from(this.pressed_mouse_mask),
                        wy,
                        wx,
                    );
                    cx.stop_propagation();
                }
            }))
            .child(div().absolute().inset_0().child(self.frame_view.clone()))
            .child(div().absolute().inset_0().child(self.cursor_view.clone()));

        let stage_body = match self.scale_mode {
            ScaleMode::Native => {
                let center_x = (remote_w as f32) <= stage_w;
                let center_y = (remote_h as f32) <= stage_h;
                div()
                    .id("popout-native-scroll")
                    .size_full()
                    .overflow_scrollbar()
                    .child(
                        div()
                            .min_w_full()
                            .min_h_full()
                            .flex()
                            .when(center_x, |d| d.justify_center())
                            .when(!center_x, |d| d.justify_start())
                            .when(center_y, |d| d.items_center())
                            .when(!center_y, |d| d.items_start())
                            .child(frame_box),
                    )
                    .into_any_element()
            }
            ScaleMode::Fill => div().size_full().flex().child(frame_box).into_any_element(),
            ScaleMode::Fit => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(frame_box)
                .into_any_element(),
        };

        let is_max = window.is_maximized();
        let scale_mode_now = self.scale_mode;

        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::bg_app())
            .font_family(theme::UI_FONT)
            .text_color(theme::text_primary())
            // Windowed compact integrated title bar (hidden in Fullscreen!)
            .when(!is_fs, |root| {
                root.child(
                    div()
                        .flex_none()
                        .h(px(POPOUT_TITLEBAR_HEIGHT))
                        .w_full()
                        .bg(theme::bg_topbar())
                        .border_b_1()
                        .border_color(theme::border_hairline())
                        .pl(px(10.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(div().flex_none().size(px(7.)).rounded_full().bg(status_dot))
                        .child(
                            div()
                                .max_w(px(180.))
                                .truncate()
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text_primary())
                                .child(info.host_name.clone()),
                        )
                        .child(
                            div()
                                .flex_none()
                                .px(px(6.))
                                .py(px(1.5))
                                .rounded(px(theme::RADIUS_XS))
                                .bg(theme::bg_pill())
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_2XS))
                                .text_color(theme::text_muted())
                                .child(format!("Display {mon_num} · {remote_w}×{remote_h}")),
                        )
                        // Empty flexible drag spacer (NEVER wraps interactive buttons!)
                        .child(
                            div()
                                .flex_1()
                                .h_full()
                                .window_control_area(WindowControlArea::Drag),
                        )
                        // Scale mode toggle (Fit / Fill / 1:1)
                        .child(
                            div()
                                .flex_none()
                                .flex()
                                .items_center()
                                .gap(px(2.))
                                .p(px(2.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(theme::bg_input())
                                .children(
                                    [
                                        (ScaleMode::Fit, "Fit"),
                                        (ScaleMode::Fill, "Fill"),
                                        (ScaleMode::Native, "1:1"),
                                    ]
                                    .into_iter()
                                    .enumerate()
                                    .map(|(ix, (m, lbl))| {
                                        let active = m == scale_mode_now;
                                        div()
                                            .id(("pop-scale", ix))
                                            .px(px(6.))
                                            .py(px(2.))
                                            .rounded(px(theme::RADIUS_XS))
                                            .bg(if active {
                                                theme::bg_selected()
                                            } else {
                                                rgba(0x00000000).into()
                                            })
                                            .text_size(px(theme::TEXT_2XS))
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(if active {
                                                theme::text_white()
                                            } else {
                                                theme::text_muted()
                                            })
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.scale_mode = m;
                                                window.focus(&this.viewport_focus, cx);
                                                cx.notify();
                                            }))
                                            .child(lbl)
                                    }),
                                ),
                        )
                        // Grab toggle
                        .child(
                            div()
                                .id("pop-grab")
                                .flex_none()
                                .h(px(24.))
                                .px(px(7.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(if grab_armed {
                                    theme::signal_live_bg()
                                } else if grab_on {
                                    theme::bg_selected()
                                } else {
                                    rgba(0x00000000).into()
                                })
                                .border_1()
                                .border_color(if grab_armed {
                                    theme::signal_live_border()
                                } else {
                                    rgba(0x00000000).into()
                                })
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .text_size(px(theme::TEXT_2XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(if grab_armed {
                                    theme::signal_live_text()
                                } else if grab_on {
                                    theme::text_white()
                                } else {
                                    theme::text_secondary()
                                })
                                .cursor_pointer()
                                .hover(|s| {
                                    if grab_armed {
                                        s
                                    } else {
                                        s.bg(theme::bg_hover()).text_color(theme::text_white())
                                    }
                                })
                                .tooltip(move |window, cx| {
                                    Tooltip::new(format!(
                                        "Grab All Keys on Display {mon_num} (Escape: {esc_label})"
                                    ))
                                    .build(window, cx)
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    let next = !this.keyboard_grab_enabled;
                                    this.set_grab_enabled(next, false, Some(window), cx);
                                }))
                                .child(Icon::new(VersyxIcon::Keyboard).size(px(11.5)))
                                .child(if grab_on { "Grabbed" } else { "Grab" }),
                        )
                        // Fullscreen button
                        .child(
                            div()
                                .id("pop-fullscreen")
                                .flex_none()
                                .size(px(24.))
                                .rounded(px(theme::RADIUS_SM))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_color(theme::text_secondary())
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_white()))
                                .tooltip(|window, cx| {
                                    Tooltip::new("Fullscreen (F11)").build(window, cx)
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.release_held_modifiers(true, cx);
                                    window.toggle_fullscreen();
                                }))
                                .child(Icon::new(IconName::Maximize).size(px(12.))),
                        )
                        // Flush-right native Win32 caption buttons
                        .child(
                            div()
                                .flex_none()
                                .h_full()
                                .flex()
                                .items_center()
                                .child(
                                    div()
                                        .w(px(36.))
                                        .h_full()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .window_control_area(WindowControlArea::Min)
                                        .hover(|s| s.bg(theme::bg_hover()))
                                        .child(
                                            Icon::new(IconName::WindowMinimize)
                                                .size(px(11.))
                                                .text_color(theme::text_secondary()),
                                        ),
                                )
                                .child(
                                    div()
                                        .w(px(36.))
                                        .h_full()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .window_control_area(WindowControlArea::Max)
                                        .hover(|s| s.bg(theme::bg_hover()))
                                        .child(
                                            Icon::new(if is_max {
                                                IconName::WindowRestore
                                            } else {
                                                IconName::WindowMaximize
                                            })
                                            .size(px(11.))
                                            .text_color(theme::text_secondary()),
                                        ),
                                )
                                .child(
                                    div()
                                        .w(px(36.))
                                        .h_full()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .window_control_area(WindowControlArea::Close)
                                        .hover(|s| s.bg(rgba(0xe11d48dd)))
                                        .child(
                                            Icon::new(IconName::WindowClose)
                                                .size(px(11.))
                                                .text_color(theme::text_secondary()),
                                        ),
                                ),
                        ),
                )
            })
            // Main stage (strictly `.flex().flex_col().overflow_hidden()` around scroll area)
            .child(
                div()
                    .id("popout-stage")
                    .key_context("RemoteViewport")
                    .relative()
                    .flex_1()
                    .min_h(px(0.))
                    .w_full()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .bg(theme::bg_stage())
                    .track_focus(&self.viewport_focus)
                    .on_action(cx.listener(|this, _: &ViewportTab, _, cx| {
                        this.handle_tab(false, cx);
                    }))
                    .on_action(cx.listener(|this, _: &ViewportShiftTab, _, cx| {
                        this.handle_tab(true, cx);
                    }))
                    .on_key_down(cx.listener(|this, evt, window, cx| {
                        this.handle_key_down(evt, window, cx);
                    }))
                    .on_key_up(cx.listener(|this, evt, _, cx| {
                        this.handle_key_up(evt, cx);
                    }))
                    .on_modifiers_changed(cx.listener(|this, evt, _, cx| {
                        this.handle_modifiers_changed(evt, cx);
                    }))
                    .child(
                        canvas(
                            move |bounds, window, _| {
                                let prev = sb_measure.get().map(|b| b.size);
                                sb_measure.set(Some(bounds));
                                if prev != Some(bounds.size) {
                                    window.refresh();
                                }
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
                    .child(stage_body)
                    .when(!info.connected || mon_info.is_none(), |stage| {
                        let msg = if !info.connected {
                            if info.reconnect.is_some() {
                                format!("Reconnecting to {}…", info.host_name)
                            } else {
                                format!("Disconnected from {}", info.host_name)
                            }
                        } else {
                            format!("Display {mon_num} is no longer reported by {}", info.host_name)
                        };
                        stage.child(
                            div()
                                .id("popout-status-overlay")
                                .absolute()
                                .inset_0()
                                .bg(rgba(0x060606cc))
                                .occlude()
                                .cursor_default()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
                                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                                .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_mouse_up(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
                                .on_mouse_up(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                                .on_scroll(|_, _, cx| cx.stop_propagation())
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    div()
                                        .px(px(14.))
                                        .py(px(8.))
                                        .rounded(px(theme::RADIUS_MD))
                                        .bg(theme::bg_topbar())
                                        .border_1()
                                        .border_color(theme::border_strong())
                                        .text_size(px(theme::TEXT_SM))
                                        .text_color(theme::text_primary())
                                        .child(msg),
                                ),
                        )
                    })
                    // Fullscreen auto-hiding floating pill for pop-out window
                    .when(is_fs, |stage| {
                        if self.fullscreen_pill_visible {
                            let scale_lbl = match self.scale_mode {
                                ScaleMode::Fit => "Fit",
                                ScaleMode::Fill => "Fill",
                                ScaleMode::Native => "1:1",
                            };
                            stage.child(
                                div()
                                    .absolute()
                                    .top_0()
                                    .left_0()
                                    .right_0()
                                    .px(px(8.))
                                    .flex()
                                    .justify_center()
                                    .child(
                                        div()
                                            .id("popout-fs-pill-bridge")
                                            .pt(px(8.))
                                            .flex()
                                            .justify_center()
                                            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                                                this.fullscreen_pill_hovered = *hovered;
                                                if *hovered {
                                                    this.fullscreen_pill_visible = true;
                                                    this.fullscreen_pill_hide_at = None;
                                                    this.update_cursor_local_pos(None, cx);
                                                } else if this.is_fullscreen {
                                                    this.fullscreen_pill_hide_at = Some(
                                                        Instant::now()
                                                            + Duration::from_millis(1200),
                                                    );
                                                }
                                            }))
                                            .child(
                                                div()
                                                    .id("popout-fs-pill")
                                                    .h(px(30.))
                                                    .px(px(9.))
                                                    .rounded(px(theme::RADIUS_MD))
                                                    .bg(rgba(0x0c0c0cf2))
                                                    .border_1()
                                                    .border_color(theme::border_strong())
                                                    .shadow_lg()
                                                    .occlude()
                                                    .cursor_default()
                                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                        cx.stop_propagation()
                                                    })
                                                    .on_mouse_up(MouseButton::Left, |_, _, cx| {
                                                        cx.stop_propagation()
                                                    })
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(6.))
                                                    .child(
                                                        div()
                                                            .flex_none()
                                                            .size(px(6.))
                                                            .rounded_full()
                                                            .bg(status_dot),
                                                    )
                                                    .child(
                                                        div()
                                                            .max_w(px(160.))
                                                            .truncate()
                                                            .text_size(px(theme::TEXT_XS))
                                                            .font_weight(gpui::FontWeight::MEDIUM)
                                                            .text_color(theme::text_primary())
                                                            .child(format!(
                                                                "{} · Disp {mon_num}",
                                                                info.host_name
                                                            )),
                                                    )
                                                    .child(
                                                        div()
                                                            .id("pop-fs-grab")
                                                            .flex_none()
                                                            .h(px(20.))
                                                            .px(px(6.))
                                                            .rounded(px(theme::RADIUS_SM))
                                                            .bg(if grab_armed {
                                                                theme::signal_live_bg()
                                                            } else {
                                                                theme::bg_pill()
                                                            })
                                                            .border_1()
                                                            .border_color(if grab_armed {
                                                                theme::signal_live_border()
                                                            } else {
                                                                theme::border_subtle()
                                                            })
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(4.))
                                                            .text_size(px(theme::TEXT_2XS))
                                                            .text_color(if grab_armed {
                                                                theme::signal_live_text()
                                                            } else {
                                                                theme::text_secondary()
                                                            })
                                                            .cursor_pointer()
                                                            .on_click(cx.listener(
                                                                |this, _, window, cx| {
                                                                    cx.stop_propagation();
                                                                    let next =
                                                                        !this.keyboard_grab_enabled;
                                                                    this.set_grab_enabled(
                                                                        next,
                                                                        false,
                                                                        Some(window),
                                                                        cx,
                                                                    );
                                                                },
                                                            ))
                                                            .child(if grab_on {
                                                                "Grabbed"
                                                            } else {
                                                                "Grab"
                                                            })
                                                            .child(
                                                                div()
                                                                    .font_family(theme::MONO_FONT)
                                                                    .text_color(theme::text_dim())
                                                                    .child(esc_badge),
                                                            ),
                                                    )
                                                    .child(
                                                        div()
                                                            .id("pop-fs-scale")
                                                            .flex_none()
                                                            .h(px(20.))
                                                            .px(px(6.))
                                                            .rounded(px(theme::RADIUS_SM))
                                                            .bg(theme::bg_pill())
                                                            .flex()
                                                            .items_center()
                                                            .font_family(theme::MONO_FONT)
                                                            .text_size(px(theme::TEXT_2XS))
                                                            .text_color(theme::text_secondary())
                                                            .cursor_pointer()
                                                            .on_click(cx.listener(
                                                                |this, _, window, cx| {
                                                                    cx.stop_propagation();
                                                                    this.scale_mode =
                                                                        match this.scale_mode {
                                                                            ScaleMode::Fill => {
                                                                                ScaleMode::Fit
                                                                            }
                                                                            _ => ScaleMode::Fill,
                                                                        };
                                                                    window.focus(
                                                                        &this.viewport_focus,
                                                                        cx,
                                                                    );
                                                                    cx.notify();
                                                                },
                                                            ))
                                                            .child(scale_lbl),
                                                    )
                                                    .child(
                                                        div()
                                                            .id("pop-fs-exit")
                                                            .flex_none()
                                                            .h(px(20.))
                                                            .px(px(6.))
                                                            .rounded(px(theme::RADIUS_SM))
                                                            .bg(theme::bg_pill())
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(3.))
                                                            .text_size(px(theme::TEXT_2XS))
                                                            .text_color(theme::text_secondary())
                                                            .cursor_pointer()
                                                            .on_click(cx.listener(
                                                                |this, _, window, cx| {
                                                                    cx.stop_propagation();
                                                                    this.release_held_modifiers(
                                                                        true, cx,
                                                                    );
                                                                    window.toggle_fullscreen();
                                                                },
                                                            ))
                                                            .child(
                                                                Icon::new(IconName::Minimize)
                                                                    .size(px(10.5)),
                                                            )
                                                            .child("Exit"),
                                                    ),
                                            ),
                                    ),
                            )
                        } else {
                            stage.child(
                                div()
                                    .absolute()
                                    .top_0()
                                    .left_0()
                                    .right_0()
                                    .flex()
                                    .justify_center()
                                    .child(
                                        div()
                                            .id("popout-fs-hotzone")
                                            .w(px(280.))
                                            .h(px(6.))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                                                if *hovered && this.is_fullscreen {
                                                    this.fullscreen_pill_visible = true;
                                                    this.fullscreen_pill_hide_at = Some(
                                                        Instant::now()
                                                            + Duration::from_millis(2200),
                                                    );
                                                    cx.notify();
                                                }
                                            }))
                                            .child(
                                                div()
                                                    .w(px(28.))
                                                    .h(px(2.))
                                                    .rounded_full()
                                                    .bg(rgba(0xffffff38)),
                                            ),
                                    ),
                            )
                        }
                    }),
            )
    }
}
