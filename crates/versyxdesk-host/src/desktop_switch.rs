use std::path::{Path, PathBuf};

/// Tracks and follows the active Windows input desktop (`Default`, `Winlogon` for UAC/Lock Screen,
/// `Screen-saver`) on a dedicated non-GUI thread (capture, input injection, or clipboard).
///
/// When running as `NT AUTHORITY\SYSTEM` inside the active console session, calling
/// `sync_to_input_desktop()` attaches the calling thread to whichever desktop is currently visible
/// so DXGI/GDI capture and `SendInput` work seamlessly across UAC prompts and the Lock/Login screen.
pub struct InputDesktopTracker {
    current_name: String,
    #[cfg(target_os = "windows")]
    current_handle: Option<windows::Win32::System::StationsAndDesktops::HDESK>,
}

impl Default for InputDesktopTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl InputDesktopTracker {
    pub fn new() -> Self {
        Self {
            current_name: String::new(),
            #[cfg(target_os = "windows")]
            current_handle: None,
        }
    }

    pub fn current_desktop_name(&self) -> &str {
        if self.current_name.is_empty() {
            "Default"
        } else {
            &self.current_name
        }
    }

    pub fn is_secure_desktop(&self) -> bool {
        self.current_name.eq_ignore_ascii_case("Winlogon")
    }

    /// Checks the currently active input desktop and switches the calling thread onto it if needed.
    /// Returns `Ok(true)` if the desktop changed (meaning DXGI/GDI capture should reinitialize),
    /// `Ok(false)` if still on the same desktop, or `Err` if the desktop could not be opened
    /// (normal for unprivileged user processes while Windows is on the Secure Desktop).
    pub fn sync_to_input_desktop(&mut self) -> Result<bool, String> {
        #[cfg(target_os = "windows")]
        {
            use windows::Win32::System::StationsAndDesktops::{
                CloseDesktop, DESKTOP_ACCESS_FLAGS, DESKTOP_CONTROL_FLAGS, OpenInputDesktop,
                SetThreadDesktop,
            };

            const ACCESS: u32 = 0x01FF; // DESKTOP_READOBJECTS | CREATEWINDOW | CREATEMENU | HOOKCONTROL | JOURNALRECORD | JOURNALPLAYBACK | ENUMERATE | WRITEOBJECTS | SWITCHDESKTOP

            let hdesk = unsafe {
                OpenInputDesktop(
                    DESKTOP_CONTROL_FLAGS(0),
                    false,
                    DESKTOP_ACCESS_FLAGS(ACCESS),
                )
            }
                .map_err(|e| format!("OpenInputDesktop failed: {e}"))?;

            let name = get_desktop_name(hdesk).unwrap_or_else(|| "Default".to_string());
            if !self.current_name.is_empty() && name.eq_ignore_ascii_case(&self.current_name) {
                unsafe {
                    let _ = CloseDesktop(hdesk);
                }
                return Ok(false);
            }

            if let Err(err) = unsafe { SetThreadDesktop(hdesk) } {
                unsafe {
                    let _ = CloseDesktop(hdesk);
                }
                return Err(format!("SetThreadDesktop({name}) failed: {err}"));
            }

            if let Some(prev) = self.current_handle.replace(hdesk) {
                unsafe {
                    let _ = CloseDesktop(prev);
                }
            }
            let changed = !self.current_name.is_empty();
            self.current_name = name;
            Ok(changed)
        }

        #[cfg(not(target_os = "windows"))]
        {
            Ok(false)
        }
    }
}

#[cfg(target_os = "windows")]
impl Drop for InputDesktopTracker {
    fn drop(&mut self) {
        if let Some(h) = self.current_handle.take() {
            unsafe {
                let _ = windows::Win32::System::StationsAndDesktops::CloseDesktop(h);
            }
        }
    }
}

#[cfg(target_os = "windows")]
fn get_desktop_name(
    hdesk: windows::Win32::System::StationsAndDesktops::HDESK,
) -> Option<String> {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::StationsAndDesktops::{GetUserObjectInformationW, UOI_NAME};

    let mut buf = [0u16; 128];
    let mut needed: u32 = 0;
    let ok = unsafe {
        GetUserObjectInformationW(
            HANDLE(hdesk.0),
            UOI_NAME,
            Some(buf.as_mut_ptr() as *mut core::ffi::c_void),
            (buf.len() * 2) as u32,
            Some(&mut needed),
        )
    };
    if ok.is_err() {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..len]))
}

