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
use crate::pen_input::{PenCanvasTarget, PenInputHandle};
use crate::relative_mouse::RelativeMouseHandle;
use crate::state::{
    DesktopFrameView, PhysicalKeyId, RemoteCursorView, VersyxDeskWorkbench,
    standard_cursor_to_gpui,
};
use crate::theme::{self, ScaleMode, keystroke_to_x11_keysym, rgba_bytes_to_render_image, rgba_to_render_image};
use crate::viewport::{
    compute_viewport_transform, map_canvas_point_to_remote, map_canvas_point_to_remote_clamped,
};
use crate::{ViewportShiftTab, ViewportTab};
use gpui::{
    AppContext as _, Bounds, Context, CursorStyle, Entity, FocusHandle, InteractiveElement as _,
    IntoElement, KeyDownEvent, KeyUpEvent, Modifiers, ModifiersChangedEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _, PinchEvent, Pixels, Point,
    Render, RenderImage, ScrollDelta, ScrollEvent, StatefulInteractiveElement as _, Styled as _,
    Task, TouchPhase, WeakEntity, Window, WindowControlArea, canvas, div,
    prelude::FluentBuilder as _, px, rgba,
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
use versyxdesk_core::desktop::native_proto::{
    NativePinchGestureEvent, PINCH_FLAG_PREFER_TOUCH, PINCH_SCALE_DELTA_PPM_MAX, PinchPhase,
    PinchWheelAccumulator, PrecisionScrollAccumulator,
};
use versyxdesk_core::desktop::session_manager::DesktopSession;
use versyxdesk_core::i18n::{MsgKey, ResolvedLanguage, t, t_fmt};
use versyxdesk_core::types::{
    ControlMode, HostProtocol, KeyboardGrabEscapeChord, PinchGestureMode, SessionInfo,
};

const POPOUT_TITLEBAR_HEIGHT: f32 = 34.0;

#[derive(Clone, Copy, PartialEq, Eq)]
struct MonitorPollSnapshot {
    connected: bool,
    reconnecting: bool,
    control_mode: ControlMode,
    monitor_dims: Option<(u32, u32)>,
    relative_mouse_supported: bool,
    input_allowed: bool,
    pen_input_supported: bool,
    precision_gesture_supported: bool,
}

pub struct MonitorWindowView {
    pub session_id: String,
    pub session: Arc<DesktopSession>,
    pub monitor_index: u32,
    pub window_hwnd: isize,
    pub grab_slot: usize,
    grab_handle: KeyboardGrabSlotHandle,
    relative_mouse: RelativeMouseHandle,
    relative_mouse_locked: bool,
    relative_mouse_auto_engaged_grab: bool,
    pen_input: PenInputHandle,
    pinch_gesture_mode: PinchGestureMode,
    scroll_acc: PrecisionScrollAccumulator,
    pinch_wheel_acc: PinchWheelAccumulator,
    pinch_active: Option<(i32, i32, u8)>,
    pinch_legacy_ctrl_held: bool,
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
    resolved_language: ResolvedLanguage,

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
    last_poll_state: MonitorPollSnapshot,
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
        relative_mouse: RelativeMouseHandle,
        pen_input: PenInputHandle,
        grab_enabled_flag: Arc<AtomicBool>,
        remote_cursor_sync_rx: tokio::sync::watch::Receiver<bool>,
        tokio_rt: Arc<tokio::runtime::Runtime>,
        parent_wb: WeakEntity<VersyxDeskWorkbench>,
        remote_cursor_sync: bool,
        escape_chord: KeyboardGrabEscapeChord,
        auto_grab_in_fullscreen: bool,
        pinch_gesture_mode: PinchGestureMode,
        resolved_language: ResolvedLanguage,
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
        let last_poll_state = MonitorPollSnapshot {
            connected: init_info.connected,
            reconnecting: init_info.reconnect.is_some(),
            control_mode: init_info.control_mode,
            monitor_dims: init_mon_dims,
            relative_mouse_supported: init_info.relative_mouse_supported,
            input_allowed: init_info.input_allowed,
            pen_input_supported: init_info.pen_input_supported,
            precision_gesture_supported: init_info.precision_gesture_supported,
        };
        let view = Self {
            session_id,
            session,
            monitor_index,
            window_hwnd,
            grab_slot,
            grab_handle,
            relative_mouse,
            relative_mouse_locked: false,
            relative_mouse_auto_engaged_grab: false,
            pen_input,
            pinch_gesture_mode,
            scroll_acc: PrecisionScrollAccumulator::new(),
            pinch_wheel_acc: PinchWheelAccumulator::new(),
            pinch_active: None,
            pinch_legacy_ctrl_held: false,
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
            resolved_language,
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
                this.unlock_relative_mouse(true, cx);
                this.cancel_active_pinch();
                this.pen_input.clear_window(this.window_hwnd);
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
                let info = this.session.get_info();
                this.sync_pen_input(window, &info);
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
            this.unlock_relative_mouse(true, cx);
            this.cancel_active_pinch();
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
                                this.is_relative_mouse_effectively_locked(),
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
                                this.is_relative_mouse_effectively_locked()
                                    || (this.canvas_hovered
                                        && next_hide_os
                                        && this.cursor_render_ctx.get().0),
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
        pinch_gesture_mode: PinchGestureMode,
        resolved_language: ResolvedLanguage,
        cx: &mut Context<Self>,
    ) {
        self.remote_cursor_sync = remote_cursor_sync;
        self.escape_chord = escape_chord;
        self.auto_grab_in_fullscreen = auto_grab_in_fullscreen;
        self.pinch_gesture_mode = pinch_gesture_mode;
        self.resolved_language = resolved_language;
        if !remote_cursor_sync {
            self.remote_cursor_style = CursorStyle::Arrow;
            self.remote_cursor_has_custom_image = false;
            self.remote_cursor_hide_os = false;
            crate::keyboard_grab::set_window_os_cursor_hidden(
                self.window_hwnd,
                self.is_relative_mouse_effectively_locked(),
            );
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
        let poll_state = MonitorPollSnapshot {
            connected: info.connected,
            reconnecting: info.reconnect.is_some(),
            control_mode: info.control_mode,
            monitor_dims: mon_dims,
            relative_mouse_supported: info.relative_mouse_supported,
            input_allowed: info.input_allowed,
            pen_input_supported: info.pen_input_supported,
            precision_gesture_supported: info.precision_gesture_supported,
        };
        if poll_state != self.last_poll_state {
            self.last_poll_state = poll_state;
            changed = true;
        }
        if !self.is_monitor_interactive(&info) {
            self.unlock_relative_mouse(true, cx);
            self.cancel_active_pinch();
            self.pen_input.clear_window(self.window_hwnd);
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
        } else if self.relative_mouse_locked
            && (!info.relative_mouse_supported || !info.input_allowed)
        {
            self.unlock_relative_mouse(true, cx);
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
            self.unlock_relative_mouse(false, cx);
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

    fn is_relative_mouse_effectively_locked(&self) -> bool {
        self.relative_mouse_locked && self.relative_mouse.is_window_locked(self.window_hwnd)
    }

    fn is_relative_mouse_eligible(&self, window: &Window, info: &SessionInfo) -> bool {
        self.window_hwnd != 0
            && window.is_window_active()
            && self.viewport_focus.is_focused(window)
            && info.protocol == HostProtocol::Native
            && self.is_monitor_interactive(info)
            && info.relative_mouse_supported
            && info.input_allowed
    }

    fn toggle_relative_mouse_lock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.relative_mouse_locked {
            self.unlock_relative_mouse(true, cx);
            return;
        }
        let info = self.session.get_info();
        if info.protocol != HostProtocol::Native
            || !self.is_monitor_interactive(&info)
            || !info.relative_mouse_supported
            || !info.input_allowed
        {
            return;
        }
        let mut auto_engaged_grab = false;
        if !self.keyboard_grab_enabled {
            self.set_grab_enabled(true, false, Some(window), cx);
            if !self.keyboard_grab_enabled {
                return;
            }
            auto_engaged_grab = true;
        } else {
            window.focus(&self.viewport_focus, cx);
            self.sync_grab_arming(window);
        }

        if self.pressed_mouse_mask != 0 {
            let (rx, ry) = self.last_hover_coords.unwrap_or((0, 0));
            self.session
                .send_human_mouse_on_monitor(self.monitor_index, rx, ry, 0);
            self.pressed_mouse_mask = 0;
        }

        let bounds = self.canvas_bounds.get().or_else(|| self.stage_bounds.get());
        let scale_factor = window.scale_factor();
        if let Err(err) = self
            .relative_mouse
            .lock_window(self.window_hwnd, self.session.clone(), bounds, scale_factor)
        {
            tracing::warn!(
                "Pop-out Display {} Relative Mouse Lock failed: {err}",
                self.monitor_index + 1
            );
            if auto_engaged_grab {
                self.set_grab_enabled(false, false, Some(window), cx);
            }
            return;
        }

        self.relative_mouse_locked = true;
        self.relative_mouse_auto_engaged_grab = auto_engaged_grab;
        self.cancel_active_pinch();
        self.pen_input.clear_window(self.window_hwnd);
        self.update_cursor_local_pos(None, cx);
        if self.is_fullscreen {
            self.fullscreen_pill_visible = false;
            self.fullscreen_pill_hovered = false;
            self.fullscreen_pill_hide_at = None;
        }
        cx.notify();
    }

    fn unlock_relative_mouse(&mut self, restore_grab: bool, cx: &mut Context<Self>) {
        let was_locked = self.relative_mouse_locked;
        self.relative_mouse_locked = false;
        self.relative_mouse.unlock_window(self.window_hwnd);
        if was_locked {
            crate::keyboard_grab::set_window_os_cursor_hidden(self.window_hwnd, false);
        }
        let auto_grab = std::mem::take(&mut self.relative_mouse_auto_engaged_grab);
        if restore_grab && auto_grab && self.keyboard_grab_enabled {
            self.keyboard_grab_enabled = false;
            self.keyboard_grab_auto_engaged = false;
            self.grab_enabled_flag.store(false, Ordering::Release);
            self.grab_handle
                .set_window_armed(self.grab_slot, self.window_hwnd, false);
            let _ = self.parent_wb.update(cx, |wb, cx| {
                wb.maybe_stop_grab_hook_if_idle(cx);
            });
        }
        if was_locked {
            cx.notify();
        }
    }

    /// Invoked by `VersyxDeskWorkbench` when Win32 auto-releases Relative Mouse Lock on this
    /// pop-out window. Returns `true` when the parent should call `maybe_stop_grab_hook_if_idle`
    /// AFTER this update lease ends (avoiding GPUI double-lease panics).
    pub fn handle_relative_mouse_auto_released(&mut self, cx: &mut Context<Self>) -> bool {
        let was_locked = self.relative_mouse_locked;
        self.relative_mouse_locked = false;
        if was_locked {
            crate::keyboard_grab::set_window_os_cursor_hidden(self.window_hwnd, false);
        }
        let auto_grab = std::mem::take(&mut self.relative_mouse_auto_engaged_grab);
        let mut disarmed_grab = false;
        if auto_grab && self.keyboard_grab_enabled {
            self.keyboard_grab_enabled = false;
            self.keyboard_grab_auto_engaged = false;
            self.grab_enabled_flag.store(false, Ordering::Release);
            self.grab_handle
                .set_window_armed(self.grab_slot, self.window_hwnd, false);
            disarmed_grab = true;
        }
        if was_locked && self.is_fullscreen {
            self.fullscreen_pill_visible = true;
            self.fullscreen_pill_hide_at = Some(Instant::now() + Duration::from_secs(3));
        }
        if was_locked || disarmed_grab {
            cx.notify();
        }
        disarmed_grab
    }

    fn sync_fullscreen_transition(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now_fs = window.is_fullscreen();
        if now_fs != self.is_fullscreen {
            if self.relative_mouse_locked {
                if !now_fs {
                    self.unlock_relative_mouse(true, cx);
                } else if self.relative_mouse_auto_engaged_grab && self.auto_grab_in_fullscreen {
                    self.keyboard_grab_auto_engaged = true;
                    self.unlock_relative_mouse(false, cx);
                } else {
                    self.unlock_relative_mouse(true, cx);
                }
            }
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
                self.unlock_relative_mouse(false, cx);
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
        self.unlock_relative_mouse(false, cx);
        self.cancel_active_pinch();
        self.pen_input.clear_window(self.window_hwnd);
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

    fn cancel_active_pinch(&mut self) {
        self.pinch_wheel_acc.reset();
        self.scroll_acc.reset();
        if let Some((x, y, flags)) = self.pinch_active.take() {
            let _ = self
                .session
                .release_human_pinch(self.monitor_index, x, y, flags);
        }
        if self.pinch_legacy_ctrl_held {
            self.pinch_legacy_ctrl_held = false;
            if !self.held_modifier_syms.contains(&keysym::CTRL) {
                let _ = self.session.release_human_key(keysym::CTRL);
            }
        }
    }

    fn viewport_pen_exclusion_rects(&self) -> [Option<(f32, f32, f32, f32)>; 5] {
        if !self.is_fullscreen || !self.fullscreen_pill_visible || self.relative_mouse_locked {
            return [None; 5];
        }
        let Some(sb) = self.stage_bounds.get() else {
            return [None; 5];
        };
        let ox: f32 = sb.origin.x.into();
        let oy: f32 = sb.origin.y.into();
        let w: f32 = sb.size.width.into();
        let cx = ox + w * 0.5;
        let half_w = (w * 0.45).min(360.0);
        [
            Some((cx - half_w, oy, cx + half_w, oy + 52.0)),
            None,
            None,
            None,
            None,
        ]
    }

    fn sync_pen_input(&self, window: &Window, info: &SessionInfo) {
        if self.window_hwnd == 0
            || !window.is_window_active()
            || self.relative_mouse_locked
            || info.protocol != HostProtocol::Native
            || !info.input_allowed
            || !info.pen_input_supported
            || !self.is_monitor_interactive(info)
        {
            self.pen_input.clear_window(self.window_hwnd);
            return;
        }
        let mon_dims = info
            .remote_monitors
            .iter()
            .find(|m| m.index == self.monitor_index)
            .map(|m| (m.width, m.height))
            .unwrap_or((info.width, info.height));
        let clip_bounds = self.stage_bounds.get();
        let hud_excls = self.viewport_pen_exclusion_rects();
        let mut targets = Vec::with_capacity(1);
        if let Some(cb) = self.canvas_bounds.get()
            && let Some(t) = PenCanvasTarget::from_gpui_bounds_clipped(
                self.monitor_index,
                cb,
                clip_bounds,
                hud_excls,
                mon_dims.0,
                mon_dims.1,
            )
        {
            targets.push(t);
        }
        self.pen_input.sync_window(
            self.window_hwnd,
            Some(self.session.clone()),
            &[self.monitor_index],
            &targets,
            window.scale_factor(),
        );
    }

    fn handle_pinch(&mut self, rx: i32, ry: i32, evt: &PinchEvent, cx: &mut Context<Self>) -> bool {
        let _ = self.parent_wb.update(cx, |wb, _| wb.note_user_activity());
        let info = self.session.get_info();
        let ppm = if evt.delta.is_finite() {
            (f64::from(evt.delta) * 1_000_000.0)
                .round()
                .clamp(
                    -f64::from(PINCH_SCALE_DELTA_PPM_MAX),
                    f64::from(PINCH_SCALE_DELTA_PPM_MAX),
                ) as i32
        } else {
            0
        };
        let flags = if self.pinch_gesture_mode == PinchGestureMode::TouchPinch {
            PINCH_FLAG_PREFER_TOUCH
        } else {
            0
        };
        let mon_idx = self.monitor_index;
        if info.protocol == HostProtocol::Native && info.precision_gesture_supported {
            match evt.phase {
                TouchPhase::Started => {
                    if let Some((px_i, py_i, pf)) = self.pinch_active.take() {
                        let _ = self.session.release_human_pinch(mon_idx, px_i, py_i, pf);
                    }
                    if !self.session.send_human_pinch(NativePinchGestureEvent {
                        monitor_index: mon_idx,
                        x: rx,
                        y: ry,
                        phase: PinchPhase::Start,
                        flags,
                        scale_delta_ppm: 0,
                    }) {
                        return false;
                    }
                    self.pinch_active = Some((rx, ry, flags));
                    if ppm != 0 {
                        let _ = self.session.send_human_pinch(NativePinchGestureEvent {
                            monitor_index: mon_idx,
                            x: rx,
                            y: ry,
                            phase: PinchPhase::Update,
                            flags,
                            scale_delta_ppm: ppm,
                        });
                    }
                }
                TouchPhase::Moved => {
                    let prev_flags = if let Some((_, _, pf)) = self.pinch_active {
                        pf
                    } else {
                        if !self.session.send_human_pinch(NativePinchGestureEvent {
                            monitor_index: mon_idx,
                            x: rx,
                            y: ry,
                            phase: PinchPhase::Start,
                            flags,
                            scale_delta_ppm: 0,
                        }) {
                            return false;
                        }
                        flags
                    };
                    self.pinch_active = Some((rx, ry, prev_flags));
                    if ppm != 0 {
                        let _ = self.session.send_human_pinch(NativePinchGestureEvent {
                            monitor_index: mon_idx,
                            x: rx,
                            y: ry,
                            phase: PinchPhase::Update,
                            flags: prev_flags,
                            scale_delta_ppm: ppm,
                        });
                    }
                }
                TouchPhase::Ended => {
                    let Some((_, _, f)) = self.pinch_active.take() else {
                        return false;
                    };
                    if ppm != 0 {
                        let _ = self.session.send_human_pinch(NativePinchGestureEvent {
                            monitor_index: mon_idx,
                            x: rx,
                            y: ry,
                            phase: PinchPhase::Update,
                            flags: f,
                            scale_delta_ppm: ppm,
                        });
                    }
                    if !self.session.send_human_pinch(NativePinchGestureEvent {
                        monitor_index: mon_idx,
                        x: rx,
                        y: ry,
                        phase: PinchPhase::End,
                        flags: f,
                        scale_delta_ppm: 0,
                    }) {
                        let _ = self.session.release_human_pinch(mon_idx, rx, ry, f);
                    }
                }
                TouchPhase::Cancelled => {
                    let Some((x, y, f)) = self.pinch_active.take() else {
                        return false;
                    };
                    let _ = self.session.release_human_pinch(mon_idx, x, y, f);
                }
            }
            return true;
        }

        let can_send = self.is_monitor_interactive(&info) && info.input_allowed;
        match evt.phase {
            TouchPhase::Started => {
                if !can_send {
                    return false;
                }
                self.pinch_wheel_acc.reset();
                let wy = self.pinch_wheel_acc.accumulate_ppm(ppm);
                if wy != 0 {
                    if !self.held_modifier_syms.contains(&keysym::CTRL)
                        && !evt.modifiers.control
                        && !self.pinch_legacy_ctrl_held
                    {
                        self.session.send_human_key(true, keysym::CTRL);
                        self.pinch_legacy_ctrl_held = true;
                    }
                    self.session.send_human_wheel_on_monitor(
                        mon_idx,
                        rx,
                        ry,
                        i32::from(self.pressed_mouse_mask),
                        wy,
                        0,
                    );
                }
                true
            }
            TouchPhase::Moved => {
                if !can_send {
                    self.cancel_active_pinch();
                    return false;
                }
                let wy = self.pinch_wheel_acc.accumulate_ppm(ppm);
                if wy != 0 {
                    if !self.held_modifier_syms.contains(&keysym::CTRL)
                        && !evt.modifiers.control
                        && !self.pinch_legacy_ctrl_held
                    {
                        self.session.send_human_key(true, keysym::CTRL);
                        self.pinch_legacy_ctrl_held = true;
                    }
                    self.session.send_human_wheel_on_monitor(
                        mon_idx,
                        rx,
                        ry,
                        i32::from(self.pressed_mouse_mask),
                        wy,
                        0,
                    );
                }
                true
            }
            TouchPhase::Ended | TouchPhase::Cancelled => {
                if evt.phase == TouchPhase::Ended && can_send && ppm != 0 {
                    let wy = self.pinch_wheel_acc.accumulate_ppm(ppm);
                    if wy != 0 {
                        if !self.held_modifier_syms.contains(&keysym::CTRL)
                            && !evt.modifiers.control
                            && !self.pinch_legacy_ctrl_held
                        {
                            self.session.send_human_key(true, keysym::CTRL);
                            self.pinch_legacy_ctrl_held = true;
                        }
                        self.session.send_human_wheel_on_monitor(
                            mon_idx,
                            rx,
                            ry,
                            i32::from(self.pressed_mouse_mask),
                            wy,
                            0,
                        );
                    }
                }
                self.pinch_wheel_acc.reset();
                if self.pinch_legacy_ctrl_held {
                    self.pinch_legacy_ctrl_held = false;
                    if !self.held_modifier_syms.contains(&keysym::CTRL) {
                        let _ = self.session.release_human_key(keysym::CTRL);
                    }
                }
                true
            }
        }
    }
}

impl Render for MonitorWindowView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_grab_arming(window);
        let info = self.session.get_info();
        if self.relative_mouse_locked {
            if !self.relative_mouse.is_window_locked(self.window_hwnd)
                || !self.is_relative_mouse_eligible(window, &info)
            {
                // Synchronously clear UI lock state & unhide OS cursor before painting this frame.
                self.relative_mouse_locked = false;
                self.relative_mouse.unlock_window(self.window_hwnd);
                crate::keyboard_grab::set_window_os_cursor_hidden(self.window_hwnd, false);
                let weak = cx.entity().downgrade();
                window.defer(cx, move |_window, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        let auto_grab = std::mem::take(&mut this.relative_mouse_auto_engaged_grab);
                        if auto_grab && this.keyboard_grab_enabled {
                            this.set_grab_enabled(false, false, None, cx);
                        } else {
                            cx.notify();
                        }
                    });
                });
            } else {
                let bounds = self.canvas_bounds.get().or_else(|| self.stage_bounds.get());
                self.relative_mouse.update_clip_rect(
                    self.window_hwnd,
                    bounds,
                    window.scale_factor(),
                );
            }
        }
        self.sync_pen_input(window, &info);
        if window.is_fullscreen() != self.is_fullscreen {
            let weak = cx.entity().downgrade();
            window.defer(cx, move |window, cx| {
                let _ = weak.update(cx, |this, cx| {
                    this.sync_fullscreen_transition(window, cx);
                });
            });
        }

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
        let rel_locked = self.is_relative_mouse_effectively_locked();
        let apply_cursor = !rel_locked
            && self.remote_cursor_sync
            && info.connected
            && info.headless_ready
            && info.cursor_shape_supported
            && !matches!(info.control_mode, ControlMode::Watch);
        self.cursor_render_ctx.set((apply_cursor, remote_w, remote_h));
        crate::keyboard_grab::set_window_os_cursor_hidden(
            self.window_hwnd,
            rel_locked || (self.canvas_hovered && apply_cursor && self.remote_cursor_hide_os),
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
        let cb_pinch = self.canvas_bounds.clone();
        let sb_measure = self.stage_bounds.clone();
        let pen_handle = self.pen_input.clone();
        let pen_hwnd = self.window_hwnd;
        let pen_clip = self.stage_bounds.clone();
        let pen_pill_excl = self.viewport_pen_exclusion_rects();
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
                let hide = this.is_relative_mouse_effectively_locked()
                    || (*hovered
                        && this.remote_cursor_hide_os
                        && this.cursor_render_ctx.get().0);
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
                    move |bounds, window, _| {
                        cb_measure.set(Some(bounds));
                        pen_handle.update_target_bounds(
                            pen_hwnd,
                            mon_idx,
                            bounds,
                            pen_clip.get(),
                            pen_pill_excl,
                            remote_w,
                            remote_h,
                            window.scale_factor(),
                        );
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .on_mouse_move(cx.listener(move |this, evt: &MouseMoveEvent, _, cx| {
                if this.relative_mouse_locked {
                    cx.stop_propagation();
                    return;
                }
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
                    if this.relative_mouse_locked {
                        cx.stop_propagation();
                        return;
                    }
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
                    if this.relative_mouse_locked {
                        cx.stop_propagation();
                        return;
                    }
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
                    if this.relative_mouse_locked {
                        cx.stop_propagation();
                        return;
                    }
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
                    if this.relative_mouse_locked {
                        cx.stop_propagation();
                        return;
                    }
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
                    if this.relative_mouse_locked {
                        cx.stop_propagation();
                        return;
                    }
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
                    if this.relative_mouse_locked {
                        cx.stop_propagation();
                        return;
                    }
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
                    if this.relative_mouse_locked {
                        return;
                    }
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
                    if this.relative_mouse_locked {
                        return;
                    }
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
                    if this.relative_mouse_locked {
                        return;
                    }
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
                if this.relative_mouse_locked {
                    cx.stop_propagation();
                    return;
                }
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
                if evt.touch_phase == TouchPhase::Started {
                    this.scroll_acc.reset();
                }
                let (wy, wx, is_pixels) = match evt.delta {
                    ScrollDelta::Lines(pt) => {
                        let (wy, wx) = this.scroll_acc.accumulate_lines(pt.x, pt.y);
                        (wy, wx, false)
                    }
                    ScrollDelta::Pixels(pt) => {
                        let dx: f32 = pt.x.into();
                        let dy: f32 = pt.y.into();
                        let (wy, wx) = this.scroll_acc.accumulate_pixels(dx, dy);
                        (wy, wx, true)
                    }
                };
                if matches!(evt.touch_phase, TouchPhase::Ended | TouchPhase::Cancelled) {
                    this.scroll_acc.reset();
                }
                if wy != 0 || wx != 0 {
                    let _ = this.parent_wb.update(cx, |wb, _| wb.note_user_activity());
                    this.session.send_human_wheel_on_monitor(
                        mon_idx,
                        rx,
                        ry,
                        i32::from(this.pressed_mouse_mask),
                        wy,
                        wx,
                    );
                    cx.stop_propagation();
                } else if is_pixels {
                    let _ = this.parent_wb.update(cx, |wb, _| wb.note_user_activity());
                    cx.stop_propagation();
                }
            }))
            .on_pinch(cx.listener(move |this, evt: &PinchEvent, _, cx| {
                if this.relative_mouse_locked {
                    cx.stop_propagation();
                    return;
                }
                if !can_interact {
                    return;
                }
                let Some(cb) = cb_pinch.get() else {
                    return;
                };
                let mapped = if evt.phase == TouchPhase::Started {
                    map_canvas_point_to_remote(evt.position, cb, remote_w, remote_h)
                } else {
                    map_canvas_point_to_remote_clamped(evt.position, cb, remote_w, remote_h).map(
                        |(x, y)| {
                            (
                                x.min(remote_w.saturating_sub(1) as i32),
                                y.min(remote_h.saturating_sub(1) as i32),
                            )
                        },
                    )
                };
                let Some((rx, ry)) = mapped else {
                    return;
                };
                if this.handle_pinch(rx, ry, evt, cx) {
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

        let lang = self.resolved_language;
        let is_max = window.is_maximized();
        let win_w: f32 = window.viewport_size().width.into();
        let compact_titlebar = win_w < 820.0;
        let scale_mode_now = self.scale_mode;
        let mon_num_str = mon_num.to_string();
        let remote_w_str = remote_w.to_string();
        let remote_h_str = remote_h.to_string();
        let display_badge = t_fmt(
            lang,
            MsgKey::CommonDisplayNumRes,
            &[
                ("num", mon_num_str.as_str()),
                ("width", remote_w_str.as_str()),
                ("height", remote_h_str.as_str()),
            ],
        );
        let grab_tip = t_fmt(
            lang,
            MsgKey::MonitorGrabTip,
            &[("num", mon_num_str.as_str()), ("chord", esc_label)],
        );
        let rel_tip_supported = t_fmt(
            lang,
            MsgKey::MonitorRelMouseTip,
            &[("num", mon_num_str.as_str()), ("chord", esc_label)],
        );
        let rel_tip_unsupported = t(lang, MsgKey::CommonRelMouseRequiresHost).into_owned();
        let fs_tip = t(lang, MsgKey::MonitorFullscreenTip).into_owned();

        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::bg_app())
            .font(theme::ui_font_for_locale(lang.locale))
            .text_color(theme::text_primary())
            // Windowed compact integrated title bar (hidden in Fullscreen!)
            .when(!is_fs, |root| {
                let rel_tip_bar_supported = rel_tip_supported.clone();
                let rel_tip_bar_unsupported = rel_tip_unsupported.clone();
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
                                .min_w_0()
                                .max_w(px(180.))
                                .truncate()
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text_primary())
                                .child(info.host_name.clone()),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .max_w(px(190.))
                                .truncate()
                                .whitespace_nowrap()
                                .px(px(6.))
                                .py(px(1.5))
                                .rounded(px(theme::RADIUS_XS))
                                .bg(theme::bg_pill())
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_2XS))
                                .text_color(theme::text_muted())
                                .child(display_badge),
                        )
                        // Empty flexible drag spacer (NEVER wraps interactive buttons!)
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(24.))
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
                                        (ScaleMode::Fit, t(lang, MsgKey::ChromeScaleFit)),
                                        (ScaleMode::Fill, t(lang, MsgKey::ChromeScaleFill)),
                                        (ScaleMode::Native, t(lang, MsgKey::ChromeScaleNative)),
                                    ]
                                    .into_iter()
                                    .enumerate()
                                    .map(|(ix, (m, lbl))| {
                                        let active = m == scale_mode_now;
                                        div()
                                            .id(("pop-scale", ix))
                                            .whitespace_nowrap()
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
                                            .child(lbl.into_owned())
                                    }),
                                ),
                        )
                        // Grab toggle
                        .child(
                            div()
                                .id("pop-grab")
                                .flex_none()
                                .whitespace_nowrap()
                                .h(px(24.))
                                .px(px(if compact_titlebar { 6. } else { 7. }))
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
                                    Tooltip::new(grab_tip.clone()).build(window, cx)
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    let next = !this.keyboard_grab_enabled;
                                    this.set_grab_enabled(next, false, Some(window), cx);
                                }))
                                .child(Icon::new(VersyxIcon::Keyboard).size(px(11.5)))
                                .when(!compact_titlebar, |btn| {
                                    btn.child(
                                        t(
                                            lang,
                                            if grab_on {
                                                MsgKey::CommonGrabbed
                                            } else {
                                                MsgKey::CommonGrab
                                            },
                                        )
                                        .into_owned(),
                                    )
                                }),
                        )
                        // Relative Mouse Lock toggle (Native hosts)
                        .when(info.protocol == HostProtocol::Native, |bar| {
                            let rel_supported = info.relative_mouse_supported;
                            let tip_text = if !rel_supported {
                                rel_tip_bar_unsupported
                            } else {
                                rel_tip_bar_supported
                            };
                            bar.child(
                                div()
                                    .id("pop-rel-mouse")
                                    .flex_none()
                                    .whitespace_nowrap()
                                    .h(px(24.))
                                    .px(px(if compact_titlebar { 6. } else { 7. }))
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(if rel_locked {
                                        theme::signal_live_bg()
                                    } else {
                                        rgba(0x00000000).into()
                                    })
                                    .border_1()
                                    .border_color(if rel_locked {
                                        theme::signal_live_border()
                                    } else {
                                        rgba(0x00000000).into()
                                    })
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .text_size(px(theme::TEXT_2XS))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(if rel_locked {
                                        theme::signal_live_text()
                                    } else if rel_supported {
                                        theme::text_secondary()
                                    } else {
                                        theme::text_dim()
                                    })
                                    .cursor_pointer()
                                    .hover(|s| {
                                        if rel_locked {
                                            s
                                        } else {
                                            s.bg(theme::bg_hover()).text_color(theme::text_white())
                                        }
                                    })
                                    .tooltip(move |window, cx| {
                                        Tooltip::new(tip_text.clone()).build(window, cx)
                                    })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.toggle_relative_mouse_lock(window, cx);
                                    }))
                                    .child(Icon::new(VersyxIcon::Lock).size(px(10.5)))
                                    .when(!compact_titlebar, |btn| {
                                        btn.child(
                                            t(
                                                lang,
                                                if rel_locked {
                                                    MsgKey::CommonRelLocked
                                                } else {
                                                    MsgKey::CommonRelMouse
                                                },
                                            )
                                            .into_owned(),
                                        )
                                    }),
                            )
                        })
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
                                .tooltip(move |window, cx| {
                                    Tooltip::new(fs_tip.clone()).build(window, cx)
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
                    .when(rel_locked, |stage| {
                        stage.child(
                            div()
                                .absolute()
                                .bottom(px(14.))
                                .left_0()
                                .right_0()
                                .flex()
                                .justify_center()
                                .child(
                                    div()
                                        .max_w(px((stage_w - 24.0).max(200.0)))
                                        .px(px(11.))
                                        .py(px(5.))
                                        .rounded(px(theme::RADIUS_MD))
                                        .bg(rgba(0x0a0a0ae6))
                                        .border_1()
                                        .border_color(theme::signal_live_border())
                                        .shadow_lg()
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .justify_center()
                                        .gap(px(6.))
                                        .child(
                                            div()
                                                .flex_none()
                                                .size(px(6.))
                                                .rounded_full()
                                                .bg(theme::signal_live()),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(theme::TEXT_XS))
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(theme::text_primary())
                                                .child(
                                                    t(lang, MsgKey::CommonRelMouseLocked)
                                                        .into_owned(),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(theme::TEXT_2XS))
                                                .text_color(theme::text_dim())
                                                .child("·"),
                                        )
                                        .child(
                                            div()
                                                .font_family(theme::MONO_FONT)
                                                .text_size(px(theme::TEXT_2XS))
                                                .text_color(theme::signal_live_text())
                                                .child(t_fmt(
                                                    lang,
                                                    MsgKey::CommonPressToRelease,
                                                    &[("chord", esc_label)],
                                                )),
                                        ),
                                ),
                        )
                    })
                    .when(!info.connected || mon_info.is_none(), |stage| {
                        let msg = if !info.connected {
                            if info.reconnect.is_some() {
                                t_fmt(
                                    lang,
                                    MsgKey::CommonReconnectingHost,
                                    &[("host", info.host_name.as_str())],
                                )
                            } else {
                                t_fmt(
                                    lang,
                                    MsgKey::CommonDisconnectedHost,
                                    &[("host", info.host_name.as_str())],
                                )
                            }
                        } else {
                            t_fmt(
                                lang,
                                MsgKey::MonitorDisplayRemoved,
                                &[
                                    ("num", mon_num_str.as_str()),
                                    ("host", info.host_name.as_str()),
                                ],
                            )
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
                    .when(is_fs && !rel_locked, |stage| {
                        if self.fullscreen_pill_visible {
                            let scale_lbl = t(
                                lang,
                                match self.scale_mode {
                                    ScaleMode::Fit => MsgKey::ChromeScaleFit,
                                    ScaleMode::Fill => MsgKey::ChromeScaleFill,
                                    ScaleMode::Native => MsgKey::ChromeScaleNative,
                                },
                            )
                            .into_owned();
                            let fs_host_disp = t_fmt(
                                lang,
                                MsgKey::MonitorFsHostDisplay,
                                &[
                                    ("host", info.host_name.as_str()),
                                    ("num", mon_num_str.as_str()),
                                ],
                            );
                            let rel_tip_fs_supported = rel_tip_supported.clone();
                            let rel_tip_fs_unsupported = rel_tip_unsupported.clone();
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
                                                    .max_w(px((stage_w - 16.0).max(240.0)))
                                                    .min_w_0()
                                                    .overflow_hidden()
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
                                                            .child(fs_host_disp),
                                                    )
                                                    .child(
                                                        div()
                                                            .id("pop-fs-grab")
                                                            .flex_none()
                                                            .whitespace_nowrap()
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
                                                            .child(
                                                                t(
                                                                    lang,
                                                                    if grab_on {
                                                                        MsgKey::CommonGrabbed
                                                                    } else {
                                                                        MsgKey::CommonGrab
                                                                    },
                                                                )
                                                                .into_owned(),
                                                            )
                                                            .child(
                                                                div()
                                                                    .font_family(theme::MONO_FONT)
                                                                    .text_color(theme::text_dim())
                                                                    .child(esc_badge),
                                                            ),
                                                    )
                                                    .when(
                                                        info.protocol == HostProtocol::Native,
                                                        |row| {
                                                            let rel_supported =
                                                                info.relative_mouse_supported;
                                                            let tip_text = if !rel_supported {
                                                                rel_tip_fs_unsupported
                                                            } else {
                                                                rel_tip_fs_supported
                                                            };
                                                            row.child(
                                                                div()
                                                                    .id("pop-fs-rel-mouse")
                                                                    .flex_none()
                                                                    .whitespace_nowrap()
                                                                    .h(px(20.))
                                                                    .px(px(6.))
                                                                    .rounded(px(theme::RADIUS_SM))
                                                                    .bg(if rel_locked {
                                                                        theme::signal_live_bg()
                                                                    } else {
                                                                        theme::bg_pill()
                                                                    })
                                                                    .border_1()
                                                                    .border_color(if rel_locked {
                                                                        theme::signal_live_border()
                                                                    } else {
                                                                        theme::border_subtle()
                                                                    })
                                                                    .flex()
                                                                    .items_center()
                                                                    .gap(px(4.))
                                                                    .text_size(px(theme::TEXT_2XS))
                                                                    .text_color(if rel_locked {
                                                                        theme::signal_live_text()
                                                                    } else if rel_supported {
                                                                        theme::text_secondary()
                                                                    } else {
                                                                        theme::text_dim()
                                                                    })
                                                                    .cursor_pointer()
                                                                    .tooltip(move |window, cx| {
                                                                        Tooltip::new(
                                                                            tip_text.clone(),
                                                                        )
                                                                        .build(window, cx)
                                                                    })
                                                                    .on_click(cx.listener(
                                                                        |this, _, window, cx| {
                                                                            cx.stop_propagation();
                                                                            this.toggle_relative_mouse_lock(
                                                                                window, cx,
                                                                            );
                                                                        },
                                                                    ))
                                                                    .child(
                                                                        t(
                                                                            lang,
                                                                            if rel_locked {
                                                                                MsgKey::CommonRelLocked
                                                                            } else {
                                                                                MsgKey::CommonRelMouse
                                                                            },
                                                                        )
                                                                        .into_owned(),
                                                                    ),
                                                            )
                                                        },
                                                    )
                                                    .child(
                                                        div()
                                                            .id("pop-fs-scale")
                                                            .flex_none()
                                                            .whitespace_nowrap()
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
                                                            .whitespace_nowrap()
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
                                                            .child(
                                                                t(lang, MsgKey::CommonExit)
                                                                    .into_owned(),
                                                            ),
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
                                                if *hovered
                                                    && this.is_fullscreen
                                                    && !this.relative_mouse_locked
                                                {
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
