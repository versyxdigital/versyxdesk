use crate::tray::{self, TrayAction, TrayHandle};
use crate::{ConnectedClientInfo, SharedHostState};
use gpui::{
    App, AppContext as _, Application, Bounds, ClipboardItem, Context, Corners, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, PathBuilder, Render,
    StatefulInteractiveElement as _, Styled as _, TitlebarOptions, Window, WindowBounds,
    WindowControlArea, WindowOptions, canvas, div, fill, point, prelude::FluentBuilder as _, px,
    rgba, size,
};
use gpui_component::{Icon, IconName, Root, Theme, ThemeMode};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::borrow::Cow;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

const UI_FONT: &str = "Geist";
const MONO_FONT: &str = "Geist Mono";

const CARD_WIDTH: f32 = 404.0;
const CARD_HEIGHT: f32 = 700.0;
const TITLEBAR_HEIGHT: f32 = 40.0;

// Official Versyx Digital Monochrome + Signal Palette
fn bg_app() -> Hsla {
    rgba(0x060606ff).into()
}
fn bg_topbar() -> Hsla {
    rgba(0x0d0d0dff).into()
}
fn bg_card() -> Hsla {
    rgba(0x111111ff).into()
}
fn bg_card_hover() -> Hsla {
    rgba(0x171717ff).into()
}
fn bg_field() -> Hsla {
    rgba(0x090909ff).into()
}
fn bg_white_06() -> Hsla {
    rgba(0xffffff14).into()
}
fn border_hairline() -> Hsla {
    rgba(0x2a2a2aff).into()
}
fn border_subtle() -> Hsla {
    rgba(0x1e1e1eff).into()
}
fn text_white() -> Hsla {
    rgba(0xf2f2f2ff).into()
}
fn text_primary() -> Hsla {
    rgba(0xecececff).into()
}
fn text_secondary() -> Hsla {
    rgba(0xbdbdbdff).into()
}
fn text_muted() -> Hsla {
    rgba(0x9a9a9aff).into()
}
fn text_dim() -> Hsla {
    rgba(0x737373ff).into()
}
fn live_dot() -> Hsla {
    rgba(0x22c55eff).into()
}
fn live_text() -> Hsla {
    rgba(0x4ade80ff).into()
}
fn live_bg() -> Hsla {
    rgba(0x0b160fff).into()
}
fn live_border() -> Hsla {
    rgba(0x16a34a59).into()
}
fn amber_text() -> Hsla {
    rgba(0xfcd34dff).into()
}
fn amber_bg() -> Hsla {
    rgba(0x1c1507ff).into()
}
fn amber_border() -> Hsla {
    rgba(0xf59e0b55).into()
}
fn rose_text() -> Hsla {
    rgba(0xfda4afff).into()
}
fn rose_bg() -> Hsla {
    rgba(0x220c10ff).into()
}
fn rose_bg_hover() -> Hsla {
    rgba(0x321117ff).into()
}
fn rose_border() -> Hsla {
    rgba(0xf43f5e66).into()
}

fn register_versyx_fonts(cx: &mut App) {
    let fonts: Vec<Cow<'static, [u8]>> = vec![
        Cow::Borrowed(include_bytes!("../../versyxdesk-app/assets/fonts/Geist-Regular.ttf")),
        Cow::Borrowed(include_bytes!("../../versyxdesk-app/assets/fonts/Geist-Medium.ttf")),
        Cow::Borrowed(include_bytes!("../../versyxdesk-app/assets/fonts/Geist-SemiBold.ttf")),
        Cow::Borrowed(include_bytes!("../../versyxdesk-app/assets/fonts/Geist-Bold.ttf")),
        Cow::Borrowed(include_bytes!("../../versyxdesk-app/assets/fonts/GeistMono-Regular.ttf")),
        Cow::Borrowed(include_bytes!("../../versyxdesk-app/assets/fonts/GeistMono-Medium.ttf")),
        Cow::Borrowed(include_bytes!("../../versyxdesk-app/assets/fonts/GeistMono-SemiBold.ttf")),
    ];
    let _ = cx.text_system().add_fonts(fonts);
}

fn apply_versyx_theme(window: &mut Window, cx: &mut App) {
    Theme::change(ThemeMode::Dark, Some(window), cx);
    let theme = Theme::global_mut(cx);
    theme.font_family = UI_FONT.into();
    theme.font_size = px(13.);
    theme.mono_font_family = MONO_FONT.into();
    theme.mono_font_size = px(12.);
    window.refresh();
}

