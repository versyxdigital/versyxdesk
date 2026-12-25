use crate::desktop_switch::{InputDesktopTracker, is_input_desktop_secure, is_running_as_system};
use std::collections::VecDeque;
use std::path::Path;
use std::sync::{Arc, mpsc as std_mpsc};
use std::time::{Duration, Instant};
use tokio::sync::oneshot;
use versyxdesk_core::desktop::coop::sanitize_single_line_text;
use versyxdesk_core::desktop::native_proto::{
    MAX_REMOTE_WINDOWS, WindowControlAction, WindowControlRequestPayload,
    WindowControlResponsePayload,
};
use versyxdesk_core::desktop::ui_tree::{
    MAX_NATIVE_UI_RESPONSE_BYTES, MAX_UI_META_CHARS, MAX_UI_NAME_CHARS, MAX_UI_VALUE_CHARS,
    UiElementNode, UiInspectScope, UiRect, UiTreeRequestPayload, UiTreeResponsePayload,
    is_point_promotable_role, is_sensitive_password_hint, sanitize_ui_text,
};
use versyxdesk_core::types::{MonitorInfo, RemoteWindowInfo, ScreenRegion};

/// Bounded internal traversal deadline so a hung or unresponsive Win32 application can never
/// stall the dedicated `versyxdesk-host-uia` COM worker thread.
const UIA_TRAVERSAL_BUDGET: Duration = Duration::from_millis(1_500);
/// Hard cap on total COM elements visited or queued per request even if many are skipped.
const MAX_VISITED_COM_ELEMENTS: usize = 1_500;
/// Bounded command queue depth for the dedicated UIA + Window Control OS thread.
const UIA_QUEUE_CAPACITY: usize = 8;

struct UiQueryJob {
    req: UiTreeRequestPayload,
    monitor: MonitorInfo,
    reply: oneshot::Sender<UiTreeResponsePayload>,
}

type WindowPreExecCheck = Arc<dyn Fn() -> Option<&'static str> + Send + Sync>;

struct WindowControlJob {
    req: WindowControlRequestPayload,
    monitor: MonitorInfo,
    pre_exec_check: Option<WindowPreExecCheck>,
    reply: oneshot::Sender<WindowControlResponsePayload>,
}

enum UiaWorkerJob {
    Inspect(UiQueryJob),
    WindowControl(WindowControlJob),
}

/// Cloneable handle to the single dedicated `"versyxdesk-host-uia"` OS thread.
///
/// Design invariants:
/// - **Zero idle CPU / 0 wakeups/sec:** blocks on `std::sync::mpsc::Receiver::recv()` until an
///   authenticated client explicitly sends `0x29 UiTreeRequest` or `0x35 WindowControlRequest`.
/// - **Dedicated COM MTA thread:** initializes `COINIT_MULTITHREADED` once on this OS thread so
///   `IUIAutomation` never deadlocks with GPUI's STA thread and `SetThreadDesktop` is NEVER
///   called on Tokio's reusable `spawn_blocking` pool.
/// - **Secure Desktop (`Winlogon`) hygiene:** in `SYSTEM` service mode, follows `Default <-> Winlogon`
///   via `InputDesktopTracker` so UAC/Lock Screen buttons & dialog titles are inspectable while
///   unconditionally suppressing `value` on ALL `edit`/`document`/`custom`/`combobox` controls on
///   `Winlogon` (and on ALL password/PIN controls on every desktop). Top-level Window Control
///   (`0x35` List/Focus) fails closed with zero disclosure on `Winlogon`.
#[derive(Clone)]
pub struct UiAutomationHandle {
    tx: std_mpsc::SyncSender<UiaWorkerJob>,
}

impl UiAutomationHandle {
    pub fn spawn() -> Self {
        let (tx, rx) = std_mpsc::sync_channel::<UiaWorkerJob>(UIA_QUEUE_CAPACITY);
        let spawn_res = std::thread::Builder::new()
            .name("versyxdesk-host-uia".into())
            .spawn(move || run_uia_worker_thread(rx));
        if let Err(err) = spawn_res {
            tracing::error!("Failed spawning versyxdesk-host-uia worker thread: {err}");
        }
        Self { tx }
    }

    pub async fn inspect(
        &self,
        req: UiTreeRequestPayload,
        monitor: MonitorInfo,
        timeout: Duration,
    ) -> UiTreeResponsePayload {
        let req = req.sanitized();
        let req_id = req.request_id;
        let monitor_index = monitor.index;
        let (reply_tx, reply_rx) = oneshot::channel();
        let job = UiaWorkerJob::Inspect(UiQueryJob {
            req,
            monitor,
            reply: reply_tx,
        });
        match self.tx.try_send(job) {
            Ok(()) => {}
            Err(std_mpsc::TrySendError::Full(_)) => {
                return error_response(
                    req_id,
                    monitor_index,
                    None,
                    "Host UI inspection queue is busy; try again shortly.",
                );
            }
            Err(std_mpsc::TrySendError::Disconnected(_)) => {
                return error_response(
                    req_id,
                    monitor_index,
                    None,
                    "Host UI Automation worker is unavailable.",
                );
            }
        }

        match tokio::time::timeout(timeout, reply_rx).await {
            Ok(Ok(resp)) => resp,
            Ok(Err(_)) => error_response(
                req_id,
                monitor_index,
                None,
                "Host UI Automation worker closed before returning a result.",
            ),
            Err(_) => error_response(
                req_id,
                monitor_index,
                None,
                format!(
                    "Host UI Automation query timed out after {} ms.",
                    timeout.as_millis()
                ),
            ),
        }
    }

    pub async fn window_control(
        &self,
        req: WindowControlRequestPayload,
        monitor: MonitorInfo,
        pre_exec_check: Option<WindowPreExecCheck>,
        timeout: Duration,
    ) -> WindowControlResponsePayload {
        let req_id = req.request_id;
        let validated = match req.validated() {
            Ok(v) => v,
            Err(err) => return window_error_response(req_id, err),
        };
        let (reply_tx, reply_rx) = oneshot::channel();
        let job = UiaWorkerJob::WindowControl(WindowControlJob {
            req: validated,
            monitor,
            pre_exec_check,
            reply: reply_tx,
        });
        match self.tx.try_send(job) {
            Ok(()) => {}
            Err(std_mpsc::TrySendError::Full(_)) => {
                return window_error_response(
                    req_id,
                    "Host window control queue is busy; try again shortly.",
                );
            }
            Err(std_mpsc::TrySendError::Disconnected(_)) => {
                return window_error_response(req_id, "Host window control worker is unavailable.");
            }
        }
        match tokio::time::timeout(timeout, reply_rx).await {
            Ok(Ok(resp)) => resp,
            Ok(Err(_)) => window_error_response(
                req_id,
                "Host window control worker closed before returning a result.",
            ),
            Err(_) => window_error_response(
                req_id,
                format!(
                    "Host window control request timed out after {} ms.",
                    timeout.as_millis()
                ),
            ),
        }
    }
}

fn window_error_response(request_id: u64, message: impl Into<String>) -> WindowControlResponsePayload {
    WindowControlResponsePayload {
        request_id,
        ok: false,
        windows: Vec::new(),
        focused_hwnd: None,
        error: Some(message.into()),
    }
    .sanitized()
}

pub(crate) fn is_blocked_window_process(process_name: Option<&str>) -> bool {
    let Some(name) = process_name else {
        return false;
    };
    matches!(
        name.trim().to_ascii_lowercase().as_str(),
        "winlogon.exe"
            | "logonui.exe"
            | "consent.exe"
            | "csrss.exe"
            | "credentialuibroker.exe"
            | "lockapp.exe"
    )
}

pub(crate) fn is_ignored_shell_window_title(title: &str) -> bool {
    matches!(
        title.trim(),
        "" | "Program Manager"
            | "Windows Input Experience"
            | "Default IME"
            | "MSCTFIME UI"
    )
}

fn error_response(
    request_id: u64,
    monitor_index: u32,
    desktop_name: Option<String>,
    message: impl Into<String>,
) -> UiTreeResponsePayload {
    UiTreeResponsePayload {
        request_id,
        ok: false,
        error: Some(message.into()),
        desktop_name,
        monitor_index,
        window_title: None,
        process_name: None,
        process_id: None,
        focused_node_id: None,
        truncated: false,
        elapsed_ms: 0,
        nodes: Vec::new(),
    }
    .sanitized()
}