/// Non-mutating, fail-closed check for whether the active Windows input desktop is currently a
/// Secure Desktop (e.g. `Winlogon` for UAC / Lock Screen, or `Screen-saver`).
///
/// Unlike `InputDesktopTracker::sync_to_input_desktop()`, this helper NEVER calls
/// `SetThreadDesktop`, so it is safe to call from reusable `tokio::task::spawn_blocking` pool
/// threads without leaving them attached to another desktop. If `OpenInputDesktop` fails (such as
/// `ERROR_ACCESS_DENIED` for an unelevated standalone host during UAC or Lock Screen), it fails
/// **closed** (`true`).
pub fn is_input_desktop_secure() -> bool {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::System::StationsAndDesktops::{
            CloseDesktop, DESKTOP_ACCESS_FLAGS, DESKTOP_CONTROL_FLAGS, OpenInputDesktop,
        };

        const DESKTOP_READOBJECTS: u32 = 0x0001;
        let Ok(hdesk) = (unsafe {
            OpenInputDesktop(
                DESKTOP_CONTROL_FLAGS(0),
                false,
                DESKTOP_ACCESS_FLAGS(DESKTOP_READOBJECTS),
            )
        }) else {
            return true;
        };
        let name = get_desktop_name(hdesk);
        unsafe {
            let _ = CloseDesktop(hdesk);
        }
        match name {
            Some(n) => !n.eq_ignore_ascii_case("Default"),
            None => true,
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

/// Triggers the real Windows Secure Attention Sequence (`Ctrl+Alt+Del`) via `sas.dll!SendSAS(FALSE)`.
/// Works when running as a `SYSTEM` service/worker with `SoftwareSASGeneration` enabled.
pub fn send_sas_ctrl_alt_del() -> bool {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::Foundation::FreeLibrary;
        use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
        use windows::core::{BOOL, s, w};

        type SendSasFn = unsafe extern "system" fn(BOOL);
        unsafe {
            let Ok(hmod) = LoadLibraryW(w!("sas.dll")) else {
                return false;
            };
            let proc = GetProcAddress(hmod, s!("SendSAS"));
            let invoked = if let Some(f) = proc {
                let send_sas: SendSasFn = core::mem::transmute(f);
                send_sas(BOOL(0)); // AsUser = FALSE (service / SYSTEM worker)
                true
            } else {
                false
            };
            let _ = FreeLibrary(hmod);
            invoked
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

/// Returns `true` when the current process is running as `NT AUTHORITY\SYSTEM`.
pub fn is_running_as_system() -> bool {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::Foundation::{CloseHandle, HANDLE};
        use windows::Win32::Security::{
            GetTokenInformation, IsWellKnownSid, TOKEN_QUERY, TOKEN_USER, TokenUser,
            WinLocalSystemSid,
        };
        use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

        unsafe {
            let mut token = HANDLE::default();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
                return false;
            }
            let mut needed = 0u32;
            let _ = GetTokenInformation(token, TokenUser, None, 0, &mut needed);
            if needed == 0 {
                let _ = CloseHandle(token);
                return false;
            }
            let mut buf = vec![0u8; needed as usize];
            let ok = GetTokenInformation(
                token,
                TokenUser,
                Some(buf.as_mut_ptr() as *mut core::ffi::c_void),
                needed,
                &mut needed,
            )
            .is_ok();
            let is_sys = if ok {
                let user = &*(buf.as_ptr() as *const TOKEN_USER);
                IsWellKnownSid(user.User.Sid, WinLocalSystemSid).as_bool()
            } else {
                false
            };
            let _ = CloseHandle(token);
            is_sys
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

/// Returns `true` when the current process is running as `NT AUTHORITY\SYSTEM` OR as an
/// elevated member of `BUILTIN\Administrators` (guards against `EnableLUA=0` where standard users
/// report `TokenIsElevated != 0`).
pub fn is_elevated_admin() -> bool {
    #[cfg(target_os = "windows")]
    {
        if is_running_as_system() {
            return true;
        }

        use windows::Win32::Foundation::{CloseHandle, HANDLE};
        use windows::Win32::Security::{
            CheckTokenMembership, CreateWellKnownSid, GetTokenInformation, PSID,
            SECURITY_MAX_SID_SIZE, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation,
            WinBuiltinAdministratorsSid,
        };
        use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
        use windows::core::BOOL;

        unsafe {
            let mut token = HANDLE::default();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
                return false;
            }
            let mut elev = TOKEN_ELEVATION::default();
            let mut ret_len = 0u32;
            let elev_ok = GetTokenInformation(
                token,
                TokenElevation,
                Some(&mut elev as *mut TOKEN_ELEVATION as *mut core::ffi::c_void),
                core::mem::size_of::<TOKEN_ELEVATION>() as u32,
                &mut ret_len,
            )
            .is_ok();
            let _ = CloseHandle(token);
            if !elev_ok || elev.TokenIsElevated == 0 {
                return false;
            }

            let mut sid_buf = [0u8; SECURITY_MAX_SID_SIZE as usize];
            let mut sid_size = sid_buf.len() as u32;
            let admin_sid = PSID(sid_buf.as_mut_ptr() as *mut core::ffi::c_void);
            if CreateWellKnownSid(
                WinBuiltinAdministratorsSid,
                None,
                Some(admin_sid),
                &mut sid_size,
            )
            .is_err()
            {
                return false;
            }
            let mut is_member = BOOL(0);
            CheckTokenMembership(None, admin_sid, &mut is_member).is_ok() && is_member.as_bool()
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

/// Returns the active interactive Windows console session ID, or `None` when headless / no
/// active console session is attached.
pub fn active_console_session_id() -> Option<u32> {
    #[cfg(target_os = "windows")]
    {
        let sid = unsafe { windows::Win32::System::RemoteDesktop::WTSGetActiveConsoleSessionId() };
        if sid == 0xFFFF_FFFF { None } else { Some(sid) }
    }
    #[cfg(not(target_os = "windows"))]
    {
        None
    }
}

/// Returns `true` when the current process token holds `SeShutdownPrivilege` (required for
/// remote Sleep and Restart; always present under `SYSTEM` service mode, often absent for
/// unelevated standalone sessions).
pub fn has_shutdown_privilege() -> bool {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::Foundation::{CloseHandle, HANDLE, LUID};
        use windows::Win32::Security::{
            GetTokenInformation, LookupPrivilegeValueW, SE_SHUTDOWN_NAME, TOKEN_QUERY,
            TokenPrivileges,
        };
        use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
        use windows::core::PCWSTR;

        unsafe {
            let mut token = HANDLE::default();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
                return false;
            }
            let mut target_luid = LUID::default();
            if LookupPrivilegeValueW(PCWSTR::null(), SE_SHUTDOWN_NAME, &mut target_luid).is_err() {
                let _ = CloseHandle(token);
                return false;
            }
            let mut needed = 0u32;
            let _ = GetTokenInformation(token, TokenPrivileges, None, 0, &mut needed);
            if (needed as usize) < core::mem::size_of::<u32>() {
                let _ = CloseHandle(token);
                return false;
            }
            // Allocate `Vec<u32>` so the buffer satisfies `TOKEN_PRIVILEGES` / `LUID_AND_ATTRIBUTES`
            // 4-byte alignment, and validate byte bounds before slicing `Privileges`.
            let word_len = (needed as usize).div_ceil(core::mem::size_of::<u32>());
            let mut buf = vec![0u32; word_len];
            let buf_bytes = (word_len * core::mem::size_of::<u32>()) as u32;
            let ok = GetTokenInformation(
                token,
                TokenPrivileges,
                Some(buf.as_mut_ptr() as *mut core::ffi::c_void),
                buf_bytes,
                &mut needed,
            )
            .is_ok();
            let _ = CloseHandle(token);
            if !ok || (needed as usize) < core::mem::size_of::<u32>() {
                return false;
            }
            let count = buf[0] as usize;
            let req_bytes = match count
                .checked_mul(core::mem::size_of::<windows::Win32::Security::LUID_AND_ATTRIBUTES>())
                .and_then(|n| n.checked_add(core::mem::size_of::<u32>()))
            {
                Some(n) if n <= (needed as usize).min(buf_bytes as usize) => n,
                _ => return false,
            };
            let _ = req_bytes;
            let privs_ptr = buf.as_ptr().add(1) as *const windows::Win32::Security::LUID_AND_ATTRIBUTES;
            let privs = core::slice::from_raw_parts(privs_ptr, count);
            privs
                .iter()
                .any(|p| p.Luid.LowPart == target_luid.LowPart && p.Luid.HighPart == target_luid.HighPart)
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

/// Resolves `Desktop\VersyxDesk Transfers` for the active interactive console user when running
/// inside a `SYSTEM` session worker. Falls back to `Public\Desktop\VersyxDesk Transfers` when
/// no interactive user is signed in yet (e.g. Windows login screen).
pub fn resolve_active_user_transfers_dir() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::Foundation::{CloseHandle, HANDLE};
        use windows::Win32::System::Com::CoTaskMemFree;
        use windows::Win32::System::RemoteDesktop::{
            WTSGetActiveConsoleSessionId, WTSQueryUserToken,
        };
        use windows::Win32::UI::Shell::{FOLDERID_Desktop, KF_FLAG_DEFAULT, SHGetKnownFolderPath};

        unsafe {
            let sid = WTSGetActiveConsoleSessionId();
            if sid != 0xFFFF_FFFF {
                let mut user_token = HANDLE::default();
                if WTSQueryUserToken(sid, &mut user_token).is_ok() {
                    let known =
                        SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT, Some(user_token));
                    let _ = CloseHandle(user_token);
                    if let Ok(pwstr) = known {
                        let desktop_str = pwstr.to_string().ok();
                        CoTaskMemFree(Some(pwstr.0 as *const core::ffi::c_void));
                        if let Some(d) = desktop_str {
                            let trimmed = d.trim();
                            if !trimmed.is_empty() {
                                return Some(PathBuf::from(trimmed).join("VersyxDesk Transfers"));
                            }
                        }
                    }
                }
            }
        }

        if let Ok(public) = std::env::var("PUBLIC") {
            let trimmed = public.trim();
            if !trimmed.is_empty() {
                return Some(
                    PathBuf::from(trimmed)
                        .join("Desktop")
                        .join("VersyxDesk Transfers"),
                );
            }
        }
        None
    }

    #[cfg(not(target_os = "windows"))]
    {
        None
    }
}

/// Locks a service data directory (`%ProgramData%\VersyxDesk-Host`) and all regular descendants
/// to `SYSTEM` + `Administrators` only via direct Win32 `SetNamedSecurityInfoW` (Protected DACL,
/// zero external `icacls` subprocesses, fails closed on error or planted reparse points).
pub fn restrict_service_data_dir(path: &Path) -> std::io::Result<()> {
    versyxdesk_core::store::config::restrict_dir_tree_to_system_admins(path)
        .map_err(std::io::Error::other)
}

/// Thread-local RAII guard (`!Send`) that impersonates the active interactive Windows console user
/// when `versyxdesk-host` is running as `NT AUTHORITY\SYSTEM`, reverting via `RevertToSelf()` on
/// drop. Always construct inside `spawn_blocking` (never across `.await` points) so transfer I/O
/// in a user-writable Desktop folder enforces the signed-in user's ACLs instead of `SYSTEM`.
pub struct ActiveUserImpersonationGuard {
    impersonating: bool,
    _not_send: std::marker::PhantomData<*const ()>,
}

impl ActiveUserImpersonationGuard {
    /// Impersonates the active interactive console user when running as `SYSTEM`.
    /// - In standalone non-SYSTEM mode: returns a no-op guard (`Ok`).
    /// - In `SYSTEM` mode when an interactive user is signed in: impersonates their token (`Ok`).
    /// - In `SYSTEM` mode when no interactive user is signed in: fails closed unless `transfers_dir`
    ///   is strictly inside the hardened `SYSTEM`/`Administrators`-only service data directory
    ///   (`%ProgramData%\VersyxDesk-Host`), never writing as `SYSTEM` into `Public\Desktop` or
    ///   any user profile folder.
    pub fn enter_for_transfers_dir(transfers_dir: &Path) -> Result<Self, String> {
        #[cfg(target_os = "windows")]
        {
            if !is_running_as_system() {
                return Ok(Self {
                    impersonating: false,
                    _not_send: std::marker::PhantomData,
                });
            }

            use windows::Win32::Foundation::{CloseHandle, HANDLE};
            use windows::Win32::Security::ImpersonateLoggedOnUser;
            use windows::Win32::System::RemoteDesktop::{
                WTSGetActiveConsoleSessionId, WTSQueryUserToken,
            };

            let sid = unsafe { WTSGetActiveConsoleSessionId() };
            if sid != 0xFFFF_FFFF {
                let mut token = HANDLE::default();
                if unsafe { WTSQueryUserToken(sid, &mut token) }.is_ok() {
                    let imp_res = unsafe { ImpersonateLoggedOnUser(token) };
                    let _ = unsafe { CloseHandle(token) };
                    imp_res.map_err(|e| format!("Failed impersonating active console user: {e}"))?;
                    return Ok(Self {
                        impersonating: true,
                        _not_send: std::marker::PhantomData,
                    });
                }
            }

            // No active interactive console user signed in (e.g. Lock Screen before sign-in):
            // NEVER write as `NT AUTHORITY\SYSTEM` into user-writable locations like
            // `Public\Desktop` or another user's profile (junction/hardlink escalation risk).
            // Fail closed unless `transfers_dir` is strictly inside the hardened
            // `SYSTEM`/`Administrators`-only service data directory (`%ProgramData%\VersyxDesk-Host`).
            let service_dir = std::path::absolute(crate::service::service_data_dir())
                .unwrap_or_else(|_| crate::service::service_data_dir());
            let normalized = std::path::absolute(transfers_dir)
                .unwrap_or_else(|_| transfers_dir.to_path_buf());
            let clean_lower = |p: &Path| {
                let mut s = p.to_string_lossy().replace('/', "\\").to_ascii_lowercase();
                if let Some(stripped) = s.strip_prefix(r"\\?\") {
                    s = stripped.to_string();
                }
                s.trim_end_matches('\\').to_string()
            };
            let target_lower = clean_lower(&normalized);
            let svc_lower = clean_lower(&service_dir);
            let is_hardened_service_dir = !svc_lower.is_empty()
                && (target_lower == svc_lower
                    || target_lower.starts_with(&format!("{svc_lower}\\")));
            if !is_hardened_service_dir {
                return Err(
                    "No interactive Windows user is signed in on the host. Sign in before transferring files."
                        .into(),
                );
            }
            Ok(Self {
                impersonating: false,
                _not_send: std::marker::PhantomData,
            })
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = transfers_dir;
            Ok(Self {
                impersonating: false,
                _not_send: std::marker::PhantomData,
            })
        }
    }

    /// Strictly impersonates the active signed-in interactive Windows console user when running
    /// as `NT AUTHORITY\SYSTEM`, failing closed whenever no interactive user is signed in.
    /// Used by opt-in Remote File Browser operations and custom-directory transfers so arbitrary
    /// host paths are NEVER browsed, read, created, renamed, or deleted as `SYSTEM`.
    pub fn enter_for_interactive_user() -> Result<Self, String> {
        #[cfg(target_os = "windows")]
        {
            if !is_running_as_system() {
                return Ok(Self {
                    impersonating: false,
                    _not_send: std::marker::PhantomData,
                });
            }

            use windows::Win32::Foundation::{CloseHandle, HANDLE};
            use windows::Win32::Security::ImpersonateLoggedOnUser;
            use windows::Win32::System::RemoteDesktop::{
                WTSGetActiveConsoleSessionId, WTSQueryUserToken,
            };

            let sid = unsafe { WTSGetActiveConsoleSessionId() };
            if sid == 0xFFFF_FFFF {
                return Err(
                    "No interactive Windows user is signed in on the host. Sign in before accessing host files."
                        .into(),
                );
            }
            let mut token = HANDLE::default();
            unsafe { WTSQueryUserToken(sid, &mut token) }.map_err(|_| {
                "No interactive Windows user is signed in on the host. Sign in before accessing host files."
                    .to_string()
            })?;
            let imp_res = unsafe { ImpersonateLoggedOnUser(token) };
            let _ = unsafe { CloseHandle(token) };
            imp_res.map_err(|e| format!("Failed impersonating active console user: {e}"))?;
            Ok(Self {
                impersonating: true,
                _not_send: std::marker::PhantomData,
            })
        }
        #[cfg(not(target_os = "windows"))]
        {
            Ok(Self {
                impersonating: false,
                _not_send: std::marker::PhantomData,
            })
        }
    }
}

impl Drop for ActiveUserImpersonationGuard {
    fn drop(&mut self) {
        #[cfg(target_os = "windows")]
        if self.impersonating {
            let _ = unsafe { windows::Win32::Security::RevertToSelf() };
        }
    }
}

#[cfg(target_os = "windows")]
fn enable_process_privilege(privilege_name: windows::core::PCWSTR, label: &str) -> Result<(), String> {
    use windows::Win32::Foundation::{CloseHandle, ERROR_NOT_ALL_ASSIGNED, GetLastError, HANDLE, LUID};
    use windows::Win32::Security::{
        AdjustTokenPrivileges, LookupPrivilegeValueW, SE_PRIVILEGE_ENABLED,
        TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
    };
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    use windows::core::PCWSTR;

    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
            &mut token,
        )
        .map_err(|e| format!("OpenProcessToken failed: {e}"))?;

        let mut luid = LUID::default();
        let lookup_res = LookupPrivilegeValueW(PCWSTR::null(), privilege_name, &mut luid);
        if let Err(e) = lookup_res {
            let _ = CloseHandle(token);
            return Err(format!("LookupPrivilegeValueW({label}) failed: {e}"));
        }

        let mut tp = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            ..Default::default()
        };
        tp.Privileges[0].Luid = luid;
        tp.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;

        let adjust_res = AdjustTokenPrivileges(token, false, Some(&tp), 0, None, None);
        let last_err = GetLastError();
        let _ = CloseHandle(token);
        adjust_res.map_err(|e| format!("AdjustTokenPrivileges({label}) failed: {e}"))?;
        if last_err == ERROR_NOT_ALL_ASSIGNED {
            return Err(format!("Process does not hold {label}."));
        }
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn enable_shutdown_privilege() -> Result<(), String> {
    enable_process_privilege(
        windows::Win32::Security::SE_SHUTDOWN_NAME,
        "SeShutdownPrivilege",
    )
    .map_err(|err| {
        if !is_running_as_system() {
            format!(
                "{err} Install the VersyxDeskHost SYSTEM service (or run elevated) to allow remote Sleep & Restart."
            )
        } else {
            err
        }
    })
}

#[cfg(target_os = "windows")]
pub(crate) fn enable_token_spawn_privileges() {
    use windows::Win32::Security::{
        SE_ASSIGNPRIMARYTOKEN_NAME, SE_INCREASE_QUOTA_NAME, SE_TCB_NAME,
    };
    let _ = enable_process_privilege(SE_TCB_NAME, "SeTcbPrivilege");
    let _ = enable_process_privilege(
        SE_ASSIGNPRIMARYTOKEN_NAME,
        "SeAssignPrimaryTokenPrivilege",
    );
    let _ = enable_process_privilege(SE_INCREASE_QUOTA_NAME, "SeIncreaseQuotaPrivilege");
}

#[cfg(target_os = "windows")]
pub(crate) fn resolve_system32_dir() -> PathBuf {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{FOLDERID_System, KF_FLAG_DEFAULT, SHGetKnownFolderPath};

    unsafe {
        if let Ok(pwstr) = SHGetKnownFolderPath(&FOLDERID_System, KF_FLAG_DEFAULT, None) {
            let resolved = pwstr.to_string().ok();
            CoTaskMemFree(Some(pwstr.0 as *const core::ffi::c_void));
            if let Some(dir) = resolved.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
                return PathBuf::from(dir);
            }
        }
    }
    PathBuf::from(r"C:\Windows\System32")
}

#[cfg(target_os = "windows")]
pub(crate) fn resolve_program_files_dir() -> PathBuf {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{
        FOLDERID_ProgramFiles, KF_FLAG_DEFAULT, SHGetKnownFolderPath,
    };

    unsafe {
        if let Ok(pwstr) = SHGetKnownFolderPath(&FOLDERID_ProgramFiles, KF_FLAG_DEFAULT, None) {
            let resolved = pwstr.to_string().ok();
            CoTaskMemFree(Some(pwstr.0 as *const core::ffi::c_void));
            if let Some(dir) = resolved.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
                return PathBuf::from(dir);
            }
        }
    }
    PathBuf::from(r"C:\Program Files")
}

/// Resolves the active interactive user's profile directory (`%USERPROFILE%`).
/// Under `SYSTEM` service mode, queries `WTSQueryUserToken` + `SHGetKnownFolderPath(FOLDERID_Profile)`
/// and returns `None` if no interactive user is signed in (fail-closed).
pub fn resolve_interactive_user_profile_dir() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::Foundation::{CloseHandle, HANDLE};
        use windows::Win32::System::Com::CoTaskMemFree;
        use windows::Win32::System::RemoteDesktop::{
            WTSGetActiveConsoleSessionId, WTSQueryUserToken,
        };
        use windows::Win32::UI::Shell::{FOLDERID_Profile, KF_FLAG_DEFAULT, SHGetKnownFolderPath};

        if !is_running_as_system() {
            return dirs::home_dir();
        }
        unsafe {
            let sid = WTSGetActiveConsoleSessionId();
            if sid == 0xFFFF_FFFF {
                return None;
            }
            let mut user_token = HANDLE::default();
            if WTSQueryUserToken(sid, &mut user_token).is_err() {
                return None;
            }
            let known = SHGetKnownFolderPath(&FOLDERID_Profile, KF_FLAG_DEFAULT, Some(user_token));
            let _ = CloseHandle(user_token);
            let pwstr = known.ok()?;
            let resolved = pwstr.to_string().ok();
            CoTaskMemFree(Some(pwstr.0 as *const core::ffi::c_void));
            resolved
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        dirs::home_dir()
    }
}

/// Resolves active interactive user Quick Places (`Desktop`, `Downloads`, `Documents`, `Home`).
/// Returns empty if running as `SYSTEM` with no signed-in interactive console user.
pub fn resolve_interactive_user_quick_places(
) -> Vec<(String, PathBuf, versyxdesk_core::desktop::native_proto::RemoteBrowseRootKind)> {
    use versyxdesk_core::desktop::native_proto::RemoteBrowseRootKind;

    #[cfg(target_os = "windows")]
    {
        use windows::Win32::Foundation::{CloseHandle, HANDLE};
        use windows::Win32::System::Com::CoTaskMemFree;
        use windows::Win32::System::RemoteDesktop::{
            WTSGetActiveConsoleSessionId, WTSQueryUserToken,
        };
        use windows::Win32::UI::Shell::{
            FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Profile,
            KF_FLAG_DEFAULT, SHGetKnownFolderPath,
        };

        let mut token_opt: Option<HANDLE> = None;
        if is_running_as_system() {
            let sid = unsafe { WTSGetActiveConsoleSessionId() };
            if sid == 0xFFFF_FFFF {
                return Vec::new();
            }
            let mut tok = HANDLE::default();
            if unsafe { WTSQueryUserToken(sid, &mut tok) }.is_err() {
                return Vec::new();
            }
            token_opt = Some(tok);
        }

        let specs = [
            ("Desktop", &FOLDERID_Desktop, RemoteBrowseRootKind::Desktop),
            ("Downloads", &FOLDERID_Downloads, RemoteBrowseRootKind::Downloads),
            ("Documents", &FOLDERID_Documents, RemoteBrowseRootKind::Documents),
            ("Home", &FOLDERID_Profile, RemoteBrowseRootKind::Home),
        ];
        let mut out = Vec::new();
        for (label, fid, kind) in specs {
            if let Ok(pwstr) = unsafe { SHGetKnownFolderPath(fid, KF_FLAG_DEFAULT, token_opt) } {
                let s = unsafe { pwstr.to_string().ok() };
                unsafe { CoTaskMemFree(Some(pwstr.0 as *const core::ffi::c_void)) };
                if let Some(dir) = s.map(|v| v.trim().to_string()).filter(|v| !v.is_empty()) {
                    out.push((label.to_string(), PathBuf::from(dir), kind));
                }
            }
        }
        if let Some(tok) = token_opt {
            unsafe {
                let _ = CloseHandle(tok);
            }
        }
        out
    }

    #[cfg(not(target_os = "windows"))]
    {
        let mut out = Vec::new();
        if let Some(p) = dirs::desktop_dir() {
            out.push(("Desktop".to_string(), p, RemoteBrowseRootKind::Desktop));
        }
        if let Some(p) = dirs::download_dir() {
            out.push(("Downloads".to_string(), p, RemoteBrowseRootKind::Downloads));
        }
        if let Some(p) = dirs::document_dir() {
            out.push(("Documents".to_string(), p, RemoteBrowseRootKind::Documents));
        }
        if let Some(p) = dirs::home_dir() {
            out.push(("Home".to_string(), p, RemoteBrowseRootKind::Home));
        }
        out
    }
}

/// Locks the active Windows desktop workstation.
/// - Standalone interactive mode: invokes Win32 `LockWorkStation()` directly.
/// - `SYSTEM` service mode: launches `<System32>\rundll32.exe "<System32>\user32.dll",LockWorkStation`
///   under the active interactive console user token (`WTSQueryUserToken` + `CreateProcessAsUserW`
///   with `CREATE_NO_WINDOW` and `lpCurrentDirectory = System32`) so Windows reliably locks the
///   real interactive user desktop even for non-admin accounts.
pub fn lock_active_console_workstation() -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        if !is_running_as_system() {
            return unsafe { windows::Win32::System::Shutdown::LockWorkStation() }
                .map_err(|e| format!("LockWorkStation failed: {e}"));
        }

        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
        use windows::Win32::Security::{
            SE_ASSIGNPRIMARYTOKEN_NAME, SE_INCREASE_QUOTA_NAME, SE_TCB_NAME,
        };
        use windows::Win32::System::RemoteDesktop::{
            WTSGetActiveConsoleSessionId, WTSQueryUserToken,
        };
        use windows::Win32::System::Threading::{
            CREATE_NO_WINDOW, CREATE_UNICODE_ENVIRONMENT, CreateProcessAsUserW,
            GetExitCodeProcess, PROCESS_INFORMATION, STARTUPINFOW, WaitForSingleObject,
        };
        use windows::core::{PCWSTR, PWSTR};

        // Best-effort enable token-assignment & TCB privileges on the SYSTEM process token in case
        // the host was launched under SYSTEM outside the SCM service wrapper.
        let _ = enable_process_privilege(SE_TCB_NAME, "SeTcbPrivilege");
        let _ = enable_process_privilege(
            SE_ASSIGNPRIMARYTOKEN_NAME,
            "SeAssignPrimaryTokenPrivilege",
        );
        let _ = enable_process_privilege(SE_INCREASE_QUOTA_NAME, "SeIncreaseQuotaPrivilege");

        let sid = unsafe { WTSGetActiveConsoleSessionId() };
        if sid == 0xFFFF_FFFF {
            return Err("No active console session is signed in to lock.".into());
        }
        let mut user_token = HANDLE::default();
        unsafe { WTSQueryUserToken(sid, &mut user_token) }
            .map_err(|e| format!("No signed-in interactive user session to lock ({e})."))?;

        let system32 = resolve_system32_dir();
        let rundll32 = system32.join("rundll32.exe");
        let user32 = system32.join("user32.dll");
        let exe_wide: Vec<u16> = rundll32
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let cwd_wide: Vec<u16> = system32
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let mut cmdline_wide: Vec<u16> = format!(
            "\"{}\" \"{}\",LockWorkStation",
            rundll32.to_string_lossy(),
            user32.to_string_lossy()
        )
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
        let mut desktop_wide: Vec<u16> = "winsta0\\default"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        // Minimal Unicode environment block (SystemRoot only) so `NT AUTHORITY\SYSTEM` environment
        // variables are never inherited by the user-session `rundll32.exe` child.
        let mut env_wide: Vec<u16> = Vec::new();
        if let Some(sys_root) = system32.parent() {
            env_wide.extend(
                format!("SystemRoot={}", sys_root.to_string_lossy()).encode_utf16(),
            );
            env_wide.push(0);
        }
        env_wide.push(0);
        if env_wide.len() == 1 {
            env_wide.push(0);
        }

        let si = STARTUPINFOW {
            cb: core::mem::size_of::<STARTUPINFOW>() as u32,
            lpDesktop: PWSTR(desktop_wide.as_mut_ptr()),
            ..Default::default()
        };
        let mut pi = PROCESS_INFORMATION::default();
        let spawn_res = unsafe {
            CreateProcessAsUserW(
                Some(user_token),
                PCWSTR(exe_wide.as_ptr()),
                Some(PWSTR(cmdline_wide.as_mut_ptr())),
                None,
                None,
                false,
                CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT,
                Some(env_wide.as_ptr() as *const core::ffi::c_void),
                PCWSTR(cwd_wide.as_ptr()),
                &si,
                &mut pi,
            )
        };
        let _ = unsafe { CloseHandle(user_token) };
        spawn_res.map_err(|e| format!("CreateProcessAsUserW(LockWorkStation) failed: {e}"))?;
        let wait_res = unsafe { WaitForSingleObject(pi.hProcess, 3000) };
        let mut exit_code: u32 = 0;
        let exit_ok = if wait_res == WAIT_OBJECT_0 {
            unsafe { GetExitCodeProcess(pi.hProcess, &mut exit_code) }.is_ok()
        } else {
            false
        };
        unsafe {
            let _ = CloseHandle(pi.hThread);
            let _ = CloseHandle(pi.hProcess);
        }
        if exit_ok && exit_code != 0 {
            return Err(format!(
                "LockWorkStation helper exited with code {exit_code}."
            ));
        }
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    {
        Err("Remote Lock is only supported on Windows hosts.".into())
    }
}

