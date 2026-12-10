use crate::desktop_switch::{is_elevated_admin, restrict_service_data_dir};
use std::path::{Path, PathBuf};

pub const SERVICE_NAME: &str = "VersyxDeskHost";
pub const SERVICE_DISPLAY_NAME: &str = "VersyxDesk Native Host";
pub const SERVICE_DESCRIPTION: &str = "Encrypted 60 FPS Windows remote desktop streaming host with UAC and Lock Screen support (Versyx Digital).";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceState {
    NotInstalled,
    Stopped,
    StartPending,
    StopPending,
    Running,
    Unknown,
}

impl ServiceState {
    pub fn label(self) -> &'static str {
        match self {
            Self::NotInstalled => "Not installed",
            Self::Stopped => "Stopped",
            Self::StartPending => "Starting...",
            Self::StopPending => "Stopping...",
            Self::Running => "Running (SYSTEM)",
            Self::Unknown => "Unknown",
        }
    }
}

/// Secure admin-only installation directory (`%ProgramFiles%\VersyxDesk\VersyxDesk-Host.exe`)
/// so unprivileged user-session code can never overwrite the `SYSTEM` service binary.
pub fn service_install_exe_path() -> PathBuf {
    let base = std::env::var("ProgramFiles")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| r"C:\Program Files".to_string());
    PathBuf::from(base)
        .join("VersyxDesk")
        .join("VersyxDesk-Host.exe")
}

/// Shared `SYSTEM`-accessible service data directory (`%ProgramData%\VersyxDesk-Host`).
pub fn service_data_dir() -> PathBuf {
    let base = std::env::var("ProgramData")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| r"C:\ProgramData".to_string());
    PathBuf::from(base).join("VersyxDesk-Host")
}

/// Queries the Windows Service Control Manager without requiring Administrator privileges.
pub fn query_service_state() -> ServiceState {
    #[cfg(target_os = "windows")]
    {
        win_scm::query_state()
    }

    #[cfg(not(target_os = "windows"))]
    {
        ServiceState::NotInstalled
    }
}

/// Installs (or updates) the `VersyxDeskHost` `NT AUTHORITY\SYSTEM` Windows Service, migrates
/// any existing user `host.json` / TLS certificate into `%ProgramData%\VersyxDesk-Host` so
/// existing clients reconnect with zero changes, enables `SoftwareSASGeneration` for Ctrl+Alt+Del,
/// opens Private Windows Firewall for the installed binary, and starts the service.
pub fn install_and_start_service(migrate_from: Option<&Path>) -> anyhow::Result<String> {
    #[cfg(target_os = "windows")]
    {
        if !is_elevated_admin() {
            anyhow::bail!(
                "Administrator privileges are required to install the VersyxDeskHost Windows Service. Re-run from an elevated PowerShell window or click Install Service in the Host Card."
            );
        }
        win_scm::install_and_start(migrate_from)
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = migrate_from;
        anyhow::bail!("Windows Service installation is only supported on Windows.")
    }
}

pub fn uninstall_service() -> anyhow::Result<String> {
    #[cfg(target_os = "windows")]
    {
        if !is_elevated_admin() {
            anyhow::bail!("Administrator privileges are required to uninstall the VersyxDeskHost service.");
        }
        win_scm::uninstall()
    }

    #[cfg(not(target_os = "windows"))]
    {
        anyhow::bail!("Windows Service uninstall is only supported on Windows.")
    }
}

pub fn start_service() -> anyhow::Result<String> {
    #[cfg(target_os = "windows")]
    {
        if !is_elevated_admin() {
            anyhow::bail!("Administrator privileges are required to start the VersyxDeskHost service.");
        }
        win_scm::start_existing()
    }

    #[cfg(not(target_os = "windows"))]
    {
        anyhow::bail!("Windows Service control is only supported on Windows.")
    }
}

pub fn stop_service() -> anyhow::Result<String> {
    #[cfg(target_os = "windows")]
    {
        if !is_elevated_admin() {
            anyhow::bail!("Administrator privileges are required to stop the VersyxDeskHost service.");
        }
        win_scm::stop_existing()
    }

    #[cfg(not(target_os = "windows"))]
    {
        anyhow::bail!("Windows Service control is only supported on Windows.")
    }
}

/// Runs the Session-0 `NT AUTHORITY\SYSTEM` Windows Service dispatcher & active-console session
/// worker supervisor (`versyxdesk-host.exe --service --data-dir ...`).
pub fn run_windows_service(data_dir: PathBuf) -> anyhow::Result<()> {
    #[cfg(target_os = "windows")]
    {
        win_scm::run_service_dispatcher(data_dir)
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = data_dir;
        anyhow::bail!("--service mode is only supported on Windows.")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ElevatedLaunchError {
    Cancelled,
    Failed(String),
}

impl std::fmt::Display for ElevatedLaunchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cancelled => f.write_str("UAC elevation prompt was cancelled"),
            Self::Failed(msg) => f.write_str(msg),
        }
    }
}

