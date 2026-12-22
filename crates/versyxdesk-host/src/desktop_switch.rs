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
    /// - In `SYSTEM` mode when no interactive user is signed in: returns `Ok` no-op ONLY if the
    ///   target path is under `Public\Desktop`; otherwise fails closed if `WTSQueryUserToken` fails
    ///   while targeting a user profile directory.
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
            // permit only if the configured folder is NOT inside another user's profile, or fail
            // closed if under `%SystemDrive%\Users\...` outside `Public\Desktop`.
            let normalized = std::path::absolute(transfers_dir)
                .unwrap_or_else(|_| transfers_dir.to_path_buf());
            let mut lower = normalized.to_string_lossy().replace('/', "\\").to_ascii_lowercase();
            if let Some(stripped) = lower.strip_prefix(r"\\?\") {
                lower = stripped.to_string();
            }
            let public_desktop = std::env::var("PUBLIC").ok().map(|p| {
                let norm = p.trim().replace('/', "\\").to_ascii_lowercase();
                format!("{}\\desktop", norm.trim_end_matches('\\'))
            });
            let is_public = public_desktop.as_deref().is_some_and(|pub_d| {
                lower == pub_d || lower.starts_with(&format!("{pub_d}\\"))
            });
            if lower.contains("\\users\\") && !is_public {
                return Err(
                    "No interactive console user session is available to access user transfers folder."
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
}

impl Drop for ActiveUserImpersonationGuard {
    fn drop(&mut self) {
        #[cfg(target_os = "windows")]
        if self.impersonating {
            let _ = unsafe { windows::Win32::Security::RevertToSelf() };
        }
    }
}