/// Official Versyx Digital isometric cube mark rendered with crisp vector geometry.
fn render_versyx_mark(size_px: f32) -> impl IntoElement {
    canvas(
        |bounds, _window, _cx| bounds,
        move |bounds, _, window, _cx| {
            let ox: f32 = bounds.origin.x.into();
            let oy: f32 = bounds.origin.y.into();
            let w: f32 = bounds.size.width.into();
            let h: f32 = bounds.size.height.into();
            let dim = w.min(h).max(1.0);
            let s = dim / 28.0;
            let dx = ox + (w - dim) * 0.5;
            let dy = oy + (h - dim) * 0.5;
            let pt = |vx: f32, vy: f32| point(px(dx + vx * s), px(dy + vy * s));

            let mut hex = PathBuilder::stroke(px((1.0 * s).max(1.0)));
            hex.move_to(pt(14.0, 3.5));
            hex.line_to(pt(23.0, 8.6));
            hex.line_to(pt(23.0, 18.9));
            hex.line_to(pt(14.0, 24.0));
            hex.line_to(pt(5.0, 18.9));
            hex.line_to(pt(5.0, 8.6));
            hex.close();
            if let Ok(path) = hex.build() {
                window.paint_path(path, rgba(0xececec73));
            }

            let mut top_fill = PathBuilder::fill();
            top_fill.move_to(pt(14.0, 3.5));
            top_fill.line_to(pt(23.0, 8.6));
            top_fill.line_to(pt(14.0, 13.7));
            top_fill.line_to(pt(5.0, 8.6));
            top_fill.close();
            if let Ok(path) = top_fill.build() {
                window.paint_path(path, rgba(0x0e0e0eff));
            }

            let mut top_stroke = PathBuilder::stroke(px((1.1 * s).max(1.1)));
            top_stroke.move_to(pt(14.0, 3.5));
            top_stroke.line_to(pt(23.0, 8.6));
            top_stroke.line_to(pt(14.0, 13.7));
            top_stroke.line_to(pt(5.0, 8.6));
            top_stroke.close();
            if let Ok(path) = top_stroke.build() {
                window.paint_path(path, rgba(0xecececff));
            }

            let mut seam = PathBuilder::stroke(px((1.0 * s).max(1.0)));
            seam.move_to(pt(14.0, 13.7));
            seam.line_to(pt(14.0, 24.0));
            if let Ok(path) = seam.build() {
                window.paint_path(path, rgba(0xecececff));
            }

            let r = (1.45 * s).max(1.3);
            let cx_p = dx + 14.0 * s;
            let cy_p = dy + 13.7 * s;
            window.paint_quad(
                fill(
                    Bounds::new(
                        point(px(cx_p - r), px(cy_p - r)),
                        size(px(r * 2.0), px(r * 2.0)),
                    ),
                    rgba(0xecececff),
                )
                .corner_radii(Corners::all(px(r))),
            );
        },
    )
    .size(px(size_px))
    .flex_none()
}

fn format_elapsed(d: Duration) -> String {
    let total = d.as_secs();
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    format!("{h:02}:{m:02}:{s:02}")
}

fn mask_token(token: &str) -> String {
    if let Some(rest) = token.strip_prefix("VXD-") {
        let masked_parts: Vec<&str> = rest.split('-').map(|_| "••••").collect();
        format!("VXD-{}", masked_parts.join("-"))
    } else {
        "••••••••••••••••".to_string()
    }
}