#[cfg(target_os = "windows")]
fn classify_elevated_shell_error(err: windows::core::Error) -> ElevatedLaunchError {
    use windows::Win32::Foundation::ERROR_CANCELLED;
    if err.code() == ERROR_CANCELLED.to_hresult() {
        ElevatedLaunchError::Cancelled
    } else {
        ElevatedLaunchError::Failed(format!("ShellExecuteExW failed: {err}"))
    }
}

/// Synchronously launches the current `VersyxDesk-Host.exe` elevated via UAC
/// (`ShellExecuteExW("runas")`) on a dedicated COM STA thread with
/// `SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI`, returning once elevation succeeds, is cancelled, or
/// fails. Always call from a background executor — never directly on GPUI's UI thread.
pub fn launch_elevated_self_sync(args: String) -> Result<(), ElevatedLaunchError> {
    #[cfg(target_os = "windows")]
    {
        let handle = std::thread::Builder::new()
            .name("versyxdesk-uac-launch".into())
            .spawn(move || -> Result<(), ElevatedLaunchError> {
                use std::os::windows::ffi::OsStrExt;
                use windows::Win32::Foundation::HWND;
                use windows::Win32::System::Com::{
                    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx,
                    CoUninitialize,
                };
                use windows::Win32::UI::Shell::{
                    SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW,
                };
                use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;
                use windows::core::{PCWSTR, w};

                let exe = std::env::current_exe().map_err(|e| {
                    let msg = format!("Failed resolving current executable path: {e}");
                    tracing::warn!("{msg}");
                    ElevatedLaunchError::Failed(msg)
                })?;
                let exe = crate::tray::normalize_shell_path(&exe);
                let exe_w: Vec<u16> = exe
                    .as_os_str()
                    .encode_wide()
                    .chain(std::iter::once(0))
                    .collect();
                let args_w: Vec<u16> = args.encode_utf16().chain(std::iter::once(0)).collect();

                unsafe {
                    let hr =
                        CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
                    let need_uninit = hr.is_ok();

                    let mut sei = SHELLEXECUTEINFOW {
                        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
                        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
                        hwnd: HWND::default(),
                        lpVerb: w!("runas"),
                        lpFile: PCWSTR(exe_w.as_ptr()),
                        lpParameters: PCWSTR(args_w.as_ptr()),
                        lpDirectory: PCWSTR::null(),
                        nShow: SW_HIDE.0,
                        ..Default::default()
                    };
                    let res = ShellExecuteExW(&mut sei);

                    if need_uninit {
                        CoUninitialize();
                    }

                    if let Err(err) = res {
                        let classified = classify_elevated_shell_error(err);
                        match &classified {
                            ElevatedLaunchError::Cancelled => {
                                tracing::info!("Elevated launch cancelled by user (UAC declined)");
                            }
                            ElevatedLaunchError::Failed(msg) => {
                                tracing::warn!("Elevated launch failed: {msg}");
                            }
                        }
                        return Err(classified);
                    }
                    Ok(())
                }
            })
            .map_err(|e| {
                let msg = format!("Failed spawning UAC launcher thread: {e}");
                tracing::warn!("{msg}");
                ElevatedLaunchError::Failed(msg)
            })?;

        handle.join().map_err(|_| {
            let msg = "UAC launcher thread panicked".to_string();
            tracing::warn!("{msg}");
            ElevatedLaunchError::Failed(msg)
        })?
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = args;
        Err(ElevatedLaunchError::Failed(
            "Elevated UAC launch is only supported on Windows".into(),
        ))
    }
}