/// Ensures `UiTreeResponsePayload` always serializes within `MAX_NATIVE_UI_RESPONSE_BYTES`
/// (512 KiB) so large ASCII or multi-byte CJK/emoji UI trees can NEVER cause `writer_task` to
/// fail encoding and drop an active remote desktop session.
pub(crate) fn fit_response_to_wire_limit(mut resp: UiTreeResponsePayload) -> UiTreeResponsePayload {
    let fits = |r: &UiTreeResponsePayload| {
        serde_json::to_vec(r)
            .map(|v| v.len() <= MAX_NATIVE_UI_RESPONSE_BYTES)
            .unwrap_or(false)
    };
    if fits(&resp) {
        return resp;
    }

    // Binary search for the largest prefix of `resp.nodes` that fits within the 512 KiB wire cap.
    let all_nodes = std::mem::take(&mut resp.nodes);
    resp.truncated = true;
    let mut lo = 0usize;
    let mut hi = all_nodes.len();
    while lo < hi {
        let mid = lo + (hi - lo).div_ceil(2);
        resp.nodes = all_nodes[..mid].to_vec();
        if fits(&resp) {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    resp.nodes = all_nodes.into_iter().take(lo).collect();
    if let Some(ref fid) = resp.focused_node_id
        && !resp.nodes.iter().any(|n| n.id == *fid)
    {
        resp.focused_node_id = None;
    }
    resp
}

/// Converts a virtual-screen `(left, top, right, bottom)` rectangle into active-monitor-relative
/// pixel coordinates `(x, y, width, height, cx, cy)` matching Versyx Native input/frame space.
pub(crate) fn normalize_rect_to_monitor(
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    monitor: &MonitorInfo,
) -> UiRect {
    let rel_left = left.saturating_sub(monitor.x);
    let rel_top = top.saturating_sub(monitor.y);
    let w = right.saturating_sub(left).max(0) as u32;
    let h = bottom.saturating_sub(top).max(0) as u32;
    UiRect::from_xywh(rel_left, rel_top, w, h)
}

/// Refines a monitor-relative [`UiRect`]'s click center `(cx, cy)` using an optional virtual-screen
/// clickable point returned by `IUIAutomationElement::GetClickablePoint`. Accepts the point only
/// when it lies strictly inside both the control's bounding rectangle and active monitor bounds.
pub(crate) fn refine_rect_clickable_point(
    mut rect: UiRect,
    clickable_screen: Option<(i32, i32)>,
    monitor: &MonitorInfo,
) -> UiRect {
    if rect.is_empty() {
        return rect;
    }
    let Some((sx, sy)) = clickable_screen else {
        return rect;
    };
    let rx = sx.saturating_sub(monitor.x);
    let ry = sy.saturating_sub(monitor.y);
    let in_mon = rx >= 0
        && ry >= 0
        && (rx as u32) < monitor.width
        && (ry as u32) < monitor.height;
    let x_end = i64::from(rect.x).saturating_add(i64::from(rect.width));
    let y_end = i64::from(rect.y).saturating_add(i64::from(rect.height));
    let in_rect = i64::from(rx) >= i64::from(rect.x)
        && i64::from(rx) < x_end
        && i64::from(ry) >= i64::from(rect.y)
        && i64::from(ry) < y_end;
    if in_mon && in_rect {
        rect.cx = rx;
        rect.cy = ry;
    }
    rect
}

/// Extracts ONLY the sanitized executable filename (e.g. `"notepad.exe"`) from a full Win32 image
/// path so directory structures / usernames are never leaked to remote clients.
pub(crate) fn extract_process_basename(full_path: &str) -> Option<String> {
    let trimmed = full_path.trim().trim_end_matches(['\\', '/']);
    if trimmed.is_empty() {
        return None;
    }
    let base = trimmed
        .rsplit(['\\', '/'])
        .next()
        .filter(|s| !s.is_empty())
        .or_else(|| Path::new(trimmed).file_name().and_then(|s| s.to_str()))?;
    let clean = sanitize_ui_text(base, MAX_UI_META_CHARS);
    (!clean.is_empty()).then_some(clean)
}

/// Returns `(is_password, suppress_value)` deciding whether `IUIAutomationValuePattern::CurrentValue()`
/// MUST NOT even be queried.
///
/// Enforces three strict fail-closed privacy guarantees:
/// 1. Any password/PIN control (`uia_is_password == Some(true)` or `is_sensitive_password_hint(...)`
///    against the **untruncated** raw name/ids) NEVER reads or transmits its value on ANY desktop.
/// 2. If `CurrentIsPassword()` returned a COM error (`None`), we fail **closed** and suppress
///    `ValuePattern` reading so an errored password check can never leak secret text.
/// 3. On a Secure Desktop (`Winlogon` / `Screen-saver`), ALL text-entry/value controls
///    (`edit`, `document`, `custom`, `password`, `combobox`) suppress their value as defense-in-depth,
///    while non-password UAC/Lock Screen buttons and labels remain inspectable in `SYSTEM` mode.
pub(crate) fn should_suppress_ui_value(
    role: &str,
    raw_name: &str,
    raw_automation_id: Option<&str>,
    raw_class_name: Option<&str>,
    uia_is_password: Option<bool>,
    on_secure_desktop: bool,
) -> (bool, bool) {
    let is_password = uia_is_password == Some(true)
        || is_sensitive_password_hint(role, raw_name, raw_automation_id, raw_class_name);
    let suppress_value = is_password
        || uia_is_password.is_none()
        || (on_secure_desktop
            && matches!(
                role,
                "edit" | "document" | "custom" | "password" | "combobox"
            ));
    (is_password, suppress_value)
}

/// Maps Win32 `UIA_*ControlTypeId` constants (`50000..=50040`) to compact lowercase semantic roles.
pub(crate) fn control_type_id_to_role(control_type_id: i32) -> &'static str {
    match control_type_id {
        50000 => "button",
        50001 => "calendar",
        50002 => "checkbox",
        50003 => "combobox",
        50004 => "edit",
        50005 => "hyperlink",
        50006 => "image",
        50007 => "listitem",
        50008 => "list",
        50009 => "menu",
        50010 => "menubar",
        50011 => "menuitem",
        50012 => "progressbar",
        50013 => "radio",
        50014 => "scrollbar",
        50015 => "slider",
        50016 => "spinner",
        50017 => "statusbar",
        50018 => "tab",
        50019 => "tabitem",
        50020 => "text",
        50021 => "toolbar",
        50022 => "tooltip",
        50023 => "tree",
        50024 => "treeitem",
        50025 => "custom",
        50026 => "group",
        50027 => "thumb",
        50028 => "datagrid",
        50029 => "dataitem",
        50030 => "document",
        50031 => "splitbutton",
        50032 => "window",
        50033 => "pane",
        50034 => "header",
        50035 => "headeritem",
        50036 => "table",
        50037 => "titlebar",
        50038 => "separator",
        50039 => "semanticzoom",
        50040 => "appbar",
        _ => "unknown",
    }
}

#[cfg(target_os = "windows")]
fn run_uia_worker_thread(rx: std_mpsc::Receiver<UiaWorkerJob>) {
    use windows::Win32::Foundation::{RPC_E_CHANGED_MODE, S_FALSE, S_OK};
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
        CoUninitialize,
    };
    use windows::Win32::UI::Accessibility::{CUIAutomation, IUIAutomation};

    struct ComGuard(bool);
    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }
    // Lazy COM MTA initialization: only initialize COM when the first UI inspection query arrives
    // so idle hosts and non-UIA test fixtures never churn global COM MTA refcounts.
    // Declared BEFORE `cached_uia` so Rust drops COM proxies before calling `CoUninitialize`.
    let mut com_guard: Option<ComGuard> = None;
    let mut com_init_err: Option<String> = None;
    let mut tracker = InputDesktopTracker::new();
    let mut cached_uia: Option<IUIAutomation> = None;

    while let Ok(worker_job) = rx.recv() {
        match worker_job {
            UiaWorkerJob::WindowControl(job) => {
                if job.reply.is_closed() {
                    continue;
                }
                let req_id = job.req.request_id;
                let sync_res = match tracker.sync_to_input_desktop() {
                    Ok(changed) => {
                        if changed {
                            cached_uia = None;
                        }
                        Ok(())
                    }
                    Err(_) => {
                        cached_uia = None;
                        tracker.sync_to_input_desktop().map(|_| ())
                    }
                };
                let on_secure = sync_res.is_err()
                    || tracker.is_secure_desktop()
                    || !tracker.current_desktop_name().eq_ignore_ascii_case("Default")
                    || is_input_desktop_secure();
                if on_secure {
                    let _ = job.reply.send(window_error_response(
                        req_id,
                        "Window listing and focus are blocked on the Windows Secure Desktop (UAC / Lock Screen).",
                    ));
                    continue;
                }
                // Re-check live host/token policy immediately before executing (eliminates TOCTOU
                // while a Focus job waited behind a UiTreeRequest in the worker queue).
                if let Some(ref check) = job.pre_exec_check
                    && let Some(blocked_reason) = check()
                {
                    let _ = job.reply.send(window_error_response(req_id, blocked_reason));
                    continue;
                }
                let resp = execute_window_control(&job.req, &job.monitor);
                if !job.reply.is_closed() {
                    let _ = job.reply.send(resp.sanitized());
                }
                continue;
            }
            UiaWorkerJob::Inspect(job) => {
        if job.reply.is_closed() {
            continue;
        }
        if com_guard.is_none() && com_init_err.is_none() {
            let com_hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            let need_uninit = com_hr == S_OK || com_hr == S_FALSE;
            if need_uninit || com_hr == RPC_E_CHANGED_MODE {
                com_guard = Some(ComGuard(need_uninit));
            } else {
                tracing::error!("CoInitializeEx failed on versyxdesk-host-uia thread: {com_hr:?}");
                com_init_err = Some(format!(
                    "Failed initializing COM for Windows UI Automation: {com_hr:?}"
                ));
            }
        }
        if let Some(ref err_msg) = com_init_err {
            let _ = job.reply.send(error_response(
                job.req.request_id,
                job.monitor.index,
                None,
                err_msg.clone(),
            ));
            continue;
        }
        let started = Instant::now();
        let req_id = job.req.request_id;
        let mon_idx = job.monitor.index;

        // If the input desktop transitioned or failed to sync while holding a COM proxy,
        // drop `cached_uia` BEFORE retrying `SetThreadDesktop` so Win32 never sees stale hooks/windows.
        let sync_res = match tracker.sync_to_input_desktop() {
            Ok(changed) => {
                if changed {
                    cached_uia = None;
                }
                Ok(())
            }
            Err(first_err) => {
                cached_uia = None;
                match tracker.sync_to_input_desktop() {
                    Ok(_) => Ok(()),
                    Err(retry_err) => {
                        tracing::warn!(
                            "UIA desktop sync failed (initial: {first_err}; retry: {retry_err})"
                        );
                        Err(retry_err)
                    }
                }
            }
        };

        if let Err(err) = sync_res {
            let secure_now = is_input_desktop_secure();
            if secure_now {
                let msg = if is_running_as_system() {
                    format!(
                        "Unable to attach to the Secure Desktop (Winlogon) for UI inspection: {err}"
                    )
                } else {
                    "Windows is on the Secure Desktop (UAC / Lock Screen). Install VersyxDesk-Host as a SYSTEM Service to inspect non-password UAC and Lock Screen controls.".to_string()
                };
                let _ = job.reply.send(error_response(
                    req_id,
                    mon_idx,
                    Some("Winlogon".into()),
                    msg,
                ));
                continue;
            }
            // If we are currently stuck on a non-Default desktop (e.g., failed switching back
            // Winlogon -> Default), fail closed instead of querying the wrong stale desktop.
            if tracker.is_secure_desktop()
                || !tracker.current_desktop_name().eq_ignore_ascii_case("Default")
            {
                let _ = job.reply.send(error_response(
                    req_id,
                    mon_idx,
                    Some(tracker.current_desktop_name().to_string()),
                    format!("Failed switching UIA thread back to active desktop: {err}"),
                ));
                continue;
            }
        }

        let desktop_name = tracker.current_desktop_name().to_string();
        let on_secure_desktop = tracker.is_secure_desktop()
            || !desktop_name.eq_ignore_ascii_case("Default")
            || is_input_desktop_secure();

        let uia = match cached_uia.as_ref() {
            Some(existing) => existing,
            None => match unsafe {
                CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
            } {
                Ok(instance) => cached_uia.insert(instance),
                Err(err) => {
                    let _ = job.reply.send(error_response(
                        req_id,
                        mon_idx,
                        Some(desktop_name),
                        format!("Failed creating Windows IUIAutomation instance: {err}"),
                    ));
                    continue;
                }
            },
        };

        let mut resp = execute_uia_query(
            uia,
            &job.req,
            &job.monitor,
            &desktop_name,
            on_secure_desktop,
            started,
            || job.reply.is_closed(),
        );
        if job.reply.is_closed() {
            continue;
        }
        resp.elapsed_ms = started.elapsed().as_millis() as u64;
        let _ = job.reply.send(fit_response_to_wire_limit(resp.sanitized()));
            }
        }
    }
}

