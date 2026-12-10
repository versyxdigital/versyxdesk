use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    WindowRestored,
    CopyAddress,
    CopyToken,
    OpenTransfers,
    DisconnectAll,
    Quit,
}

#[derive(Clone)]
pub struct TrayHandle {
    #[cfg(target_os = "windows")]
    hwnd: Arc<AtomicIsize>,
    #[cfg(target_os = "windows")]
    state: Arc<Mutex<TraySharedState>>,
    #[cfg(target_os = "windows")]
    connected: Arc<AtomicBool>,
    #[cfg(target_os = "windows")]
    service_mode: Arc<AtomicBool>,
}

#[cfg(target_os = "windows")]
struct TraySharedState {
    tooltip: String,
    tx: mpsc::UnboundedSender<TrayAction>,
    main_hwnd: Arc<AtomicIsize>,
    taskbar_created_msg: u32,
}

impl TrayHandle {
    pub fn spawn(
        tx: mpsc::UnboundedSender<TrayAction>,
        main_hwnd: Arc<AtomicIsize>,
        initial_tip: String,
        is_service_mode: bool,
    ) -> Self {
        #[cfg(target_os = "windows")]
        {
            let hwnd = Arc::new(AtomicIsize::new(0));
            let connected = Arc::new(AtomicBool::new(false));
            let service_mode = Arc::new(AtomicBool::new(is_service_mode));
            let state = Arc::new(Mutex::new(TraySharedState {
                tooltip: initial_tip,
                tx,
                main_hwnd,
                taskbar_created_msg: 0,
            }));

            let hwnd_c = hwnd.clone();
            let state_c = state.clone();
            let connected_c = connected.clone();
            let service_mode_c = service_mode.clone();
            std::thread::Builder::new()
                .name("versyxdesk-host-tray".into())
                .spawn(move || {
                    win_tray::run_tray_loop(hwnd_c, state_c, connected_c, service_mode_c);
                })
                .ok();

            Self {
                hwnd,
                state,
                connected,
                service_mode,
            }
        }

        #[cfg(not(target_os = "windows"))]
        {
            let _ = (tx, main_hwnd, initial_tip, is_service_mode);
            Self {}
        }
    }

    pub fn set_service_mode(&self, enabled: bool) {
        #[cfg(target_os = "windows")]
        {
            self.service_mode.store(enabled, Ordering::Relaxed);
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = enabled;
        }
    }

    pub fn update_status(&self, tooltip: &str, is_connected: bool) {
        #[cfg(target_os = "windows")]
        {
            let changed_conn = self.connected.swap(is_connected, Ordering::Relaxed) != is_connected;
            let mut changed_tip = false;
            if let Ok(mut st) = self.state.lock()
                && st.tooltip != tooltip
            {
                st.tooltip = tooltip.to_string();
                changed_tip = true;
            }
            if changed_tip || changed_conn {
                let raw = self.hwnd.load(Ordering::Acquire);
                if raw != 0 {
                    win_tray::post_update(raw);
                }
            }
        }

        #[cfg(not(target_os = "windows"))]
        {
            let _ = (tooltip, is_connected);
        }
    }

    pub fn shutdown(&self) {
        #[cfg(target_os = "windows")]
        {
            let raw = self.hwnd.swap(0, Ordering::AcqRel);
            if raw != 0 {
                win_tray::post_quit(raw);
            }
        }
    }
}

