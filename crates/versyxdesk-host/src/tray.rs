use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;
use versyxdesk_core::i18n::{self, MsgKey, ResolvedLanguage};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    WindowRestored,
    OpenUpdates,
    CopyPairingLink,
    CopyAddress,
    CopyToken,
    OpenTransfers,
    DisconnectAll,
    Quit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TrayMenuLabels {
    pub open: String,
    pub copy_pairing: String,
    pub copy_addr: String,
    pub copy_token: String,
    pub open_transfers: String,
    pub updates: String,
    pub disconnect: String,
    pub quit: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TrayTooltipKind<'a> {
    Status(&'a str),
    PendingKnocks(usize),
    ConnectedSingle { client_name: &'a str, ip: &'a str },
    ConnectedMany(usize),
    ReadySystem(&'a str),
    Ready(&'a str),
}

pub(crate) fn format_tray_tooltip(
    language: ResolvedLanguage,
    kind: TrayTooltipKind<'_>,
) -> String {
    match kind {
        TrayTooltipKind::Status(status) => {
            i18n::t_fmt(language, MsgKey::HostTrayTipStatus, &[("status", status)])
        }
        TrayTooltipKind::PendingKnocks(count) => {
            i18n::t_plural(language, MsgKey::HostTrayTipKnocks, count as u64, &[])
        }
        TrayTooltipKind::ConnectedSingle { client_name, ip } => i18n::t_fmt(
            language,
            MsgKey::HostTrayTipConnectedOne,
            &[("client", client_name), ("ip", ip)],
        ),
        TrayTooltipKind::ConnectedMany(count) => {
            i18n::t_plural(language, MsgKey::HostTrayTipConnectedMany, count as u64, &[])
        }
        TrayTooltipKind::ReadySystem(address) => i18n::t_fmt(
            language,
            MsgKey::HostTrayTipReadySystem,
            &[("address", address)],
        ),
        TrayTooltipKind::Ready(address) => {
            i18n::t_fmt(language, MsgKey::HostTrayTipReady, &[("address", address)])
        }
    }
}

#[cfg(test)]
pub(crate) fn format_update_menu_label(available_version: Option<&str>) -> String {
    format_update_menu_label_for_lang(ResolvedLanguage::ENGLISH, available_version)
}

pub(crate) fn format_update_menu_label_for_lang(
    language: ResolvedLanguage,
    available_version: Option<&str>,
) -> String {
    match available_version
        .map(|v| v.trim().trim_start_matches(['v', 'V']))
        .filter(|v| !v.is_empty())
    {
        Some(ver) => i18n::t_fmt(language, MsgKey::HostTrayUpdateAvailable, &[("version", ver)]),
        None => i18n::t(language, MsgKey::HostTrayCheckUpdates).into_owned(),
    }
}

pub(crate) fn build_tray_menu_labels(
    language: ResolvedLanguage,
    available_version: Option<&str>,
    service_mode: bool,
) -> TrayMenuLabels {
    TrayMenuLabels {
        open: i18n::t(language, MsgKey::HostTrayOpen).into_owned(),
        copy_pairing: i18n::t(language, MsgKey::HostTrayCopyPairing).into_owned(),
        copy_addr: i18n::t(language, MsgKey::HostTrayCopyAddr).into_owned(),
        copy_token: i18n::t(language, MsgKey::HostTrayCopyToken).into_owned(),
        open_transfers: i18n::t(language, MsgKey::HostTrayOpenTransfers).into_owned(),
        updates: format_update_menu_label_for_lang(language, available_version),
        disconnect: i18n::t(language, MsgKey::HostTrayDisconnect).into_owned(),
        quit: i18n::t(
            language,
            if service_mode {
                MsgKey::HostTrayCloseCardServiceOn
            } else {
                MsgKey::HostTrayQuit
            },
        )
        .into_owned(),
    }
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
    available_update_version: Option<String>,
    language: ResolvedLanguage,
    tx: mpsc::UnboundedSender<TrayAction>,
    main_hwnd: Arc<AtomicIsize>,
    taskbar_created_msg: u32,
}

#[cfg(target_os = "windows")]
fn update_tray_language_state(
    state: &Mutex<TraySharedState>,
    language: ResolvedLanguage,
) -> bool {
    let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
    if st.language != language {
        st.language = language;
        true
    } else {
        false
    }
}

impl TrayHandle {
    pub fn spawn(
        tx: mpsc::UnboundedSender<TrayAction>,
        main_hwnd: Arc<AtomicIsize>,
        initial_tip: String,
        is_service_mode: bool,
        initial_language: ResolvedLanguage,
    ) -> Self {
        #[cfg(target_os = "windows")]
        {
            let hwnd = Arc::new(AtomicIsize::new(0));
            let connected = Arc::new(AtomicBool::new(false));
            let service_mode = Arc::new(AtomicBool::new(is_service_mode));
            let state = Arc::new(Mutex::new(TraySharedState {
                tooltip: initial_tip,
                available_update_version: None,
                language: initial_language,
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
            let _ = (tx, main_hwnd, initial_tip, is_service_mode, initial_language);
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

    /// Updates the tray's active display language and posts `WM_TRAY_UPDATE` only when the
    /// resolved language actually changes (preserving 0.0% idle CPU and zero GPUI re-entrancy).
    pub fn set_language(&self, language: ResolvedLanguage) {
        #[cfg(target_os = "windows")]
        {
            if update_tray_language_state(&self.state, language) {
                let raw = self.hwnd.load(Ordering::Acquire);
                if raw != 0 {
                    win_tray::post_update(raw);
                }
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = language;
        }
    }

    pub fn set_available_update_version(&self, version: Option<String>) {
        #[cfg(target_os = "windows")]
        {
            let cleaned = version
                .map(|v| v.trim().trim_start_matches(['v', 'V']).to_string())
                .filter(|v| !v.is_empty());
            if let Ok(mut st) = self.state.lock() {
                st.available_update_version = cleaned;
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = version;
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

/// Asynchronously restores the Host Card window from the tray and flashes its taskbar/caption
/// to draw the owner's attention to an incoming "Knock to Connect" request without synchronously
/// re-entering GPUI's WndProc (`RefCell` safe).
pub fn restore_and_flash_window_async(hwnd: isize) {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::{
            FLASHW_ALL, FLASHW_TIMERNOFG, FLASHWINFO, FlashWindowEx, SW_RESTORE, SW_SHOW,
            ShowWindowAsync,
        };
        if hwnd != 0 {
            let target = HWND(hwnd as *mut core::ffi::c_void);
            unsafe {
                let _ = ShowWindowAsync(target, SW_SHOW);
                let _ = ShowWindowAsync(target, SW_RESTORE);
                let info = FLASHWINFO {
                    cbSize: std::mem::size_of::<FLASHWINFO>() as u32,
                    hwnd: target,
                    dwFlags: FLASHW_ALL | FLASHW_TIMERNOFG,
                    uCount: 4,
                    dwTimeout: 0,
                };
                let _ = FlashWindowEx(&info);
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = hwnd;
    }
}

/// Executes a Windows Shell verb on a dedicated STA-initialized thread using `ShellExecuteExW`
/// (`SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI`) so COM `DelegateExecute` handlers (such as Windows 11
/// Packaged Notepad) initialize cleanly, finish before the thread exits, and never re-enter GPUI's
/// UI thread while `AppCell` is borrowed.
#[cfg(target_os = "windows")]
fn shell_execute_sync(path: &Path, verb: Option<&str>) -> Result<(), String> {
    let owned_path = path.to_path_buf();
    let owned_verb = verb.map(str::to_string);

    std::thread::Builder::new()
        .name("versyxdesk-shell-open".into())
        .spawn(move || {
            use std::os::windows::ffi::OsStrExt;
            use windows::Win32::Foundation::HWND;
            use windows::Win32::System::Com::{
                COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
            };
            use windows::Win32::UI::Shell::{
                SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW,
            };
            use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
            use windows::core::PCWSTR;

            let file_wide: Vec<u16> = owned_path
                .as_os_str()
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            let verb_wide: Option<Vec<u16>> = owned_verb
                .as_deref()
                .map(|v| v.encode_utf16().chain(std::iter::once(0)).collect());

            unsafe {
                let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
                let need_uninit = hr.is_ok();

                let mut sei = SHELLEXECUTEINFOW {
                    cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
                    fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
                    hwnd: HWND::default(),
                    lpVerb: verb_wide
                        .as_ref()
                        .map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr())),
                    lpFile: PCWSTR(file_wide.as_ptr()),
                    lpParameters: PCWSTR::null(),
                    lpDirectory: PCWSTR::null(),
                    nShow: SW_SHOWNORMAL.0,
                    ..Default::default()
                };

                let res =
                    ShellExecuteExW(&mut sei).map_err(|e| format!("ShellExecuteExW failed: {e}"));

                if need_uninit {
                    CoUninitialize();
                }
                res
            }
        })
        .map_err(|e| format!("Failed spawning shell opener thread: {e}"))?
        .join()
        .map_err(|_| "Shell opener thread panicked".to_string())?
}

/// Strips Windows extended-length verbatim prefixes (`\\?\UNC\` -> `\\`, `\\?\X:\` -> `X:\`) so
/// Windows Shell APIs (`ShellExecuteExW`, Explorer `/select`, and Packaged `notepad.exe`) accept
/// the path cleanly without corrupting volume/device paths such as `\\?\C:` or `\\?\Volume{...}`.
#[cfg(target_os = "windows")]
fn strip_verbatim_prefix(path: &Path) -> PathBuf {
    use std::ffi::OsString;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};

    let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    const VERBATIM: &[u16] = &[b'\\' as u16, b'\\' as u16, b'?' as u16, b'\\' as u16];
    if let Some(rest) = wide.strip_prefix(VERBATIM) {
        if rest.len() >= 4
            && matches!(rest[0], 0x55 | 0x75) // 'U' | 'u'
            && matches!(rest[1], 0x4E | 0x6E) // 'N' | 'n'
            && matches!(rest[2], 0x43 | 0x63) // 'C' | 'c'
            && rest[3] == b'\\' as u16
        {
            let mut unc = Vec::with_capacity(2 + rest.len() - 4);
            unc.push(b'\\' as u16);
            unc.push(b'\\' as u16);
            unc.extend_from_slice(&rest[4..]);
            return PathBuf::from(OsString::from_wide(&unc));
        }
        if rest.len() >= 3
            && u8::try_from(rest[0]).is_ok_and(|b| b.is_ascii_alphabetic())
            && rest[1] == b':' as u16
            && rest[2] == b'\\' as u16
        {
            return PathBuf::from(OsString::from_wide(rest));
        }
    }
    path.to_path_buf()
}

/// Normalizes a filesystem path into a clean, absolute, non-verbatim OS path with native separators
/// so `ShellExecuteExW`, Explorer `/select`, and Packaged `notepad.exe` handle relative,
/// forward-slash, and `\\?\` paths reliably.
pub(crate) fn normalize_shell_path(path: &Path) -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        use std::ffi::OsString;
        use std::os::windows::ffi::{OsStrExt, OsStringExt};

        if path.as_os_str().is_empty() {
            return PathBuf::new();
        }
        // Normalize '/' -> '\' first so mixed-slash verbatim inputs like `\\?\UNC/srv/share` or
        // `//?/C:/a/../b` are recognized by `strip_verbatim_prefix` before `std::path::absolute`.
        let slashed_wide: Vec<u16> = path
            .as_os_str()
            .encode_wide()
            .map(|c| if c == b'/' as u16 { b'\\' as u16 } else { c })
            .collect();
        let slashed = PathBuf::from(OsString::from_wide(&slashed_wide));
        let unprefixed = strip_verbatim_prefix(&slashed);
        let resolved = std::path::absolute(&unprefixed).unwrap_or(unprefixed);
        let cleaned = strip_verbatim_prefix(&resolved);
        let wide: Vec<u16> = cleaned
            .as_os_str()
            .encode_wide()
            .map(|c| if c == b'/' as u16 { b'\\' as u16 } else { c })
            .collect();
        PathBuf::from(OsString::from_wide(&wide))
    }
    #[cfg(not(target_os = "windows"))]
    {
        if path.as_os_str().is_empty() {
            return PathBuf::new();
        }
        std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
    }
}

/// Resolves a Windows system executable under `%SystemRoot%` (e.g. `%SystemRoot%\explorer.exe` or
/// `%SystemRoot%\System32\notepad.exe`) to avoid PATH/CWD hijacking, falling back to `fallback` if
/// `%SystemRoot%` is unset, relative, or the file does not exist.
#[cfg(target_os = "windows")]
fn resolve_system_binary(rel_parts: &[&str], fallback: &str) -> PathBuf {
    if let Some(root) = std::env::var_os("SystemRoot")
        .or_else(|| std::env::var_os("WINDIR"))
        .and_then(|v| {
            let trimmed = v.to_str().map(str::trim);
            match trimmed {
                Some("") => None,
                Some(s) => Some(PathBuf::from(s)),
                None if !v.is_empty() => Some(PathBuf::from(v)),
                None => None,
            }
        })
        .filter(|p| p.is_absolute())
    {
        let mut candidate = root;
        for part in rel_parts {
            candidate.push(part);
        }
        if candidate.is_file() {
            return candidate;
        }
    }
    PathBuf::from(fallback)
}

/// Opens a directory in Windows Explorer with localized error messages.
/// Call from a background executor, never on GPUI's UI thread.
pub fn open_directory_sync_localized(path: &Path, lang: ResolvedLanguage) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        let normalized = normalize_shell_path(path);
        if shell_execute_sync(&normalized, Some("open")).is_ok() {
            return Ok(());
        }
        let explorer = resolve_system_binary(&["explorer.exe"], "explorer.exe");
        std::process::Command::new(explorer)
            .arg(&normalized)
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map(|_| ())
            .map_err(|e| {
                let err_s = e.to_string();
                i18n::t_fmt(lang, MsgKey::HostTrayErrOpenFolder, &[("error", &err_s)])
            })
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (path, lang);
        Ok(())
    }
}

/// Returns `true` if Windows has a real registered handler for `path`'s extension (ignoring
/// `HKCR\Unknown` / `OpenWith.exe` fallbacks) so unassociated `.log` files go straight to
/// `notepad.exe` instead of popping up the "How do you want to open this file?" picker.
#[cfg(target_os = "windows")]
fn has_registered_file_association(path: &Path) -> bool {
    use windows::Win32::UI::Shell::{
        ASSOCF_INIT_IGNOREUNKNOWN, ASSOCSTR_EXECUTABLE, AssocQueryStringW,
    };
    use windows::core::{PCWSTR, PWSTR};

    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    let dot_ext: Vec<u16> = format!(".{ext}")
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut buf = [0u16; 512];
    let mut len = buf.len() as u32;
    let hr = unsafe {
        AssocQueryStringW(
            ASSOCF_INIT_IGNOREUNKNOWN,
            ASSOCSTR_EXECUTABLE,
            PCWSTR(dot_ext.as_ptr()),
            PCWSTR::null(),
            Some(PWSTR(buf.as_mut_ptr())),
            &mut len,
        )
    };
    if hr.is_err() {
        return false;
    }
    let nul_pos = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let exe = String::from_utf16_lossy(&buf[..nul_pos]);
    !exe.is_empty() && !exe.to_ascii_lowercase().ends_with("openwith.exe")
}

#[cfg(target_os = "windows")]
fn explorer_select_raw_arg(path: &Path) -> String {
    let normalized = normalize_shell_path(path);
    // Explorer expects `/select,"<path>"` (unquoted flag + quoted path) so paths containing spaces
    // select the target file instead of falling back to the Documents folder.
    let mut sanitized = normalized.to_string_lossy().replace('"', "");
    // Trim non-root trailing backslashes so `"<path>\"` cannot escape the closing quote.
    while sanitized.ends_with('\\') && sanitized.len() > 3 && !sanitized.ends_with(r":\") {
        sanitized.pop();
    }
    // If a drive root like `C:\` still ends with `\`, double trailing backslashes per
    // Windows `CommandLineToArgvW` quoting rules so the closing quote stays a delimiter.
    if sanitized.ends_with('\\') {
        let trailing = sanitized.bytes().rev().take_while(|&b| b == b'\\').count();
        for _ in 0..trailing {
            sanitized.push('\\');
        }
    }
    format!("/select,\"{sanitized}\"")
}

/// Opens a text/log file using the user's configured handler (default verb via STA
/// `ShellExecuteExW`), falling back to `notepad.exe` if `.log` is unassociated and finally to
/// `explorer.exe /select,"<path>"`, with localized error messages. Call from a background
/// executor, never on GPUI's UI thread.
pub fn open_log_file_sync_localized(path: &Path, lang: ResolvedLanguage) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        let normalized = normalize_shell_path(path);
        if has_registered_file_association(&normalized)
            && shell_execute_sync(&normalized, None).is_ok()
        {
            return Ok(());
        }
        let notepad = resolve_system_binary(&["System32", "notepad.exe"], "notepad.exe");
        if std::process::Command::new(notepad)
            .arg(&normalized)
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .is_ok()
        {
            return Ok(());
        }
        let explorer = resolve_system_binary(&["explorer.exe"], "explorer.exe");
        std::process::Command::new(explorer)
            .raw_arg(explorer_select_raw_arg(&normalized))
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map(|_| ())
            .map_err(|e| {
                let err_s = e.to_string();
                i18n::t_fmt(lang, MsgKey::HostTrayErrOpenLog, &[("error", &err_s)])
            })
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (path, lang);
        Ok(())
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
    use super::{TrayAction, TraySharedState, build_tray_menu_labels};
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
    const MENU_CHECK_UPDATES: usize = 1007;
    const MENU_COPY_PAIRING_LINK: usize = 1008;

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

    pub(super) fn write_tip_utf16(dst: &mut [u16; 128], text: &str) {
        dst.fill(0);
        let mut idx = 0usize;
        let mut buf = [0u16; 2];
        for ch in text.chars() {
            let units = ch.encode_utf16(&mut buf);
            if idx + units.len() > 127 {
                break;
            }
            dst[idx..idx + units.len()].copy_from_slice(units);
            idx += units.len();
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

    fn to_wide_nul(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    unsafe fn show_context_menu(hwnd: HWND, ctx: &TrayContext) {
        let Ok(menu) = (unsafe { CreatePopupMenu() }) else {
            return;
        };
        let is_connected = ctx.connected.load(Ordering::Relaxed);
        let is_service = ctx.service_mode.load(Ordering::Relaxed);
        let (update_ver, lang) = ctx
            .state
            .lock()
            .ok()
            .map(|s| (s.available_update_version.clone(), s.language))
            .unwrap_or((None, versyxdesk_core::i18n::ResolvedLanguage::ENGLISH));
        let labels = build_tray_menu_labels(lang, update_ver.as_deref(), is_service);
        let open_w = to_wide_nul(&labels.open);
        let copy_pairing_w = to_wide_nul(&labels.copy_pairing);
        let copy_addr_w = to_wide_nul(&labels.copy_addr);
        let copy_token_w = to_wide_nul(&labels.copy_token);
        let open_transfers_w = to_wide_nul(&labels.open_transfers);
        let updates_w = to_wide_nul(&labels.updates);
        let disconnect_w = to_wide_nul(&labels.disconnect);
        let quit_w = to_wide_nul(&labels.quit);
        unsafe {
            let _ = AppendMenuW(menu, MF_STRING, MENU_SHOW, PCWSTR(open_w.as_ptr()));
            let _ = SetMenuDefaultItem(menu, MENU_SHOW as u32, 0);
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(
                menu,
                MF_STRING,
                MENU_COPY_PAIRING_LINK,
                PCWSTR(copy_pairing_w.as_ptr()),
            );
            let _ = AppendMenuW(menu, MF_STRING, MENU_COPY_ADDR, PCWSTR(copy_addr_w.as_ptr()));
            let _ = AppendMenuW(menu, MF_STRING, MENU_COPY_TOKEN, PCWSTR(copy_token_w.as_ptr()));
            let _ = AppendMenuW(
                menu,
                MF_STRING,
                MENU_OPEN_TRANSFERS,
                PCWSTR(open_transfers_w.as_ptr()),
            );
            let _ = AppendMenuW(
                menu,
                MF_STRING,
                MENU_CHECK_UPDATES,
                PCWSTR(updates_w.as_ptr()),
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
                PCWSTR(disconnect_w.as_ptr()),
            );
            let _ = AppendMenuW(menu, MF_STRING, MENU_QUIT, PCWSTR(quit_w.as_ptr()));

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
                    if cmd == MENU_CHECK_UPDATES {
                        unsafe { restore_main_window(ctx) };
                        if let Ok(st) = ctx.state.lock() {
                            let _ = st.tx.send(TrayAction::OpenUpdates);
                        }
                        return LRESULT(0);
                    }
                    let action = match cmd {
                        MENU_COPY_PAIRING_LINK => Some(TrayAction::CopyPairingLink),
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

#[cfg(all(test, target_os = "windows"))]
mod tests {
    use super::{
        TraySharedState, TrayTooltipKind, build_tray_menu_labels, explorer_select_raw_arg,
        format_tray_tooltip, format_update_menu_label, format_update_menu_label_for_lang,
        has_registered_file_association, normalize_shell_path, resolve_system_binary,
        update_tray_language_state, win_tray::write_tip_utf16,
    };
    use std::path::Path;
    use std::sync::atomic::AtomicIsize;
    use std::sync::{Arc, Mutex};
    use tokio::sync::mpsc;
    use versyxdesk_core::i18n::{Locale, ResolvedLanguage};

    #[test]
    fn registered_association_check_distinguishes_known_and_unknown_extensions() {
        assert!(has_registered_file_association(Path::new("notes.txt")));
        assert!(!has_registered_file_association(Path::new(
            "file.versyxdesk_unassociated_ext_test"
        )));
        assert!(!has_registered_file_association(Path::new("no_extension")));
    }

    #[test]
    fn normalize_shell_path_handles_forward_slashes_relative_and_verbatim_paths() {
        assert_eq!(
            normalize_shell_path(Path::new("C:/ProgramData/VersyxDesk-Host/host.log")),
            Path::new(r"C:\ProgramData\VersyxDesk-Host\host.log")
        );
        assert_eq!(
            normalize_shell_path(Path::new(r"\\?\C:\ProgramData\VersyxDesk-Host\host.log")),
            Path::new(r"C:\ProgramData\VersyxDesk-Host\host.log")
        );
        assert_eq!(
            normalize_shell_path(Path::new(r"\\?\UNC\fileserver\share\VersyxDesk-Host\host.log")),
            Path::new(r"\\fileserver\share\VersyxDesk-Host\host.log")
        );
        // Mixed-slash and lowercase UNC verbatim inputs must also strip the verbatim prefix and collapse `..`.
        assert_eq!(
            normalize_shell_path(Path::new(r"\\?\UNC/fileserver/share/a/../host.log")),
            Path::new(r"\\fileserver\share\host.log")
        );
        assert_eq!(
            normalize_shell_path(Path::new(r"\\?\unc\fileserver\share\host.log")),
            Path::new(r"\\fileserver\share\host.log")
        );
        assert_eq!(
            normalize_shell_path(Path::new("//?/C:/ProgramData/sub/../VersyxDesk-Host/host.log")),
            Path::new(r"C:\ProgramData\VersyxDesk-Host\host.log")
        );
        // Bare drive device paths (`\\?\C:`) must not be turned into drive-relative `C:`.
        assert_eq!(
            normalize_shell_path(Path::new(r"\\?\C:")),
            Path::new(r"\\?\C:")
        );
        // Empty path stays empty rather than resolving to CWD.
        assert_eq!(normalize_shell_path(Path::new("")), Path::new(""));

        let rel = normalize_shell_path(Path::new("logs/sub/../service-host.log"));
        assert!(rel.is_absolute());
        let rel_str = rel.to_string_lossy();
        assert!(!rel_str.contains('/'), "unexpected forward slash: {rel_str}");
        assert!(
            !rel_str.starts_with(r"\\?\"),
            "unexpected verbatim prefix: {rel_str}"
        );
        assert!(rel_str.ends_with(r"\logs\service-host.log"));
    }

    #[test]
    fn explorer_select_raw_arg_quotes_only_normalized_path() {
        assert_eq!(
            explorer_select_raw_arg(Path::new(r"C:\ProgramData\VersyxDesk-Host\host.log")),
            r#"/select,"C:\ProgramData\VersyxDesk-Host\host.log""#
        );
        assert_eq!(
            explorer_select_raw_arg(Path::new(
                r"C:\Users\Jane Doe\AppData\Local\VersyxDesk-Host\service-host.log"
            )),
            r#"/select,"C:\Users\Jane Doe\AppData\Local\VersyxDesk-Host\service-host.log""#
        );
        assert_eq!(
            explorer_select_raw_arg(Path::new("C:/Temp/VersyxDesk Host/host.log")),
            r#"/select,"C:\Temp\VersyxDesk Host\host.log""#
        );
        assert_eq!(
            explorer_select_raw_arg(Path::new(r"\\?\C:\Temp\host.log")),
            r#"/select,"C:\Temp\host.log""#
        );
        assert_eq!(
            explorer_select_raw_arg(Path::new(r"\\?\UNC\server\share\host.log")),
            r#"/select,"\\server\share\host.log""#
        );
        assert_eq!(
            explorer_select_raw_arg(Path::new(r"C:\Temp\VersyxDesk Host\")),
            r#"/select,"C:\Temp\VersyxDesk Host""#
        );
        assert_eq!(
            explorer_select_raw_arg(Path::new(r"C:\")),
            r#"/select,"C:\\""#
        );

        let rel_arg = explorer_select_raw_arg(Path::new("relative/dir/host.log"));
        let quoted_path = rel_arg
            .strip_prefix("/select,")
            .expect("must start with /select,");
        assert!(quoted_path.starts_with('"') && quoted_path.ends_with('"'));
        assert!(quoted_path.ends_with(r#"\relative\dir\host.log""#));
        assert!(!quoted_path.contains('/'));
    }

    #[test]
    fn resolve_system_binary_qualifies_known_binaries_and_falls_back() {
        let notepad = resolve_system_binary(&["System32", "notepad.exe"], "notepad.exe");
        assert!(notepad.is_absolute());
        assert!(
            notepad
                .to_string_lossy()
                .to_ascii_lowercase()
                .ends_with(r"\system32\notepad.exe")
        );

        let explorer = resolve_system_binary(&["explorer.exe"], "explorer.exe");
        assert!(explorer.is_absolute());
        assert!(
            explorer
                .to_string_lossy()
                .to_ascii_lowercase()
                .ends_with(r"\explorer.exe")
        );

        let fallback = resolve_system_binary(
            &["System32", "definitely_missing_versyxdesk_bin.exe"],
            "fallback.exe",
        );
        assert_eq!(fallback, Path::new("fallback.exe"));
    }

    #[test]
    fn format_update_menu_label_switches_between_default_and_available() {
        assert_eq!(format_update_menu_label(None), "Check for Updates…");
        assert_eq!(format_update_menu_label(Some("")), "Check for Updates…");
        assert_eq!(format_update_menu_label(Some("  ")), "Check for Updates…");
        assert_eq!(
            format_update_menu_label(Some("0.1.5")),
            "Update Available (v0.1.5)…"
        );
        assert_eq!(
            format_update_menu_label(Some("v0.2.0")),
            "Update Available (v0.2.0)…"
        );
        let pseudo_lbl = format_update_menu_label_for_lang(ResolvedLanguage::pseudo(), None);
        assert!(pseudo_lbl.starts_with('[') && pseudo_lbl.ends_with(']'));
        assert_eq!(
            format_update_menu_label_for_lang(ResolvedLanguage::new(Locale::De), Some("0.1.38")),
            "Update verfügbar (v0.1.38)…"
        );
        assert_eq!(
            format_update_menu_label_for_lang(ResolvedLanguage::new(Locale::Ja), Some("0.1.38")),
            "アップデート利用可能（v0.1.38）…"
        );
        assert_eq!(
            format_update_menu_label_for_lang(ResolvedLanguage::new(Locale::ZhCn), Some("0.1.38")),
            "有可用更新（v0.1.38）…"
        );
        assert_eq!(
            format_update_menu_label_for_lang(ResolvedLanguage::new(Locale::Ko), Some("0.1.38")),
            "업데이트 사용 가능 (v0.1.38)…"
        );
        for (loc, expected_substr) in [
            (Locale::Ja, "待機中"),
            (Locale::ZhCn, "就绪"),
            (Locale::Ko, "준비됨"),
        ] {
            let tip = format_tray_tooltip(
                ResolvedLanguage::new(loc),
                TrayTooltipKind::Ready("192.0.2.10:4685"),
            );
            assert!(
                tip.contains("192.0.2.10:4685") && tip.contains(expected_substr),
                "unexpected {loc:?} tray tooltip: {tip:?}"
            );
        }
        assert_eq!(
            format_tray_tooltip(
                ResolvedLanguage::ENGLISH,
                TrayTooltipKind::Ready("192.0.2.10:4685")
            ),
            "VersyxDesk Host · Ready (192.0.2.10:4685)"
        );
        assert_eq!(
            format_tray_tooltip(
                ResolvedLanguage::ENGLISH,
                TrayTooltipKind::ReadySystem("192.0.2.10:4685")
            ),
            "VersyxDesk Host (SYSTEM) · Ready (192.0.2.10:4685)"
        );
        assert_eq!(
            format_tray_tooltip(ResolvedLanguage::ENGLISH, TrayTooltipKind::PendingKnocks(1)),
            "VersyxDesk Host · 1 incoming connection request awaiting approval"
        );
        assert_eq!(
            format_tray_tooltip(ResolvedLanguage::ENGLISH, TrayTooltipKind::PendingKnocks(3)),
            "VersyxDesk Host · 3 incoming connection requests awaiting approval"
        );
        assert_eq!(
            format_tray_tooltip(ResolvedLanguage::ENGLISH, TrayTooltipKind::ConnectedMany(2)),
            "VersyxDesk Host · 2 clients connected"
        );
        let pseudo_tip = format_tray_tooltip(
            ResolvedLanguage::pseudo(),
            TrayTooltipKind::Ready("192.0.2.10:4685"),
        );
        assert!(pseudo_tip.starts_with('[') && pseudo_tip.ends_with(']'));
        assert!(pseudo_tip.contains("192.0.2.10:4685"));

        let en_menu = build_tray_menu_labels(ResolvedLanguage::ENGLISH, Some("0.2.0"), false);
        assert_eq!(en_menu.open, "Open VersyxDesk Host");
        assert_eq!(en_menu.quit, "Quit VersyxDesk Host");
        assert_eq!(en_menu.updates, "Update Available (v0.2.0)…");

        let svc_menu = build_tray_menu_labels(ResolvedLanguage::ENGLISH, None, true);
        assert_eq!(svc_menu.quit, "Close Host Card (Service Stays On)");
        assert_eq!(svc_menu.updates, "Check for Updates…");

        let ps_menu = build_tray_menu_labels(ResolvedLanguage::pseudo(), Some("0.2.0"), true);
        for item in [
            &ps_menu.open,
            &ps_menu.copy_pairing,
            &ps_menu.copy_addr,
            &ps_menu.copy_token,
            &ps_menu.open_transfers,
            &ps_menu.updates,
            &ps_menu.disconnect,
            &ps_menu.quit,
        ] {
            assert!(
                item.starts_with('[') && item.ends_with(']') && !item.contains('{'),
                "bad pseudo tray label: {item}"
            );
        }
        assert!(ps_menu.updates.contains("0.2.0"));
    }

    #[test]
    fn write_tip_utf16_handles_multiscript_and_surrogate_pair_boundary() {
        let mut dst = [0u16; 128];
        let multi = "VersyxDesk Host · Deutsch · 日本語 · 简体中文 · 한국어 · Українська";
        write_tip_utf16(&mut dst, multi);
        assert_eq!(dst[127], 0);
        let nul = dst.iter().position(|&c| c == 0).unwrap();
        assert_eq!(String::from_utf16(&dst[..nul]).unwrap(), multi);

        // Place a 2-unit UTF-16 surrogate pair (`🚀`, U+1F680) right at unit 126 so naive truncation
        // would leave an unpaired high surrogate at index 126.
        let boundary = format!("{}🚀", "A".repeat(126));
        write_tip_utf16(&mut dst, &boundary);
        assert_eq!(dst[126], 0, "surrogate pair must not be split across index 126/127");
        assert_eq!(dst[127], 0);
        let nul_b = dst.iter().position(|&c| c == 0).unwrap();
        assert_eq!(String::from_utf16(&dst[..nul_b]).unwrap(), "A".repeat(126));
    }

    #[test]
    fn tray_language_state_updates_only_on_actual_change() {
        let (tx, _rx) = mpsc::unbounded_channel();
        let state = Mutex::new(TraySharedState {
            tooltip: "VersyxDesk Host".into(),
            available_update_version: None,
            language: ResolvedLanguage::ENGLISH,
            tx,
            main_hwnd: Arc::new(AtomicIsize::new(0)),
            taskbar_created_msg: 0,
        });

        assert!(!update_tray_language_state(&state, ResolvedLanguage::ENGLISH));
        assert!(update_tray_language_state(
            &state,
            ResolvedLanguage::new(Locale::Ja)
        ));
        assert!(!update_tray_language_state(
            &state,
            ResolvedLanguage::new(Locale::Ja)
        ));
        assert!(update_tray_language_state(&state, ResolvedLanguage::pseudo()));
        assert_eq!(state.lock().unwrap().language, ResolvedLanguage::pseudo());
    }

    #[test]
    fn tray_labels_and_tooltips_encode_cleanly_across_all_8_european_locales() {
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
            for service_mode in [false, true] {
                let menu = build_tray_menu_labels(lang, Some("0.2.0"), service_mode);
                for item in [
                    &menu.open,
                    &menu.copy_pairing,
                    &menu.copy_addr,
                    &menu.copy_token,
                    &menu.open_transfers,
                    &menu.updates,
                    &menu.disconnect,
                    &menu.quit,
                ] {
                    assert!(!item.trim().is_empty(), "{loc:?} empty tray menu item");
                    assert!(!item.contains('{'), "{loc:?} placeholder leak: {item}");
                }
                assert!(menu.updates.contains("0.2.0"));
            }

            for kind in [
                TrayTooltipKind::Ready("192.0.2.10:4685"),
                TrayTooltipKind::ReadySystem("192.0.2.10:4685"),
                TrayTooltipKind::ConnectedSingle {
                    client_name: "DESKTOP-01",
                    ip: "192.0.2.20",
                },
                TrayTooltipKind::PendingKnocks(1),
                TrayTooltipKind::PendingKnocks(3),
                TrayTooltipKind::PendingKnocks(5),
                TrayTooltipKind::ConnectedMany(2),
                TrayTooltipKind::ConnectedMany(5),
            ] {
                let tip = format_tray_tooltip(lang, kind);
                assert!(!tip.contains('{'), "{loc:?} tooltip placeholder leak: {tip}");
                let mut dst = [0xFFFFu16; 128];
                write_tip_utf16(&mut dst, &tip);
                assert_eq!(dst[127], 0);
                let nul = dst.iter().position(|&c| c == 0).unwrap();
                assert_eq!(
                    String::from_utf16(&dst[..nul]).unwrap(),
                    tip,
                    "{loc:?} tooltip unexpectedly truncated past 127 UTF-16 units: {tip}"
                );
            }
        }
    }

    #[test]
    fn tray_labels_and_tooltips_encode_cleanly_across_all_3_cjk_locales() {
        for loc in [Locale::Ja, Locale::ZhCn, Locale::Ko] {
            let lang = ResolvedLanguage::new(loc);
            for service_mode in [false, true] {
                let menu = build_tray_menu_labels(lang, Some("0.2.0"), service_mode);
                for item in [
                    &menu.open,
                    &menu.copy_pairing,
                    &menu.copy_addr,
                    &menu.copy_token,
                    &menu.open_transfers,
                    &menu.updates,
                    &menu.disconnect,
                    &menu.quit,
                ] {
                    assert!(!item.trim().is_empty(), "{loc:?} empty tray menu item");
                    assert!(!item.contains('{'), "{loc:?} placeholder leak: {item}");
                }
                assert!(menu.updates.contains("0.2.0"));
            }

            for kind in [
                TrayTooltipKind::Ready("192.0.2.10:4685"),
                TrayTooltipKind::ReadySystem("192.0.2.10:4685"),
                TrayTooltipKind::ConnectedSingle {
                    client_name: "DESKTOP-01",
                    ip: "192.0.2.20",
                },
                TrayTooltipKind::PendingKnocks(1),
                TrayTooltipKind::PendingKnocks(3),
                TrayTooltipKind::ConnectedMany(2),
            ] {
                let tip = format_tray_tooltip(lang, kind);
                assert!(!tip.contains('{'), "{loc:?} tooltip placeholder leak: {tip}");
                let mut dst = [0xFFFFu16; 128];
                write_tip_utf16(&mut dst, &tip);
                assert_eq!(dst[127], 0);
                let nul = dst.iter().position(|&c| c == 0).unwrap();
                assert_eq!(
                    String::from_utf16(&dst[..nul]).unwrap(),
                    tip,
                    "{loc:?} tooltip unexpectedly truncated past 127 UTF-16 units: {tip}"
                );
            }
        }
    }
}