#[cfg(target_os = "windows")]
type DwmGetWindowAttributeFn = unsafe extern "system" fn(
    hwnd: windows::Win32::Foundation::HWND,
    dwattribute: u32,
    pvattribute: *mut std::ffi::c_void,
    cbattribute: u32,
) -> windows::core::HRESULT;

#[cfg(target_os = "windows")]
fn load_dwm_get_window_attribute() -> Option<DwmGetWindowAttributeFn> {
    use std::sync::OnceLock;
    use windows::Win32::System::LibraryLoader::{
        GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
    };
    use windows::core::{PCSTR, w};

    static FN_PTR: OnceLock<Option<DwmGetWindowAttributeFn>> = OnceLock::new();
    *FN_PTR.get_or_init(|| unsafe {
        // Strictly restrict search to System32 to prevent DLL search-order hijacking (especially
        // critical when VersyxDesk-Host runs as NT AUTHORITY\SYSTEM).
        let module = LoadLibraryExW(w!("dwmapi.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
        let proc = GetProcAddress(module, PCSTR(c"DwmGetWindowAttribute".as_ptr().cast()))?;
        Some(std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            DwmGetWindowAttributeFn,
        >(proc))
    })
}

#[cfg(target_os = "windows")]
fn is_window_cloaked(hwnd: windows::Win32::Foundation::HWND) -> bool {
    const DWMWA_CLOAKED: u32 = 14;
    let Some(dwm_fn) = load_dwm_get_window_attribute() else {
        return false;
    };
    let mut cloaked: u32 = 0;
    let hr = unsafe {
        dwm_fn(
            hwnd,
            DWMWA_CLOAKED,
            (&mut cloaked as *mut u32).cast(),
            std::mem::size_of::<u32>() as u32,
        )
    };
    hr.is_ok() && cloaked != 0
}

#[cfg(target_os = "windows")]
fn get_window_bounds_rect(
    hwnd: windows::Win32::Foundation::HWND,
    minimized: bool,
) -> Option<windows::Win32::Foundation::RECT> {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowPlacement, GetWindowRect, WINDOWPLACEMENT,
    };
    const DWMWA_EXTENDED_FRAME_BOUNDS: u32 = 9;

    if minimized {
        let mut wp = WINDOWPLACEMENT {
            length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        if unsafe { GetWindowPlacement(hwnd, &mut wp) }.is_ok() {
            return Some(wp.rcNormalPosition);
        }
    }
    if let Some(dwm_fn) = load_dwm_get_window_attribute() {
        let mut rect = RECT::default();
        let hr = unsafe {
            dwm_fn(
                hwnd,
                DWMWA_EXTENDED_FRAME_BOUNDS,
                (&mut rect as *mut RECT).cast(),
                std::mem::size_of::<RECT>() as u32,
            )
        };
        if hr.is_ok() && rect.right > rect.left && rect.bottom > rect.top {
            return Some(rect);
        }
    }
    let mut rect = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut rect) }.is_ok() {
        Some(rect)
    } else {
        None
    }
}