#[cfg(target_os = "windows")]
mod win_scm {
    use super::{
        SERVICE_DESCRIPTION, SERVICE_DISPLAY_NAME, SERVICE_NAME, ServiceState,
        restrict_service_data_dir, service_data_dir, service_install_exe_path,
    };
    use std::ffi::c_void;
    use std::fs;
    use std::os::windows::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, HANDLE, WAIT_OBJECT_0};
    use windows::Win32::Security::{
        AdjustTokenPrivileges, DuplicateTokenEx, LUID_AND_ATTRIBUTES, LookupPrivilegeValueW,
        SE_PRIVILEGE_ENABLED, SecurityImpersonation, SetTokenInformation, TOKEN_ADJUST_PRIVILEGES,
        TOKEN_ALL_ACCESS, TOKEN_PRIVILEGES, TokenPrimary, TokenSessionId,
    };
    use windows::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject,
    };
    use windows::Win32::System::Registry::{
        HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_DWORD, REG_OPTION_NON_VOLATILE,
        RegCloseKey, RegCreateKeyExW, RegQueryValueExW, RegSetValueExW,
    };
    use windows::Win32::System::RemoteDesktop::WTSGetActiveConsoleSessionId;
    use windows::Win32::System::Services::{
        ChangeServiceConfig2W, ChangeServiceConfigW, CloseServiceHandle, ControlService,
        CreateServiceW, DeleteService, OpenSCManagerW, OpenServiceW, QueryServiceStatus,
        RegisterServiceCtrlHandlerExW, SC_ACTION, SC_ACTION_RESTART, SC_HANDLE,
        SC_MANAGER_ALL_ACCESS, SC_MANAGER_CONNECT, SERVICE_ACCEPT_SESSIONCHANGE,
        SERVICE_ACCEPT_SHUTDOWN, SERVICE_ACCEPT_STOP, SERVICE_ALL_ACCESS, SERVICE_AUTO_START,
        SERVICE_CONFIG_DESCRIPTION, SERVICE_CONFIG_FAILURE_ACTIONS, SERVICE_CONTROL_INTERROGATE,
        SERVICE_CONTROL_SESSIONCHANGE, SERVICE_CONTROL_SHUTDOWN, SERVICE_CONTROL_STOP,
        SERVICE_DESCRIPTIONW, SERVICE_ERROR_NORMAL, SERVICE_FAILURE_ACTIONSW,
        SERVICE_QUERY_STATUS, SERVICE_RUNNING, SERVICE_START,
        SERVICE_START_PENDING, SERVICE_STATUS, SERVICE_STATUS_HANDLE, SERVICE_STOP,
        SERVICE_STOP_PENDING, SERVICE_STOPPED, SERVICE_TABLE_ENTRYW, SERVICE_WIN32_OWN_PROCESS,
        SetServiceStatus, StartServiceCtrlDispatcherW, StartServiceW,
    };
    use windows::Win32::System::Threading::{
        CREATE_NO_WINDOW, CreateProcessAsUserW, GetCurrentProcess, GetExitCodeProcess,
        OpenProcessToken, PROCESS_INFORMATION, STARTUPINFOW, TerminateProcess,
        WaitForSingleObject,
    };
    use windows::core::{PCWSTR, PWSTR, w};

    const CREATE_NO_WINDOW_U32: u32 = 0x0800_0000;

    static SERVICE_DATA_DIR_SLOT: OnceLock<PathBuf> = OnceLock::new();
    static SERVICE_STOP_FLAG: AtomicBool = AtomicBool::new(false);
    static SERVICE_SESSION_CHANGED: AtomicBool = AtomicBool::new(false);
    static SERVICE_STATUS_HANDLE_SLOT: Mutex<Option<usize>> = Mutex::new(None);
    static SERVICE_CHECKPOINT: AtomicU32 = AtomicU32::new(1);

    fn to_wide_null(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn query_state() -> ServiceState {
        unsafe {
            let Ok(scm) = OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_CONNECT) else {
                return ServiceState::Unknown;
            };
            let name_w = to_wide_null(SERVICE_NAME);
            let svc = OpenServiceW(scm, PCWSTR(name_w.as_ptr()), SERVICE_QUERY_STATUS);
            let state = match svc {
                Ok(h) => {
                    let mut st = SERVICE_STATUS::default();
                    let res = if QueryServiceStatus(h, &mut st).is_ok() {
                        match st.dwCurrentState {
                            SERVICE_RUNNING => ServiceState::Running,
                            SERVICE_STOPPED => ServiceState::Stopped,
                            SERVICE_START_PENDING => ServiceState::StartPending,
                            SERVICE_STOP_PENDING => ServiceState::StopPending,
                            _ => ServiceState::Unknown,
                        }
                    } else {
                        ServiceState::Unknown
                    };
                    let _ = CloseServiceHandle(h);
                    res
                }
                Err(_) => ServiceState::NotInstalled,
            };
            let _ = CloseServiceHandle(scm);
            state
        }
    }

    fn wait_for_service_state(
        svc: SC_HANDLE,
        desired: windows::Win32::System::Services::SERVICE_STATUS_CURRENT_STATE,
        timeout: Duration,
    ) -> bool {
        let start = Instant::now();
        while start.elapsed() < timeout {
            let mut st = SERVICE_STATUS::default();
            if unsafe { QueryServiceStatus(svc, &mut st) }.is_ok() && st.dwCurrentState == desired {
                return true;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        false
    }

    fn enable_software_sas_generation() {
        unsafe {
            let subkey = w!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System");
            let val_name = w!("SoftwareSASGeneration");
            let mut hkey = windows::Win32::System::Registry::HKEY::default();
            if RegCreateKeyExW(
                HKEY_LOCAL_MACHINE,
                subkey,
                Some(0),
                PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_QUERY_VALUE | KEY_SET_VALUE,
                None,
                &mut hkey,
                None,
            ) == ERROR_SUCCESS
            {
                let mut current: u32 = 0;
                let mut sz = 4u32;
                let mut kind = REG_DWORD;
                let _ = RegQueryValueExW(
                    hkey,
                    val_name,
                    None,
                    Some(&mut kind),
                    Some(&mut current as *mut u32 as *mut u8),
                    Some(&mut sz),
                );
                let updated = current | 1; // Bit 0 = allow Services (SYSTEM) to invoke SendSAS
                if updated != current {
                    let bytes = updated.to_le_bytes();
                    let _ = RegSetValueExW(hkey, val_name, Some(0), REG_DWORD, Some(&bytes));
                }
                let _ = RegCloseKey(hkey);
            }
        }
    }

    fn read_configured_port(data_dir: &Path) -> u16 {
        let cfg_path = data_dir.join("host.json");
        fs::read_to_string(&cfg_path)
            .ok()
            .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
            .and_then(|v| v.get("port").and_then(|p| p.as_u64()))
            .and_then(|p| u16::try_from(p).ok())
            .filter(|&p| p > 0)
            .unwrap_or(versyxdesk_core::desktop::native_proto::NATIVE_DEFAULT_PORT)
    }

    fn ensure_firewall_rule(installed_exe: &Path, port: u16) {
        let exe_str = installed_exe.to_string_lossy().to_string();
        let port_arg = format!("localport={port}");
        let _ = std::process::Command::new("netsh")
            .args([
                "advfirewall",
                "firewall",
                "delete",
                "rule",
                "name=VersyxDesk Native Host (Service)",
            ])
            .creation_flags(CREATE_NO_WINDOW_U32)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();

        let program_arg = format!("program={exe_str}");
        let _ = std::process::Command::new("netsh")
            .args([
                "advfirewall",
                "firewall",
                "add",
                "rule",
                "name=VersyxDesk Native Host (Service)",
                "dir=in",
                "action=allow",
                "protocol=TCP",
                &port_arg,
                "profile=private",
                &program_arg,
            ])
            .creation_flags(CREATE_NO_WINDOW_U32)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }

    fn migrate_user_config_if_needed(target_data_dir: &Path, explicit_source: Option<&Path>) {
        if target_data_dir.join("host.json").is_file() {
            return;
        }
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Some(src) = explicit_source {
            candidates.push(src.to_path_buf());
        }
        if let Ok(lad) = std::env::var("LOCALAPPDATA") {
            let trimmed = lad.trim();
            if !trimmed.is_empty() {
                candidates.push(PathBuf::from(trimmed).join("VersyxDesk-Host"));
            }
        }

        for src_dir in candidates {
            if src_dir.join("host.json").is_file() {
                for fname in ["host.json", "host-cert.der", "host-key.der"] {
                    let from = src_dir.join(fname);
                    let to = target_data_dir.join(fname);
                    if from.is_file() && !to.exists() {
                        let _ = fs::copy(&from, &to);
                    }
                }
                break;
            }
        }
    }

    pub fn install_and_start(migrate_from: Option<&Path>) -> anyhow::Result<String> {
        let current_exe = std::env::current_exe()?;
        let install_exe = service_install_exe_path();
        let data_dir = service_data_dir();

        if let Some(parent) = install_exe.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::create_dir_all(&data_dir)?;
        migrate_user_config_if_needed(&data_dir, migrate_from);
        let _ = restrict_service_data_dir(&data_dir);

        // Stop existing service before copying the binary to %ProgramFiles%\VersyxDesk\
        let _ = stop_existing();

        let same_file = fs::canonicalize(&current_exe)
            .ok()
            .zip(fs::canonicalize(&install_exe).ok())
            .is_some_and(|(a, b)| a == b);
        if !same_file {
            // Brief retry loop in case the old worker handle is still closing
            let mut copied = false;
            let mut last_err = None;
            for _ in 0..10 {
                match fs::copy(&current_exe, &install_exe) {
                    Ok(_) => {
                        copied = true;
                        break;
                    }
                    Err(e) => {
                        last_err = Some(e);
                        std::thread::sleep(Duration::from_millis(250));
                    }
                }
            }
            if !copied {
                anyhow::bail!(
                    "Failed copying {} -> {}: {}",
                    current_exe.display(),
                    install_exe.display(),
                    last_err
                        .map(|e| e.to_string())
                        .unwrap_or_else(|| "unknown error".into())
                );
            }
        }

        enable_software_sas_generation();
        let configured_port = read_configured_port(&data_dir);
        ensure_firewall_rule(&install_exe, configured_port);

        let bin_cmd = format!(
            "\"{}\" --service --data-dir \"{}\"",
            install_exe.display(),
            data_dir.display()
        );
        let name_w = to_wide_null(SERVICE_NAME);
        let display_w = to_wide_null(SERVICE_DISPLAY_NAME);
        let bin_w = to_wide_null(&bin_cmd);
        let mut desc_w = to_wide_null(SERVICE_DESCRIPTION);

        unsafe {
            let scm = OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_ALL_ACCESS)
                .map_err(|e| anyhow::anyhow!("OpenSCManagerW failed: {e}"))?;

            let svc = match OpenServiceW(scm, PCWSTR(name_w.as_ptr()), SERVICE_ALL_ACCESS) {
                Ok(existing) => {
                    let _ = ChangeServiceConfigW(
                        existing,
                        SERVICE_WIN32_OWN_PROCESS,
                        SERVICE_AUTO_START,
                        SERVICE_ERROR_NORMAL,
                        PCWSTR(bin_w.as_ptr()),
                        PCWSTR::null(),
                        None,
                        PCWSTR::null(),
                        PCWSTR::null(),
                        PCWSTR::null(),
                        PCWSTR(display_w.as_ptr()),
                    );
                    existing
                }
                Err(_) => CreateServiceW(
                    scm,
                    PCWSTR(name_w.as_ptr()),
                    PCWSTR(display_w.as_ptr()),
                    SERVICE_ALL_ACCESS,
                    SERVICE_WIN32_OWN_PROCESS,
                    SERVICE_AUTO_START,
                    SERVICE_ERROR_NORMAL,
                    PCWSTR(bin_w.as_ptr()),
                    PCWSTR::null(),
                    None,
                    PCWSTR::null(),
                    PCWSTR::null(), // LocalSystem (NT AUTHORITY\SYSTEM)
                    PCWSTR::null(),
                )
                .map_err(|e| {
                    let _ = CloseServiceHandle(scm);
                    anyhow::anyhow!("CreateServiceW failed: {e}")
                })?,
            };

            let desc = SERVICE_DESCRIPTIONW {
                lpDescription: PWSTR(desc_w.as_mut_ptr()),
            };
            let _ = ChangeServiceConfig2W(
                svc,
                SERVICE_CONFIG_DESCRIPTION,
                Some(&desc as *const SERVICE_DESCRIPTIONW as *const c_void),
            );

            let mut actions = [
                SC_ACTION {
                    Type: SC_ACTION_RESTART,
                    Delay: 3000,
                },
                SC_ACTION {
                    Type: SC_ACTION_RESTART,
                    Delay: 5000,
                },
                SC_ACTION {
                    Type: SC_ACTION_RESTART,
                    Delay: 10000,
                },
            ];
            let failure = SERVICE_FAILURE_ACTIONSW {
                dwResetPeriod: 60 * 60,
                lpRebootMsg: PWSTR::null(),
                lpCommand: PWSTR::null(),
                cActions: actions.len() as u32,
                lpsaActions: actions.as_mut_ptr(),
            };
            let _ = ChangeServiceConfig2W(
                svc,
                SERVICE_CONFIG_FAILURE_ACTIONS,
                Some(&failure as *const SERVICE_FAILURE_ACTIONSW as *const c_void),
            );

            let _ = StartServiceW(svc, None);
            let started = wait_for_service_state(svc, SERVICE_RUNNING, Duration::from_secs(10));
            let _ = CloseServiceHandle(svc);
            let _ = CloseServiceHandle(scm);

            if started {
                Ok(format!(
                    "VersyxDeskHost SYSTEM service installed and running ({}).",
                    install_exe.display()
                ))
            } else {
                Ok(format!(
                    "VersyxDeskHost service installed ({}); start requested.",
                    install_exe.display()
                ))
            }
        }
    }

    pub fn start_existing() -> anyhow::Result<String> {
        unsafe {
            let scm = OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_CONNECT)
                .map_err(|e| anyhow::anyhow!("OpenSCManagerW failed: {e}"))?;
            let name_w = to_wide_null(SERVICE_NAME);
            let svc = OpenServiceW(
                scm,
                PCWSTR(name_w.as_ptr()),
                SERVICE_START | SERVICE_QUERY_STATUS,
            )
            .map_err(|e| {
                let _ = CloseServiceHandle(scm);
                anyhow::anyhow!("VersyxDeskHost service not found: {e}")
            })?;
            let res = StartServiceW(svc, None);
            let ok = res.is_ok()
                || wait_for_service_state(svc, SERVICE_RUNNING, Duration::from_secs(8));
            let _ = CloseServiceHandle(svc);
            let _ = CloseServiceHandle(scm);
            if ok {
                Ok("VersyxDeskHost service started.".into())
            } else {
                anyhow::bail!("Failed starting VersyxDeskHost service.")
            }
        }
    }

    pub fn stop_existing() -> anyhow::Result<String> {
        unsafe {
            let scm = OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_CONNECT)
                .map_err(|e| anyhow::anyhow!("OpenSCManagerW failed: {e}"))?;
            let name_w = to_wide_null(SERVICE_NAME);
            let Ok(svc) = OpenServiceW(
                scm,
                PCWSTR(name_w.as_ptr()),
                SERVICE_STOP | SERVICE_QUERY_STATUS,
            ) else {
                let _ = CloseServiceHandle(scm);
                return Ok("Service not installed.".into());
            };
            let mut st = SERVICE_STATUS::default();
            let _ = ControlService(svc, SERVICE_CONTROL_STOP, &mut st);
            let _ = wait_for_service_state(svc, SERVICE_STOPPED, Duration::from_secs(10));
            let _ = CloseServiceHandle(svc);
            let _ = CloseServiceHandle(scm);
            Ok("VersyxDeskHost service stopped.".into())
        }
    }

    pub fn uninstall() -> anyhow::Result<String> {
        let _ = stop_existing();
        unsafe {
            let scm = OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_ALL_ACCESS)
                .map_err(|e| anyhow::anyhow!("OpenSCManagerW failed: {e}"))?;
            let name_w = to_wide_null(SERVICE_NAME);
            let svc = OpenServiceW(scm, PCWSTR(name_w.as_ptr()), SERVICE_ALL_ACCESS).map_err(
                |e| {
                    let _ = CloseServiceHandle(scm);
                    anyhow::anyhow!("VersyxDeskHost service not installed: {e}")
                },
            )?;
            let del = DeleteService(svc);
            let _ = CloseServiceHandle(svc);
            let _ = CloseServiceHandle(scm);
            del.map_err(|e| anyhow::anyhow!("DeleteService failed: {e}"))?;
            Ok("VersyxDeskHost service uninstalled (config preserved in C:\\ProgramData\\VersyxDesk-Host).".into())
        }
    }

    // ==================== Session-0 SCM Service Dispatcher & Supervisor ====================

    pub fn run_service_dispatcher(data_dir: PathBuf) -> anyhow::Result<()> {
        let _ = SERVICE_DATA_DIR_SLOT.set(data_dir);
        let mut name_w = to_wide_null(SERVICE_NAME);
        let table = [
            SERVICE_TABLE_ENTRYW {
                lpServiceName: PWSTR(name_w.as_mut_ptr()),
                lpServiceProc: Some(service_main),
            },
            SERVICE_TABLE_ENTRYW {
                lpServiceName: PWSTR::null(),
                lpServiceProc: None,
            },
        ];
        unsafe {
            StartServiceCtrlDispatcherW(table.as_ptr())
                .map_err(|e| anyhow::anyhow!("StartServiceCtrlDispatcherW failed: {e}"))?;
        }
        Ok(())
    }

    fn report_status(
        state: windows::Win32::System::Services::SERVICE_STATUS_CURRENT_STATE,
        win32_exit: u32,
        wait_hint_ms: u32,
    ) {
        let raw = SERVICE_STATUS_HANDLE_SLOT.lock().ok().and_then(|g| *g);
        let Some(raw_handle) = raw else {
            return;
        };
        let accepted = if state == SERVICE_RUNNING {
            SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN | SERVICE_ACCEPT_SESSIONCHANGE
        } else {
            0
        };
        let checkpoint = if state == SERVICE_RUNNING || state == SERVICE_STOPPED {
            0
        } else {
            SERVICE_CHECKPOINT.fetch_add(1, Ordering::Relaxed)
        };
        let status = SERVICE_STATUS {
            dwServiceType: SERVICE_WIN32_OWN_PROCESS,
            dwCurrentState: state,
            dwControlsAccepted: accepted,
            dwWin32ExitCode: win32_exit,
            dwServiceSpecificExitCode: 0,
            dwCheckPoint: checkpoint,
            dwWaitHint: wait_hint_ms,
        };
        unsafe {
            let _ = SetServiceStatus(SERVICE_STATUS_HANDLE(raw_handle as *mut c_void), &status);
        }
    }

    unsafe extern "system" fn service_ctrl_handler(
        control: u32,
        _event_type: u32,
        _event_data: *mut c_void,
        _context: *mut c_void,
    ) -> u32 {
        match control {
            SERVICE_CONTROL_STOP | SERVICE_CONTROL_SHUTDOWN => {
                report_status(SERVICE_STOP_PENDING, 0, 5000);
                SERVICE_STOP_FLAG.store(true, Ordering::SeqCst);
                0
            }
            SERVICE_CONTROL_SESSIONCHANGE => {
                SERVICE_SESSION_CHANGED.store(true, Ordering::SeqCst);
                0
            }
            SERVICE_CONTROL_INTERROGATE => 0,
            _ => 0,
        }
    }

    unsafe extern "system" fn service_main(_argc: u32, _argv: *mut PWSTR) {
        let name_w = to_wide_null(SERVICE_NAME);
        let Ok(handle) = (unsafe {
            RegisterServiceCtrlHandlerExW(
                PCWSTR(name_w.as_ptr()),
                Some(service_ctrl_handler),
                None,
            )
        }) else {
            return;
        };
        if let Ok(mut slot) = SERVICE_STATUS_HANDLE_SLOT.lock() {
            *slot = Some(handle.0 as usize);
        }

        report_status(SERVICE_START_PENDING, 0, 3000);
        let data_dir = SERVICE_DATA_DIR_SLOT
            .get()
            .cloned()
            .unwrap_or_else(service_data_dir);
        let _ = fs::create_dir_all(&data_dir);

        report_status(SERVICE_RUNNING, 0, 0);
        supervise_session_worker(&data_dir);
        report_status(SERVICE_STOPPED, 0, 0);
    }

    fn enable_privilege(token: HANDLE, priv_name: PCWSTR) {
        unsafe {
            let mut luid = windows::Win32::Foundation::LUID::default();
            if LookupPrivilegeValueW(PCWSTR::null(), priv_name, &mut luid).is_ok() {
                let tp = TOKEN_PRIVILEGES {
                    PrivilegeCount: 1,
                    Privileges: [LUID_AND_ATTRIBUTES {
                        Luid: luid,
                        Attributes: SE_PRIVILEGE_ENABLED,
                    }],
                };
                let _ = AdjustTokenPrivileges(token, false, Some(&tp), 0, None, None);
            }
        }
    }

    struct WorkerChild {
        session_id: u32,
        process: HANDLE,
        job: HANDLE,
    }

    impl WorkerChild {
        fn is_alive(&self) -> bool {
            unsafe {
                if WaitForSingleObject(self.process, 0) == WAIT_OBJECT_0 {
                    return false;
                }
                let mut code = 0u32;
                GetExitCodeProcess(self.process, &mut code).is_ok() && code == 259 // STILL_ACTIVE
            }
        }

        fn terminate_and_close(self) {
            unsafe {
                let _ = TerminateProcess(self.process, 0);
                let _ = WaitForSingleObject(self.process, 3000);
                let _ = CloseHandle(self.process);
                if !self.job.is_invalid() {
                    let _ = CloseHandle(self.job);
                }
            }
        }
    }

    fn append_service_log(data_dir: &Path, line: &str) {
        use std::io::Write;
        let log_path = data_dir.join("service.log");
        if let Ok(mut f) = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(log_path)
        {
            let ts = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
            let _ = writeln!(f, "[{ts}] {line}");
        }
    }

    fn spawn_worker_in_session(session_id: u32, data_dir: &Path) -> Option<WorkerChild> {
        let exe = std::env::current_exe().ok()?;
        let cmdline = format!(
            "\"{}\" --session-worker --data-dir \"{}\"",
            exe.display(),
            data_dir.display()
        );
        let mut cmd_w = to_wide_null(&cmdline);
        let mut desktop_w = to_wide_null(r"winsta0\default");

        unsafe {
            let mut cur_token = HANDLE::default();
            OpenProcessToken(
                GetCurrentProcess(),
                TOKEN_ALL_ACCESS | TOKEN_ADJUST_PRIVILEGES,
                &mut cur_token,
            )
            .ok()?;

            enable_privilege(cur_token, w!("SeTcbPrivilege"));
            enable_privilege(cur_token, w!("SeAssignPrimaryTokenPrivilege"));
            enable_privilege(cur_token, w!("SeIncreaseQuotaPrivilege"));

            let mut dup_token = HANDLE::default();
            let dup_ok = DuplicateTokenEx(
                cur_token,
                TOKEN_ALL_ACCESS,
                None,
                SecurityImpersonation,
                TokenPrimary,
                &mut dup_token,
            );
            let _ = CloseHandle(cur_token);
            if dup_ok.is_err() {
                return None;
            }

            let sid_val = session_id;
            if SetTokenInformation(
                dup_token,
                TokenSessionId,
                &sid_val as *const u32 as *const c_void,
                std::mem::size_of::<u32>() as u32,
            )
            .is_err()
            {
                let _ = CloseHandle(dup_token);
                return None;
            }

            // Create a Job Object with KILL_ON_JOB_CLOSE so the worker never outlives the service.
            let job = CreateJobObjectW(None, PCWSTR::null()).unwrap_or(HANDLE::default());
            if !job.is_invalid() {
                let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
                limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                let _ = SetInformationJobObject(
                    job,
                    JobObjectExtendedLimitInformation,
                    &limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION as *const c_void,
                    std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                );
            }

            let si = STARTUPINFOW {
                cb: std::mem::size_of::<STARTUPINFOW>() as u32,
                lpDesktop: PWSTR(desktop_w.as_mut_ptr()),
                ..Default::default()
            };
            let mut pi = PROCESS_INFORMATION::default();
            let created = CreateProcessAsUserW(
                Some(dup_token),
                PCWSTR::null(),
                Some(PWSTR(cmd_w.as_mut_ptr())),
                None,
                None,
                false,
                CREATE_NO_WINDOW,
                None,
                PCWSTR::null(),
                &si,
                &mut pi,
            );
            let _ = CloseHandle(dup_token);
            if let Err(err) = created {
                append_service_log(
                    data_dir,
                    &format!("CreateProcessAsUserW failed for session {session_id}: {err}"),
                );
                if !job.is_invalid() {
                    let _ = CloseHandle(job);
                }
                return None;
            }

            if !job.is_invalid() {
                let _ = AssignProcessToJobObject(job, pi.hProcess);
            }
            let pid = pi.dwProcessId;
            let _ = CloseHandle(pi.hThread);
            append_service_log(
                data_dir,
                &format!("Spawned SYSTEM session worker pid={pid} in console session {session_id}"),
            );

            Some(WorkerChild {
                session_id,
                process: pi.hProcess,
                job,
            })
        }
    }

    fn supervise_session_worker(data_dir: &Path) {
        append_service_log(data_dir, "VersyxDeskHost SYSTEM service supervisor started");
        let mut child: Option<WorkerChild> = None;

        while !SERVICE_STOP_FLAG.load(Ordering::SeqCst) {
            let active_sid = unsafe { WTSGetActiveConsoleSessionId() };
            let session_changed = SERVICE_SESSION_CHANGED.swap(false, Ordering::SeqCst);

            if active_sid == 0xFFFF_FFFF {
                if let Some(c) = child.take() {
                    c.terminate_and_close();
                }
                std::thread::sleep(Duration::from_millis(500));
                continue;
            }

            let need_spawn = match &child {
                None => true,
                Some(c) => {
                    if c.session_id != active_sid || !c.is_alive() {
                        true
                    } else {
                        let _ = session_changed;
                        false
                    }
                }
            };

            if need_spawn {
                if let Some(old) = child.take() {
                    old.terminate_and_close();
                }
                if !SERVICE_STOP_FLAG.load(Ordering::SeqCst) {
                    child = spawn_worker_in_session(active_sid, data_dir);
                    if child.is_none() {
                        std::thread::sleep(Duration::from_millis(1000));
                        continue;
                    }
                }
            }

            std::thread::sleep(Duration::from_millis(400));
        }

        if let Some(c) = child.take() {
            c.terminate_and_close();
        }
        append_service_log(data_dir, "VersyxDeskHost SYSTEM service supervisor stopped");
    }
}

#[cfg(all(test, target_os = "windows"))]
mod tests {
    use super::{ElevatedLaunchError, classify_elevated_shell_error};
    use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_CANCELLED};

    #[test]
    fn classify_elevated_shell_error_distinguishes_uac_cancel_from_other_errors() {
        let cancel = windows::core::Error::from_hresult(ERROR_CANCELLED.to_hresult());
        assert_eq!(
            classify_elevated_shell_error(cancel),
            ElevatedLaunchError::Cancelled
        );

        let denied = windows::core::Error::from_hresult(ERROR_ACCESS_DENIED.to_hresult());
        match classify_elevated_shell_error(denied) {
            ElevatedLaunchError::Failed(msg) => assert!(msg.contains("ShellExecuteExW failed")),
            other => panic!("expected Failed, got {other:?}"),
        }
    }
}
