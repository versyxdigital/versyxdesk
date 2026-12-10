use crate::ipc::{self, ConnectedClientDto, HostSnapshot, IpcRequest, IpcResponse, PermissionKind};
use crate::service::{self, ServiceState};
use crate::tray::{self, TrayAction, TrayHandle};
use crate::SharedHostState;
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
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

const UI_FONT: &str = "Geist";
const MONO_FONT: &str = "Geist Mono";

const CARD_WIDTH: f32 = 408.0;
const CARD_HEIGHT: f32 = 752.0;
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

fn format_elapsed_secs(total: u64) -> String {
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    format!("{h:02}:{m:02}:{s:02}")
}

fn peer_ip_display(peer: &str) -> &str {
    peer.rsplit_once(':').map(|(ip, _)| ip).unwrap_or(peer)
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

const IPC_SNAPSHOT_SOURCE_NOTE: &str =
    "Fetched via SYSTEM service IPC — click \"Host Log\" again to refresh.";
const DIRECT_SNAPSHOT_SOURCE_NOTE: &str =
    "Read from SYSTEM host log — click \"Host Log\" again to refresh.";

fn format_service_log_snapshot_with_note(
    source_path: &str,
    source_note: &str,
    content: &str,
    truncated: bool,
) -> String {
    let mut out = String::with_capacity(content.len() + 256);
    out.push_str(&format!(
        "# VersyxDesk Host Log Snapshot ({source_path})\r\n# {source_note}\r\n\r\n"
    ));
    if truncated {
        out.push_str("[... earlier log entries omitted (showing latest 256 KB) ...]\r\n");
    }
    if content.is_empty() {
        out.push_str("(Host log is currently empty)\r\n");
    } else {
        out.push_str(content);
    }
    out
}

#[cfg(test)]
fn format_service_log_snapshot(source_path: &str, content: &str, truncated: bool) -> String {
    format_service_log_snapshot_with_note(source_path, IPC_SNAPSHOT_SOURCE_NOTE, content, truncated)
}

fn resolve_service_log_snapshot_dir() -> PathBuf {
    ["VERSYXDESK_HOST_DATA_DIR", "VERSYXDESK_DATA_DIR"]
        .into_iter()
        .find_map(|key| {
            std::env::var(key)
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
        })
        .or_else(|| {
            std::env::var("LOCALAPPDATA")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .map(|s| PathBuf::from(s).join("VersyxDesk-Host"))
        })
        .unwrap_or_else(|| std::env::temp_dir().join("VersyxDesk-Host"))
}

fn write_service_log_snapshot_in_dir_with_note(
    base_dir: &Path,
    source_path: &str,
    source_note: &str,
    content: &str,
    truncated: bool,
) -> Result<PathBuf, String> {
    let normalized_dir = tray::normalize_shell_path(base_dir);
    let snap_path = normalized_dir.join("service-host.log");
    let body = format_service_log_snapshot_with_note(source_path, source_note, content, truncated);
    versyxdesk_core::store::config::atomic_write_bytes(&snap_path, body.as_bytes())
        .map_err(|e| format!("Failed writing log snapshot: {e}"))?;
    Ok(snap_path)
}

fn write_service_log_snapshot(
    source_path: &str,
    content: &str,
    truncated: bool,
) -> Result<PathBuf, String> {
    let base_dir = resolve_service_log_snapshot_dir();
    write_service_log_snapshot_in_dir_with_note(
        &base_dir,
        source_path,
        IPC_SNAPSHOT_SOURCE_NOTE,
        content,
        truncated,
    )
}

fn snapshot_direct_service_log_in_dir(log_path: &Path, base_dir: &Path) -> Result<PathBuf, String> {
    let (content, truncated) = ipc::read_log_tail(log_path, ipc::DEFAULT_LOG_IPC_READ_BYTES)?;
    let source_path = log_path.to_string_lossy();
    write_service_log_snapshot_in_dir_with_note(
        base_dir,
        &source_path,
        DIRECT_SNAPSHOT_SOURCE_NOTE,
        &content,
        truncated,
    )
}

fn snapshot_direct_service_log(log_path: &Path) -> Result<PathBuf, String> {
    let base_dir = resolve_service_log_snapshot_dir();
    snapshot_direct_service_log_in_dir(log_path, &base_dir)
}

fn format_install_service_args(migrate_from: Option<&Path>) -> String {
    let Some(dir) = migrate_from.filter(|p| !p.as_os_str().is_empty()) else {
        return "--install-service".to_string();
    };
    let normalized = tray::normalize_shell_path(dir);
    let mut cleaned = normalized.to_string_lossy().replace('"', "");
    // Strip non-root trailing backslashes so `"<path>\"` never escapes the closing quote.
    while cleaned.ends_with('\\') && cleaned.len() > 3 && !cleaned.ends_with(r":\") {
        cleaned.pop();
    }
    // If a drive root like `C:\` still ends with `\`, double trailing backslashes per
    // Windows `CommandLineToArgvW` quoting rules so the closing quote stays a delimiter.
    if cleaned.ends_with('\\') {
        let trailing = cleaned.bytes().rev().take_while(|&b| b == b'\\').count();
        for _ in 0..trailing {
            cleaned.push('\\');
        }
    }
    format!("--install-service --migrate-from \"{cleaned}\"")
}

fn classify_remote_log_open_error(svc_state: ServiceState, open_err: &std::io::Error) -> String {
    if matches!(
        svc_state,
        ServiceState::Stopped | ServiceState::StopPending | ServiceState::NotInstalled
    ) {
        "Host service stopped — log requires Administrator access".to_string()
    } else if svc_state == ServiceState::StartPending {
        "Host service is starting — try again shortly".to_string()
    } else if open_err.kind() == std::io::ErrorKind::PermissionDenied {
        "Log locked to SYSTEM/Admin — reinstall service or run as Admin".to_string()
    } else {
        format!("Could not open host log: {open_err}")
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

enum HostBackend {
    Local(Arc<SharedHostState>),
    RemoteIpc { unreachable: bool },
}

impl HostBackend {
    fn is_remote(&self) -> bool {
        matches!(self, Self::RemoteIpc { .. })
    }

    fn is_unreachable(&self) -> bool {
        matches!(self, Self::RemoteIpc { unreachable: true })
    }
}

struct HostCardView {
    backend: HostBackend,
    snapshot: HostSnapshot,
    snapshot_at: Instant,
    service_state: ServiceState,
    service_busy: Option<&'static str>,
    log_opening: bool,
    ipc_poller_started: bool,

    tray: TrayHandle,
    hwnd: Arc<AtomicIsize>,
    quitting: Arc<AtomicBool>,
    hidden_in_tray: Arc<AtomicBool>,

    show_token: bool,
    copied: Option<(CopiedField, Instant)>,
    toast: Option<ToastMsg>,
}

impl HostCardView {
    #[allow(clippy::too_many_arguments)]
    fn new(
        backend: HostBackend,
        initial_snapshot: HostSnapshot,
        tray: TrayHandle,
        mut tray_rx: mpsc::UnboundedReceiver<TrayAction>,
        hwnd: Arc<AtomicIsize>,
        quitting: Arc<AtomicBool>,
        hidden_in_tray: Arc<AtomicBool>,
        cx: &mut Context<Self>,
    ) -> Self {
        let is_remote = backend.is_remote();
        let service_state = if is_remote {
            ServiceState::Running
        } else {
            service::query_service_state()
        };

        // Task 1: Purely event-driven tray action handler (0 wakeups/sec when idle)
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

        // Task 2 (Local Mode): Event-driven in-process host state watcher
        if let HostBackend::Local(ref shared) = backend {
            let weak_ev = cx.entity().downgrade();
            let ui_notify = shared.ui_notify.clone();
            cx.spawn(async move |_, cx| {
                loop {
                    ui_notify.notified().await;
                    if weak_ev
                        .update(cx, |this, cx| this.sync_local_state(cx))
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
        }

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

        let mut view = Self {
            backend,
            snapshot: initial_snapshot,
            snapshot_at: Instant::now(),
            service_state,
            service_busy: None,
            log_opening: false,
            ipc_poller_started: false,
            tray,
            hwnd,
            quitting,
            hidden_in_tray,
            show_token: false,
            copied: None,
            toast: None,
        };

        if is_remote {
            view.ensure_ipc_poller(cx);
        }
        view.update_tray_tooltip();
        view
    }

    fn ensure_ipc_poller(&mut self, cx: &mut Context<Self>) {
        if self.ipc_poller_started {
            return;
        }
        self.ipc_poller_started = true;
        let weak = cx.entity().downgrade();
        let hidden = self.hidden_in_tray.clone();
        cx.spawn(async move |_, cx| {
            loop {
                let sleep_ms = if hidden.load(Ordering::Relaxed) {
                    3500
                } else {
                    1200
                };
                cx.background_executor()
                    .timer(Duration::from_millis(sleep_ms))
                    .await;

                let poll_res = cx
                    .background_executor()
                    .spawn(async move {
                        let ipc_res = ipc::send_ipc_request(&IpcRequest::GetState);
                        let svc_state = if ipc_res.is_ok() {
                            ServiceState::Running
                        } else {
                            service::query_service_state()
                        };
                        (ipc_res, svc_state)
                    })
                    .await;

                let keep_going = weak.update(cx, |this, cx| {
                    if !this.backend.is_remote() {
                        return false;
                    }
                    this.service_state = poll_res.1;
                    match poll_res.0 {
                        Ok(IpcResponse::State { snapshot, .. }) => {
                            this.backend = HostBackend::RemoteIpc { unreachable: false };
                            this.apply_snapshot(*snapshot, cx);
                        }
                        Ok(IpcResponse::Error { .. } | IpcResponse::Log { .. }) | Err(_) => {
                            if !this.backend.is_unreachable() {
                                this.backend = HostBackend::RemoteIpc { unreachable: true };
                                this.snapshot.clients.clear();
                                this.update_tray_tooltip();
                            }
                            if !this.hidden_in_tray.load(Ordering::Relaxed) {
                                cx.notify();
                            }
                        }
                    }
                    true
                });
                if !matches!(keep_going, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    fn show_toast(&mut self, text: impl Into<String>, is_warn: bool, cx: &mut Context<Self>) {
        self.toast = Some(ToastMsg {
            text: text.into(),
            is_warn,
            expires_at: Instant::now() + Duration::from_millis(2600),
        });
        cx.notify();
    }

    fn copy_field(
        &mut self,
        field: CopiedField,
        value: String,
        label: &str,
        cx: &mut Context<Self>,
    ) {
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
        match &self.backend {
            HostBackend::Local(_) => self.sync_local_state(cx),
            HostBackend::RemoteIpc { .. } => self.refresh_remote_now(cx),
        }
        cx.notify();
    }

    fn quit_or_close_card(&mut self, cx: &mut Context<Self>) {
        self.quitting.store(true, Ordering::SeqCst);
        if let HostBackend::Local(ref shared) = self.backend {
            shared.request_shutdown();
        }
        self.tray.shutdown();
        cx.quit();
    }

    fn update_tray_tooltip(&self) {
        let has_clients = !self.snapshot.clients.is_empty();
        let tip = if self.backend.is_unreachable() {
            format!("VersyxDesk Host · {}", self.service_state.label())
        } else if has_clients {
            if self.snapshot.clients.len() == 1 {
                let c = &self.snapshot.clients[0];
                format!(
                    "VersyxDesk Host · Connected: {} ({})",
                    c.client_name,
                    peer_ip_display(&c.peer)
                )
            } else {
                format!(
                    "VersyxDesk Host · {} clients connected",
                    self.snapshot.clients.len()
                )
            }
        } else if self.snapshot.running_as_service {
            format!(
                "VersyxDesk Host (SYSTEM) · Ready ({})",
                self.snapshot.connect_address()
            )
        } else {
            format!("VersyxDesk Host · Ready ({})", self.snapshot.connect_address())
        };
        self.tray.update_status(&tip, has_clients);
    }

    fn apply_snapshot(&mut self, snapshot: HostSnapshot, cx: &mut Context<Self>) {
        self.snapshot = snapshot;
        self.snapshot_at = Instant::now();
        self.update_tray_tooltip();
        if !self.hidden_in_tray.load(Ordering::Relaxed) {
            cx.notify();
        }
    }

    fn sync_local_state(&mut self, cx: &mut Context<Self>) {
        if let HostBackend::Local(ref shared) = self.backend {
            let snap = HostSnapshot::from_shared(shared);
            self.apply_snapshot(snap, cx);
        }
    }

    fn refresh_remote_now(&mut self, cx: &mut Context<Self>) {
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let ipc_res = ipc::send_ipc_request(&IpcRequest::GetState);
                    let svc_state = if ipc_res.is_ok() {
                        ServiceState::Running
                    } else {
                        service::query_service_state()
                    };
                    (ipc_res, svc_state)
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
                this.service_state = res.1;
                if let Ok(IpcResponse::State { snapshot, .. }) = res.0 {
                    this.backend = HostBackend::RemoteIpc { unreachable: false };
                    this.apply_snapshot(*snapshot, cx);
                }
            });
        })
        .detach();
    }

    fn dispatch_remote_mutation(
        &mut self,
        req: IpcRequest,
        fallback_toast: Option<(String, bool)>,
        reveal_token: bool,
        cx: &mut Context<Self>,
    ) {
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { ipc::send_ipc_request(&req) })
                .await;
            let _ = weak.update(cx, |this, cx| match res {
                Ok(IpcResponse::State { snapshot, message }) => {
                    this.backend = HostBackend::RemoteIpc { unreachable: false };
                    if reveal_token {
                        this.show_token = true;
                    }
                    this.apply_snapshot(*snapshot, cx);
                    if let Some((txt, is_warn)) = fallback_toast {
                        this.show_toast(txt, is_warn, cx);
                    } else if let Some(msg) = message {
                        this.show_toast(msg, false, cx);
                    }
                }
                Ok(IpcResponse::Error { message }) => {
                    this.show_toast(message, true, cx);
                }
                Ok(IpcResponse::Log { .. }) => {
                    this.show_toast("Unexpected service response", true, cx);
                }
                Err(err) => {
                    this.backend = HostBackend::RemoteIpc { unreachable: true };
                    this.show_toast(err, true, cx);
                }
            });
        })
        .detach();
    }

    fn toggle_permission(&mut self, kind: PermissionKind, cx: &mut Context<Self>) {
        let (next, toast_text, is_warn) = match kind {
            PermissionKind::Input => {
                let next = !self.snapshot.allow_input;
                (
                    next,
                    if next {
                        "Remote input enabled"
                    } else {
                        "Switched to view-only mode"
                    },
                    false,
                )
            }
            PermissionKind::Clipboard => {
                let next = !self.snapshot.allow_clipboard;
                (
                    next,
                    if next {
                        "Clipboard sync enabled"
                    } else {
                        "Clipboard sync disabled"
                    },
                    false,
                )
            }
            PermissionKind::Files => {
                let next = !self.snapshot.allow_files;
                (
                    next,
                    if next {
                        "Incoming file transfers enabled"
                    } else {
                        "Incoming file transfers blocked"
                    },
                    false,
                )
            }
            PermissionKind::PauseScreen => {
                let next = !self.snapshot.pause_screen;
                (
                    next,
                    if next {
                        "Screen streaming paused"
                    } else {
                        "Screen streaming resumed"
                    },
                    next,
                )
            }
        };

        match &self.backend {
            HostBackend::Local(shared) => {
                match kind {
                    PermissionKind::Input => shared.set_allow_input(next),
                    PermissionKind::Clipboard => shared.set_allow_clipboard(next),
                    PermissionKind::Files => shared.set_allow_files(next),
                    PermissionKind::PauseScreen => shared.set_pause_screen(next),
                }
                self.sync_local_state(cx);
                self.show_toast(toast_text, is_warn, cx);
            }
            HostBackend::RemoteIpc { .. } => {
                self.dispatch_remote_mutation(
                    IpcRequest::SetPermission { kind, value: next },
                    Some((toast_text.to_string(), is_warn)),
                    false,
                    cx,
                );
            }
        }
    }

    fn rotate_token(&mut self, cx: &mut Context<Self>) {
        match &self.backend {
            HostBackend::Local(shared) => match shared.regenerate_token() {
                Ok(_) => {
                    self.show_token = true;
                    self.sync_local_state(cx);
                    self.show_toast("Generated new access token", false, cx);
                }
                Err(err) => {
                    self.show_toast(err, true, cx);
                }
            },
            HostBackend::RemoteIpc { .. } => {
                self.dispatch_remote_mutation(
                    IpcRequest::RotateToken,
                    Some(("Generated new access token".to_string(), false)),
                    true,
                    cx,
                );
            }
        }
    }

    fn disconnect_all(&mut self, cx: &mut Context<Self>) {
        match &self.backend {
            HostBackend::Local(shared) => {
                shared.disconnect_all_clients();
                self.show_toast("Disconnected remote client(s)", false, cx);
                self.sync_local_state(cx);
            }
            HostBackend::RemoteIpc { .. } => {
                self.dispatch_remote_mutation(
                    IpcRequest::DisconnectAll,
                    Some(("Disconnected remote client(s)".to_string(), false)),
                    false,
                    cx,
                );
            }
        }
    }

    /// Launches the elevated `--install-service` UAC flow and seamlessly transitions this open
    /// Host Card from Standalone User Mode into `SYSTEM` Service Controller Mode once started.
    fn trigger_install_service(&mut self, cx: &mut Context<Self>) {
        if self.service_busy.is_some() {
            return;
        }
        let local_shared = match &self.backend {
            HostBackend::Local(shared) => Some(shared.clone()),
            HostBackend::RemoteIpc { .. } => None,
        };
        let args = format_install_service_args(local_shared.as_ref().map(|s| s.data_dir.as_path()));

        self.service_busy = Some("Installing service...");
        self.show_toast("Approve UAC prompt to install SYSTEM service", false, cx);

        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let launch_res = cx
                .background_executor()
                .spawn(async move { service::launch_elevated_self_sync(args) })
                .await;
            if let Err(err) = launch_res {
                let msg = match err {
                    service::ElevatedLaunchError::Cancelled => {
                        "Service install cancelled (UAC declined)".to_string()
                    }
                    service::ElevatedLaunchError::Failed(detail) => {
                        format!("Could not launch elevated installer: {detail}")
                    }
                };
                let _ = weak.update(cx, |this, cx| {
                    this.service_busy = None;
                    this.show_toast(msg, true, cx);
                });
                return;
            }

            let deadline = Instant::now() + Duration::from_secs(35);
            let mut handed_off = false;

            while Instant::now() < deadline {
                cx.background_executor()
                    .timer(Duration::from_millis(450))
                    .await;

                let st = cx
                    .background_executor()
                    .spawn(async { service::query_service_state() })
                    .await;

                if matches!(st, ServiceState::StartPending | ServiceState::Running) {
                    // Release our standalone port 4685 listener so the SYSTEM worker binds cleanly.
                    if let Some(ref shared) = local_shared
                        && !handed_off
                    {
                        shared.request_shutdown();
                        handed_off = true;
                    }

                    if let Some(snap) = cx
                        .background_executor()
                        .spawn(async { ipc::probe_service_ipc() })
                        .await
                    {
                        let _ = weak.update(cx, |this, cx| {
                            this.service_busy = None;
                            this.service_state = ServiceState::Running;
                            this.backend = HostBackend::RemoteIpc { unreachable: false };
                            this.tray.set_service_mode(true);
                            this.apply_snapshot(snap, cx);
                            this.ensure_ipc_poller(cx);
                            this.show_toast(
                                "SYSTEM service active — UAC & Lock Screen enabled",
                                false,
                                cx,
                            );
                        });
                        return;
                    }
                }
            }

            let final_st = cx
                .background_executor()
                .spawn(async { service::query_service_state() })
                .await;
            let _ = weak.update(cx, |this, cx| {
                this.service_busy = None;
                this.service_state = final_st;
                if handed_off {
                    this.backend = HostBackend::RemoteIpc { unreachable: true };
                    this.tray.set_service_mode(true);
                    this.ensure_ipc_poller(cx);
                    this.show_toast("Service installed — waiting for worker...", true, cx);
                } else {
                    this.show_toast("Service install cancelled or timed out", true, cx);
                }
            });
        })
        .detach();
    }

    fn trigger_start_service(&mut self, cx: &mut Context<Self>) {
        if self.service_busy.is_some() {
            return;
        }
        self.service_busy = Some("Starting service...");
        self.show_toast("Approve UAC prompt to start SYSTEM service", false, cx);

        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let launch_res = cx
                .background_executor()
                .spawn(async { service::launch_elevated_self_sync("--start-service".to_string()) })
                .await;
            if let Err(err) = launch_res {
                let msg = match err {
                    service::ElevatedLaunchError::Cancelled => {
                        "Service start cancelled (UAC declined)".to_string()
                    }
                    service::ElevatedLaunchError::Failed(detail) => {
                        format!("Could not launch elevated service starter: {detail}")
                    }
                };
                let _ = weak.update(cx, |this, cx| {
                    this.service_busy = None;
                    this.show_toast(msg, true, cx);
                });
                return;
            }

            let deadline = Instant::now() + Duration::from_secs(25);
            while Instant::now() < deadline {
                cx.background_executor()
                    .timer(Duration::from_millis(450))
                    .await;
                if let Some(snap) = cx
                    .background_executor()
                    .spawn(async { ipc::probe_service_ipc() })
                    .await
                {
                    let _ = weak.update(cx, |this, cx| {
                        this.service_busy = None;
                        this.service_state = ServiceState::Running;
                        this.backend = HostBackend::RemoteIpc { unreachable: false };
                        this.apply_snapshot(snap, cx);
                        this.show_toast("SYSTEM service running", false, cx);
                    });
                    return;
                }
            }
            let st = cx
                .background_executor()
                .spawn(async { service::query_service_state() })
                .await;
            let _ = weak.update(cx, |this, cx| {
                this.service_busy = None;
                this.service_state = st;
                cx.notify();
            });
        })
        .detach();
    }

    fn trigger_uninstall_service(&mut self, cx: &mut Context<Self>) {
        if self.service_busy.is_some() {
            return;
        }
        self.service_busy = Some("Uninstalling...");
        self.show_toast("Approve UAC prompt to uninstall SYSTEM service", true, cx);

        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let launch_res = cx
                .background_executor()
                .spawn(async {
                    service::launch_elevated_self_sync("--uninstall-service".to_string())
                })
                .await;
            if let Err(err) = launch_res {
                let msg = match err {
                    service::ElevatedLaunchError::Cancelled => {
                        "Service uninstall cancelled (UAC declined)".to_string()
                    }
                    service::ElevatedLaunchError::Failed(detail) => {
                        format!("Could not launch elevated uninstaller: {detail}")
                    }
                };
                let _ = weak.update(cx, |this, cx| {
                    this.service_busy = None;
                    this.show_toast(msg, true, cx);
                });
                return;
            }

            let deadline = Instant::now() + Duration::from_secs(25);
            while Instant::now() < deadline {
                cx.background_executor()
                    .timer(Duration::from_millis(500))
                    .await;
                let st = cx
                    .background_executor()
                    .spawn(async { service::query_service_state() })
                    .await;
                if st == ServiceState::NotInstalled {
                    let _ = weak.update(cx, |this, cx| {
                        this.service_busy = None;
                        this.service_state = ServiceState::NotInstalled;
                        this.backend = HostBackend::RemoteIpc { unreachable: true };
                        this.snapshot.clients.clear();
                        this.update_tray_tooltip();
                        this.show_toast("SYSTEM service uninstalled", false, cx);
                    });
                    return;
                }
            }
            let st = cx
                .background_executor()
                .spawn(async { service::query_service_state() })
                .await;
            let _ = weak.update(cx, |this, cx| {
                this.service_busy = None;
                this.service_state = st;
                cx.notify();
            });
        })
        .detach();
    }

    fn open_transfers_folder(&mut self, cx: &mut Context<Self>) {
        let dir = PathBuf::from(&self.snapshot.transfers_dir);
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    if let Err(err) = std::fs::create_dir_all(&dir) {
                        return Err(format!("Could not create transfers folder: {err}"));
                    }
                    tray::open_directory_sync(&dir)
                })
                .await;
            if let Err(err) = res {
                let _ = weak.update(cx, |this, cx| {
                    this.show_toast(err, true, cx);
                });
            }
        })
        .detach();
    }

    fn open_host_log(&mut self, cx: &mut Context<Self>) {
        if self.log_opening {
            return;
        }
        self.log_opening = true;

        let log_path = PathBuf::from(&self.snapshot.log_path);
        let is_remote = self.backend.is_remote();
        let weak = cx.entity().downgrade();

        cx.spawn(async move |_, cx| {
            let (res, observed_svc_state): (Result<Option<String>, String>, Option<ServiceState>) =
                cx.background_executor()
                    .spawn(async move {
                        if is_remote {
                            // In SYSTEM service mode, always prefer local IPC `ReadLog` -> user-private
                            // atomic snapshot first (even if the Host Card itself is elevated), because
                            // Windows 11 Packaged Notepad and unelevated editors run outside the elevated
                            // token and hit Access Denied on ACL-locked `%ProgramData%\VersyxDesk-Host`.
                            match ipc::send_ipc_request(&IpcRequest::ReadLog {
                                max_bytes: ipc::DEFAULT_LOG_IPC_READ_BYTES,
                            }) {
                                Ok(IpcResponse::Log {
                                    content,
                                    path,
                                    truncated,
                                }) => {
                                    let res = write_service_log_snapshot(&path, &content, truncated)
                                        .and_then(|snap_path| {
                                            tray::open_log_file_sync(&snap_path)?;
                                            Ok(Some("Opened SYSTEM host log snapshot".to_string()))
                                        });
                                    return (res, Some(ServiceState::Running));
                                }
                                Ok(IpcResponse::Error { message }) => {
                                    return (Err(message), Some(ServiceState::Running));
                                }
                                Ok(IpcResponse::State { .. }) => {
                                    return (
                                        Err("Unexpected service response reading host log"
                                            .to_string()),
                                        Some(ServiceState::Running),
                                    );
                                }
                                Err(_) => {
                                    // IPC failed (e.g., service stopped or older service binary without
                                    // `ReadLog`): query live SCM state and fall back to reading the log
                                    // directly if permitted (copying to an owner-readable atomic snapshot
                                    // so Windows 11 Packaged Notepad still succeeds when the Host Card is
                                    // elevated and the service is stopped).
                                    let svc_state = service::query_service_state();
                                    if !log_path.as_os_str().is_empty() {
                                        match std::fs::File::open(&log_path) {
                                            Ok(f) => {
                                                drop(f);
                                                let res = snapshot_direct_service_log(&log_path)
                                                    .and_then(|snap_path| {
                                                        tray::open_log_file_sync(&snap_path)?;
                                                        Ok(Some(
                                                            "Opened SYSTEM host log snapshot"
                                                                .to_string(),
                                                        ))
                                                    })
                                                    .or_else(|_| {
                                                        tray::open_log_file_sync(&log_path)
                                                            .map(|()| None)
                                                    });
                                                return (res, Some(svc_state));
                                            }
                                            Err(open_err) => {
                                                return (
                                                    Err(classify_remote_log_open_error(
                                                        svc_state, &open_err,
                                                    )),
                                                    Some(svc_state),
                                                );
                                            }
                                        }
                                    }
                                    let msg = if matches!(
                                        svc_state,
                                        ServiceState::Stopped
                                            | ServiceState::StopPending
                                            | ServiceState::NotInstalled
                                    ) {
                                        "Host service stopped — log requires Administrator access"
                                            .to_string()
                                    } else if svc_state == ServiceState::StartPending {
                                        "Host service is starting — try again shortly".to_string()
                                    } else {
                                        "Host log path is unavailable".to_string()
                                    };
                                    return (Err(msg), Some(svc_state));
                                }
                            }
                        }

                        if log_path.as_os_str().is_empty() {
                            return (Err("Host log path is unavailable".to_string()), None);
                        }

                        let res = match std::fs::File::open(&log_path) {
                            Ok(f) => {
                                drop(f);
                                tray::open_log_file_sync(&log_path).map(|()| None)
                            }
                            Err(open_err) if open_err.kind() == std::io::ErrorKind::NotFound => {
                                if let Some(parent) = log_path.parent()
                                    && !parent.as_os_str().is_empty()
                                {
                                    let _ = std::fs::create_dir_all(parent);
                                }
                                std::fs::OpenOptions::new()
                                    .create(true)
                                    .append(true)
                                    .open(&log_path)
                                    .map_err(|e| format!("Could not create host log: {e}"))
                                    .and_then(|f| {
                                        drop(f);
                                        tray::open_log_file_sync(&log_path).map(|()| None)
                                    })
                            }
                            Err(open_err) => Err(format!("Could not open host log: {open_err}")),
                        };
                        (res, None)
                    })
                    .await;

            let _ = weak.update(cx, |this, cx| {
                this.log_opening = false;
                let mut state_updated = false;
                if let Some(st) = observed_svc_state {
                    if this.service_state != st {
                        this.service_state = st;
                        state_updated = true;
                    }
                    if this.backend.is_remote() {
                        if st != ServiceState::Running && !this.backend.is_unreachable() {
                            this.backend = HostBackend::RemoteIpc { unreachable: true };
                            this.snapshot.clients.clear();
                            this.update_tray_tooltip();
                            state_updated = true;
                        } else if st == ServiceState::Running && this.backend.is_unreachable() {
                            this.refresh_remote_now(cx);
                        }
                    }
                }
                match res {
                    Ok(Some(msg)) => this.show_toast(msg, false, cx),
                    Ok(None) => {
                        if state_updated {
                            cx.notify();
                        }
                    }
                    Err(err) => this.show_toast(err, true, cx),
                }
            });
        })
        .detach();
    }

    fn handle_tray_action(&mut self, action: TrayAction, cx: &mut Context<Self>) {
        match action {
            TrayAction::WindowRestored => self.on_restored_from_tray(cx),
            TrayAction::CopyAddress => {
                let addr = self.snapshot.connect_address();
                self.copy_field(CopiedField::Address, addr, "host address", cx);
            }
            TrayAction::CopyToken => {
                let tok = self.snapshot.access_token.clone();
                self.copy_field(CopiedField::Token, tok, "access token", cx);
            }
            TrayAction::OpenTransfers => self.open_transfers_folder(cx),
            TrayAction::DisconnectAll => self.disconnect_all(cx),
            TrayAction::Quit => self.quit_or_close_card(cx),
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
        if !self.hidden_in_tray.load(Ordering::Relaxed)
            && (need_repaint || !self.snapshot.clients.is_empty())
        {
            cx.notify();
        }
    }
}