#[cfg(target_os = "windows")]
fn read_window_title_sanitized(hwnd: windows::Win32::Foundation::HWND) -> String {
    use windows::Win32::UI::WindowsAndMessaging::GetWindowTextW;
    let mut buf = [0u16; 256];
    let len = unsafe { GetWindowTextW(hwnd, &mut buf) };
    if len <= 0 {
        return String::new();
    }
    let raw = String::from_utf16_lossy(&buf[..(len as usize).min(buf.len())]);
    sanitize_single_line_text(&raw, 120)
}

#[cfg(target_os = "windows")]
fn rect_to_monitor_region(
    rect: windows::Win32::Foundation::RECT,
    monitor: &MonitorInfo,
    allow_non_overlapping: bool,
) -> Option<ScreenRegion> {
    let mon_right = monitor.x.saturating_add(monitor.width as i32);
    let mon_bottom = monitor.y.saturating_add(monitor.height as i32);
    let overlaps = rect.right > monitor.x
        && rect.left < mon_right
        && rect.bottom > monitor.y
        && rect.top < mon_bottom;
    if !overlaps && !allow_non_overlapping {
        return None;
    }
    let clamped_left = rect.left.max(monitor.x).min(mon_right.saturating_sub(1));
    let clamped_top = rect.top.max(monitor.y).min(mon_bottom.saturating_sub(1));
    let clamped_right = rect.right.min(mon_right).max(clamped_left.saturating_add(1));
    let clamped_bottom = rect
        .bottom
        .min(mon_bottom)
        .max(clamped_top.saturating_add(1));
    Some(ScreenRegion {
        x: clamped_left.saturating_sub(monitor.x).max(0) as u32,
        y: clamped_top.saturating_sub(monitor.y).max(0) as u32,
        width: clamped_right.saturating_sub(clamped_left).max(1) as u32,
        height: clamped_bottom.saturating_sub(clamped_top).max(1) as u32,
    })
}

#[cfg(target_os = "windows")]
fn describe_window(
    hwnd: windows::Win32::Foundation::HWND,
    fg_hwnd: windows::Win32::Foundation::HWND,
    monitor: &MonitorInfo,
    allow_non_overlapping: bool,
) -> Option<RemoteWindowInfo> {
    use windows::Win32::UI::WindowsAndMessaging::{GetWindowThreadProcessId, IsIconic};

    let title = read_window_title_sanitized(hwnd);
    if title.is_empty() || is_ignored_shell_window_title(&title) {
        return None;
    }
    let mut pid: u32 = 0;
    unsafe {
        let _ = GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    if pid == 0 || pid == std::process::id() {
        return None;
    }
    let process_name = query_process_basename(pid);
    if is_blocked_window_process(process_name.as_deref()) {
        return None;
    }
    let minimized = unsafe { IsIconic(hwnd).as_bool() };
    let rect = get_window_bounds_rect(hwnd, minimized)?;
    if !minimized
        && (rect.right.saturating_sub(rect.left) < 32 || rect.bottom.saturating_sub(rect.top) < 24)
    {
        return None;
    }
    // Do NOT force `allow_non_overlapping` solely because `minimized == true` — a minimized
    // window whose `rcNormalPosition` lies on another monitor should not collapse to a 1px sliver.
    let region = rect_to_monitor_region(rect, monitor, allow_non_overlapping)?;
    Some(RemoteWindowInfo {
        hwnd: hwnd.0 as usize as u64,
        title,
        process_name,
        rect: region,
        focused: !minimized && hwnd == fg_hwnd,
        minimized,
    })
}

#[cfg(target_os = "windows")]
fn is_eligible_app_window_style(hwnd: windows::Win32::Foundation::HWND) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        GW_OWNER, GWL_EXSTYLE, GetWindow, GetWindowLongW, IsWindowVisible, WS_EX_APPWINDOW,
        WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    };
    if !unsafe { IsWindowVisible(hwnd).as_bool() } {
        return false;
    }
    let ex_style = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32;
    if (ex_style & WS_EX_NOACTIVATE.0) != 0 {
        return false;
    }
    let has_app_window = (ex_style & WS_EX_APPWINDOW.0) != 0;
    if (ex_style & WS_EX_TOOLWINDOW.0) != 0 && !has_app_window {
        return false;
    }
    if !has_app_window
        && unsafe { GetWindow(hwnd, GW_OWNER) }
            .map(|o| !o.0.is_null())
            .unwrap_or(false)
    {
        return false;
    }
    if is_window_cloaked(hwnd) {
        return false;
    }
    true
}

#[cfg(target_os = "windows")]
fn execute_window_control(
    req: &WindowControlRequestPayload,
    monitor: &MonitorInfo,
) -> WindowControlResponsePayload {
    use windows::Win32::Foundation::{HWND, LPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GA_ROOT, GetAncestor, GetForegroundWindow, GetWindowThreadProcessId,
        HWND_TOP, IsIconic, IsWindow, SW_RESTORE, SW_SHOW, SWP_ASYNCWINDOWPOS, SWP_NOMOVE,
        SWP_NOSIZE, SetForegroundWindow, SetWindowPos, ShowWindowAsync,
    };
    use windows::core::BOOL;

    match req.action {
        WindowControlAction::List => {
            struct EnumCtx<'a> {
                fg_hwnd: HWND,
                monitor: &'a MonitorInfo,
                windows: Vec<RemoteWindowInfo>,
            }
            unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
                let ctx = unsafe { &mut *(lparam.0 as *mut EnumCtx<'_>) };
                if ctx.windows.len() >= MAX_REMOTE_WINDOWS {
                    return BOOL(0);
                }
                if !is_eligible_app_window_style(hwnd) {
                    return BOOL(1);
                }
                if let Some(info) = describe_window(hwnd, ctx.fg_hwnd, ctx.monitor, false) {
                    ctx.windows.push(info);
                }
                BOOL(1)
            }

            let fg_hwnd = unsafe { GetForegroundWindow() };
            let mut ctx = EnumCtx {
                fg_hwnd,
                monitor,
                windows: Vec::new(),
            };
            unsafe {
                let _ = EnumWindows(Some(enum_cb), LPARAM((&mut ctx as *mut EnumCtx<'_>) as isize));
            }
            let focused_hwnd = ctx
                .windows
                .iter()
                .find(|w| w.focused)
                .map(|w| w.hwnd);
            WindowControlResponsePayload {
                request_id: req.request_id,
                ok: true,
                windows: ctx.windows,
                focused_hwnd,
                error: None,
            }
        }
        WindowControlAction::Focus { hwnd } => {
            let Ok(hwnd_usize) = usize::try_from(hwnd) else {
                return window_error_response(req.request_id, "Invalid window handle range.");
            };
            if hwnd_usize == 0 {
                return window_error_response(req.request_id, "Invalid window handle (0).");
            }
            let target = HWND(hwnd_usize as *mut std::ffi::c_void);
            if !unsafe { IsWindow(Some(target)).as_bool() } {
                return window_error_response(
                    req.request_id,
                    format!("Target window (hwnd {hwnd}) no longer exists."),
                );
            }
            if unsafe { GetAncestor(target, GA_ROOT) } != target {
                return window_error_response(
                    req.request_id,
                    "Only top-level application windows may be focused.",
                );
            }
            if !is_eligible_app_window_style(target) {
                return window_error_response(
                    req.request_id,
                    "Target window is hidden, cloaked, or not an eligible top-level application window.",
                );
            }
            let title = read_window_title_sanitized(target);
            if title.is_empty() || is_ignored_shell_window_title(&title) {
                return window_error_response(
                    req.request_id,
                    "Target shell/untitled window cannot be focused.",
                );
            }
            let mut pid: u32 = 0;
            unsafe {
                let _ = GetWindowThreadProcessId(target, Some(&mut pid));
            }
            if pid == 0 || pid == std::process::id() {
                return window_error_response(
                    req.request_id,
                    "Focusing VersyxDesk-Host internal windows is blocked.",
                );
            }
            let proc_name = query_process_basename(pid);
            // Fail closed on inaccessible (e.g. PPL/elevated security) processes as well as
            // explicitly blocked Winlogon/LogonUI/consent processes.
            if proc_name.is_none() || is_blocked_window_process(proc_name.as_deref()) {
                return window_error_response(
                    req.request_id,
                    "Focusing protected or inaccessible Windows security processes is blocked.",
                );
            }
            if unsafe { IsIconic(target).as_bool() } {
                let _ = unsafe { ShowWindowAsync(target, SW_RESTORE) };
                // Bounded brief wait so asynchronous SW_RESTORE settles before SetForegroundWindow.
                let restore_deadline = Instant::now() + Duration::from_millis(160);
                while unsafe { IsIconic(target).as_bool() } && Instant::now() < restore_deadline {
                    std::thread::sleep(Duration::from_millis(15));
                }
            }
            // Use asynchronous Z-order promotion (`SWP_ASYNCWINDOWPOS`) instead of synchronous
            // `BringWindowToTop` so a hung/unresponsive target window can never freeze this thread.
            let _ = unsafe {
                SetWindowPos(
                    target,
                    Some(HWND_TOP),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_ASYNCWINDOWPOS,
                )
            };
            let mut fg_ok = unsafe { SetForegroundWindow(target).as_bool() };
            if !fg_ok && unsafe { GetForegroundWindow() } != target {
                let _ = unsafe { ShowWindowAsync(target, SW_SHOW) };
                fg_ok = unsafe { SetForegroundWindow(target).as_bool() };
            }
            let fg_now = unsafe { GetForegroundWindow() };
            let still_iconic = unsafe { IsIconic(target).as_bool() };
            if still_iconic || (fg_now != target && !fg_ok) {
                return window_error_response(
                    req.request_id,
                    "Windows refused to bring the target window to the foreground (foreground lock or elevated UIPI window).",
                );
            }
            let info = describe_window(target, target, monitor, true).unwrap_or(RemoteWindowInfo {
                hwnd,
                title,
                process_name: proc_name,
                rect: ScreenRegion {
                    x: 0,
                    y: 0,
                    width: monitor.width.max(1),
                    height: monitor.height.max(1),
                },
                focused: true,
                minimized: false,
            });
            WindowControlResponsePayload {
                request_id: req.request_id,
                ok: true,
                windows: vec![info],
                focused_hwnd: Some(hwnd),
                error: None,
            }
        }
    }
}

#[cfg(target_os = "windows")]
fn query_process_basename(pid: u32) -> Option<String> {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };
    use windows::core::PWSTR;

    if pid == 0 {
        return None;
    }
    struct HandleGuard(HANDLE);
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            if !self.0.is_invalid() {
                unsafe {
                    let _ = CloseHandle(self.0);
                }
            }
        }
    }
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let _guard = HandleGuard(handle);
    let mut buf = [0u16; 512];
    let mut len = buf.len() as u32;
    unsafe {
        QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
    }
    .ok()?;
    let full = String::from_utf16_lossy(&buf[..(len as usize).min(buf.len())]);
    extract_process_basename(&full)
}