fn short_fingerprint(fp: &str) -> String {
    let bytes: Vec<&str> = fp.split(':').collect();
    if bytes.len() > 8 {
        format!(
            "{} … {}",
            bytes[..4].join(":"),
            bytes[bytes.len() - 4..].join(":")
        )
    } else {
        fp.to_string()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CopiedField {
    Address,
    Token,
    Fingerprint,
}

struct ToastMsg {
    text: String,
    is_warn: bool,
    expires_at: Instant,
}

struct HostCardView {
    shared: Arc<SharedHostState>,
    tray: TrayHandle,
    hwnd: Arc<AtomicIsize>,
    quitting: Arc<AtomicBool>,
    hidden_in_tray: Arc<AtomicBool>,

    clients: Vec<ConnectedClientInfo>,
    token_cache: String,
    show_token: bool,
    copied: Option<(CopiedField, Instant)>,
    toast: Option<ToastMsg>,
}

impl HostCardView {
    fn new(
        shared: Arc<SharedHostState>,
        tray: TrayHandle,
        mut tray_rx: mpsc::UnboundedReceiver<TrayAction>,
        hwnd: Arc<AtomicIsize>,
        quitting: Arc<AtomicBool>,
        hidden_in_tray: Arc<AtomicBool>,
        cx: &mut Context<Self>,
    ) -> Self {
        let token_cache = shared.current_token();
        let clients = shared.connected_clients_snapshot();

        // Task 1: Purely event-driven tray action handler (0 wakeups/sec when idle, 0ms latency!)
        let weak_tray = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            while let Some(act) = tray_rx.recv().await {
                if weak_tray
                    .update(cx, |this, cx| this.handle_tray_action(act, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();

        // Task 2: Purely event-driven host state watcher (connect/disconnect/token updates)
        let weak_ev = cx.entity().downgrade();
        let ui_notify = shared.ui_notify.clone();
        cx.spawn(async move |_, cx| {
            loop {
                ui_notify.notified().await;
                if weak_ev
                    .update(cx, |this, cx| this.sync_live_state(cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();

        // Task 3: Lightweight 1Hz tick ONLY when connected+visible (elapsed clock) or toast/copied active
        let weak_tick = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(1))
                    .await;
                if weak_tick
                    .update(cx, |this, cx| this.tick_timers(cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();

        Self {
            shared,
            tray,
            hwnd,
            quitting,
            hidden_in_tray,
            clients,
            token_cache,
            show_token: false,
            copied: None,
            toast: None,
        }
    }

    fn show_toast(&mut self, text: impl Into<String>, is_warn: bool, cx: &mut Context<Self>) {
        self.toast = Some(ToastMsg {
            text: text.into(),
            is_warn,
            expires_at: Instant::now() + Duration::from_millis(2400),
        });
        cx.notify();
    }

    fn copy_field(&mut self, field: CopiedField, value: String, label: &str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(value));
        self.copied = Some((field, Instant::now() + Duration::from_millis(1600)));
        self.show_toast(format!("Copied {label}"), false, cx);
    }

    fn hide_to_tray(&mut self, cx: &mut Context<Self>) {
        self.hidden_in_tray.store(true, Ordering::SeqCst);
        let h = self.hwnd.load(Ordering::Acquire);
        tray::hide_window_async(h);
        cx.notify();
    }

    fn on_restored_from_tray(&mut self, cx: &mut Context<Self>) {
        self.hidden_in_tray.store(false, Ordering::SeqCst);
        self.sync_live_state(cx);
        cx.notify();
    }

    fn quit_host(&mut self, cx: &mut Context<Self>) {
        self.quitting.store(true, Ordering::SeqCst);
        self.shared.request_shutdown();
        self.tray.shutdown();
        cx.quit();
    }

    fn handle_tray_action(&mut self, action: TrayAction, cx: &mut Context<Self>) {
        match action {
            TrayAction::WindowRestored => self.on_restored_from_tray(cx),
            TrayAction::CopyAddress => {
                let addr = self.shared.connect_address();
                self.copy_field(CopiedField::Address, addr, "host address", cx);
            }
            TrayAction::CopyToken => {
                let tok = self.shared.current_token();
                self.copy_field(CopiedField::Token, tok, "access token", cx);
            }
            TrayAction::OpenTransfers => {
                let _ = std::fs::create_dir_all(&self.shared.transfers_dir);
                tray::open_path_in_explorer(&self.shared.transfers_dir);
            }
            TrayAction::DisconnectAll => {
                self.shared.disconnect_all_clients();
                self.show_toast("Disconnected remote client(s)", false, cx);
                self.sync_live_state(cx);
            }
            TrayAction::Quit => self.quit_host(cx),
        }
    }

    fn tick_timers(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();
        let mut need_repaint = false;
        if let Some((_, exp)) = self.copied
            && now >= exp
        {
            self.copied = None;
            need_repaint = true;
        }
        if let Some(ref t) = self.toast
            && now >= t.expires_at
        {
            self.toast = None;
            need_repaint = true;
        }
        // Only tick the UI for the HH:MM:SS elapsed clock while visible AND connected.
        if !self.hidden_in_tray.load(Ordering::Relaxed) && (need_repaint || !self.clients.is_empty())
        {
            cx.notify();
        }
    }

    fn sync_live_state(&mut self, cx: &mut Context<Self>) {
        let live_clients = self.shared.connected_clients_snapshot();
        let live_token = self.shared.current_token();
        if live_token != self.token_cache {
            self.token_cache = live_token;
        }

        let has_clients = !live_clients.is_empty();
        self.clients = live_clients;

        let tip = if has_clients {
            if self.clients.len() == 1 {
                format!(
                    "VersyxDesk Host · Connected: {} ({})",
                    self.clients[0].client_name,
                    self.clients[0].peer.ip()
                )
            } else {
                format!("VersyxDesk Host · {} clients connected", self.clients.len())
            }
        } else {
            format!("VersyxDesk Host · Ready ({})", self.shared.connect_address())
        };
        self.tray.update_status(&tip, has_clients);

        if !self.hidden_in_tray.load(Ordering::Relaxed) {
            cx.notify();
        }
    }
}

impl Render for HostCardView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_connected = !self.clients.is_empty();
        let primary_client = self.clients.first().cloned();
        let connect_addr = self.shared.connect_address();
        let token_display = if self.show_token {
            self.token_cache.clone()
        } else {
            mask_token(&self.token_cache)
        };
        let short_fp = short_fingerprint(&self.shared.cert_fp);

        let allow_input = self.shared.allow_input.load(Ordering::Relaxed);
        let allow_clipboard = self.shared.allow_clipboard.load(Ordering::Relaxed);
        let allow_files = self.shared.allow_files.load(Ordering::Relaxed);
        let pause_screen = self.shared.pause_screen.load(Ordering::Relaxed);

        let copied_addr = matches!(self.copied, Some((CopiedField::Address, _)));
        let copied_tok = matches!(self.copied, Some((CopiedField::Token, _)));
        let copied_fp = matches!(self.copied, Some((CopiedField::Fingerprint, _)));

        let display_summary = match self.shared.monitors.as_slice() {
            [] => "Default Display".to_string(),
            [m] => format!("{} · {}×{}", m.name, m.width, m.height),
            list => {
                let p = list.iter().find(|m| m.primary).unwrap_or(&list[0]);
                format!("{} displays · {}×{}", list.len(), p.width, p.height)
            }
        };

        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(bg_app())
            .font_family(UI_FONT)
            .text_color(text_primary())
            // ==================== 1. CUSTOM DARK NATIVE TITLEBAR ====================
            .child(
                div()
                    .h(px(TITLEBAR_HEIGHT))
                    .w_full()
                    .flex_none()
                    .bg(bg_topbar())
                    .border_b_1()
                    .border_color(border_subtle())
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex_1()
                            .h_full()
                            .pl(px(12.))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .window_control_area(WindowControlArea::Drag)
                            .child(render_versyx_mark(20.))
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(text_white())
                                    .child("VersyxDesk Host"),
                            )
                            .child(
                                div()
                                    .size(px(7.))
                                    .rounded_full()
                                    .bg(if pause_screen { amber_text() } else { live_dot() }),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .h_full()
                            .flex()
                            .items_center()
                            .child(
                                div()
                                    .id("host-win-min")
                                    .w(px(40.))
                                    .h_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .window_control_area(WindowControlArea::Min)
                                    .hover(|s| s.bg(bg_white_06()))
                                    .child(
                                        Icon::new(IconName::WindowMinimize)
                                            .size(px(12.))
                                            .text_color(text_secondary()),
                                    ),
                            )
                            .child(
                                div()
                                    .id("host-win-close")
                                    .w(px(44.))
                                    .h_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .window_control_area(WindowControlArea::Close)
                                    .hover(|s| s.bg(rgba(0xc42b1cff)))
                                    .child(
                                        Icon::new(IconName::WindowClose)
                                            .size(px(12.))
                                            .text_color(text_secondary()),
                                    ),
                            ),
                    ),
            )
            // ==================== 2. MAIN CARD BODY ====================
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.))
                    .w_full()
                    .px(px(14.))
                    .py(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    // ---- HERO STATUS / ACTIVE CLIENT CARD ----
                    .child(if let Some(ref client) = primary_client {
                        let initial = client
                            .client_name
                            .chars()
                            .next()
                            .unwrap_or('V')
                            .to_ascii_uppercase()
                            .to_string();
                        let elapsed = format_elapsed(client.connected_at.elapsed());
                        let extra = if self.clients.len() > 1 {
                            format!("  +{} more", self.clients.len() - 1)
                        } else {
                            String::new()
                        };
                        div()
                            .w_full()
                            .rounded(px(12.))
                            .bg(live_bg())
                            .border_1()
                            .border_color(live_border())
                            .p(px(13.))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(12.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .gap(px(11.))
                                    .child(
                                        div()
                                            .size(px(40.))
                                            .flex_none()
                                            .rounded(px(10.))
                                            .bg(rgba(0x16a34a33))
                                            .border_1()
                                            .border_color(live_border())
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_size(px(18.))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(live_text())
                                            .child(initial),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_col()
                                            .gap(px(2.))
                                            .child(
                                                div()
                                                    .truncate()
                                                    .text_size(px(14.))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(text_white())
                                                    .child(format!("{}{}", client.client_name, extra)),
                                            )
                                            .child(
                                                div()
                                                    .truncate()
                                                    .font_family(MONO_FONT)
                                                    .text_size(px(11.5))
                                                    .text_color(text_secondary())
                                                    .child(format!("{}", client.peer.ip())),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .flex()
                                    .flex_col()
                                    .items_end()
                                    .gap(px(3.))
                                    .child(
                                        div()
                                            .px(px(7.))
                                            .py(px(2.))
                                            .rounded_full()
                                            .bg(rgba(0x16a34a2e))
                                            .border_1()
                                            .border_color(live_border())
                                            .flex()
                                            .items_center()
                                            .gap(px(5.))
                                            .child(div().size(px(6.)).rounded_full().bg(live_dot()))
                                            .child(
                                                div()
                                                    .text_size(px(10.5))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(live_text())
                                                    .child("Connected"),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .font_family(MONO_FONT)
                                            .text_size(px(11.5))
                                            .text_color(text_secondary())
                                            .child(elapsed),
                                    ),
                            )
                    } else {
                        div()
                            .w_full()
                            .rounded(px(12.))
                            .bg(bg_card())
                            .border_1()
                            .border_color(border_hairline())
                            .p(px(13.))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(10.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .gap(px(11.))
                                    .child(
                                        div()
                                            .size(px(40.))
                                            .flex_none()
                                            .rounded(px(10.))
                                            .bg(bg_field())
                                            .border_1()
                                            .border_color(border_hairline())
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(render_versyx_mark(22.)),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_col()
                                            .gap(px(2.))
                                            .child(
                                                div()
                                                    .truncate()
                                                    .text_size(px(14.))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(text_white())
                                                    .child(self.shared.host_name.clone()),
                                            )
                                            .child(
                                                div()
                                                    .truncate()
                                                    .font_family(MONO_FONT)
                                                    .text_size(px(11.))
                                                    .text_color(text_dim())
                                                    .child(format!(
                                                        "TLS 1.3 · DXGI · {} FPS",
                                                        self.shared.fps
                                                    )),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .px(px(8.))
                                    .py(px(3.))
                                    .rounded_full()
                                    .bg(live_bg())
                                    .border_1()
                                    .border_color(live_border())
                                    .flex()
                                    .items_center()
                                    .gap(px(5.))
                                    .child(div().size(px(6.)).rounded_full().bg(live_dot()))
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(live_text())
                                            .child("Ready"),
                                    ),
                            )
                    })
                    // ---- CONNECTION DETAILS CARD (ADDRESS + ACCESS TOKEN) ----
                    .child(
                        div()
                            .w_full()
                            .rounded(px(12.))
                            .bg(bg_card())
                            .border_1()
                            .border_color(border_hairline())
                            .p(px(12.))
                            .flex()
                            .flex_col()
                            .gap(px(9.))
                            // Host Address field
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.))
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(text_dim())
                                            .child("HOST ADDRESS"),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .h(px(36.))
                                            .px(px(10.))
                                            .rounded(px(8.))
                                            .bg(bg_field())
                                            .border_1()
                                            .border_color(border_subtle())
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(6.))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .font_family(MONO_FONT)
                                                    .text_size(px(13.5))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(text_white())
                                                    .child(connect_addr.clone()),
                                            )
                                            .child(icon_action_btn(
                                                "copy-addr-btn",
                                                if copied_addr {
                                                    IconName::Check
                                                } else {
                                                    IconName::Copy
                                                },
                                                copied_addr,
                                                cx.listener(move |this, _, _, cx| {
                                                    let a = this.shared.connect_address();
                                                    this.copy_field(
                                                        CopiedField::Address,
                                                        a,
                                                        "host address",
                                                        cx,
                                                    );
                                                }),
                                            )),
                                    ),
                            )
                            // Access Token field
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.))
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(text_dim())
                                            .child("ACCESS TOKEN"),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .h(px(36.))
                                            .px(px(10.))
                                            .rounded(px(8.))
                                            .bg(bg_field())
                                            .border_1()
                                            .border_color(border_subtle())
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(4.))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .font_family(MONO_FONT)
                                                    .text_size(px(13.))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(if self.show_token {
                                                        text_white()
                                                    } else {
                                                        text_secondary()
                                                    })
                                                    .child(token_display),
                                            )
                                            .child(
                                                div()
                                                    .flex_none()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(2.))
                                                    .child(icon_action_btn(
                                                        "toggle-tok-btn",
                                                        if self.show_token {
                                                            IconName::EyeOff
                                                        } else {
                                                            IconName::Eye
                                                        },
                                                        false,
                                                        cx.listener(|this, _, _, cx| {
                                                            this.show_token = !this.show_token;
                                                            cx.notify();
                                                        }),
                                                    ))
                                                    .child(icon_action_btn(
                                                        "copy-tok-btn",
                                                        if copied_tok {
                                                            IconName::Check
                                                        } else {
                                                            IconName::Copy
                                                        },
                                                        copied_tok,
                                                        cx.listener(|this, _, _, cx| {
                                                            let t = this.shared.current_token();
                                                            this.copy_field(
                                                                CopiedField::Token,
                                                                t,
                                                                "access token",
                                                                cx,
                                                            );
                                                        }),
                                                    ))
                                                    .child(icon_action_btn(
                                                        "reset-tok-btn",
                                                        IconName::Redo2,
                                                        false,
                                                        cx.listener(|this, _, _, cx| {
                                                            match this.shared.regenerate_token() {
                                                                Ok(tok) => {
                                                                    this.token_cache = tok;
                                                                    this.show_token = true;
                                                                    this.show_toast(
                                                                        "Generated new access token",
                                                                        false,
                                                                        cx,
                                                                    );
                                                                }
                                                                Err(err) => {
                                                                    this.show_toast(
                                                                        err,
                                                                        true,
                                                                        cx,
                                                                    );
                                                                }
                                                            }
                                                        }),
                                                    )),
                                            ),
                                    ),
                            ),
                    )
                    // ---- LIVE PERMISSIONS CARD (2x2 GRID, RUSTDESK-INSPIRED) ----
                    .child(
                        div()
                            .w_full()
                            .rounded(px(12.))
                            .bg(bg_card())
                            .border_1()
                            .border_color(border_hairline())
                            .p(px(12.))
                            .flex()
                            .flex_col()
                            .gap(px(9.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(text_dim())
                                            .child("PERMISSIONS"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(text_dim())
                                            .child("Live controls"),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .gap(px(8.))
                                    .child(perm_tile(
                                        "perm-input",
                                        IconName::SquareTerminal,
                                        "Input",
                                        if allow_input { "Allowed" } else { "View-Only" },
                                        allow_input,
                                        false,
                                        cx.listener(|this, _, _, cx| {
                                            let next = !this
                                                .shared
                                                .allow_input
                                                .load(Ordering::Relaxed);
                                            this.shared.set_allow_input(next);
                                            this.show_toast(
                                                if next {
                                                    "Remote input enabled"
                                                } else {
                                                    "Switched to view-only mode"
                                                },
                                                false,
                                                cx,
                                            );
                                        }),
                                    ))
                                    .child(perm_tile(
                                        "perm-clip",
                                        IconName::Copy,
                                        "Clipboard",
                                        if allow_clipboard { "Synced" } else { "Blocked" },
                                        allow_clipboard,
                                        false,
                                        cx.listener(|this, _, _, cx| {
                                            let next = !this
                                                .shared
                                                .allow_clipboard
                                                .load(Ordering::Relaxed);
                                            this.shared.set_allow_clipboard(next);
                                            this.show_toast(
                                                if next {
                                                    "Clipboard sync enabled"
                                                } else {
                                                    "Clipboard sync disabled"
                                                },
                                                false,
                                                cx,
                                            );
                                        }),
                                    )),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .gap(px(8.))
                                    .child(perm_tile(
                                        "perm-files",
                                        IconName::File,
                                        "File Transfer",
                                        if allow_files { "Allowed" } else { "Blocked" },
                                        allow_files,
                                        false,
                                        cx.listener(|this, _, _, cx| {
                                            let next = !this
                                                .shared
                                                .allow_files
                                                .load(Ordering::Relaxed);
                                            this.shared.set_allow_files(next);
                                            this.show_toast(
                                                if next {
                                                    "Incoming file transfers enabled"
                                                } else {
                                                    "Incoming file transfers blocked"
                                                },
                                                false,
                                                cx,
                                            );
                                        }),
                                    ))
                                    .child(perm_tile(
                                        "perm-screen",
                                        if pause_screen {
                                            IconName::EyeOff
                                        } else {
                                            IconName::Eye
                                        },
                                        "Screen",
                                        if pause_screen { "Paused" } else { "Streaming" },
                                        !pause_screen,
                                        pause_screen,
                                        cx.listener(|this, _, _, cx| {
                                            let next = !this
                                                .shared
                                                .pause_screen
                                                .load(Ordering::Relaxed);
                                            this.shared.set_pause_screen(next);
                                            this.show_toast(
                                                if next {
                                                    "Screen streaming paused"
                                                } else {
                                                    "Screen streaming resumed"
                                                },
                                                next,
                                                cx,
                                            );
                                        }),
                                    )),
                            ),
                    )
                    // ---- SYSTEM DETAILS & QUICK LINKS ----
                    .child(
                        div()
                            .w_full()
                            .rounded(px(12.))
                            .bg(bg_card())
                            .border_1()
                            .border_color(border_hairline())
                            .p(px(11.))
                            .flex()
                            .flex_col()
                            .gap(px(7.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(text_dim())
                                            .child("Display"),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .font_family(MONO_FONT)
                                            .text_size(px(11.))
                                            .text_color(text_secondary())
                                            .child(display_summary),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(text_dim())
                                            .child("TLS SHA-256"),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(4.))
                                            .child(
                                                div()
                                                    .font_family(MONO_FONT)
                                                    .text_size(px(11.))
                                                    .text_color(text_secondary())
                                                    .child(short_fp),
                                            )
                                            .child(icon_action_btn(
                                                "copy-fp-btn",
                                                if copied_fp {
                                                    IconName::Check
                                                } else {
                                                    IconName::Copy
                                                },
                                                copied_fp,
                                                cx.listener(|this, _, _, cx| {
                                                    let fp = this.shared.cert_fp.clone();
                                                    this.copy_field(
                                                        CopiedField::Fingerprint,
                                                        fp,
                                                        "TLS fingerprint",
                                                        cx,
                                                    );
                                                }),
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .pt(px(3.))
                                    .flex()
                                    .gap(px(7.))
                                    .child(
                                        div()
                                            .id("open-transfers-btn")
                                            .flex_1()
                                            .h(px(30.))
                                            .px(px(9.))
                                            .rounded(px(7.))
                                            .bg(bg_field())
                                            .border_1()
                                            .border_color(border_subtle())
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .gap(px(6.))
                                            .cursor_pointer()
                                            .hover(|s| {
                                                s.bg(bg_card_hover()).border_color(border_hairline())
                                            })
                                            .on_click(cx.listener(|this, _, _, _| {
                                                let _ = std::fs::create_dir_all(
                                                    &this.shared.transfers_dir,
                                                );
                                                tray::open_path_in_explorer(
                                                    &this.shared.transfers_dir,
                                                );
                                            }))
                                            .child(
                                                Icon::new(IconName::FolderOpen)
                                                    .size(px(12.))
                                                    .text_color(text_muted()),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.5))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(text_secondary())
                                                    .child("Transfers Folder"),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id("open-log-btn")
                                            .flex_1()
                                            .h(px(30.))
                                            .px(px(9.))
                                            .rounded(px(7.))
                                            .bg(bg_field())
                                            .border_1()
                                            .border_color(border_subtle())
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .gap(px(6.))
                                            .cursor_pointer()
                                            .hover(|s| {
                                                s.bg(bg_card_hover()).border_color(border_hairline())
                                            })
                                            .on_click(cx.listener(|this, _, _, _| {
                                                tray::open_path_in_explorer(&this.shared.log_path);
                                            }))
                                            .child(
                                                Icon::new(IconName::File)
                                                    .size(px(12.))
                                                    .text_color(text_muted()),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.5))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(text_secondary())
                                                    .child("Host Log"),
                                            ),
                                    ),
                            ),
                    )
                    // Spacer pushes bottom action controls cleanly to bottom edge
                    .child(div().flex_1())
                    // ---- DISCONNECT BUTTON (ONLY WHEN CLIENT CONNECTED) ----
                    .when(is_connected, |col| {
                        col.child(
                            div()
                                .id("disconnect-all-btn")
                                .w_full()
                                .h(px(36.))
                                .rounded(px(9.))
                                .bg(rose_bg())
                                .border_1()
                                .border_color(rose_border())
                                .flex()
                                .items_center()
                                .justify_center()
                                .gap(px(7.))
                                .cursor_pointer()
                                .hover(|s| s.bg(rose_bg_hover()))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.shared.disconnect_all_clients();
                                    this.show_toast("Disconnected remote client(s)", false, cx);
                                    this.sync_live_state(cx);
                                }))
                                .child(
                                    Icon::new(IconName::Close)
                                        .size(px(13.))
                                        .text_color(rose_text()),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rose_text())
                                        .child(if self.clients.len() > 1 {
                                            format!("Disconnect All ({})", self.clients.len())
                                        } else {
                                            "Disconnect Client".to_string()
                                        }),
                                ),
                        )
                    })
                    // ---- FOOTER STRIP (HIDE TO TRAY · QUIT HOST) ----
                    .child(
                        div()
                            .w_full()
                            .pt(px(2.))
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .id("hide-tray-btn")
                                    .px(px(8.))
                                    .py(px(5.))
                                    .rounded(px(6.))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(bg_white_06()).text_color(text_primary()))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.hide_to_tray(cx);
                                    }))
                                    .text_size(px(11.5))
                                    .text_color(text_muted())
                                    .child("Hide to Tray"),
                            )
                            .child(
                                div()
                                    .id("quit-host-btn")
                                    .px(px(8.))
                                    .py(px(5.))
                                    .rounded(px(6.))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(rose_bg()).text_color(rose_text()))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.quit_host(cx);
                                    }))
                                    .text_size(px(11.5))
                                    .text_color(text_dim())
                                    .child("Quit Host"),
                            ),
                    ),
            )
            // ---- FLOATING MICRO TOAST ----
            .when_some(self.toast.as_ref(), |root, t| {
                root.child(
                    div()
                        .absolute()
                        .bottom(px(46.))
                        .left_0()
                        .right_0()
                        .px(px(16.))
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .px(px(12.))
                                .py(px(6.))
                                .rounded(px(8.))
                                .bg(if t.is_warn {
                                    amber_bg()
                                } else {
                                    rgba(0x141414f5).into()
                                })
                                .border_1()
                                .border_color(if t.is_warn {
                                    amber_border()
                                } else {
                                    border_hairline()
                                })
                                .shadow_md()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if t.is_warn {
                                    amber_text()
                                } else {
                                    text_white()
                                })
                                .child(t.text.clone()),
                        ),
                )
            })
    }
}

