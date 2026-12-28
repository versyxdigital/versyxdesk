//! Native Windows desktop notifications & taskbar attention helper for Region Watchers.
//!
//! Runs on a lazily-started dedicated Win32 COM STA worker thread (`versyxdesk-app-notify`) so
//! GPUI's main window loop and `RefCell` borrows are never re-entered synchronously. Uses zero new
//! crates (`Shell_NotifyIconW` `NIF_INFO` Action Center notifications + `FlashWindowEx`).

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;

#[derive(Debug, Clone)]
struct PendingToast {
    title: String,
    body: String,
    session_id: String,
}

/// Lazily-initialized Win32 notification dispatcher. Spawns zero background threads and registers
/// zero tray icons until the first Region Watcher alert with `notify_toast == true` fires.
pub struct DesktopNotifier {
    main_hwnd: Arc<AtomicIsize>,
    click_tx: mpsc::UnboundedSender<String>,
    #[cfg(target_os = "windows")]
    started: AtomicBool,
    #[cfg(target_os = "windows")]
    shutdown_requested: Arc<AtomicBool>,
    #[cfg(target_os = "windows")]
    worker_hwnd: Arc<AtomicIsize>,
    #[cfg(target_os = "windows")]
    worker_thread: Mutex<Option<std::thread::JoinHandle<()>>>,
    #[cfg(target_os = "windows")]
    queue: Arc<Mutex<VecDeque<PendingToast>>>,
    #[cfg(target_os = "windows")]
    last_session_id: Arc<Mutex<Option<String>>>,
    #[cfg(target_os = "windows")]
    tray_tip: Arc<Mutex<String>>,
}

impl DesktopNotifier {
    pub fn new(main_hwnd: isize, initial_tray_tip: String) -> (Self, mpsc::UnboundedReceiver<String>) {
        let (click_tx, click_rx) = mpsc::unbounded_channel();
        #[cfg(not(target_os = "windows"))]
        let _ = initial_tray_tip;
        (
            Self {
                main_hwnd: Arc::new(AtomicIsize::new(main_hwnd)),
                click_tx,
                #[cfg(target_os = "windows")]
                started: AtomicBool::new(false),
                #[cfg(target_os = "windows")]
                shutdown_requested: Arc::new(AtomicBool::new(false)),
                #[cfg(target_os = "windows")]
                worker_hwnd: Arc::new(AtomicIsize::new(0)),
                #[cfg(target_os = "windows")]
                worker_thread: Mutex::new(None),
                #[cfg(target_os = "windows")]
                queue: Arc::new(Mutex::new(VecDeque::new())),
                #[cfg(target_os = "windows")]
                last_session_id: Arc::new(Mutex::new(None)),
                #[cfg(target_os = "windows")]
                tray_tip: Arc::new(Mutex::new(initial_tray_tip)),
            },
            click_rx,
        )
    }