impl Render for HostCardView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let unreachable = self.backend.is_unreachable();
        let is_service = self.snapshot.running_as_service || self.backend.is_remote();
        let on_secure_desktop = self
            .snapshot
            .active_desktop
            .eq_ignore_ascii_case("Winlogon");
        let is_connected = !unreachable && !self.snapshot.clients.is_empty();
        let primary_client: Option<ConnectedClientDto> = if unreachable {
            None
        } else {
            self.snapshot.clients.first().cloned()
        };
        let delta_secs = self.snapshot_at.elapsed().as_secs();

        let connect_addr = self.snapshot.connect_address();
        let token_display = if self.show_token {
            self.snapshot.access_token.clone()
        } else {
            mask_token(&self.snapshot.access_token)
        };
        let short_fp = short_fingerprint(&self.snapshot.cert_fp);

        let allow_input = self.snapshot.allow_input;
        let allow_clipboard = self.snapshot.allow_clipboard;
        let allow_files = self.snapshot.allow_files;
        let pause_screen = self.snapshot.pause_screen;

        let copied_addr = matches!(self.copied, Some((CopiedField::Address, _)));
        let copied_tok = matches!(self.copied, Some((CopiedField::Token, _)));
        let copied_fp = matches!(self.copied, Some((CopiedField::Fingerprint, _)));

        let display_summary = match self.snapshot.monitors.as_slice() {
            [] => "Default Display".to_string(),
            [m] => format!("{} · {}×{}", m.name, m.width, m.height),
            list => {
                let p = list.iter().find(|m| m.primary).unwrap_or(&list[0]);
                format!("{} displays · {}×{}", list.len(), p.width, p.height)
            }
        };

        let title_dot = if unreachable {
            rose_text()
        } else if pause_screen || on_secure_desktop {
            amber_text()
        } else {
            live_dot()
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
                            .child(div().size(px(7.)).rounded_full().bg(title_dot)),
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
                        let elapsed =
                            format_elapsed_secs(client.connected_secs.saturating_add(delta_secs));
                        let extra = if self.snapshot.clients.len() > 1 {
                            format!("  +{} more", self.snapshot.clients.len() - 1)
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
                                                    .child(format!(
                                                        "{}{}",
                                                        client.client_name, extra
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .truncate()
                                                    .font_family(MONO_FONT)
                                                    .text_size(px(11.5))
                                                    .text_color(text_secondary())
                                                    .child(
                                                        peer_ip_display(&client.peer).to_string(),
                                                    ),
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
                                            .bg(if on_secure_desktop {
                                                amber_bg()
                                            } else {
                                                rgba(0x16a34a2e).into()
                                            })
                                            .border_1()
                                            .border_color(if on_secure_desktop {
                                                amber_border()
                                            } else {
                                                live_border()
                                            })
                                            .flex()
                                            .items_center()
                                            .gap(px(5.))
                                            .child(div().size(px(6.)).rounded_full().bg(
                                                if on_secure_desktop {
                                                    amber_text()
                                                } else {
                                                    live_dot()
                                                },
                                            ))
                                            .child(
                                                div()
                                                    .text_size(px(10.5))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(if on_secure_desktop {
                                                        amber_text()
                                                    } else {
                                                        live_text()
                                                    })
                                                    .child(if on_secure_desktop {
                                                        "Secure Desktop"
                                                    } else {
                                                        "Connected"
                                                    }),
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
                        let subtitle = if is_service {
                            format!("TLS 1.3 · SYSTEM Service · {} FPS", self.snapshot.fps)
                        } else {
                            format!("TLS 1.3 · DXGI · {} FPS", self.snapshot.fps)
                        };
                        let (badge_bg, badge_border, badge_dot, badge_txt, badge_label) =
                            if unreachable {
                                (
                                    amber_bg(),
                                    amber_border(),
                                    amber_text(),
                                    amber_text(),
                                    self.service_state.label(),
                                )
                            } else {
                                (live_bg(), live_border(), live_dot(), live_text(), "Ready")
                            };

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
                                                    .child(self.snapshot.host_name.clone()),
                                            )
                                            .child(
                                                div()
                                                    .truncate()
                                                    .font_family(MONO_FONT)
                                                    .text_size(px(11.))
                                                    .text_color(text_dim())
                                                    .child(subtitle),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .px(px(8.))
                                    .py(px(3.))
                                    .rounded_full()
                                    .bg(badge_bg)
                                    .border_1()
                                    .border_color(badge_border)
                                    .flex()
                                    .items_center()
                                    .gap(px(5.))
                                    .child(div().size(px(6.)).rounded_full().bg(badge_dot))
                                    .child(
                                        div()
                                            .text_size(px(11.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(badge_txt)
                                            .child(badge_label),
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
                                                    let a = this.snapshot.connect_address();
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
                                                            let t =
                                                                this.snapshot.access_token.clone();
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
                                                            this.rotate_token(cx);
                                                        }),
                                                    )),
                                            ),
                                    ),
                            ),
                    )
                    // ---- LIVE PERMISSIONS CARD (2x2 GRID) ----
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
                                            this.toggle_permission(PermissionKind::Input, cx);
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
                                            this.toggle_permission(PermissionKind::Clipboard, cx);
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
                                            this.toggle_permission(PermissionKind::Files, cx);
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
                                            this.toggle_permission(PermissionKind::PauseScreen, cx);
                                        }),
                                    )),
                            ),
                    )
                    // ---- SYSTEM DETAILS, SERVICE MODE & QUICK LINKS ----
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
                                            .child("Privilege"),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .font_family(MONO_FONT)
                                            .text_size(px(11.))
                                            .text_color(if is_service && !unreachable {
                                                live_text()
                                            } else {
                                                text_secondary()
                                            })
                                            .child(if is_service && !unreachable {
                                                "SYSTEM · UAC & Lock Screen"
                                            } else if unreachable {
                                                self.service_state.label()
                                            } else {
                                                "User session · No UAC"
                                            }),
                                    ),
                            )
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
                                                    let fp = this.snapshot.cert_fp.clone();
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
                                                s.bg(bg_card_hover())
                                                    .border_color(border_hairline())
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.open_transfers_folder(cx);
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
                                                s.bg(bg_card_hover())
                                                    .border_color(border_hairline())
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.open_host_log(cx);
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
                            )
                            // One-click SYSTEM Service installer (Local Mode) or Service recovery (Stopped)
                            .when(!is_service || unreachable, |card| {
                                let is_start = unreachable
                                    && matches!(
                                        self.service_state,
                                        ServiceState::Stopped | ServiceState::StopPending
                                    );
                                let label = if let Some(busy) = self.service_busy {
                                    busy
                                } else if is_start {
                                    "Start SYSTEM Service"
                                } else {
                                    "Install SYSTEM Service (UAC & Lock Screen)"
                                };
                                card.child(
                                    div()
                                        .id("install-or-start-svc-btn")
                                        .w_full()
                                        .h(px(30.))
                                        .px(px(10.))
                                        .rounded(px(7.))
                                        .bg(if self.service_busy.is_some() {
                                            amber_bg()
                                        } else {
                                            bg_field()
                                        })
                                        .border_1()
                                        .border_color(if self.service_busy.is_some() {
                                            amber_border()
                                        } else {
                                            live_border()
                                        })
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .gap(px(6.))
                                        .cursor_pointer()
                                        .hover(|s| s.bg(bg_card_hover()))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if is_start {
                                                this.trigger_start_service(cx);
                                            } else {
                                                this.trigger_install_service(cx);
                                            }
                                        }))
                                        .child(div().size(px(6.)).rounded_full().bg(
                                            if self.service_busy.is_some() {
                                                amber_text()
                                            } else {
                                                live_dot()
                                            },
                                        ))
                                        .child(
                                            div()
                                                .text_size(px(11.5))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(if self.service_busy.is_some() {
                                                    amber_text()
                                                } else {
                                                    text_primary()
                                                })
                                                .child(label),
                                        ),
                                )
                            }),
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
                                    this.disconnect_all(cx);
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
                                        .child(if self.snapshot.clients.len() > 1 {
                                            format!(
                                                "Disconnect All ({})",
                                                self.snapshot.clients.len()
                                            )
                                        } else {
                                            "Disconnect Client".to_string()
                                        }),
                                ),
                        )
                    })
                    // ---- FOOTER STRIP ----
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
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .when(
                                        is_service && self.service_state != ServiceState::NotInstalled,
                                        |row| {
                                            row.child(
                                                div()
                                                    .id("uninstall-svc-btn")
                                                    .px(px(8.))
                                                    .py(px(5.))
                                                    .rounded(px(6.))
                                                    .cursor_pointer()
                                                    .hover(|s| {
                                                        s.bg(rose_bg()).text_color(rose_text())
                                                    })
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.trigger_uninstall_service(cx);
                                                    }))
                                                    .text_size(px(11.5))
                                                    .text_color(text_dim())
                                                    .child("Uninstall Service"),
                                            )
                                        },
                                    )
                                    .child(
                                        div()
                                            .id("quit-host-btn")
                                            .px(px(8.))
                                            .py(px(5.))
                                            .rounded(px(6.))
                                            .cursor_pointer()
                                            .hover(|s| {
                                                if is_service {
                                                    s.bg(bg_white_06()).text_color(text_primary())
                                                } else {
                                                    s.bg(rose_bg()).text_color(rose_text())
                                                }
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.quit_or_close_card(cx);
                                            }))
                                            .text_size(px(11.5))
                                            .text_color(text_dim())
                                            .child(if is_service {
                                                "Close Card"
                                            } else {
                                                "Quit Host"
                                            }),
                                    ),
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