#[cfg(target_os = "windows")]
fn find_top_level_window(
    uia: &windows::Win32::UI::Accessibility::IUIAutomation,
    walker: &windows::Win32::UI::Accessibility::IUIAutomationTreeWalker,
    start: &windows::Win32::UI::Accessibility::IUIAutomationElement,
) -> windows::Win32::UI::Accessibility::IUIAutomationElement {
    let desktop_root = unsafe { uia.GetRootElement() }.ok();
    let mut current = start.clone();
    // Deep Chromium/Edge/Electron/VS Code DOM controls can sit 25-45 UIA hops below the top window.
    for _ in 0..64 {
        let Ok(parent) = (unsafe { walker.GetParentElement(&current) }) else {
            break;
        };
        if let Some(ref root) = desktop_root
            && unsafe { uia.CompareElements(&parent, root) }
                .map(|b| b.as_bool())
                .unwrap_or(false)
        {
            return current;
        }
        current = parent;
    }
    current
}

#[cfg(target_os = "windows")]
fn is_container_role(role: &str) -> bool {
    matches!(
        role,
        "window"
            | "pane"
            | "group"
            | "toolbar"
            | "menu"
            | "menubar"
            | "tab"
            | "list"
            | "tree"
            | "table"
            | "datagrid"
            | "document"
            | "custom"
            | "statusbar"
            | "appbar"
            | "titlebar"
    )
}

#[cfg(target_os = "windows")]
#[allow(clippy::too_many_arguments)]
fn extract_node(
    uia: &windows::Win32::UI::Accessibility::IUIAutomation,
    elem: &windows::Win32::UI::Accessibility::IUIAutomationElement,
    focused_elem: Option<&windows::Win32::UI::Accessibility::IUIAutomationElement>,
    id: String,
    parent_id: Option<String>,
    depth: u8,
    monitor: &MonitorInfo,
    on_secure_desktop: bool,
    prechecked_offscreen: Option<bool>,
) -> UiElementNode {
    use windows::Win32::UI::Accessibility::{
        ExpandCollapseState_Expanded, ExpandCollapseState_PartiallyExpanded,
        IUIAutomationExpandCollapsePattern, IUIAutomationSelectionItemPattern,
        IUIAutomationTogglePattern, IUIAutomationValuePattern, ToggleState_On,
        UIA_ExpandCollapsePatternId, UIA_SelectionItemPatternId, UIA_TogglePatternId,
        UIA_ValuePatternId,
    };

    let ctrl_id = unsafe { elem.CurrentControlType() }.map(|c| c.0).unwrap_or(0);
    let role = control_type_id_to_role(ctrl_id).to_string();

    let raw_name = unsafe { elem.CurrentName() }
        .map(|s| s.to_string())
        .unwrap_or_default();
    let name = sanitize_ui_text(&raw_name, MAX_UI_NAME_CHARS);

    let raw_automation_id = unsafe { elem.CurrentAutomationId() }
        .ok()
        .map(|s| s.to_string());
    let automation_id = raw_automation_id
        .as_deref()
        .map(|s| sanitize_ui_text(s, MAX_UI_META_CHARS))
        .filter(|s| !s.is_empty());

    let raw_class_name = unsafe { elem.CurrentClassName() }
        .ok()
        .map(|s| s.to_string());
    let class_name = raw_class_name
        .as_deref()
        .map(|s| sanitize_ui_text(s, MAX_UI_META_CHARS))
        .filter(|s| !s.is_empty());

    let enabled = unsafe { elem.CurrentIsEnabled() }
        .map(|b| b.as_bool())
        .unwrap_or(true);
    let offscreen = prechecked_offscreen.unwrap_or_else(|| {
        unsafe { elem.CurrentIsOffscreen() }
            .map(|b| b.as_bool())
            .unwrap_or(false)
    });
    let uia_is_password = unsafe { elem.CurrentIsPassword() }.ok().map(|b| b.as_bool());

    let (is_password, suppress_value) = should_suppress_ui_value(
        &role,
        &raw_name,
        raw_automation_id.as_deref(),
        raw_class_name.as_deref(),
        uia_is_password,
        on_secure_desktop,
    );

    let focused = focused_elem
        .and_then(|fe| unsafe { uia.CompareElements(elem, fe) }.ok())
        .map(|b| b.as_bool())
        .unwrap_or(false);

    let base_rect = unsafe { elem.CurrentBoundingRectangle() }
        .map(|r| normalize_rect_to_monitor(r.left, r.top, r.right, r.bottom, monitor))
        .unwrap_or_default();
    let clickable_pt =
        if enabled && !offscreen && !base_rect.is_empty() && is_point_promotable_role(&role) {
            let mut pt = windows::Win32::Foundation::POINT::default();
            match unsafe { elem.GetClickablePoint(&mut pt) } {
                Ok(got) if got.as_bool() => Some((pt.x, pt.y)),
                _ => None,
            }
        } else {
            None
        };
    let rect = refine_rect_clickable_point(base_rect, clickable_pt, monitor);

    // Only query ValuePattern when NOT suppressed and only for value-bearing control roles.
    let value = if !suppress_value
        && matches!(
            role.as_str(),
            "edit" | "combobox" | "document" | "slider" | "progressbar" | "spinner" | "custom"
        ) {
        unsafe { elem.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) }
            .ok()
            .and_then(|pat| unsafe { pat.CurrentValue() }.ok())
            .map(|s| sanitize_ui_text(&s.to_string(), MAX_UI_VALUE_CHARS))
            .filter(|s| !s.is_empty())
    } else {
        None
    };

    let checked = if matches!(role.as_str(), "checkbox" | "button" | "menuitem") {
        unsafe { elem.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId) }
            .ok()
            .and_then(|pat| unsafe { pat.CurrentToggleState() }.ok())
            .map(|st| st == ToggleState_On)
    } else {
        None
    };

    let selected = if matches!(
        role.as_str(),
        "radio" | "listitem" | "tabitem" | "treeitem" | "dataitem"
    ) {
        unsafe {
            elem.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(
                UIA_SelectionItemPatternId,
            )
        }
        .ok()
        .and_then(|pat| unsafe { pat.CurrentIsSelected() }.ok())
        .map(|b| b.as_bool())
    } else {
        None
    };

    let expanded = if matches!(role.as_str(), "combobox" | "treeitem" | "menuitem" | "button") {
        unsafe {
            elem.GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(
                UIA_ExpandCollapsePatternId,
            )
        }
        .ok()
        .and_then(|pat| unsafe { pat.CurrentExpandCollapseState() }.ok())
        .map(|st| st == ExpandCollapseState_Expanded || st == ExpandCollapseState_PartiallyExpanded)
    } else {
        None
    };

    UiElementNode {
        id,
        parent_id,
        depth,
        role,
        name,
        automation_id,
        class_name,
        value,
        is_password,
        enabled,
        focused,
        offscreen,
        checked,
        expanded,
        selected,
        rect,
    }
}