    /// Updates the localized tray icon tooltip text without spawning a background worker thread
    /// if no alerts have been emitted yet. If the worker is already live, refreshes `szTip` via Win32.
    pub fn set_tray_tooltip(&self, tip: String) {
        #[cfg(target_os = "windows")]
        {
            if let Ok(mut guard) = self.tray_tip.lock() {
                *guard = tip;
            }
            let raw = self.worker_hwnd.load(Ordering::Acquire);
            if raw != 0 {
                win_notify::post_update_tip(raw);
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = tip;
        }
    }

    /// Clears queued toasts and the remembered click-to-jump session (called on Security Vault Lock
    /// so clicking a prior notification or tray icon cannot target a locked session).
    pub fn clear_last_session(&self) {
        #[cfg(target_os = "windows")]
        {
            if let Ok(mut last) = self.last_session_id.lock() {
                *last = None;
            }
            if let Ok(mut q) = self.queue.lock() {
                q.clear();
            }
        }
    }

    /// Enqueues a native Windows Action Center notification and softly flashes the taskbar if
    /// VersyxDesk is not the foreground window. Safe to call from any thread (non-blocking).
    pub fn notify(&self, title: String, body: String, session_id: String) {
        #[cfg(target_os = "windows")]
        {
            if self.shutdown_requested.load(Ordering::SeqCst) {
                return;
            }
            if let Ok(mut q) = self.queue.lock() {
                if q.len() >= 16 {
                    q.pop_front();
                }
                q.push_back(PendingToast {
                    title,
                    body,
                    session_id,
                });
            }
            self.ensure_worker_started();
            let raw = self.worker_hwnd.load(Ordering::Acquire);
            if raw != 0 {
                win_notify::post_flush(raw);
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (title, body, session_id);
        }
    }

    pub fn shutdown(&self) {
        #[cfg(target_os = "windows")]
        {
            // Dekker Store-Load pair with `run_notify_loop` (`worker_hwnd.store` ->
            // `shutdown_requested.load`): SeqCst guarantees cross-thread visibility even on ARM64.
            self.shutdown_requested.store(true, Ordering::SeqCst);
            let raw = self.worker_hwnd.swap(0, Ordering::SeqCst);
            if raw != 0 {
                win_notify::post_quit(raw);
            }
            if let Ok(mut handle_slot) = self.worker_thread.lock()
                && let Some(handle) = handle_slot.take()
                && handle.thread().id() != std::thread::current().id()
            {
                let _ = handle.join();
            }
        }
    }

    #[cfg(target_os = "windows")]
    fn ensure_worker_started(&self) {
        if self
            .started
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        let worker_hwnd = self.worker_hwnd.clone();
        let main_hwnd = self.main_hwnd.clone();
        let shutdown_requested = self.shutdown_requested.clone();
        let queue = self.queue.clone();
        let last_session_id = self.last_session_id.clone();
        let tray_tip = self.tray_tip.clone();
        let click_tx = self.click_tx.clone();
        if let Ok(handle) = std::thread::Builder::new()
            .name("versyxdesk-app-notify".into())
            .spawn(move || {
                win_notify::run_notify_loop(
                    worker_hwnd,
                    main_hwnd,
                    shutdown_requested,
                    queue,
                    last_session_id,
                    tray_tip,
                    click_tx,
                );
            })
            && let Ok(mut slot) = self.worker_thread.lock()
        {
            *slot = Some(handle);
        }
    }
}

impl Drop for DesktopNotifier {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Copies `text` into a fixed-size UTF-16 buffer with a guaranteed trailing NUL terminator,
/// never splitting a UTF-16 surrogate pair across the truncation boundary.
pub fn write_utf16_nul_truncated(dst: &mut [u16], text: &str) {
    dst.fill(0);
    if dst.len() <= 1 {
        return;
    }
    let max_units = dst.len() - 1;
    let mut idx = 0usize;
    let mut tmp = [0u16; 2];
    for ch in text.chars() {
        let encoded = ch.encode_utf16(&mut tmp);
        if idx + encoded.len() > max_units {
            break;
        }
        dst[idx..idx + encoded.len()].copy_from_slice(encoded);
        idx += encoded.len();
    }
}

#[cfg(target_os = "windows")]
mod win_notify {
    use super::{PendingToast, write_utf16_nul_truncated};
    use std::collections::VecDeque;
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
    use std::sync::{Arc, Mutex};
    use tokio::sync::mpsc;
    use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, S_FALSE, S_OK, WPARAM};
    use windows::Win32::System::Com::{
        COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::Shell::{
        NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIIF_RESPECT_QUIET_TIME, NIM_ADD,
        NIM_DELETE, NIM_MODIFY, NIN_BALLOONUSERCLICK, NOTIFYICONDATAW, Shell_NotifyIconW,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, FLASHW_TIMERNOFG,
        FLASHW_TRAY, FLASHWINFO, FlashWindowEx, GWLP_USERDATA, GetForegroundWindow, GetMessageW,
        GetWindowLongPtrW, HICON, IDI_APPLICATION, IMAGE_ICON, IsIconic, IsWindow, LR_DEFAULTSIZE,
        LR_SHARED, LoadIconW, LoadImageW, MSG, PostMessageW, PostQuitMessage, RegisterClassW,
        RegisterWindowMessageW, SW_RESTORE, SetForegroundWindow, SetWindowLongPtrW,
        ShowWindowAsync, TranslateMessage, WINDOW_EX_STYLE, WM_APP, WM_DESTROY, WM_LBUTTONUP,
        WNDCLASSW, WS_OVERLAPPED,
    };
    use windows::core::{PCWSTR, w};

    const NOTIFY_ICON_UID: u32 = 0x5644; // "VD"
    const WM_NOTIFY_CALLBACK: u32 = WM_APP + 11;
    const WM_NOTIFY_FLUSH: u32 = WM_APP + 12;
    const WM_NOTIFY_QUIT: u32 = WM_APP + 13;
    const WM_NOTIFY_UPDATE_TIP: u32 = WM_APP + 14;

    struct ComStaGuard(bool);
    impl Drop for ComStaGuard {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }

    struct NotifyContext {
        main_hwnd: Arc<AtomicIsize>,
        queue: Arc<Mutex<VecDeque<PendingToast>>>,
        click_tx: mpsc::UnboundedSender<String>,
        icon: HICON,
        last_session_id: Arc<Mutex<Option<String>>>,
        tray_tip: Arc<Mutex<String>>,
        taskbar_created_msg: u32,
    }

    impl NotifyContext {
        fn current_tip(&self) -> String {
            self.tray_tip
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clone()
        }
    }

    pub fn post_flush(raw_hwnd: isize) {
        unsafe {
            let _ = PostMessageW(
                Some(HWND(raw_hwnd as *mut c_void)),
                WM_NOTIFY_FLUSH,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }

    pub fn post_update_tip(raw_hwnd: isize) {
        unsafe {
            let _ = PostMessageW(
                Some(HWND(raw_hwnd as *mut c_void)),
                WM_NOTIFY_UPDATE_TIP,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }

    pub fn post_quit(raw_hwnd: isize) {
        unsafe {
            let _ = PostMessageW(
                Some(HWND(raw_hwnd as *mut c_void)),
                WM_NOTIFY_QUIT,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }

    fn flash_main_window_if_unfocused(main_hwnd: isize) {
        if main_hwnd == 0 {
            return;
        }
        unsafe {
            let target = HWND(main_hwnd as *mut c_void);
            if GetForegroundWindow() == target {
                return;
            }
            let info = FLASHWINFO {
                cbSize: std::mem::size_of::<FLASHWINFO>() as u32,
                hwnd: target,
                dwFlags: FLASHW_TRAY | FLASHW_TIMERNOFG,
                uCount: 3,
                dwTimeout: 0,
            };
            let _ = FlashWindowEx(&info);
        }
    }

    fn restore_and_focus_main_window(main_hwnd: isize) {
        if main_hwnd == 0 {
            return;
        }
        unsafe {
            let target = HWND(main_hwnd as *mut c_void);
            // Only call SW_RESTORE when minimized (`IsIconic`) so maximized/fullscreen windows
            // are never un-maximized on notification click.
            if IsIconic(target).as_bool() {
                let _ = ShowWindowAsync(target, SW_RESTORE);
            }
            let _ = SetForegroundWindow(target);
        }
    }

    unsafe fn add_tray_icon(hwnd: HWND, icon: HICON, tip: &str) {
        let mut add_nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: NOTIFY_ICON_UID,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: WM_NOTIFY_CALLBACK,
            hIcon: icon,
            ..Default::default()
        };
        write_utf16_nul_truncated(&mut add_nid.szTip, tip);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_ADD, &add_nid);
        }
    }

    unsafe fn update_tray_tip(hwnd: HWND, tip: &str) {
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: NOTIFY_ICON_UID,
            uFlags: NIF_TIP,
            ..Default::default()
        };
        write_utf16_nul_truncated(&mut nid.szTip, tip);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }

    unsafe fn delete_tray_icon(hwnd: HWND) {
        let nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: NOTIFY_ICON_UID,
            ..Default::default()
        };
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
        }
    }

    unsafe fn emit_toast(hwnd: HWND, ctx: &NotifyContext, toast: &PendingToast) {
        if let Ok(mut last) = ctx.last_session_id.lock() {
            *last = Some(toast.session_id.clone());
        }
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: NOTIFY_ICON_UID,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_INFO,
            uCallbackMessage: WM_NOTIFY_CALLBACK,
            hIcon: ctx.icon,
            dwInfoFlags: NIIF_INFO | NIIF_RESPECT_QUIET_TIME,
            ..Default::default()
        };
        let tip = ctx.current_tip();
        write_utf16_nul_truncated(&mut nid.szTip, &tip);
        write_utf16_nul_truncated(&mut nid.szInfoTitle, &toast.title);
        write_utf16_nul_truncated(&mut nid.szInfo, &toast.body);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
        flash_main_window_if_unfocused(ctx.main_hwnd.load(Ordering::Acquire));
    }

    unsafe fn flush_queue(hwnd: HWND, ctx: &NotifyContext) {
        let items: Vec<PendingToast> = ctx
            .queue
            .lock()
            .map(|mut q| q.drain(..).collect())
            .unwrap_or_default();
        for toast in items {
            unsafe { emit_toast(hwnd, ctx, &toast) };
        }
    }

    unsafe extern "system" fn wndproc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const NotifyContext;
        if !ptr.is_null() {
            let ctx = unsafe { &*ptr };
            if ctx.taskbar_created_msg != 0 && msg == ctx.taskbar_created_msg {
                let tip = ctx.current_tip();
                unsafe { add_tray_icon(hwnd, ctx.icon, &tip) };
                return LRESULT(0);
            }
        }
        match msg {
            WM_NOTIFY_FLUSH => {
                if !ptr.is_null() {
                    let ctx = unsafe { &*ptr };
                    unsafe { flush_queue(hwnd, ctx) };
                }
                LRESULT(0)
            }
            WM_NOTIFY_UPDATE_TIP => {
                if !ptr.is_null() {
                    let ctx = unsafe { &*ptr };
                    let tip = ctx.current_tip();
                    unsafe { update_tray_tip(hwnd, &tip) };
                }
                LRESULT(0)
            }
            WM_NOTIFY_CALLBACK => {
                let ev = (lparam.0 as u32) & 0xFFFF;
                if (ev == NIN_BALLOONUSERCLICK || ev == WM_LBUTTONUP) && !ptr.is_null() {
                    let ctx = unsafe { &*ptr };
                    restore_and_focus_main_window(ctx.main_hwnd.load(Ordering::Acquire));
                    if let Ok(last) = ctx.last_session_id.lock()
                        && let Some(ref sid) = *last
                    {
                        let _ = ctx.click_tx.send(sid.clone());
                    }
                }
                LRESULT(0)
            }
            WM_NOTIFY_QUIT => {
                let _ = unsafe { DestroyWindow(hwnd) };
                LRESULT(0)
            }
            WM_DESTROY => {
                unsafe {
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                    delete_tray_icon(hwnd);
                    PostQuitMessage(0);
                }
                LRESULT(0)
            }
            _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        }
    }

    pub fn run_notify_loop(
        worker_hwnd: Arc<AtomicIsize>,
        main_hwnd: Arc<AtomicIsize>,
        shutdown_requested: Arc<AtomicBool>,
        queue: Arc<Mutex<VecDeque<PendingToast>>>,
        last_session_id: Arc<Mutex<Option<String>>>,
        tray_tip: Arc<Mutex<String>>,
        click_tx: mpsc::UnboundedSender<String>,
    ) {
        if shutdown_requested.load(Ordering::SeqCst) {
            return;
        }

        // Initialize COM STA for Shell_NotifyIconW and balance with CoUninitialize on exit.
        let com_hr =
            unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
        let _com_guard = ComStaGuard(com_hr == S_OK || com_hr == S_FALSE);

        let hinst: HINSTANCE = unsafe { GetModuleHandleW(None) }
            .map(HINSTANCE::from)
            .unwrap_or(HINSTANCE(std::ptr::null_mut()));
        let class_name = w!("VersyxDeskNotifyWindowClass");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinst,
            lpszClassName: class_name,
            ..Default::default()
        };
        unsafe {
            let _ = RegisterClassW(&wc);
        }

        let hwnd = match unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class_name,
                w!("VersyxDesk Notifications"),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(hinst),
                None,
            )
        } {
            Ok(h) => h,
            Err(_) => return,
        };

        // Load embedded winresource app icon (#1 via MAKEINTRESOURCEW(1), LR_SHARED — no DestroyIcon needed) with fallback.
        let icon = unsafe {
            LoadImageW(
                Some(hinst),
                PCWSTR(std::ptr::without_provenance(1)),
                IMAGE_ICON,
                0,
                0,
                LR_DEFAULTSIZE | LR_SHARED,
            )
            .ok()
            .map(|h| HICON(h.0))
            .filter(|h| !h.is_invalid())
            .or_else(|| LoadIconW(None, IDI_APPLICATION).ok())
            .unwrap_or_default()
        };
        let taskbar_created_msg = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };

        let ctx = Box::new(NotifyContext {
            main_hwnd,
            queue,
            click_tx,
            icon,
            last_session_id,
            tray_tip,
            taskbar_created_msg,
        });
        let ctx_ptr = Box::into_raw(ctx);
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, ctx_ptr as isize);
        }

        // Publish worker_hwnd and immediately re-check shutdown_requested using SeqCst (Dekker
        // Store-Load pair with `shutdown()`) to eliminate spawn-vs-shutdown races even on ARM64.
        worker_hwnd.store(hwnd.0 as isize, Ordering::SeqCst);
        if shutdown_requested.load(Ordering::SeqCst) {
            worker_hwnd.store(0, Ordering::SeqCst);
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                let _ = DestroyWindow(hwnd);
                drop(Box::from_raw(ctx_ptr));
            }
            return;
        }

        unsafe {
            let tip = (*ctx_ptr).current_tip();
            add_tray_icon(hwnd, icon, &tip);
            flush_queue(hwnd, &*ctx_ptr);
        }

        let mut msg = MSG::default();
        // Strictly check `> 0`: GetMessageW returns -1 on error (which `.as_bool()` treats as true!).
        while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        worker_hwnd.store(0, Ordering::Release);
        unsafe {
            // Defensively remove tray icon & destroy HWND if the loop exited without WM_DESTROY
            if IsWindow(Some(hwnd)).as_bool() {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                delete_tray_icon(hwnd);
                let _ = DestroyWindow(hwnd);
            }
            drop(Box::from_raw(ctx_ptr));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_utf16_nul_truncated_preserves_surrogate_pairs_and_nul() {
        // Basic ASCII
        let mut buf = [0xFFFFu16; 8];
        write_utf16_nul_truncated(&mut buf, "Hello");
        assert_eq!(
            &buf[..6],
            &[
                b'H' as u16,
                b'e' as u16,
                b'l' as u16,
                b'l' as u16,
                b'o' as u16,
                0
            ]
        );

        // Truncates cleanly without splitting a surrogate pair ("🚀" is 2 UTF-16 units)
        let mut small = [0xFFFFu16; 4]; // max 3 UTF-16 units + NUL
        write_utf16_nul_truncated(&mut small, "AB🚀Z");
        // "A" (1) + "B" (1) = 2 units; "🚀" needs 2 more -> would exceed 3, so must stop at "AB\0"
        assert_eq!(small, [b'A' as u16, b'B' as u16, 0, 0]);

        // Exact fit for surrogate pair
        let mut exact = [0xFFFFu16; 4];
        write_utf16_nul_truncated(&mut exact, "A🚀");
        assert_eq!(exact[0], b'A' as u16);
        assert_eq!(exact[3], 0);
        let decoded = String::from_utf16(&exact[..3]).unwrap();
        assert_eq!(decoded, "A🚀");
    }

    #[test]
    fn write_utf16_nul_truncated_handles_multilingual_cjk_cyrillic_polish_and_pseudo() {
        for sample in [
            "VersyxDesk アラート · 監視トリガー",
            "Оповещения VersyxDesk · Событие 🚀",
            "Alerty VersyxDesk · Zażółć gęślą jaźń",
            "VersyxDesk 알림 · 한국어 테스트",
            "[ṼéŕšýẋĎéšǩ Äĺéŕţš ~~~~]",
        ] {
            let mut sz_tip = [0xFFFFu16; 128];
            write_utf16_nul_truncated(&mut sz_tip, sample);
            assert_eq!(sz_tip[127], 0);
            let nul_pos = sz_tip.iter().position(|&u| u == 0).expect("NUL terminator");
            assert_eq!(String::from_utf16(&sz_tip[..nul_pos]).unwrap(), sample);

            // Tight truncation across arbitrary multi-script & surrogate boundaries must always stay valid UTF-16
            let mut tiny = [0xFFFFu16; 9];
            write_utf16_nul_truncated(&mut tiny, sample);
            assert_eq!(tiny[8], 0);
            let end = tiny.iter().position(|&u| u == 0).expect("NUL terminator");
            assert!(String::from_utf16(&tiny[..end]).is_ok());
        }
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn desktop_notifier_updates_tray_tip_lazily_without_spawning_worker() {
        let (notifier, _rx) = DesktopNotifier::new(0, "VersyxDesk Alerts".to_string());
        assert!(!notifier.started.load(Ordering::Acquire));
        assert_eq!(
            notifier.tray_tip.lock().unwrap().as_str(),
            "VersyxDesk Alerts"
        );

        notifier.set_tray_tooltip("[ṼéŕšýẋĎéšǩ Äĺéŕţš ~~~~]".to_string());
        assert!(!notifier.started.load(Ordering::Acquire));
        assert_eq!(
            notifier.tray_tip.lock().unwrap().as_str(),
            "[ṼéŕšýẋĎéšǩ Äĺéŕţš ~~~~]"
        );
    }

    #[test]
    fn european_locale_tray_tooltips_and_toasts_survive_utf16_truncation() {
        use versyxdesk_core::i18n::{self, Locale, MsgKey, ResolvedLanguage};

        for loc in [
            Locale::De,
            Locale::Fr,
            Locale::Es,
            Locale::It,
            Locale::PtBr,
            Locale::Pl,
            Locale::Ru,
            Locale::Uk,
        ] {
            let lang = ResolvedLanguage::new(loc);
            let tip = i18n::t(lang, MsgKey::NotifyTrayTip);
            assert!(!tip.trim().is_empty());
            assert_ne!(
                tip.as_ref(),
                "VersyxDesk Alerts",
                "{loc:?} NotifyTrayTip must be translated"
            );
            let mut sz_tip = [0xFFFFu16; 128];
            write_utf16_nul_truncated(&mut sz_tip, &tip);
            assert_eq!(sz_tip[127], 0);
            let nul = sz_tip.iter().position(|&u| u == 0).expect("NUL terminator");
            assert_eq!(String::from_utf16(&sz_tip[..nul]).unwrap(), tip.as_ref());

            // Also verify long translated toast messages truncate cleanly inside Win32 szInfoTitle (64)
            let body = i18n::t(lang, MsgKey::StateToastDvrMp4NeedsFfmpeg);
            let mut sz_title = [0xFFFFu16; 64];
            write_utf16_nul_truncated(&mut sz_title, &body);
            assert_eq!(sz_title[63], 0);
            let end = sz_title.iter().position(|&u| u == 0).expect("NUL terminator");
            assert!(String::from_utf16(&sz_title[..end]).is_ok());
        }
    }

    #[test]
    fn cjk_locale_tray_tooltips_and_toasts_survive_utf16_truncation() {
        use versyxdesk_core::i18n::{self, Locale, MsgKey, ResolvedLanguage};

        for loc in [Locale::Ja, Locale::ZhCn, Locale::Ko] {
            let lang = ResolvedLanguage::new(loc);
            let tip = i18n::t(lang, MsgKey::NotifyTrayTip);
            assert!(!tip.trim().is_empty());
            assert_ne!(
                tip.as_ref(),
                "VersyxDesk Alerts",
                "{loc:?} NotifyTrayTip must be translated"
            );
            let mut sz_tip = [0xFFFFu16; 128];
            write_utf16_nul_truncated(&mut sz_tip, &tip);
            assert_eq!(sz_tip[127], 0);
            let nul = sz_tip.iter().position(|&u| u == 0).expect("NUL terminator");
            assert_eq!(String::from_utf16(&sz_tip[..nul]).unwrap(), tip.as_ref());

            let body = i18n::t(lang, MsgKey::StateToastDvrMp4NeedsFfmpeg);
            let mut sz_title = [0xFFFFu16; 64];
            write_utf16_nul_truncated(&mut sz_title, &body);
            assert_eq!(sz_title[63], 0);
            let end = sz_title.iter().position(|&u| u == 0).expect("NUL terminator");
            assert!(String::from_utf16(&sz_title[..end]).is_ok());
        }
    }
}