pub fn run_host_gui_local(shared: Arc<SharedHostState>, start_minimized: bool) {
    let initial = HostSnapshot::from_shared(&shared);
    run_host_gui_inner(HostBackend::Local(shared), initial, start_minimized);
}

pub fn run_host_gui_service(initial: HostSnapshot, start_minimized: bool) {
    run_host_gui_inner(
        HostBackend::RemoteIpc { unreachable: false },
        initial,
        start_minimized,
    );
}

fn run_host_gui_inner(backend: HostBackend, initial: HostSnapshot, start_minimized: bool) {
    let hwnd_slot = Arc::new(AtomicIsize::new(0));
    let (tray_tx, tray_rx) = mpsc::unbounded_channel::<TrayAction>();
    let is_service = backend.is_remote() || initial.running_as_service;
    let initial_tip = if is_service {
        format!(
            "VersyxDesk Host (SYSTEM) · Ready ({})",
            initial.connect_address()
        )
    } else {
        format!("VersyxDesk Host · Ready ({})", initial.connect_address())
    };
    let tray_handle = TrayHandle::spawn(tray_tx, hwnd_slot.clone(), initial_tip, is_service);
    let tray_for_cleanup = tray_handle.clone();

    let quitting = Arc::new(AtomicBool::new(false));
    let hidden_in_tray = Arc::new(AtomicBool::new(start_minimized));

    Application::new()
        .with_assets(gpui_component_assets::Assets)
        .run(move |cx: &mut App| {
            gpui_component::init(cx);
            register_versyx_fonts(cx);

            let bounds = Bounds::centered(None, size(px(CARD_WIDTH), px(CARD_HEIGHT)), cx);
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
                            backend, initial, tray_c, tray_rx, hwnd_c, quit_c, hidden_c, cx,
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

#[cfg(test)]
mod tests {
    use super::{
        IPC_SNAPSHOT_SOURCE_NOTE, classify_remote_log_open_error, format_install_service_args,
        format_service_log_snapshot, snapshot_direct_service_log_in_dir,
        write_service_log_snapshot_in_dir_with_note,
    };
    use crate::service::ServiceState;
    use std::path::Path;

    #[test]
    fn service_log_snapshot_formats_empty_and_truncated_states() {
        let empty = format_service_log_snapshot(r"C:\ProgramData\VersyxDesk-Host\host.log", "", false);
        assert!(empty.contains(r"C:\ProgramData\VersyxDesk-Host\host.log"));
        assert!(empty.contains("(Host log is currently empty)"));
        assert!(!empty.contains("earlier log entries omitted"));

        let trunc = format_service_log_snapshot(
            r"C:\ProgramData\VersyxDesk-Host\host.log",
            "2026-12-10T07:28:12Z INFO listening\n",
            true,
        );
        assert!(trunc.contains("earlier log entries omitted"));
        assert!(trunc.contains("INFO listening"));
    }

    #[test]
    fn write_service_log_snapshot_writes_atomically_without_leaving_temp_files() {
        let tmp_dir = std::env::temp_dir().join(format!(
            "versyxdesk-ui-log-snap-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp_dir);

        let first = write_service_log_snapshot_in_dir_with_note(
            &tmp_dir,
            r"C:\ProgramData\VersyxDesk-Host\host.log",
            IPC_SNAPSHOT_SOURCE_NOTE,
            "first-entry\n",
            false,
        )
        .expect("write first snapshot");
        assert!(first.is_absolute());
        assert_eq!(first.file_name().and_then(|n| n.to_str()), Some("service-host.log"));
        assert!(
            std::fs::read_to_string(&first)
                .expect("read first")
                .contains("first-entry")
        );

        let second = write_service_log_snapshot_in_dir_with_note(
            &tmp_dir,
            r"C:\ProgramData\VersyxDesk-Host\host.log",
            IPC_SNAPSHOT_SOURCE_NOTE,
            "second-entry\n",
            true,
        )
        .expect("overwrite snapshot atomically");
        let text = std::fs::read_to_string(&second).expect("read second");
        assert!(text.contains("second-entry"));
        assert!(!text.contains("first-entry"));
        assert!(text.contains("earlier log entries omitted"));

        // Confirm no leftover `.tmp.*` files remain after atomic rename.
        let entries: Vec<String> = std::fs::read_dir(&tmp_dir)
            .expect("read dir")
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries, vec!["service-host.log".to_string()]);

        // Direct-open elevated fallback also writes an atomic user-readable snapshot cleanly.
        let fake_service_log = tmp_dir.join("host.log");
        std::fs::write(&fake_service_log, "direct-fallback-entry\n").expect("write source log");
        let snap_dir = tmp_dir.join("snap-out");
        let direct_snap =
            snapshot_direct_service_log_in_dir(&fake_service_log, &snap_dir).expect("direct snap");
        let direct_text = std::fs::read_to_string(&direct_snap).expect("read direct snap");
        assert!(direct_text.contains("direct-fallback-entry"));
        assert!(direct_text.contains("Read from SYSTEM host log"));

        let snap_entries: Vec<String> = std::fs::read_dir(&snap_dir)
            .expect("read snap dir")
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(snap_entries, vec!["service-host.log".to_string()]);

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn classify_remote_log_open_error_uses_live_service_state() {
        let denied = std::io::Error::new(std::io::ErrorKind::PermissionDenied, "access denied");
        let not_found = std::io::Error::new(std::io::ErrorKind::NotFound, "missing");

        assert!(
            classify_remote_log_open_error(ServiceState::Stopped, &denied)
                .contains("Host service stopped")
        );
        assert!(
            classify_remote_log_open_error(ServiceState::NotInstalled, &denied)
                .contains("Host service stopped")
        );
        assert!(
            classify_remote_log_open_error(ServiceState::StartPending, &denied)
                .contains("starting")
        );
        assert!(
            classify_remote_log_open_error(ServiceState::Running, &denied)
                .contains("reinstall service or run as Admin")
        );
        assert!(
            classify_remote_log_open_error(ServiceState::Running, &not_found)
                .contains("Could not open host log")
        );
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn format_install_service_args_normalizes_and_quotes_migrate_dir() {
        assert_eq!(format_install_service_args(None), "--install-service");
        assert_eq!(
            format_install_service_args(Some(Path::new(""))),
            "--install-service"
        );
        assert_eq!(
            format_install_service_args(Some(Path::new("C:/Temp/VersyxDesk Host/"))),
            r#"--install-service --migrate-from "C:\Temp\VersyxDesk Host""#
        );
        assert_eq!(
            format_install_service_args(Some(Path::new(r"\\?\C:\Temp\host\"))),
            r#"--install-service --migrate-from "C:\Temp\host""#
        );
        assert_eq!(
            format_install_service_args(Some(Path::new(r"C:\"))),
            r#"--install-service --migrate-from "C:\\""#
        );

        let rel = format_install_service_args(Some(Path::new("local/sub/../host-data")));
        let quoted = rel
            .strip_prefix("--install-service --migrate-from ")
            .expect("must include --migrate-from");
        assert!(quoted.starts_with('"') && quoted.ends_with('"'));
        assert!(!quoted.contains('/'));
        assert!(quoted.ends_with(r#"\local\host-data""#));
    }
}