/// Asynchronously hides the window to the tray without synchronously re-entering GPUI's WndProc
/// (avoids `RefCell already borrowed` inside `on_window_should_close` / `on_click`).
pub fn hide_window_async(hwnd: isize) {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::{SW_HIDE, ShowWindowAsync};
        if hwnd != 0 {
            unsafe {
                let _ = ShowWindowAsync(HWND(hwnd as *mut core::ffi::c_void), SW_HIDE);
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = hwnd;
    }
}

/// Opens a folder or file in Windows Explorer on a detached background thread so `ShellExecuteW`'s
/// internal COM message pump never re-enters GPUI's UI thread while `AppCell` is borrowed.
pub fn open_path_in_explorer(path: &Path) {
    #[cfg(target_os = "windows")]
    {
        let owned = path.to_path_buf();
        std::thread::spawn(move || {
            use std::os::windows::ffi::OsStrExt;
            use windows::Win32::UI::Shell::ShellExecuteW;
            use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
            use windows::core::{PCWSTR, w};

            let wide: Vec<u16> = owned
                .as_os_str()
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            unsafe {
                let _ = ShellExecuteW(
                    None,
                    w!("open"),
                    PCWSTR(wide.as_ptr()),
                    PCWSTR::null(),
                    PCWSTR::null(),
                    SW_SHOWNORMAL,
                );
            }
        });
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = path;
    }
}

pub fn attach_parent_console() {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
        unsafe {
            let _ = AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}

#[cfg(target_os = "windows")]
mod win_tray {
    use super::{TrayAction, TraySharedState};
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
    use std::sync::{Arc, Mutex};
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::Shell::{
        NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
        Shell_NotifyIconW,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyMenu,
        DestroyWindow, DispatchMessageW, GWLP_USERDATA, GetCursorPos, GetMessageW,
        GetWindowLongPtrW, HICON, IDI_APPLICATION, IMAGE_ICON, LR_DEFAULTSIZE, LR_SHARED,
        LoadIconW, LoadImageW, MF_GRAYED, MF_SEPARATOR, MF_STRING, MSG, PostMessageW,
        PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SW_RESTORE, SW_SHOW,
        SetForegroundWindow, SetMenuDefaultItem, SetWindowLongPtrW, ShowWindowAsync,
        TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RIGHTBUTTON, TrackPopupMenuEx, TranslateMessage,
        WINDOW_EX_STYLE, WM_APP, WM_COMMAND, WM_DESTROY, WM_LBUTTONDBLCLK, WM_LBUTTONUP,
        WM_RBUTTONUP, WNDCLASSW, WS_OVERLAPPED,
    };
    use windows::core::{PCWSTR, w};

    const TRAY_ICON_UID: u32 = 1;
    const WM_TRAY_CALLBACK: u32 = WM_APP + 1;
    const WM_TRAY_UPDATE: u32 = WM_APP + 2;
    const WM_TRAY_QUIT: u32 = WM_APP + 3;

    const MENU_SHOW: usize = 1001;
    const MENU_COPY_ADDR: usize = 1002;
    const MENU_COPY_TOKEN: usize = 1003;
    const MENU_OPEN_TRANSFERS: usize = 1004;
    const MENU_DISCONNECT: usize = 1005;
    const MENU_QUIT: usize = 1006;

    struct TrayContext {
        state: Arc<Mutex<TraySharedState>>,
        connected: Arc<AtomicBool>,
        service_mode: Arc<AtomicBool>,
        icon: HICON,
        icon_owned: bool,
    }

    pub fn post_update(raw_hwnd: isize) {
        unsafe {
            let _ = PostMessageW(
                Some(HWND(raw_hwnd as *mut c_void)),
                WM_TRAY_UPDATE,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }

    pub fn post_quit(raw_hwnd: isize) {
        unsafe {
            let _ = PostMessageW(
                Some(HWND(raw_hwnd as *mut c_void)),
                WM_TRAY_QUIT,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }

    fn write_tip_utf16(dst: &mut [u16; 128], text: &str) {
        dst.fill(0);
        for (slot, unit) in dst.iter_mut().take(127).zip(text.encode_utf16()) {
            *slot = unit;
        }
    }

    unsafe fn make_nid(hwnd: HWND, icon: HICON, tip: &str) -> NOTIFYICONDATAW {
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: TRAY_ICON_UID,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: WM_TRAY_CALLBACK,
            hIcon: icon,
            ..Default::default()
        };
        write_tip_utf16(&mut nid.szTip, tip);
        nid
    }

    unsafe fn add_or_update_icon(hwnd: HWND, ctx: &TrayContext, add: bool) {
        let tip = ctx
            .state
            .lock()
            .map(|s| s.tooltip.clone())
            .unwrap_or_else(|_| "VersyxDesk Host".to_string());
        let nid = unsafe { make_nid(hwnd, ctx.icon, &tip) };
        let msg = if add { NIM_ADD } else { NIM_MODIFY };
        unsafe {
            let _ = Shell_NotifyIconW(msg, &nid);
        }
    }

    unsafe fn remove_icon(hwnd: HWND) {
        let nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: TRAY_ICON_UID,
            ..Default::default()
        };
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
        }
    }

    /// Restores and focuses the main GPUI card window directly from the tray thread (never inside
    /// GPUI's `AppCell` borrow, and while Windows foreground-activation permission is active).
    unsafe fn restore_main_window(ctx: &TrayContext) {
        if let Ok(st) = ctx.state.lock() {
            let raw = st.main_hwnd.load(Ordering::Acquire);
            if raw != 0 {
                let target = HWND(raw as *mut c_void);
                unsafe {
                    let _ = ShowWindowAsync(target, SW_SHOW);
                    let _ = ShowWindowAsync(target, SW_RESTORE);
                    let _ = SetForegroundWindow(target);
                }
            }
            let _ = st.tx.send(TrayAction::WindowRestored);
        }
    }

    unsafe fn show_context_menu(hwnd: HWND, ctx: &TrayContext) {
        let Ok(menu) = (unsafe { CreatePopupMenu() }) else {
            return;
        };
        let is_connected = ctx.connected.load(Ordering::Relaxed);
        unsafe {
            let _ = AppendMenuW(menu, MF_STRING, MENU_SHOW, w!("Open VersyxDesk Host"));
            let _ = SetMenuDefaultItem(menu, MENU_SHOW as u32, 0);
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(menu, MF_STRING, MENU_COPY_ADDR, w!("Copy Host Address"));
            let _ = AppendMenuW(menu, MF_STRING, MENU_COPY_TOKEN, w!("Copy Access Token"));
            let _ = AppendMenuW(
                menu,
                MF_STRING,
                MENU_OPEN_TRANSFERS,
                w!("Open Transfers Folder"),
            );
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let disc_flags = if is_connected {
                MF_STRING
            } else {
                MF_STRING | MF_GRAYED
            };
            let _ = AppendMenuW(
                menu,
                disc_flags,
                MENU_DISCONNECT,
                w!("Disconnect Client(s)"),
            );
            let quit_label = if ctx.service_mode.load(Ordering::Relaxed) {
                w!("Close Host Card (Service Stays On)")
            } else {
                w!("Quit VersyxDesk Host")
            };
            let _ = AppendMenuW(menu, MF_STRING, MENU_QUIT, quit_label);

            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let _ = SetForegroundWindow(hwnd);
            let _ = TrackPopupMenuEx(
                menu,
                (TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON).0,
                pt.x,
                pt.y,
                hwnd,
                None,
            );
            let _ = DestroyMenu(menu);
        }
    }

    unsafe extern "system" fn tray_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut TrayContext;
        if !ptr.is_null() {
            let ctx = unsafe { &*ptr };

            // Re-register tray icon automatically if Windows Explorer restarts.
            let taskbar_msg = ctx
                .state
                .lock()
                .map(|s| s.taskbar_created_msg)
                .unwrap_or(0);
            if taskbar_msg != 0 && msg == taskbar_msg {
                unsafe { add_or_update_icon(hwnd, ctx, true) };
                return LRESULT(0);
            }

            match msg {
                WM_TRAY_CALLBACK => {
                    let event = (lparam.0 as u32) & 0xFFFF;
                    if event == WM_LBUTTONUP || event == WM_LBUTTONDBLCLK {
                        unsafe { restore_main_window(ctx) };
                    } else if event == WM_RBUTTONUP {
                        unsafe { show_context_menu(hwnd, ctx) };
                    }
                    return LRESULT(0);
                }
                WM_TRAY_UPDATE => {
                    unsafe { add_or_update_icon(hwnd, ctx, false) };
                    return LRESULT(0);
                }
                WM_TRAY_QUIT => {
                    unsafe {
                        remove_icon(hwnd);
                        let _ = DestroyWindow(hwnd);
                    }
                    return LRESULT(0);
                }
                WM_COMMAND => {
                    let cmd = wparam.0 & 0xFFFF;
                    if cmd == MENU_SHOW {
                        unsafe { restore_main_window(ctx) };
                        return LRESULT(0);
                    }
                    let action = match cmd {
                        MENU_COPY_ADDR => Some(TrayAction::CopyAddress),
                        MENU_COPY_TOKEN => Some(TrayAction::CopyToken),
                        MENU_OPEN_TRANSFERS => Some(TrayAction::OpenTransfers),
                        MENU_DISCONNECT => Some(TrayAction::DisconnectAll),
                        MENU_QUIT => Some(TrayAction::Quit),
                        _ => None,
                    };
                    if let Some(act) = action
                        && let Ok(st) = ctx.state.lock()
                    {
                        let _ = st.tx.send(act);
                    }
                    return LRESULT(0);
                }
                WM_DESTROY => {
                    unsafe {
                        remove_icon(hwnd);
                        PostQuitMessage(0);
                    }
                    return LRESULT(0);
                }
                _ => {}
            }
        }

        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    pub fn run_tray_loop(
        hwnd_slot: Arc<AtomicIsize>,
        state: Arc<Mutex<TraySharedState>>,
        connected: Arc<AtomicBool>,
        service_mode: Arc<AtomicBool>,
    ) {
        unsafe {
            let hinst = match GetModuleHandleW(PCWSTR::null()) {
                Ok(h) => h,
                Err(_) => return,
            };

            let class_name = w!("VersyxDeskHostTrayClass");
            let wc = WNDCLASSW {
                lpfnWndProc: Some(tray_wnd_proc),
                hInstance: hinst.into(),
                lpszClassName: class_name,
                ..Default::default()
            };
            let _ = RegisterClassW(&wc);

            let Ok(hwnd) = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class_name,
                w!("VersyxDesk Host Tray"),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(hinst.into()),
                None,
            ) else {
                return;
            };

            // Load embedded VersyxDesk icon resource ID 1 (MAKEINTRESOURCEW(1), compiled by build.rs).
            let icon_res_id = PCWSTR(std::ptr::without_provenance::<u16>(1));
            let (icon, icon_owned) = match LoadImageW(
                Some(hinst.into()),
                icon_res_id,
                IMAGE_ICON,
                16,
                16,
                LR_DEFAULTSIZE,
            ) {
                Ok(handle) if !handle.0.is_null() => (HICON(handle.0), true),
                _ => match LoadImageW(
                    Some(hinst.into()),
                    icon_res_id,
                    IMAGE_ICON,
                    0,
                    0,
                    LR_DEFAULTSIZE | LR_SHARED,
                ) {
                    Ok(handle) if !handle.0.is_null() => (HICON(handle.0), false),
                    _ => (
                        LoadIconW(None, IDI_APPLICATION).unwrap_or_default(),
                        false,
                    ),
                },
            };

            let taskbar_created = RegisterWindowMessageW(w!("TaskbarCreated"));
            if let Ok(mut st) = state.lock() {
                st.taskbar_created_msg = taskbar_created;
            }

            let ctx = Box::new(TrayContext {
                state,
                connected,
                service_mode,
                icon,
                icon_owned,
            });
            let ctx_ptr = Box::into_raw(ctx);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, ctx_ptr as isize);
            hwnd_slot.store(hwnd.0 as isize, Ordering::Release);

            add_or_update_icon(hwnd, &*ctx_ptr, true);

            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }

            hwnd_slot.store(0, Ordering::Release);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            let boxed = Box::from_raw(ctx_ptr);
            if boxed.icon_owned && !boxed.icon.0.is_null() {
                let _ = DestroyIcon(boxed.icon);
            }
        }
    }
}