#[cfg(target_os = "windows")]
fn execute_uia_query<F>(
    uia: &windows::Win32::UI::Accessibility::IUIAutomation,
    req: &UiTreeRequestPayload,
    monitor: &MonitorInfo,
    desktop_name: &str,
    on_secure_desktop: bool,
    started: Instant,
    is_cancelled: F,
) -> UiTreeResponsePayload
where
    F: Fn() -> bool,
{
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::Accessibility::IUIAutomationElement;
    use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

    let walker = match unsafe { uia.ControlViewWalker() } {
        Ok(w) => w,
        Err(err) => {
            return error_response(
                req.request_id,
                monitor.index,
                Some(desktop_name.to_string()),
                format!("Failed creating UIA ControlViewWalker: {err}"),
            );
        }
    };

    let focused_elem = unsafe { uia.GetFocusedElement() }.ok();

    let (root_elem, effective_max_depth): (IUIAutomationElement, u8) = match req.scope {
        UiInspectScope::Foreground => {
            let fg_hwnd = unsafe { GetForegroundWindow() };
            let from_hwnd = if !fg_hwnd.0.is_null() {
                unsafe { uia.ElementFromHandle(fg_hwnd) }.ok()
            } else {
                None
            };
            if let Some(el) = from_hwnd {
                (el, req.max_depth)
            } else if let Some(ref foc) = focused_elem {
                (find_top_level_window(uia, &walker, foc), req.max_depth)
            } else {
                match unsafe { uia.GetRootElement() } {
                    Ok(root) => (root, req.max_depth.min(2)),
                    Err(err) => {
                        return error_response(
                            req.request_id,
                            monitor.index,
                            Some(desktop_name.to_string()),
                            format!("No foreground window or desktop root available: {err}"),
                        );
                    }
                }
            }
        }
        UiInspectScope::Desktop => match unsafe { uia.GetRootElement() } {
            Ok(root) => (root, req.max_depth),
            Err(err) => {
                return error_response(
                    req.request_id,
                    monitor.index,
                    Some(desktop_name.to_string()),
                    format!("Failed retrieving UIA desktop root: {err}"),
                );
            }
        },
        UiInspectScope::Point => {
            let (Some(px), Some(py)) = (req.point_x, req.point_y) else {
                return error_response(
                    req.request_id,
                    monitor.index,
                    Some(desktop_name.to_string()),
                    "scope \"point\" requires pointX and pointY coordinates.",
                );
            };
            let screen_pt = POINT {
                x: monitor.x.saturating_add(px),
                y: monitor.y.saturating_add(py),
            };
            match unsafe { uia.ElementFromPoint(screen_pt) } {
                Ok(hit) => (hit, req.max_depth.min(2)),
                Err(err) => {
                    return error_response(
                        req.request_id,
                        monitor.index,
                        Some(desktop_name.to_string()),
                        format!("No UI element found at ({px}, {py}): {err}"),
                    );
                }
            }
        }
    };

    // Resolve top-level window metadata (title + process basename only)
    let meta_elem = match req.scope {
        UiInspectScope::Point => find_top_level_window(uia, &walker, &root_elem),
        _ => root_elem.clone(),
    };
    let window_title = unsafe { meta_elem.CurrentName() }
        .ok()
        .map(|s| sanitize_ui_text(&s.to_string(), MAX_UI_NAME_CHARS))
        .filter(|s| !s.is_empty());
    let process_id = unsafe { meta_elem.CurrentProcessId() }
        .ok()
        .and_then(|p| u32::try_from(p).ok())
        .filter(|&p| p > 0);
    let process_name = process_id.and_then(query_process_basename);

    // Start the bounded traversal deadline AFTER one-time COM activation & root resolution so a
    // cold `UIAutomationCore.dll` load on a busy machine cannot exhaust the budget before BFS starts.
    let deadline = Instant::now() + UIA_TRAVERSAL_BUDGET;

    let max_nodes = req.max_nodes as usize;
    let region_filter: Option<ScreenRegion> = req.region;
    let mut nodes: Vec<UiElementNode> = Vec::new();
    let mut focused_node_id: Option<String> = None;
    let mut truncated = false;
    let mut visited = 0usize;

    // Queue entries: `(element, parent_id, depth, is_target_root)`
    let mut queue: VecDeque<(IUIAutomationElement, Option<String>, u8, bool)> = VecDeque::new();
    // For Point hit-test, promote the nearest interactive ancestor (up to 3 hops) when the hit
    // lands on a decorative leaf (e.g. a TextBlock or Icon inside a WinUI/Electron Button), or
    // otherwise include the immediate parent context if budget permits.
    if req.scope == UiInspectScope::Point && max_nodes >= 2 {
        let desktop_root = unsafe { uia.GetRootElement() }.ok();
        let hit_role = unsafe { root_elem.CurrentControlType() }
            .map(|c| control_type_id_to_role(c.0))
            .unwrap_or("unknown");
        let mut chosen_parent: Option<IUIAutomationElement> = None;
        let mut immediate_parent: Option<IUIAutomationElement> = None;

        if !is_point_promotable_role(hit_role) {
            let mut cursor = root_elem.clone();
            for hop in 0..3 {
                let Ok(anc) = (unsafe { walker.GetParentElement(&cursor) }) else {
                    break;
                };
                let is_root = desktop_root
                    .as_ref()
                    .and_then(|dr| unsafe { uia.CompareElements(&anc, dr) }.ok())
                    .map(|b| b.as_bool())
                    .unwrap_or(false);
                if is_root {
                    break;
                }
                if hop == 0 {
                    immediate_parent = Some(anc.clone());
                }
                let anc_role = unsafe { anc.CurrentControlType() }
                    .map(|c| control_type_id_to_role(c.0))
                    .unwrap_or("unknown");
                if is_point_promotable_role(anc_role) {
                    chosen_parent = Some(anc);
                    break;
                }
                cursor = anc;
            }
        } else if let Ok(parent) = unsafe { walker.GetParentElement(&root_elem) } {
            let is_root = desktop_root
                .as_ref()
                .and_then(|dr| unsafe { uia.CompareElements(&parent, dr) }.ok())
                .map(|b| b.as_bool())
                .unwrap_or(false);
            if !is_root {
                immediate_parent = Some(parent);
            }
        }

        if let Some(parent) = chosen_parent.or(immediate_parent) {
            let parent_id = "n0".to_string();
            let pnode = extract_node(
                uia,
                &parent,
                focused_elem.as_ref(),
                parent_id.clone(),
                None,
                0,
                monitor,
                on_secure_desktop,
                None,
            );
            if pnode.focused && focused_node_id.is_none() {
                focused_node_id = Some(parent_id.clone());
            }
            nodes.push(pnode);
            queue.push_back((root_elem, Some(parent_id), 1, true));
        } else {
            queue.push_back((root_elem, None, 0, true));
        }
    } else {
        queue.push_back((root_elem, None, 0, true));
    }

    while let Some((elem, parent_id, depth, is_target_root)) = queue.pop_front() {
        if is_cancelled() {
            break;
        }
        if nodes.len() >= max_nodes {
            truncated = true;
            break;
        }
        if (visited > 0 && Instant::now() >= deadline) || visited >= MAX_VISITED_COM_ELEMENTS {
            truncated = true;
            break;
        }
        visited += 1;

        // Cheap pre-check before ~10-14 cross-process COM property calls on offscreen descendants
        // (never skip `depth == 0` or the explicit `Point` hit-tested target element!).
        let prechecked_offscreen = if depth > 0 && !req.include_offscreen && !is_target_root {
            let is_off = unsafe { elem.CurrentIsOffscreen() }
                .map(|b| b.as_bool())
                .unwrap_or(false);
            if is_off {
                continue;
            }
            Some(false)
        } else {
            None
        };

        let next_id = format!("n{}", nodes.len());
        let node = extract_node(
            uia,
            &elem,
            focused_elem.as_ref(),
            next_id.clone(),
            parent_id.clone(),
            depth,
            monitor,
            on_secure_desktop,
            prechecked_offscreen,
        );

        let in_region = region_filter
            .as_ref()
            .is_none_or(|reg| node.rect.intersects_region(reg));
        let keep_for_traversal = depth == 0 || is_target_root || is_container_role(&node.role);

        // Emit node if it matches any requested region (or is depth 0 / Point target), otherwise traverse only containers.
        let emitted_id = if in_region || depth == 0 || is_target_root {
            if node.focused && focused_node_id.is_none() {
                focused_node_id = Some(next_id.clone());
            }
            nodes.push(node);
            Some(next_id)
        } else {
            parent_id
        };

        if depth < effective_max_depth
            && (in_region || keep_for_traversal)
            && let Ok(mut child) = unsafe { walker.GetFirstChildElement(&elem) }
        {
            if nodes.len() >= max_nodes {
                truncated = true;
                break;
            }
            let mut child_budget = if req.scope == UiInspectScope::Point {
                16usize
            } else {
                256usize
            };
            loop {
                if is_cancelled() {
                    break;
                }
                if Instant::now() >= deadline
                    || visited.saturating_add(queue.len()) >= MAX_VISITED_COM_ELEMENTS
                {
                    truncated = true;
                    break;
                }
                queue.push_back((
                    child.clone(),
                    emitted_id.clone(),
                    depth.saturating_add(1),
                    false,
                ));
                child_budget = child_budget.saturating_sub(1);
                match unsafe { walker.GetNextSiblingElement(&child) } {
                    Ok(next) => {
                        if child_budget == 0 {
                            truncated = true;
                            break;
                        }
                        child = next;
                    }
                    Err(_) => break,
                }
            }
        }
    }

    UiTreeResponsePayload {
        request_id: req.request_id,
        ok: true,
        error: None,
        desktop_name: Some(desktop_name.to_string()),
        monitor_index: monitor.index,
        window_title,
        process_name,
        process_id,
        focused_node_id,
        truncated,
        elapsed_ms: started.elapsed().as_millis() as u64,
        nodes,
    }
}