/// Pre-validates privileges and OS power capability for Sleep **before** notifying or disconnecting
/// active clients, so missing privileges or sleep-disabled hardware return a clean error instead
/// of stranding the client disconnected on a machine that never slept.
pub fn preflight_suspend_host_workstation() -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        enable_shutdown_privilege()?;
        let allowed = unsafe { windows::Win32::System::Power::IsPwrSuspendAllowed() };
        if !allowed {
            return Err("Windows power policy reports sleep/suspend is unavailable on this machine.".into());
        }
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    {
        Err("Remote Sleep is only supported on Windows hosts.".into())
    }
}

/// Suspends the Windows host into sleep (S3/Modern Standby) after acquiring `SeShutdownPrivilege`.
pub fn suspend_host_workstation() -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        enable_shutdown_privilege()?;
        let ok = unsafe { windows::Win32::System::Power::SetSuspendState(false, false, false) };
        if ok {
            Ok(())
        } else {
            Err("Windows SetSuspendState returned false (sleep may be disabled by power policy).".into())
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        Err("Remote Sleep is only supported on Windows hosts.".into())
    }
}

/// Initiates a planned graceful Windows reboot (`InitiateSystemShutdownExW`) with `grace_secs`
/// timeout after acquiring `SeShutdownPrivilege`.
pub fn restart_host_workstation(grace_secs: u32) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::System::Shutdown::{
            InitiateSystemShutdownExW, SHTDN_REASON_FLAG_PLANNED, SHTDN_REASON_MAJOR_APPLICATION,
            SHTDN_REASON_MINOR_MAINTENANCE,
        };
        use windows::core::PCWSTR;

        enable_shutdown_privilege()?;
        let msg_wide: Vec<u16> = "VersyxDesk remote restart requested by authenticated operator."
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        unsafe {
            InitiateSystemShutdownExW(
                PCWSTR::null(),
                PCWSTR(msg_wide.as_ptr()),
                grace_secs,
                false,
                true,
                SHTDN_REASON_MAJOR_APPLICATION
                    | SHTDN_REASON_MINOR_MAINTENANCE
                    | SHTDN_REASON_FLAG_PLANNED,
            )
        }
        .map_err(|e| format!("InitiateSystemShutdownExW failed: {e}"))
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = grace_secs;
        Err("Remote Restart is only supported on Windows hosts.".into())
    }
}