fn icon_action_btn(
    id: &'static str,
    icon: IconName,
    accent: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .size(px(24.))
        .flex_none()
        .rounded(px(6.))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(|s| s.bg(bg_white_06()))
        .on_click(on_click)
        .child(
            Icon::new(icon)
                .size(px(13.))
                .text_color(if accent { live_text() } else { text_muted() }),
        )
}

#[allow(clippy::too_many_arguments)]
fn perm_tile(
    id: &'static str,
    icon: IconName,
    label: &'static str,
    status: &'static str,
    active: bool,
    warn_state: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let (bg, border, icon_col, status_col) = if warn_state {
        (amber_bg(), amber_border(), amber_text(), amber_text())
    } else if active {
        (bg_field(), live_border(), text_white(), live_text())
    } else {
        (bg_field(), border_subtle(), text_dim(), text_dim())
    };

    div()
        .id(id)
        .flex_1()
        .min_w_0()
        .px(px(10.))
        .py(px(9.))
        .rounded(px(9.))
        .bg(bg)
        .border_1()
        .border_color(border)
        .flex()
        .items_center()
        .gap(px(9.))
        .cursor_pointer()
        .hover(|s| s.bg(bg_card_hover()))
        .on_click(on_click)
        .child(
            div()
                .size(px(28.))
                .flex_none()
                .rounded(px(7.))
                .bg(if warn_state {
                    rgba(0xf59e0b22)
                } else if active {
                    rgba(0x16a34a22)
                } else {
                    rgba(0xffffff08)
                })
                .flex()
                .items_center()
                .justify_center()
                .child(Icon::new(icon).size(px(14.)).text_color(icon_col)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(1.))
                .child(
                    div()
                        .truncate()
                        .text_size(px(12.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if active || warn_state {
                            text_primary()
                        } else {
                            text_muted()
                        })
                        .child(label),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(px(10.5))
                        .text_color(status_col)
                        .child(status),
                ),
        )
}

pub fn run_host_gui(shared: Arc<SharedHostState>, start_minimized: bool) {
    let hwnd_slot = Arc::new(AtomicIsize::new(0));
    let (tray_tx, tray_rx) = mpsc::unbounded_channel::<TrayAction>();
    let initial_tip = format!("VersyxDesk Host · Ready ({})", shared.connect_address());
    let tray_handle = TrayHandle::spawn(tray_tx, hwnd_slot.clone(), initial_tip);
    let tray_for_cleanup = tray_handle.clone();

    let quitting = Arc::new(AtomicBool::new(false));
    let hidden_in_tray = Arc::new(AtomicBool::new(start_minimized));

    Application::new()
        .with_assets(gpui_component_assets::Assets)
        .run(move |cx: &mut App| {
            gpui_component::init(cx);
            register_versyx_fonts(cx);

            let bounds = Bounds::centered(None, size(px(CARD_WIDTH), px(CARD_HEIGHT)), cx);
            let shared_c = shared.clone();
            let tray_c = tray_handle.clone();
            let hwnd_c = hwnd_slot.clone();
            let quit_c = quitting.clone();
            let hidden_c = hidden_in_tray.clone();

            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(TitlebarOptions {
                        title: Some("VersyxDesk Host".into()),
                        appears_transparent: true,
                        traffic_light_position: None,
                    }),
                    is_resizable: false,
                    window_min_size: Some(size(px(CARD_WIDTH), px(CARD_HEIGHT))),
                    show: !start_minimized,
                    ..Default::default()
                },
                move |window, cx| {
                    apply_versyx_theme(window, cx);
                    window.set_window_title("VersyxDesk Host");

                    // Capture native Win32 HWND so tray clicks can seamlessly hide/restore the card.
                    if let Ok(wh) = window.window_handle()
                        && let RawWindowHandle::Win32(win32) = wh.as_raw()
                    {
                        hwnd_c.store(win32.hwnd.get(), Ordering::Release);
                    }

                    // Intercept clicking the × button -> hide asynchronously to system tray!
                    let hwnd_close = hwnd_c.clone();
                    let quit_close = quit_c.clone();
                    let hidden_close = hidden_c.clone();
                    window.on_window_should_close(cx, move |_window, _cx| {
                        if quit_close.load(Ordering::SeqCst) {
                            return true;
                        }
                        hidden_close.store(true, Ordering::SeqCst);
                        tray::hide_window_async(hwnd_close.load(Ordering::Acquire));
                        false
                    });

                    let view = cx.new(|cx| {
                        HostCardView::new(
                            shared_c, tray_c, tray_rx, hwnd_c, quit_c, hidden_c, cx,
                        )
                    });
                    cx.new(|cx| Root::new(view, window, cx))
                },
            )
            .expect("open VersyxDesk Host window");

            if !start_minimized {
                cx.activate(true);
            }
        });

    tray_for_cleanup.shutdown();
}