#[cfg(not(target_os = "windows"))]
fn run_uia_worker_thread(rx: std_mpsc::Receiver<UiaWorkerJob>) {
    while let Ok(worker_job) = rx.recv() {
        match worker_job {
            UiaWorkerJob::Inspect(job) => {
                if job.reply.is_closed() {
                    continue;
                }
                let _ = job.reply.send(error_response(
                    job.req.request_id,
                    job.monitor.index,
                    None,
                    "Native Windows UI Automation is only supported on Windows hosts.",
                ));
            }
            UiaWorkerJob::WindowControl(job) => {
                if job.reply.is_closed() {
                    continue;
                }
                let _ = job.reply.send(window_error_response(
                    job.req.request_id,
                    "Native Windows Window Control is only supported on Windows hosts.",
                ));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_monitor(x: i32, y: i32) -> MonitorInfo {
        MonitorInfo {
            index: 1,
            name: "Display 2".into(),
            width: 1920,
            height: 1080,
            x,
            y,
            primary: false,
            hdr: false,
        }
    }

    #[test]
    fn control_type_mapping_covers_core_win32_controls() {
        assert_eq!(control_type_id_to_role(50000), "button");
        assert_eq!(control_type_id_to_role(50002), "checkbox");
        assert_eq!(control_type_id_to_role(50004), "edit");
        assert_eq!(control_type_id_to_role(50011), "menuitem");
        assert_eq!(control_type_id_to_role(50020), "text");
        assert_eq!(control_type_id_to_role(50030), "document");
        assert_eq!(control_type_id_to_role(50032), "window");
        assert_eq!(control_type_id_to_role(50033), "pane");
        assert_eq!(control_type_id_to_role(99999), "unknown");
    }

    #[test]
    fn monitor_relative_rect_normalization_handles_negative_left_monitors() {
        let left_mon = sample_monitor(-1920, -100);
        let rect = normalize_rect_to_monitor(-1820, 50, -1620, 90, &left_mon);
        assert_eq!(rect.x, 100);
        assert_eq!(rect.y, 150);
        assert_eq!(rect.width, 200);
        assert_eq!(rect.height, 40);
        assert_eq!(rect.cx, 200);
        assert_eq!(rect.cy, 170);

        let empty = normalize_rect_to_monitor(100, 100, 50, 80, &sample_monitor(0, 0));
        assert_eq!(empty.width, 0);
        assert_eq!(empty.height, 0);
    }

    #[test]
    fn clickable_point_refinement_accepts_in_bounds_and_rejects_outside() {
        let mon = sample_monitor(-1920, 0);
        let base = normalize_rect_to_monitor(-1820, 100, -1620, 160, &mon);
        assert_eq!((base.cx, base.cy), (200, 130));

        // Valid clickable point inside control & monitor bounds overrides geometric center.
        let refined = refine_rect_clickable_point(base, Some((-1790, 115)), &mon);
        assert_eq!((refined.cx, refined.cy), (130, 115));

        // Out-of-rect clickable point is ignored (keeps geometric center).
        let outside_rect = refine_rect_clickable_point(base, Some((-1500, 115)), &mon);
        assert_eq!((outside_rect.cx, outside_rect.cy), (200, 130));

        // Out-of-monitor clickable point is ignored.
        let outside_mon = refine_rect_clickable_point(base, Some((50, 115)), &mon);
        assert_eq!((outside_mon.cx, outside_mon.cy), (200, 130));

        assert!(is_point_promotable_role("button"));
        assert!(is_point_promotable_role("edit"));
        assert!(!is_point_promotable_role("document"));
        assert!(!is_point_promotable_role("text"));
        assert!(!is_point_promotable_role("image"));
    }

    #[test]
    fn process_basename_strips_full_paths_and_usernames() {
        assert_eq!(
            extract_process_basename(r"C:\Program Files\ExampleApp\Bin\editor.exe"),
            Some("editor.exe".into())
        );
        assert_eq!(
            extract_process_basename(r"\\server\share\tools\calc.exe"),
            Some("calc.exe".into())
        );
        assert_eq!(
            extract_process_basename(r"C:\Windows\System32\consent.exe\"),
            Some("consent.exe".into())
        );
        assert_eq!(extract_process_basename("   "), None);
    }

    #[test]
    fn secure_desktop_and_password_value_suppression_policy() {
        // Default desktop: normal edit allowed, password/PIN edit suppressed
        assert_eq!(
            should_suppress_ui_value("edit", "Search", Some("SearchBox"), None, Some(false), false),
            (false, false)
        );
        assert_eq!(
            should_suppress_ui_value("edit", "Enter PIN:", Some("PinInput"), None, Some(false), false),
            (true, true)
        );
        assert_eq!(
            should_suppress_ui_value("edit", "Username", None, None, Some(true), false),
            (true, true)
        );
        // Long pre-truncation label ending in "Password" still triggers redaction
        let long_pwd_label = format!("{} Password", "A".repeat(MAX_UI_NAME_CHARS + 20));
        assert_eq!(
            should_suppress_ui_value("edit", &long_pwd_label, None, None, Some(false), false),
            (true, true)
        );
        // COM error on CurrentIsPassword (None) fails CLOSED on value suppression
        assert_eq!(
            should_suppress_ui_value("edit", "Notes", None, None, None, false),
            (false, true)
        );

        // Winlogon Secure Desktop: ALL edit/document/custom/combobox values suppressed,
        // while non-password buttons and static text labels remain inspectable.
        assert_eq!(
            should_suppress_ui_value("edit", "Username", None, None, Some(false), true),
            (false, true)
        );
        assert_eq!(
            should_suppress_ui_value("document", "Prompt", None, None, Some(false), true),
            (false, true)
        );
        assert_eq!(
            should_suppress_ui_value("button", "Yes", Some("YesBtn"), None, Some(false), true),
            (false, false)
        );
        assert_eq!(
            should_suppress_ui_value("text", "User Account Control", None, None, Some(false), true),
            (false, false)
        );
    }

    #[tokio::test]
    async fn fit_response_to_wire_limit_keeps_cjk_max_nodes_within_512kib_cap() {
        use versyxdesk_core::desktop::native_proto::{NativeMessage, write_native_message};

        let cjk_name = "設定項目".repeat(64); // 256 CJK chars = 768 UTF-8 bytes
        let cjk_val = "入力値テスト".repeat(85); // 510 CJK chars = 1530 UTF-8 bytes
        let nodes: Vec<UiElementNode> = (0..600)
            .map(|i| UiElementNode {
                id: format!("n{i}"),
                parent_id: (i > 0).then(|| "n0".into()),
                depth: if i == 0 { 0 } else { 1 },
                role: "edit".into(),
                name: cjk_name.clone(),
                automation_id: Some(format!("auto_{i}")),
                class_name: Some("EditControl".into()),
                value: Some(cjk_val.clone()),
                is_password: false,
                enabled: true,
                focused: i == 599,
                offscreen: false,
                checked: None,
                expanded: None,
                selected: None,
                rect: UiRect::from_xywh(10, 10, 200, 30),
            })
            .collect();

        let oversized = UiTreeResponsePayload {
            request_id: 99,
            ok: true,
            error: None,
            desktop_name: Some("Default".into()),
            monitor_index: 0,
            window_title: Some("CJK Heavy Window".into()),
            process_name: Some("app.exe".into()),
            process_id: Some(1234),
            focused_node_id: Some("n599".into()),
            truncated: false,
            elapsed_ms: 42,
            nodes,
        };
        assert!(
            serde_json::to_vec(&oversized).unwrap().len() > MAX_NATIVE_UI_RESPONSE_BYTES,
            "fixture must exceed 512 KiB before fitting"
        );

        let fitted = fit_response_to_wire_limit(oversized);
        assert!(fitted.truncated);
        assert!(!fitted.nodes.is_empty());
        assert!(fitted.nodes.len() < 600);
        assert_eq!(
            fitted.focused_node_id, None,
            "focused_node_id referencing truncated tail node must be cleared"
        );
        assert!(serde_json::to_vec(&fitted).unwrap().len() <= MAX_NATIVE_UI_RESPONSE_BYTES);

        // Must encode cleanly onto the native wire without failing the writer task!
        let mut wire = Vec::new();
        write_native_message(&mut wire, &NativeMessage::UiTreeResponse(fitted))
            .await
            .expect("fitted UiTreeResponse must always encode cleanly within 512 KiB wire cap");
    }

    #[cfg(target_os = "windows")]
    #[tokio::test]
    async fn live_windows_uia_worker_queries_desktop_and_rejects_missing_point_coords() {
        let handle = UiAutomationHandle::spawn();
        let mon = MonitorInfo {
            index: 0,
            name: "Primary".into(),
            width: 1920,
            height: 1080,
            x: 0,
            y: 0,
            primary: true,
            hdr: false,
        };

        // 1. Live Desktop query succeeds with sanitized nodes (generous timeout for cold COM init on CI)
        let resp = handle
            .inspect(
                UiTreeRequestPayload {
                    request_id: 1,
                    scope: UiInspectScope::Desktop,
                    max_depth: 1,
                    max_nodes: 25,
                    include_offscreen: false,
                    point_x: None,
                    point_y: None,
                    region: None,
                },
                mon.clone(),
                Duration::from_secs(10),
            )
            .await;
        assert_eq!(resp.request_id, 1);
        assert!(resp.ok, "Live UIA desktop query failed: {:?}", resp.error);
        assert!(
            !resp.nodes.is_empty(),
            "Desktop UIA query should find at least root/top windows (truncated={}, elapsed_ms={}, desktop={:?})",
            resp.truncated,
            resp.elapsed_ms,
            resp.desktop_name
        );
        for n in &resp.nodes {
            if n.is_password {
                assert_eq!(n.value, None);
            }
        }

        // 2. Point scope with missing coordinates returns clean error without crashing
        let bad_pt = handle
            .inspect(
                UiTreeRequestPayload {
                    request_id: 2,
                    scope: UiInspectScope::Point,
                    max_depth: 2,
                    max_nodes: 10,
                    include_offscreen: false,
                    point_x: None,
                    point_y: None,
                    region: None,
                },
                mon.clone(),
                Duration::from_secs(3),
            )
            .await;
        assert_eq!(bad_pt.request_id, 2);
        assert!(!bad_pt.ok);
        assert!(bad_pt.error.as_deref().unwrap_or("").contains("pointX"));

        // 3. Window Control policy helpers + live Windows list + zero-hwnd focus rejection
        assert!(is_blocked_window_process(Some("winlogon.exe")));
        assert!(is_blocked_window_process(Some("LogonUI.exe")));
        assert!(is_blocked_window_process(Some("consent.exe")));
        assert!(!is_blocked_window_process(Some("notepad.exe")));
        assert!(is_ignored_shell_window_title("Program Manager"));
        assert!(!is_ignored_shell_window_title("Settings"));

        let list_resp = handle
            .window_control(
                WindowControlRequestPayload {
                    request_id: 10,
                    action: WindowControlAction::List,
                },
                mon.clone(),
                None,
                Duration::from_secs(5),
            )
            .await;
        assert_eq!(list_resp.request_id, 10);
        assert!(list_resp.ok, "Live window list failed: {:?}", list_resp.error);
        assert!(list_resp.windows.len() <= MAX_REMOTE_WINDOWS);
        for w in &list_resp.windows {
            assert!(w.hwnd != 0);
            assert!(!is_blocked_window_process(w.process_name.as_deref()));
        }

        let bad_focus = handle
            .window_control(
                WindowControlRequestPayload {
                    request_id: 11,
                    action: WindowControlAction::Focus { hwnd: 0 },
                },
                mon,
                None,
                Duration::from_secs(3),
            )
            .await;
        assert!(!bad_focus.ok);

        // 4. Negative multi-monitor coordinate clamping & other-monitor rejection (W4/W7)
        let left_mon = sample_monitor(-1920, -100);
        let on_left = rect_to_monitor_region(
            windows::Win32::Foundation::RECT {
                left: -1820,
                top: -50,
                right: -1020,
                bottom: 550,
            },
            &left_mon,
            false,
        )
        .expect("window on negative-left monitor");
        assert_eq!(
            on_left,
            ScreenRegion {
                x: 100,
                y: 50,
                width: 800,
                height: 600,
            }
        );
        // Window wholly on Monitor 0 (0..1920) must NOT collapse to a 1px sliver on Monitor -1920..0
        assert!(
            rect_to_monitor_region(
                windows::Win32::Foundation::RECT {
                    left: 100,
                    top: 100,
                    right: 900,
                    bottom: 700,
                },
                &left_mon,
                false,
            )
            .is_none()
        );
    }
}
