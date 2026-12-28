use crate::desktop_switch::{is_elevated_admin, restrict_service_data_dir};
use std::path::{Path, PathBuf};
use std::time::Duration;
use versyxdesk_core::updater::SemVer;

pub const SERVICE_NAME: &str = "VersyxDeskHost";
pub const SERVICE_DISPLAY_NAME: &str = "VersyxDesk Native Host";
pub const SERVICE_DESCRIPTION: &str = "Encrypted 60 FPS Windows remote desktop streaming host with UAC and Lock Screen support (Versyx Digital).";

/// Structured exit codes returned by elevated `--update-service` invocations so the unelevated
/// Host Card can report exact outcomes via `GetExitCodeProcess` without passing writable file paths
/// across the UAC boundary.
pub mod update_exit {
    pub const SUCCESS: u32 = 0;
    pub const NOT_ADMIN: u32 = 10;
    pub const INVALID_REQUEST: u32 = 11;
    pub const VERIFICATION_FAILED: u32 = 12;
    pub const SWAP_FAILED: u32 = 13;
    pub const HEALTH_CHECK_ROLLED_BACK: u32 = 14;
    pub const ROLLBACK_FAILED: u32 = 15;

    pub fn describe(code: u32) -> &'static str {
        match code {
            SUCCESS => "SYSTEM service updated and restarted successfully",
            NOT_ADMIN => "Administrator privileges are required to update the SYSTEM service",
            INVALID_REQUEST => "Invalid service update request or service is not installed",
            VERIFICATION_FAILED => {
                "Update verification failed against GitHub SHA256SUMS.txt (service untouched)"
            }
            SWAP_FAILED => "Failed stopping or swapping the SYSTEM service binary (rolled back)",
            HEALTH_CHECK_ROLLED_BACK => {
                "Updated service failed health check and was rolled back to the previous version"
            }
            ROLLBACK_FAILED => {
                "Service update and automatic rollback both failed — inspect service.log"
            }
            _ => "Elevated service updater exited unexpectedly — inspect service.log",
        }
    }

    pub fn localized_describe(
        code: u32,
        lang: versyxdesk_core::i18n::ResolvedLanguage,
    ) -> std::borrow::Cow<'static, str> {
        use versyxdesk_core::i18n::{self, MsgKey};
        let key = match code {
            SUCCESS => MsgKey::HostServiceUpdateExitSuccess,
            NOT_ADMIN => MsgKey::HostServiceUpdateExitNotAdmin,
            INVALID_REQUEST => MsgKey::HostServiceUpdateExitInvalidRequest,
            VERIFICATION_FAILED => MsgKey::HostServiceUpdateExitVerificationFailed,
            SWAP_FAILED => MsgKey::HostServiceUpdateExitSwapFailed,
            HEALTH_CHECK_ROLLED_BACK => MsgKey::HostServiceUpdateExitHealthCheckRolledBack,
            ROLLBACK_FAILED => MsgKey::HostServiceUpdateExitRollbackFailed,
            _ => MsgKey::HostServiceUpdateExitUnexpected,
        };
        i18n::t(lang, key)
    }
}

#[derive(Debug, Clone, Default)]
pub struct ServiceUpdateRequest {
    pub target_version: Option<String>,
    pub staged_path: Option<PathBuf>,
    pub expected_sha256: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceUpdateError {
    pub exit_code: u32,
    pub message: String,
}

impl ServiceUpdateError {
    pub fn new(exit_code: u32, message: impl Into<String>) -> Self {
        Self {
            exit_code,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for ServiceUpdateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ServiceUpdateError {}

/// Validates and formats the elevated `--update-service` CLI arguments using Windows
/// `CommandLineToArgvW` quoting rules.
pub fn format_update_service_args(
    version: &str,
    staged_path: &Path,
    expected_sha256: &str,
) -> Result<String, String> {
    let ver = SemVer::parse(version)
        .filter(|v| !v.is_prerelease())
        .ok_or_else(|| format!("Invalid stable target version: {version}"))?;
    let sha_clean = expected_sha256.trim().to_ascii_lowercase();
    if sha_clean.len() != 64 || !sha_clean.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("Expected SHA-256 digest must be a 64-character hex string".into());
    }
    if staged_path.as_os_str().is_empty() {
        return Err("Staged executable path cannot be empty".into());
    }
    let staged_lossy = staged_path.to_string_lossy();
    if staged_lossy.chars().any(|c| matches!(c, '\0' | '\r' | '\n')) {
        return Err("Staged executable path contains forbidden control characters".into());
    }
    if !versyxdesk_core::updater::is_local_disk_path(staged_path) {
        return Err("Staged executable path must be a local drive path".into());
    }
    let quoted_staged = quote_windows_shell_path(staged_path);
    Ok(format!(
        "--update-service --target-version {ver} --staged {quoted_staged} --expected-sha256 {sha_clean}"
    ))
}

/// Owned handle to a detached `--update-service` child process spawned via
/// [`spawn_detached_service_updater`]. Dropping without awaiting cleanly closes the Win32 handle
/// without terminating the child; calling [`wait_for_exit`] blocks until the helper exits and
/// returns its Windows exit code so the caller can detect pre-stop failures and release its
/// single-flight update lock.
pub struct DetachedUpdaterProcess {
    #[cfg(target_os = "windows")]
    raw_handle: usize,
}

impl DetachedUpdaterProcess {
    #[cfg(target_os = "windows")]
    pub(crate) fn from_raw(handle: windows::Win32::Foundation::HANDLE) -> Self {
        Self {
            raw_handle: handle.0 as usize,
        }
    }

    /// Waits until the detached `--update-service` helper exits and returns its Windows exit code.
    /// Must only be called on a blocking worker thread (e.g., `tokio::task::spawn_blocking`).
    pub fn wait_for_exit(mut self) -> Result<u32, String> {
        #[cfg(target_os = "windows")]
        {
            use std::ffi::c_void;
            use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
            use windows::Win32::System::Threading::{
                GetExitCodeProcess, INFINITE, WaitForSingleObject,
            };

            let raw = std::mem::take(&mut self.raw_handle);
            if raw == 0 {
                return Err("Detached updater handle was already closed".into());
            }
            let h = HANDLE(raw as *mut c_void);
            let wait_res = unsafe { WaitForSingleObject(h, INFINITE) };
            let mut exit_code: u32 = 1;
            let code_ok = if wait_res == WAIT_OBJECT_0 {
                unsafe { GetExitCodeProcess(h, &mut exit_code) }.is_ok()
            } else {
                false
            };
            unsafe {
                let _ = CloseHandle(h);
            }
            if wait_res != WAIT_OBJECT_0 {
                return Err(format!(
                    "WaitForSingleObject on detached updater returned {wait_res:?}"
                ));
            }
            if !code_ok {
                return Err("Failed reading detached updater exit code".into());
            }
            Ok(exit_code)
        }
        #[cfg(not(target_os = "windows"))]
        {
            Err("Detached Windows Service updates are only supported on Windows.".into())
        }
    }
}

#[cfg(target_os = "windows")]
impl Drop for DetachedUpdaterProcess {
    fn drop(&mut self) {
        if self.raw_handle != 0 {
            let h = windows::Win32::Foundation::HANDLE(self.raw_handle as *mut std::ffi::c_void);
            self.raw_handle = 0;
            unsafe {
                let _ = windows::Win32::Foundation::CloseHandle(h);
            }
        }
    }
}

/// Spawns a detached, Job-Object-broken-away `VersyxDesk-Host.exe --update-service ...` child
/// process from inside the `NT AUTHORITY\SYSTEM` session worker so that stopping `VersyxDeskHost`
/// mid-swap closes the supervisor Job Object without killing the updater.
pub fn spawn_detached_service_updater(
    version: &str,
    staged_path: &Path,
    expected_sha256: &str,
) -> Result<DetachedUpdaterProcess, String> {
    let args = format_update_service_args(version, staged_path, expected_sha256)?;
    #[cfg(target_os = "windows")]
    {
        if !is_elevated_admin() {
            return Err("SYSTEM or Administrator privileges are required to spawn the service updater.".into());
        }
        win_scm::spawn_detached_updater(&args)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = args;
        Err("Detached Windows Service updates are only supported on Windows.".into())
    }
}

pub(crate) fn quote_windows_shell_path(path: &Path) -> String {
    let normalized = crate::tray::normalize_shell_path(path);
    let mut cleaned = normalized
        .to_string_lossy()
        .replace(['"', '\0', '\r', '\n'], "");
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
    format!("\"{cleaned}\"")
}

/// Validates `--update-service` CLI flag combinations and enforces anti-downgrade policy.
pub fn validate_service_update_request_flags(
    req: &ServiceUpdateRequest,
    installed: Option<&SemVer>,
) -> Result<Option<SemVer>, ServiceUpdateError> {
    if let Some(ref staged) = req.staged_path {
        let raw_ver = req.target_version.as_deref().ok_or_else(|| {
            ServiceUpdateError::new(
                update_exit::INVALID_REQUEST,
                "--target-version is required when using --update-service --staged",
            )
        })?;
        let target_ver = validate_service_update_version(raw_ver, installed)?;
        if let Some(ref exp) = req.expected_sha256 {
            let clean = exp.trim();
            if clean.len() != 64 || !clean.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(ServiceUpdateError::new(
                    update_exit::INVALID_REQUEST,
                    "Invalid --expected-sha256 digest format",
                ));
            }
        }
        let staged_lossy = staged.to_string_lossy();
        if staged.as_os_str().is_empty()
            || staged_lossy.chars().any(|c| matches!(c, '\0' | '\r' | '\n'))
            || !versyxdesk_core::updater::is_local_disk_path(staged)
        {
            return Err(ServiceUpdateError::new(
                update_exit::INVALID_REQUEST,
                "Staged executable path must be a local drive path (UNC and device paths are rejected)",
            ));
        }
        Ok(Some(target_ver))
    } else {
        if req.target_version.is_some() || req.expected_sha256.is_some() {
            return Err(ServiceUpdateError::new(
                update_exit::INVALID_REQUEST,
                "--target-version and --expected-sha256 require --staged",
            ));
        }
        Ok(None)
    }
}

/// Enforces anti-downgrade policy for `--update-service`: `target` must be a stable release
/// strictly newer than `installed` (when an installed version is known).
pub fn validate_service_update_version(
    target_raw: &str,
    installed: Option<&SemVer>,
) -> Result<SemVer, ServiceUpdateError> {
    let target = SemVer::parse(target_raw).ok_or_else(|| {
        ServiceUpdateError::new(
            update_exit::INVALID_REQUEST,
            format!("Invalid target version: {target_raw}"),
        )
    })?;
    if target.is_prerelease() {
        return Err(ServiceUpdateError::new(
            update_exit::INVALID_REQUEST,
            format!("Pre-release versions cannot be installed via --update-service (v{target})"),
        ));
    }
    if let Some(cur) = installed
        && target <= *cur
    {
        return Err(ServiceUpdateError::new(
            update_exit::INVALID_REQUEST,
            format!("Refusing to install v{target}: installed service is already v{cur}"),
        ));
    }
    Ok(target)
}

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

    pub fn localized_label(
        self,
        lang: versyxdesk_core::i18n::ResolvedLanguage,
    ) -> std::borrow::Cow<'static, str> {
        use versyxdesk_core::i18n::{self, MsgKey};
        let key = match self {
            Self::NotInstalled => MsgKey::HostServiceStateNotInstalled,
            Self::Stopped => MsgKey::HostServiceStateStopped,
            Self::StartPending => MsgKey::HostServiceStateStarting,
            Self::StopPending => MsgKey::HostServiceStateStopping,
            Self::Running => MsgKey::HostServiceStateRunningSystem,
            Self::Unknown => MsgKey::HostServiceStateUnknown,
        };
        i18n::t(lang, key)
    }
}

#[cfg(target_os = "windows")]
fn resolve_known_folder(folder_id: &windows::core::GUID) -> Option<PathBuf> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{KF_FLAG_DEFAULT, SHGetKnownFolderPath};

    unsafe {
        let pwstr = SHGetKnownFolderPath(folder_id, KF_FLAG_DEFAULT, None).ok()?;
        let s = pwstr.to_string().ok();
        CoTaskMemFree(Some(pwstr.0 as *const core::ffi::c_void));
        s.map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    }
}

/// Secure admin-only installation directory (`%ProgramFiles%\VersyxDesk\VersyxDesk-Host.exe`)
/// resolved via Win32 `SHGetKnownFolderPath(FOLDERID_ProgramFiles)` (never process env vars,
/// defeating split-token UAC environment injection).
pub fn service_install_exe_path() -> PathBuf {
    #[cfg(target_os = "windows")]
    let base = resolve_known_folder(&windows::Win32::UI::Shell::FOLDERID_ProgramFiles)
        .unwrap_or_else(|| PathBuf::from(r"C:\Program Files"));
    #[cfg(not(target_os = "windows"))]
    let base = PathBuf::from(r"C:\Program Files");
    base.join("VersyxDesk").join("VersyxDesk-Host.exe")
}

/// Shared `SYSTEM`-accessible service data directory (`%ProgramData%\VersyxDesk-Host`) resolved
/// via Win32 `SHGetKnownFolderPath(FOLDERID_ProgramData)` (never process env vars, defeating
/// split-token UAC environment injection).
pub fn service_data_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    let base = resolve_known_folder(&windows::Win32::UI::Shell::FOLDERID_ProgramData)
        .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
    #[cfg(not(target_os = "windows"))]
    let base = PathBuf::from(r"C:\ProgramData");
    base.join("VersyxDesk-Host")
}

const SERVICE_VERSION_FILE: &str = "service-version";
const MAX_SERVICE_VERSION_BYTES: u64 = 128;

fn read_recorded_service_version(data_dir: &Path) -> Option<SemVer> {
    use std::io::Read as _;
    let ver_path = data_dir.join(SERVICE_VERSION_FILE);
    versyxdesk_core::updater::reject_symlink_or_reparse_point(&ver_path).ok()?;
    let meta = std::fs::symlink_metadata(&ver_path).ok()?;
    if !meta.is_file() || meta.len() > MAX_SERVICE_VERSION_BYTES {
        return None;
    }
    let file = std::fs::File::open(&ver_path).ok()?;
    let mut raw = String::new();
    file.take(MAX_SERVICE_VERSION_BYTES)
        .read_to_string(&mut raw)
        .ok()?;
    SemVer::parse(&raw)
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

/// Updates an already-installed `VersyxDeskHost` `NT AUTHORITY\SYSTEM` Windows Service cleanly:
///
/// - Enforces Administrator elevation and verifies the service is installed.
/// - Re-verifies every binary against official pinned GitHub HTTPS `SHA256SUMS.txt` (ignoring
///   `VERSYXDESK_UPDATE_URL` to defeat UAC environment injection).
/// - Copies & cryptographically verifies `<install_exe>.new` inside admin-only `%ProgramFiles%`
///   **before** stopping the service (zero downtime on failure, zero TOCTOU).
/// - Stops the service, atomically swaps `<install_exe>` via `.old`/`.new` (succeeding even if an
///   unelevated Host Card is currently executing from `%ProgramFiles%`), restarts, verifies health,
///   and automatically rolls back to the previous binary on startup failure.
pub fn update_installed_service(
    req: ServiceUpdateRequest,
) -> Result<String, ServiceUpdateError> {
    #[cfg(target_os = "windows")]
    {
        if !is_elevated_admin() {
            return Err(ServiceUpdateError::new(
                update_exit::NOT_ADMIN,
                "Administrator privileges are required to update the VersyxDeskHost Windows Service. Re-run from an elevated PowerShell window or update via the Host Card.",
            ));
        }
        win_scm::update_installed_service(req)
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = req;
        Err(ServiceUpdateError::new(
            update_exit::INVALID_REQUEST,
            "Windows Service updates are only supported on Windows.",
        ))
    }
}

/// Named manual-reset Win32 event name used by the Session-0 service supervisor to request
/// graceful shutdown of a `--session-worker` (so display restore, curtain teardown, audit flush,
/// and `.vxd-part-*.tmp` cleanup finish cleanly before any fallback `TerminateProcess`).
pub fn worker_stop_event_name(pid: u32) -> String {
    format!(r"Global\VersyxDeskHostWorkerStop-{pid}")
}

/// Spawns a lightweight background waiter thread inside a `--session-worker` that waits on the
/// supervisor's `SYSTEM`/`Administrators`-only stop event (`Global\VersyxDeskHostWorkerStop-<pid>`)
/// and invokes `on_stop()` as soon as the Session-0 service requests shutdown or session handoff.
pub fn spawn_worker_stop_event_listener(on_stop: impl FnOnce() + Send + 'static) {
    #[cfg(target_os = "windows")]
    {
        win_scm::spawn_worker_stop_event_listener(on_stop);
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = on_stop;
    }
}

/// Computes a bounded backoff delay (in ms) when the Session-0 service supervisor observes rapid
/// worker exits or console-session flapping during boot/Windows Update transitions.
pub(crate) fn supervisor_respawn_backoff_ms(rapid_streak: u32) -> u32 {
    match rapid_streak {
        0 => 0,
        1 => 500,
        2 => 1_000,
        3 => 2_000,
        _ => 3_000,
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
    TimedOut,
    Failed(String),
}

impl std::fmt::Display for ElevatedLaunchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cancelled => f.write_str("UAC elevation prompt was cancelled"),
            Self::TimedOut => f.write_str("Elevated operation timed out waiting for completion"),
            Self::Failed(msg) => f.write_str(msg),
        }
    }
}

/// Launches `exe_path` elevated via UAC (`ShellExecuteExW("runas")` with
/// `SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI | SEE_MASK_NOCLOSEPROCESS`) on a dedicated COM STA
/// thread, waits up to `timeout` for the elevated child process to exit, and returns its Windows
/// exit code. Always call from a background executor — never on GPUI's UI thread.
pub fn launch_elevated_exe_and_wait_sync(
    exe_path: &Path,
    args: String,
    timeout: Duration,
) -> Result<u32, ElevatedLaunchError> {
    #[cfg(target_os = "windows")]
    {
        let owned_exe = exe_path.to_path_buf();
        let handle = std::thread::Builder::new()
            .name("versyxdesk-uac-wait".into())
            .spawn(move || -> Result<u32, ElevatedLaunchError> {
                use std::os::windows::ffi::OsStrExt;
                use windows::Win32::Foundation::{
                    CloseHandle, HWND, WAIT_OBJECT_0, WAIT_TIMEOUT,
                };
                use windows::Win32::System::Com::{
                    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx,
                    CoUninitialize,
                };
                use windows::Win32::System::Threading::{
                    GetExitCodeProcess, WaitForSingleObject,
                };
                use windows::Win32::UI::Shell::{
                    SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS,
                    SHELLEXECUTEINFOW, ShellExecuteExW,
                };
                use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;
                use windows::core::{PCWSTR, w};

                let exe = crate::tray::normalize_shell_path(&owned_exe);
                let exe_w: Vec<u16> = exe
                    .as_os_str()
                    .encode_wide()
                    .chain(std::iter::once(0))
                    .collect();
                let args_w: Vec<u16> = args.encode_utf16().chain(std::iter::once(0)).collect();

                let proc_handle = unsafe {
                    let hr =
                        CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
                    let need_uninit = hr.is_ok();

                    let mut sei = SHELLEXECUTEINFOW {
                        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
                        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI | SEE_MASK_NOCLOSEPROCESS,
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
                            ElevatedLaunchError::TimedOut => {}
                            ElevatedLaunchError::Failed(msg) => {
                                tracing::warn!("Elevated launch failed: {msg}");
                            }
                        }
                        return Err(classified);
                    }
                    sei.hProcess
                };

                if proc_handle.is_invalid() {
                    return Err(ElevatedLaunchError::Failed(
                        "Elevated process handle was unavailable".into(),
                    ));
                }

                let wait_ms = timeout.as_millis().clamp(1, u32::MAX as u128 - 1) as u32;
                let wait_res = unsafe { WaitForSingleObject(proc_handle, wait_ms) };
                if wait_res == WAIT_OBJECT_0 {
                    let mut exit_code: u32 = 1;
                    let ok = unsafe { GetExitCodeProcess(proc_handle, &mut exit_code) }.is_ok();
                    unsafe {
                        let _ = CloseHandle(proc_handle);
                    }
                    if ok {
                        Ok(exit_code)
                    } else {
                        Err(ElevatedLaunchError::Failed(
                            "Failed reading elevated process exit code".into(),
                        ))
                    }
                } else {
                    unsafe {
                        let _ = CloseHandle(proc_handle);
                    }
                    if wait_res == WAIT_TIMEOUT {
                        Err(ElevatedLaunchError::TimedOut)
                    } else {
                        Err(ElevatedLaunchError::Failed(format!(
                            "WaitForSingleObject returned unexpected status {wait_res:?}"
                        )))
                    }
                }
            })
            .map_err(|e| {
                ElevatedLaunchError::Failed(format!("Failed spawning UAC wait thread: {e}"))
            })?;

        handle.join().map_err(|_| {
            ElevatedLaunchError::Failed("UAC wait thread panicked".to_string())
        })?
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = (exe_path, args, timeout);
        Err(ElevatedLaunchError::Failed(
            "Elevated UAC launch is only supported on Windows".into(),
        ))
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
                            ElevatedLaunchError::TimedOut => {}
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
        DetachedUpdaterProcess, SERVICE_DESCRIPTION, SERVICE_DISPLAY_NAME, SERVICE_NAME,
        SERVICE_VERSION_FILE, ServiceState, ServiceUpdateError, ServiceUpdateRequest,
        quote_windows_shell_path, read_recorded_service_version, resolve_known_folder,
        restrict_service_data_dir, service_data_dir, service_install_exe_path, update_exit,
        validate_service_update_request_flags, validate_service_update_version,
    };
    use versyxdesk_core::updater::{self, SemVer, UpdateCheckOutcome, UpdateTarget};
    use std::ffi::c_void;
    use std::fs;
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::{
        CloseHandle, ERROR_ACCESS_DENIED, ERROR_SUCCESS, HANDLE, HLOCAL, LocalFree, WAIT_OBJECT_0,
    };
    use windows::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows::Win32::Security::{
        AdjustTokenPrivileges, DuplicateTokenEx, LUID_AND_ATTRIBUTES, LookupPrivilegeValueW,
        PSECURITY_DESCRIPTOR, SE_PRIVILEGE_ENABLED, SECURITY_ATTRIBUTES, SecurityImpersonation,
        SetTokenInformation, TOKEN_ADJUST_PRIVILEGES, TOKEN_ALL_ACCESS, TOKEN_PRIVILEGES,
        TokenPrimary, TokenSessionId,
    };
    use windows::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_BREAKAWAY_OK,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JobObjectExtendedLimitInformation, SetInformationJobObject,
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
        CREATE_BREAKAWAY_FROM_JOB, CREATE_NO_WINDOW, CreateEventW, CreateProcessAsUserW,
        CreateProcessW, GetCurrentProcess, GetExitCodeProcess, INFINITE, OpenProcessToken,
        PROCESS_INFORMATION, ResetEvent, STARTUPINFOW, SetEvent, TerminateProcess,
        WaitForMultipleObjects, WaitForSingleObject,
    };
    use windows::core::{PCWSTR, PWSTR, w};

    const CREATE_NO_WINDOW_U32: u32 = 0x0800_0000;

    static SERVICE_DATA_DIR_SLOT: OnceLock<PathBuf> = OnceLock::new();
    static SERVICE_STOP_FLAG: AtomicBool = AtomicBool::new(false);
    static SERVICE_SESSION_CHANGED: AtomicBool = AtomicBool::new(false);
    static SERVICE_WAKE_EVENT: Mutex<Option<usize>> = Mutex::new(None);
    static SERVICE_STATUS_HANDLE_SLOT: Mutex<Option<usize>> = Mutex::new(None);
    static SERVICE_CHECKPOINT: AtomicU32 = AtomicU32::new(1);

    fn signal_service_wake_event() {
        if let Ok(guard) = SERVICE_WAKE_EVENT.lock()
            && let Some(raw) = *guard
            && raw != 0
        {
            unsafe {
                let _ = SetEvent(HANDLE(raw as *mut c_void));
            }
        }
    }

    fn create_system_admin_named_manual_event(name: &str) -> Option<HANDLE> {
        let wide_name = to_wide_null(name);
        let sddl = w!("O:SYD:P(A;;GA;;;SY)(A;;GA;;;BA)");
        let mut sd = PSECURITY_DESCRIPTOR::default();
        let sd_ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl,
                SDDL_REVISION_1,
                &mut sd,
                None,
            )
            .is_ok()
        };
        if !sd_ok || sd.0.is_null() {
            return None;
        }
        let sa = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd.0,
            bInheritHandle: false.into(),
        };
        let ev = unsafe { CreateEventW(Some(&sa), true, false, PCWSTR(wide_name.as_ptr())) }.ok();
        unsafe {
            let _ = LocalFree(Some(HLOCAL(sd.0)));
        }
        ev
    }

    pub fn spawn_worker_stop_event_listener(on_stop: impl FnOnce() + Send + 'static) {
        let pid = std::process::id();
        let ev_name = super::worker_stop_event_name(pid);
        let Some(ev) = create_system_admin_named_manual_event(&ev_name) else {
            tracing::warn!("Failed creating/opening worker stop event {ev_name}");
            return;
        };
        let raw = ev.0 as usize;
        if std::thread::Builder::new()
            .name("versyxdesk-worker-stop".into())
            .spawn(move || {
                let h = HANDLE(raw as *mut c_void);
                let res = unsafe { WaitForSingleObject(h, INFINITE) };
                unsafe {
                    let _ = CloseHandle(h);
                }
                if res == WAIT_OBJECT_0 {
                    on_stop();
                }
            })
            .is_err()
        {
            unsafe {
                let _ = CloseHandle(ev);
            }
        }
    }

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

    fn resolve_system_netsh_path() -> PathBuf {
        resolve_known_folder(&windows::Win32::UI::Shell::FOLDERID_System)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows\System32"))
            .join("netsh.exe")
    }

    const FIREWALL_RULE_TCP_NAME: &str = "VersyxDesk Native Host (Service)";
    const FIREWALL_RULE_QUIC_NAME: &str = "VersyxDesk Native Host QUIC (Service)";
    const FIREWALL_RULE_MDNS_NAME: &str = "VersyxDesk Native Host mDNS (Service)";

    fn remove_firewall_rules() {
        let netsh = resolve_system_netsh_path();
        if !netsh.is_file() {
            return;
        }
        for rule_name in [
            FIREWALL_RULE_TCP_NAME,
            FIREWALL_RULE_QUIC_NAME,
            FIREWALL_RULE_MDNS_NAME,
        ] {
            let name_arg = format!("name={rule_name}");
            let _ = std::process::Command::new(&netsh)
                .args(["advfirewall", "firewall", "delete", "rule", &name_arg])
                .creation_flags(CREATE_NO_WINDOW_U32)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
        }
    }

    fn ensure_firewall_rule(installed_exe: &Path, port: u16) {
        let netsh = resolve_system_netsh_path();
        if !netsh.is_file() {
            return;
        }
        remove_firewall_rules();

        let exe_str = installed_exe.to_string_lossy().to_string();
        let port_arg = format!("localport={port}");
        let program_arg = format!("program={exe_str}");
        let tcp_name_arg = format!("name={FIREWALL_RULE_TCP_NAME}");
        let _ = std::process::Command::new(&netsh)
            .args([
                "advfirewall",
                "firewall",
                "add",
                "rule",
                &tcp_name_arg,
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

        // Companion Private-profile inbound rule for optional QUIC (UDP + TLS 1.3) transport on
        // the same host port so non-interactive SYSTEM services accept QUIC clients seamlessly.
        let quic_name_arg = format!("name={FIREWALL_RULE_QUIC_NAME}");
        let _ = std::process::Command::new(&netsh)
            .args([
                "advfirewall",
                "firewall",
                "add",
                "rule",
                &quic_name_arg,
                "dir=in",
                "action=allow",
                "protocol=UDP",
                &port_arg,
                "profile=private",
                &program_arg,
            ])
            .creation_flags(CREATE_NO_WINDOW_U32)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();

        // Companion Private-profile inbound rule for LAN mDNS discovery (`_versyxdesk._tcp.local.`)
        // so non-interactive SYSTEM services can reply to LAN discovery queries on UDP 5353.
        let mdns_name_arg = format!("name={FIREWALL_RULE_MDNS_NAME}");
        let mdns_port_arg = format!(
            "localport={}",
            versyxdesk_core::desktop::discovery::MDNS_PORT
        );
        let _ = std::process::Command::new(&netsh)
            .args([
                "advfirewall",
                "firewall",
                "add",
                "rule",
                &mdns_name_arg,
                "dir=in",
                "action=allow",
                "protocol=UDP",
                &mdns_port_arg,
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
        if let Some(lad) = resolve_known_folder(&windows::Win32::UI::Shell::FOLDERID_LocalAppData) {
            candidates.push(lad.join("VersyxDesk-Host"));
        }

        for src_dir in candidates {
            if !updater::is_local_disk_path(&src_dir)
                || updater::reject_ancestors_reparse_points(&src_dir).is_err()
            {
                continue;
            }
            let host_json = src_dir.join("host.json");
            if updater::reject_symlink_or_reparse_point(&host_json).is_err()
                || !fs::symlink_metadata(&host_json).is_ok_and(|m| m.is_file())
            {
                continue;
            }
            for fname in ["host.json", "host-cert.der", "host-key.der"] {
                let from = src_dir.join(fname);
                let to = target_data_dir.join(fname);
                if updater::reject_symlink_or_reparse_point(&from).is_ok()
                    && updater::reject_symlink_or_reparse_point(&to).is_ok()
                    && fs::symlink_metadata(&from).is_ok_and(|m| m.is_file())
                    && !to.exists()
                {
                    if fname == "host.json" {
                        migrate_host_json_unsealing_user_dpapi(&from, &to);
                    } else {
                        let _ = fs::copy(&from, &to);
                    }
                }
            }
            break;
        }
    }

    /// Migrates a standalone user's `host.json` into `%ProgramData%\VersyxDesk-Host\host.json`
    /// (already Protected-DACL locked to `SYSTEM` + `Administrators`). Unseals interactive-user
    /// `vxd-dpapi-v1:` tokens so the `NT AUTHORITY\SYSTEM` service can read them on first boot and
    /// immediately re-seal them under `SYSTEM`'s own DPAPI master key.
    fn migrate_host_json_unsealing_user_dpapi(from: &Path, to: &Path) {
        use versyxdesk_core::store::vault::{
            HOST_DPAPI_ENTROPY, dpapi_unseal_string, is_dpapi_sealed,
        };
        let Ok(raw) = fs::read_to_string(from) else {
            return;
        };
        let Ok(mut val) = serde_json::from_str::<serde_json::Value>(&raw) else {
            let _ = fs::copy(from, to);
            return;
        };
        if let Some(tok) = val.get("token").and_then(|v| v.as_str())
            && is_dpapi_sealed(tok)
            && let Ok(plain) = dpapi_unseal_string(tok, HOST_DPAPI_ENTROPY)
        {
            val["token"] = serde_json::Value::String(plain);
        }
        if let Some(arr) = val.get_mut("scopedTokens").and_then(|v| v.as_array_mut()) {
            for item in arr {
                if let Some(tok) = item.get("token").and_then(|v| v.as_str())
                    && is_dpapi_sealed(tok)
                    && let Ok(plain) = dpapi_unseal_string(tok, HOST_DPAPI_ENTROPY)
                {
                    item["token"] = serde_json::Value::String(plain);
                }
            }
        }
        if let Ok(bytes) = serde_json::to_vec_pretty(&val) {
            let _ = versyxdesk_core::store::config::atomic_write_bytes_system_admins(to, &bytes);
        }
    }

    fn write_installed_service_version(data_dir: &Path, version: &str) -> std::io::Result<()> {
        let ver_path = data_dir.join(SERVICE_VERSION_FILE);
        versyxdesk_core::store::config::atomic_write_bytes_system_admins(
            &ver_path,
            version.as_bytes(),
        )
    }

    fn detect_installed_service_version(install_exe: &Path, data_dir: &Path) -> Option<SemVer> {
        // Take the maximum across all trusted sources so no single stale/unavailable source can
        // lower the anti-downgrade baseline.
        let mut candidates: Vec<SemVer> = Vec::with_capacity(3);
        if let Some(snap) = crate::ipc::probe_service_ipc()
            && let Some(ver) = SemVer::parse(&snap.host_version)
        {
            candidates.push(ver);
        }
        if let Ok(cur_exe) = std::env::current_exe()
            && let (Ok(a), Ok(b)) = (fs::canonicalize(&cur_exe), fs::canonicalize(install_exe))
            && a == b
            && let Some(ver) = SemVer::parse(env!("CARGO_PKG_VERSION"))
        {
            candidates.push(ver);
        }
        if let Some(ver) = read_recorded_service_version(data_dir) {
            candidates.push(ver);
        }
        candidates.into_iter().max()
    }

    fn configure_and_start_service(
        install_exe: &Path,
        data_dir: &Path,
        create_if_missing: bool,
    ) -> anyhow::Result<bool> {
        enable_software_sas_generation();
        let configured_port = read_configured_port(data_dir);
        ensure_firewall_rule(install_exe, configured_port);

        let bin_cmd = format!(
            "{} --service --data-dir {}",
            quote_windows_shell_path(install_exe),
            quote_windows_shell_path(data_dir)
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
                Err(open_err) => {
                    if !create_if_missing {
                        let _ = CloseServiceHandle(scm);
                        anyhow::bail!("VersyxDeskHost service not installed: {open_err}");
                    }
                    CreateServiceW(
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
                    })?
                }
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

            let start_res = StartServiceW(svc, None);
            let started = wait_for_service_state(svc, SERVICE_RUNNING, Duration::from_secs(15));
            let _ = CloseServiceHandle(svc);
            let _ = CloseServiceHandle(scm);

            if !started && let Err(err) = start_res {
                anyhow::bail!("StartServiceW failed: {err}");
            }
            Ok(started)
        }
    }

    pub fn install_and_start(migrate_from: Option<&Path>) -> anyhow::Result<String> {
        let current_exe = std::env::current_exe()?;
        let install_exe = service_install_exe_path();
        let data_dir = service_data_dir();

        if let Some(parent) = install_exe.parent() {
            updater::reject_symlink_or_reparse_point(parent).map_err(anyhow::Error::msg)?;
            fs::create_dir_all(parent)?;
            updater::reject_symlink_or_reparse_point(parent).map_err(anyhow::Error::msg)?;
        }
        updater::reject_symlink_or_reparse_point(&data_dir).map_err(anyhow::Error::msg)?;
        fs::create_dir_all(&data_dir)?;
        updater::reject_symlink_or_reparse_point(&data_dir).map_err(anyhow::Error::msg)?;
        // Lock down `%ProgramData%\VersyxDesk-Host` BEFORE migrating secrets (`host.json`,
        // `host-key.der`) so migrated files inherit `SYSTEM` + `Administrators` only from creation.
        restrict_service_data_dir(&data_dir)
            .map_err(|e| anyhow::anyhow!("Failed hardening service data directory ACL: {e}"))?;
        migrate_user_config_if_needed(&data_dir, migrate_from);
        restrict_service_data_dir(&data_dir)
            .map_err(|e| anyhow::anyhow!("Failed hardening service data directory ACL: {e}"))?;

        let same_file = fs::canonicalize(&current_exe)
            .ok()
            .zip(fs::canonicalize(&install_exe).ok())
            .is_some_and(|(a, b)| a == b);

        // Prepare replacement inside `%ProgramFiles%\VersyxDesk\` BEFORE stopping the running
        // service, then use an atomic NTFS rename swap (`exe -> exe.old`, `exe.new -> exe`) so
        // upgrades succeed even while an unelevated Host Card is executing from `%ProgramFiles%`.
        let prepared = if !same_file {
            Some(
                updater::prepare_executable_replacement(&install_exe, &current_exe, None)
                    .map_err(|e| anyhow::anyhow!("Failed preparing service binary: {e}"))?
                    .allow_reboot_delete(true),
            )
        } else {
            None
        };

        // Stop existing service before swapping the binary in `%ProgramFiles%\VersyxDesk\`.
        let _ = stop_existing();

        if let Some(swap) = prepared {
            swap.commit()
                .map_err(|e| anyhow::anyhow!("Failed installing service binary: {e}"))?;
        }

        let started = configure_and_start_service(&install_exe, &data_dir, true)?;
        write_installed_service_version(&data_dir, env!("CARGO_PKG_VERSION"))
            .map_err(|e| anyhow::anyhow!("Failed recording installed service version: {e}"))?;
        restrict_service_data_dir(&data_dir)
            .map_err(|e| anyhow::anyhow!("Failed hardening service data directory ACL: {e}"))?;
        let _ = updater::cleanup_old_executables_for(&install_exe, false);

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

    fn stop_existing_strict(timeout: Duration) -> Result<(), String> {
        unsafe {
            let scm = OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_CONNECT)
                .map_err(|e| format!("OpenSCManagerW failed: {e}"))?;
            let name_w = to_wide_null(SERVICE_NAME);
            let Ok(svc) = OpenServiceW(
                scm,
                PCWSTR(name_w.as_ptr()),
                SERVICE_STOP | SERVICE_QUERY_STATUS,
            ) else {
                let _ = CloseServiceHandle(scm);
                return Err("VersyxDeskHost service is not installed".into());
            };
            let mut st = SERVICE_STATUS::default();
            if QueryServiceStatus(svc, &mut st).is_ok() && st.dwCurrentState == SERVICE_STOPPED {
                let _ = CloseServiceHandle(svc);
                let _ = CloseServiceHandle(scm);
                return Ok(());
            }
            let _ = ControlService(svc, SERVICE_CONTROL_STOP, &mut st);
            let stopped = wait_for_service_state(svc, SERVICE_STOPPED, timeout);
            let _ = CloseServiceHandle(svc);
            let _ = CloseServiceHandle(scm);
            if stopped {
                Ok(())
            } else {
                Err(format!(
                    "Timed out waiting {}s for VersyxDeskHost service to stop",
                    timeout.as_secs()
                ))
            }
        }
    }

    fn verify_started_service_health(target_ver: &SemVer, timeout: Duration) -> Result<(), String> {
        let active_sid = unsafe { WTSGetActiveConsoleSessionId() };
        if active_sid == 0xFFFF_FFFF {
            // Headless / no active interactive console session: confirm the Session-0 supervisor
            // stays alive and does not immediately crash.
            std::thread::sleep(Duration::from_secs(2));
            return match query_state() {
                ServiceState::Running => Ok(()),
                other => Err(format!(
                    "Service failed stability check (state={})",
                    other.label()
                )),
            };
        }

        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            let st = query_state();
            if matches!(st, ServiceState::Stopped | ServiceState::NotInstalled) {
                return Err(format!(
                    "Updated service exited unexpectedly during startup (state={})",
                    st.label()
                ));
            }
            if let Some(snap) = crate::ipc::probe_service_ipc()
                && let Some(live_ver) = SemVer::parse(&snap.host_version)
                && live_ver == *target_ver
            {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(400));
        }

        Err(format!(
            "Timed out waiting for updated worker v{target_ver} to respond on IPC pipe"
        ))
    }

    pub fn update_installed_service(
        req: ServiceUpdateRequest,
    ) -> Result<String, ServiceUpdateError> {
        if query_state() == ServiceState::NotInstalled {
            return Err(ServiceUpdateError::new(
                update_exit::INVALID_REQUEST,
                "VersyxDeskHost Windows Service is not installed. Run --install-service first.",
            ));
        }

        let install_exe = service_install_exe_path();
        let data_dir = service_data_dir();
        if let Some(parent) = install_exe.parent() {
            updater::reject_symlink_or_reparse_point(parent).map_err(|e| {
                ServiceUpdateError::new(update_exit::VERIFICATION_FAILED, e)
            })?;
            fs::create_dir_all(parent).map_err(|e| {
                ServiceUpdateError::new(
                    update_exit::SWAP_FAILED,
                    format!("Failed creating service install directory: {e}"),
                )
            })?;
            updater::reject_symlink_or_reparse_point(parent).map_err(|e| {
                ServiceUpdateError::new(update_exit::VERIFICATION_FAILED, e)
            })?;
        }
        updater::reject_symlink_or_reparse_point(&data_dir).map_err(|e| {
            ServiceUpdateError::new(update_exit::VERIFICATION_FAILED, e)
        })?;
        fs::create_dir_all(&data_dir).map_err(|e| {
            ServiceUpdateError::new(
                update_exit::SWAP_FAILED,
                format!("Failed creating service data directory: {e}"),
            )
        })?;
        restrict_service_data_dir(&data_dir).map_err(|e| {
            ServiceUpdateError::new(
                update_exit::VERIFICATION_FAILED,
                format!("Failed hardening service data directory ACL: {e}"),
            )
        })?;

        let installed_ver = detect_installed_service_version(&install_exe, &data_dir);
        let validated_staged_ver =
            validate_service_update_request_flags(&req, installed_ver.as_ref())?;

        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .map_err(|e| {
                ServiceUpdateError::new(
                    update_exit::VERIFICATION_FAILED,
                    format!("Failed initializing updater runtime: {e}"),
                )
            })?;

        // Resolve `(target_ver, staged_path, official_sha256)` strictly against pinned GitHub
        // HTTPS (ignoring `VERSYXDESK_UPDATE_URL` to prevent UAC environment-variable injection).
        let (target_ver, staged_path, official_sha256) = if let Some(staged) = req.staged_path {
            let target_ver = validated_staged_ver.expect("validated when staged_path is Some");
            updater::reject_ancestors_reparse_points(&staged).map_err(|e| {
                ServiceUpdateError::new(update_exit::VERIFICATION_FAILED, e)
            })?;
            let staged_meta = fs::symlink_metadata(&staged).map_err(|e| {
                ServiceUpdateError::new(
                    update_exit::INVALID_REQUEST,
                    format!("Staged executable not found ({}): {e}", staged.display()),
                )
            })?;
            if !staged_meta.is_file() {
                return Err(ServiceUpdateError::new(
                    update_exit::INVALID_REQUEST,
                    format!("Staged path is not a regular file: {}", staged.display()),
                ));
            }

            let official_sha256 = rt
                .block_on(updater::fetch_official_release_sha256(
                    &target_ver,
                    UpdateTarget::Host,
                ))
                .map_err(|e| {
                    append_service_log(
                        &data_dir,
                        &format!("Service update v{target_ver} rejected (GitHub SHA256SUMS.txt): {e}"),
                    );
                    ServiceUpdateError::new(
                        update_exit::VERIFICATION_FAILED,
                        format!("Failed verifying release checksum against GitHub Releases: {e}"),
                    )
                })?;

            if let Some(ref exp) = req.expected_sha256
                && !updater::sha256_hex_eq(exp, &official_sha256)
            {
                append_service_log(
                    &data_dir,
                    &format!("Service update v{target_ver} rejected: expected SHA-256 did not match GitHub Releases"),
                );
                return Err(ServiceUpdateError::new(
                    update_exit::VERIFICATION_FAILED,
                    format!(
                        "Provided SHA-256 does not match official GitHub SHA256SUMS.txt for v{target_ver}"
                    ),
                ));
            }

            (target_ver, staged, official_sha256)
        } else {
            let current_str = installed_ver
                .as_ref()
                .map(ToString::to_string)
                .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string());
            let check = rt
                .block_on(updater::check_for_official_update(
                    UpdateTarget::Host,
                    &current_str,
                ))
                .map_err(|e| {
                    ServiceUpdateError::new(
                        update_exit::VERIFICATION_FAILED,
                        format!("Failed checking GitHub Releases for service update: {e}"),
                    )
                })?;
            let release = match check.outcome {
                UpdateCheckOutcome::UpToDate {
                    current_version, ..
                } => {
                    return Ok(format!(
                        "VersyxDeskHost SYSTEM service is already up to date (v{current_version})."
                    ));
                }
                UpdateCheckOutcome::UpdateAvailable(r) => r,
            };
            let target_ver =
                validate_service_update_version(&release.version, installed_ver.as_ref())?;
            let staged = rt
                .block_on(updater::download_and_verify_official_update_to_dir(
                    &release,
                    UpdateTarget::Host,
                    &data_dir,
                    |_| {},
                ))
                .map_err(|e| {
                    updater::prune_stale_staging_dirs(&data_dir, true, &current_str);
                    let _ = restrict_service_data_dir(&data_dir);
                    append_service_log(
                        &data_dir,
                        &format!("Service update v{target_ver} download/verify failed: {e}"),
                    );
                    ServiceUpdateError::new(
                        update_exit::VERIFICATION_FAILED,
                        format!("Failed downloading/verifying VersyxDesk-Host v{target_ver}: {e}"),
                    )
                })?;
            restrict_service_data_dir(&data_dir).map_err(|e| {
                ServiceUpdateError::new(
                    update_exit::VERIFICATION_FAILED,
                    format!("Failed hardening service data directory ACL after download: {e}"),
                )
            })?;
            (target_ver, staged.staged_path, staged.sha256_hex)
        };

        // Phase 1 (Zero Downtime / Zero TOCTOU): Copy staged binary into admin-only
        // `%ProgramFiles%\VersyxDesk\VersyxDesk-Host.exe.new` and verify PE `MZ` + SHA-256 on the
        // exact copied bytes BEFORE touching the running service.
        let prepared = updater::prepare_executable_replacement(
            &install_exe,
            &staged_path,
            Some(&official_sha256),
        )
        .map_err(|e| {
            append_service_log(
                &data_dir,
                &format!("Service update v{target_ver} pre-swap verification failed: {e}"),
            );
            ServiceUpdateError::new(
                update_exit::VERIFICATION_FAILED,
                format!("Staged binary failed admin-side verification: {e}"),
            )
        })?
        .allow_reboot_delete(true);

        append_service_log(
            &data_dir,
            &format!("Applying verified SYSTEM service update to v{target_ver}..."),
        );

        // Phase 2: Stop running service, commit atomic move-while-running swap.
        if let Err(stop_err) = stop_existing_strict(Duration::from_secs(15)) {
            append_service_log(&data_dir, &format!("Service stop failed: {stop_err}"));
            return Err(ServiceUpdateError::new(update_exit::SWAP_FAILED, stop_err));
        }

        let backup_old = match prepared.commit() {
            Ok(old) => old,
            Err(swap_err) => {
                append_service_log(
                    &data_dir,
                    &format!("Service binary swap failed: {swap_err}; restarting previous service"),
                );
                let _ = start_existing();
                return Err(ServiceUpdateError::new(update_exit::SWAP_FAILED, swap_err));
            }
        };

        // Phase 3: Refresh registration/firewall, start updated service, verify health.
        let start_and_health = configure_and_start_service(&install_exe, &data_dir, false)
            .map_err(|e| e.to_string())
            .and_then(|started| {
                if !started {
                    return Err("Timed out waiting for updated service to reach SERVICE_RUNNING".into());
                }
                verify_started_service_health(&target_ver, Duration::from_secs(18))
            });

        if let Err(health_err) = start_and_health {
            append_service_log(
                &data_dir,
                &format!(
                    "Updated service v{target_ver} failed health check ({health_err}); initiating automatic rollback"
                ),
            );
            // Wait up to 15s for the failing service to stop cleanly; proceed with rollback even
            // if stop times out since `rollback_executable_swap` moves locked EXEs to `.failed.*`.
            if let Err(stop_err) = stop_existing_strict(Duration::from_secs(15)) {
                append_service_log(
                    &data_dir,
                    &format!("Rollback pre-stop warning (continuing rollback): {stop_err}"),
                );
            }
            if let Some(old_path) = backup_old {
                match updater::rollback_swapped_executable_with_options(
                    &install_exe,
                    &old_path,
                    true,
                ) {
                    Ok(note) => match start_existing() {
                        Ok(_) => {
                            append_service_log(
                                &data_dir,
                                &format!("Automatic rollback succeeded{note}; previous service restarted"),
                            );
                            return Err(ServiceUpdateError::new(
                                update_exit::HEALTH_CHECK_ROLLED_BACK,
                                format!(
                                    "Updated service v{target_ver} failed health check ({health_err}) and was rolled back to the previous version"
                                ),
                            ));
                        }
                        Err(restart_err) => {
                            append_service_log(
                                &data_dir,
                                &format!(
                                    "CRITICAL: binary rolled back{note}, but restarting previous service failed: {restart_err}"
                                ),
                            );
                            return Err(ServiceUpdateError::new(
                                update_exit::ROLLBACK_FAILED,
                                format!(
                                    "Updated service failed health check ({health_err}); previous binary was restored but failed to restart ({restart_err})"
                                ),
                            ));
                        }
                    },
                    Err(rb_err) => {
                        append_service_log(
                            &data_dir,
                            &format!("CRITICAL: automatic rollback failed: {rb_err}"),
                        );
                        return Err(ServiceUpdateError::new(
                            update_exit::ROLLBACK_FAILED,
                            format!(
                                "Updated service failed health check ({health_err}) and automatic rollback failed ({rb_err})"
                            ),
                        ));
                    }
                }
            }
            return Err(ServiceUpdateError::new(
                update_exit::SWAP_FAILED,
                format!("Updated service v{target_ver} failed health check: {health_err}"),
            ));
        }

        // Phase 4: Record installed version, re-lock `%ProgramData%`, prune staging & `.old`.
        // (Phase 3's `configure_and_start_service` already refreshed TCP, QUIC UDP, and UDP 5353 firewall rules.)
        if let Err(err) = write_installed_service_version(&data_dir, &target_ver.to_string()) {
            append_service_log(
                &data_dir,
                &format!("Warning: failed recording service-version: {err}"),
            );
        }
        updater::prune_stale_staging_dirs(&data_dir, true, &target_ver.to_string());
        if let Err(err) = restrict_service_data_dir(&data_dir) {
            append_service_log(
                &data_dir,
                &format!("Warning: failed re-locking service data directory ACL: {err}"),
            );
        }
        let _ = updater::cleanup_old_executables_for(&install_exe, false);

        append_service_log(
            &data_dir,
            &format!("VersyxDeskHost SYSTEM service updated cleanly to v{target_ver}"),
        );
        Ok(format!(
            "VersyxDeskHost SYSTEM service updated to v{target_ver} and running ({}).",
            install_exe.display()
        ))
    }

    pub fn spawn_detached_updater(args: &str) -> Result<DetachedUpdaterProcess, String> {
        let install_exe = service_install_exe_path();
        let exe = if install_exe.is_file() {
            install_exe
        } else {
            std::env::current_exe()
                .map_err(|e| format!("Failed resolving host executable path: {e}"))?
        };
        let exe = crate::tray::normalize_shell_path(&exe);
        updater::reject_ancestors_reparse_points(&exe)?;
        updater::reject_symlink_or_reparse_point(&exe)?;

        let app_w: Vec<u16> = exe
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let cmdline = format!("{} {args}", quote_windows_shell_path(&exe));
        let mut cmd_w = to_wide_null(&cmdline);

        unsafe {
            let si = STARTUPINFOW {
                cb: std::mem::size_of::<STARTUPINFOW>() as u32,
                ..Default::default()
            };
            let mut pi = PROCESS_INFORMATION::default();
            let flags = CREATE_BREAKAWAY_FROM_JOB | CREATE_NO_WINDOW;
            let res = CreateProcessW(
                PCWSTR(app_w.as_ptr()),
                Some(PWSTR(cmd_w.as_mut_ptr())),
                None,
                None,
                false,
                flags,
                None,
                PCWSTR::null(),
                &si,
                &mut pi,
            );
            match res {
                Ok(()) => {
                    let _ = CloseHandle(pi.hThread);
                    Ok(DetachedUpdaterProcess::from_raw(pi.hProcess))
                }
                Err(err) if err.code() == ERROR_ACCESS_DENIED.to_hresult() => Err(
                    "Cannot detach service updater from the active Job Object. Upgrade once from the Host Card so the breakaway-capable service supervisor is running."
                        .to_string(),
                ),
                Err(err) => Err(format!("Failed spawning detached service updater: {err}")),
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
            remove_firewall_rules();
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
                signal_service_wake_event();
                0
            }
            SERVICE_CONTROL_SESSIONCHANGE => {
                SERVICE_SESSION_CHANGED.store(true, Ordering::SeqCst);
                signal_service_wake_event();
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
        stop_event: Option<HANDLE>,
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
                // Signal graceful shutdown first so the session worker can restore modified
                // displays, tear down Privacy Curtain, flush `audit-history.json`, and remove
                // `.vxd-part-*.tmp` files before any fallback hard termination.
                let mut exited_cleanly = false;
                if let Some(ev) = self.stop_event {
                    let _ = SetEvent(ev);
                    exited_cleanly = WaitForSingleObject(self.process, 2500) == WAIT_OBJECT_0;
                    let _ = CloseHandle(ev);
                }
                if !exited_cleanly {
                    let _ = TerminateProcess(self.process, 0);
                    let _ = WaitForSingleObject(self.process, 1500);
                }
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
            "{} --session-worker --data-dir {}",
            quote_windows_shell_path(&exe),
            quote_windows_shell_path(data_dir)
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

            // Create a Job Object with KILL_ON_JOB_CLOSE so the worker never outlives the service,
            // plus BREAKAWAY_OK so a verified remote self-update can spawn `--update-service` detached.
            let job = CreateJobObjectW(None, PCWSTR::null()).unwrap_or(HANDLE::default());
            if !job.is_invalid() {
                let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
                limits.BasicLimitInformation.LimitFlags =
                    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_BREAKAWAY_OK;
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
            let stop_event =
                create_system_admin_named_manual_event(&super::worker_stop_event_name(pid));
            if stop_event.is_none() {
                append_service_log(
                    data_dir,
                    &format!(
                        "Warning: failed creating graceful stop event for worker pid={pid}; will fall back to TerminateProcess on stop"
                    ),
                );
            }
            append_service_log(
                data_dir,
                &format!("Spawned SYSTEM session worker pid={pid} in console session {session_id}"),
            );

            Some(WorkerChild {
                session_id,
                process: pi.hProcess,
                job,
                stop_event,
            })
        }
    }

    fn supervise_session_worker(data_dir: &Path) {
        append_service_log(
            data_dir,
            &format!(
                "VersyxDeskHost SYSTEM service supervisor started (v{})",
                env!("CARGO_PKG_VERSION")
            ),
        );
        let _ = write_installed_service_version(data_dir, env!("CARGO_PKG_VERSION"));

        // Event-driven supervisor wake handle (signaled by `service_ctrl_handler` on
        // STOP/SHUTDOWN/SESSIONCHANGE) so steady-state Session-0 supervision wakes 0×/sec.
        let wake_event = unsafe { CreateEventW(None, true, false, PCWSTR::null()) }.ok();
        if let Some(ev) = wake_event {
            if let Ok(mut guard) = SERVICE_WAKE_EVENT.lock() {
                *guard = Some(ev.0 as usize);
            }
            if SERVICE_STOP_FLAG.load(Ordering::SeqCst)
                || SERVICE_SESSION_CHANGED.load(Ordering::SeqCst)
            {
                let _ = unsafe { SetEvent(ev) };
            }
        }

        // Best-effort cleanup of `<exe>.old*` backups left by move-while-running updates (once any
        // unelevated Host Card exits, `SYSTEM` has Full Control on `%ProgramFiles%\VersyxDesk\`).
        let self_exe = std::env::current_exe().ok();
        let cleanup_schedule_secs: [u64; 4] = [0, 5, 25, 60];
        let mut next_cleanup_idx: usize = 0;
        let supervisor_started = Instant::now();

        let mut child: Option<WorkerChild> = None;
        let mut last_spawn_at: Option<Instant> = None;
        let mut rapid_respawn_streak: u32 = 0;

        while !SERVICE_STOP_FLAG.load(Ordering::SeqCst) {
            if let Some(ev) = wake_event {
                unsafe {
                    let _ = ResetEvent(ev);
                }
                if SERVICE_STOP_FLAG.load(Ordering::SeqCst) {
                    break;
                }
            }

            if let Some(ref exe) = self_exe
                && next_cleanup_idx < cleanup_schedule_secs.len()
                && supervisor_started.elapsed().as_secs() >= cleanup_schedule_secs[next_cleanup_idx]
            {
                let removed = updater::cleanup_old_executables_for(exe, false);
                if removed > 0 {
                    append_service_log(
                        data_dir,
                        &format!("Cleaned up {removed} previous service executable backup(s)"),
                    );
                }
                if !updater::has_leftover_backup_executables(exe) {
                    next_cleanup_idx = cleanup_schedule_secs.len();
                } else {
                    next_cleanup_idx += 1;
                }
            }

            let active_sid = unsafe { WTSGetActiveConsoleSessionId() };
            let session_changed = SERVICE_SESSION_CHANGED.swap(false, Ordering::SeqCst);

            if active_sid == 0xFFFF_FFFF {
                if let Some(c) = child.take() {
                    c.terminate_and_close();
                }
                if let Some(ev) = wake_event {
                    unsafe {
                        let _ = WaitForSingleObject(ev, 2000);
                    }
                } else {
                    std::thread::sleep(Duration::from_millis(500));
                }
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
                if let Some(prev) = last_spawn_at {
                    if prev.elapsed() < Duration::from_secs(10) {
                        rapid_respawn_streak = rapid_respawn_streak.saturating_add(1);
                    } else {
                        rapid_respawn_streak = 0;
                    }
                }
                let backoff_ms = super::supervisor_respawn_backoff_ms(rapid_respawn_streak);
                if backoff_ms > 0 && !SERVICE_STOP_FLAG.load(Ordering::SeqCst) {
                    let backoff_deadline = Instant::now() + Duration::from_millis(u64::from(backoff_ms));
                    while !SERVICE_STOP_FLAG.load(Ordering::SeqCst) {
                        let rem = backoff_deadline.saturating_duration_since(Instant::now());
                        if rem.is_zero() {
                            break;
                        }
                        if let Some(ev) = wake_event {
                            unsafe {
                                let _ = ResetEvent(ev);
                                if SERVICE_STOP_FLAG.load(Ordering::SeqCst) {
                                    break;
                                }
                                let _ = WaitForSingleObject(ev, rem.as_millis().clamp(1, 3_000) as u32);
                            }
                        } else {
                            std::thread::sleep(rem.min(Duration::from_millis(100)));
                        }
                    }
                }
                if !SERVICE_STOP_FLAG.load(Ordering::SeqCst) {
                    let fresh_sid = unsafe { WTSGetActiveConsoleSessionId() };
                    if fresh_sid == 0xFFFF_FFFF {
                        continue;
                    }
                    last_spawn_at = Some(Instant::now());
                    child = spawn_worker_in_session(fresh_sid, data_dir);
                    if child.is_none() {
                        if let Some(ev) = wake_event {
                            unsafe {
                                let _ = WaitForSingleObject(ev, 1000);
                            }
                        } else {
                            std::thread::sleep(Duration::from_millis(1000));
                        }
                        continue;
                    }
                }
            }

            // Compute next wait deadline (infinite once backup EXE cleanup finishes).
            let wait_ms: u32 = if self_exe.is_some() && next_cleanup_idx < cleanup_schedule_secs.len()
            {
                let target = Duration::from_secs(cleanup_schedule_secs[next_cleanup_idx]);
                target
                    .saturating_sub(supervisor_started.elapsed())
                    .as_millis()
                    .clamp(50, 60_000) as u32
            } else {
                INFINITE
            };

            if let Some(ev) = wake_event {
                if SERVICE_STOP_FLAG.load(Ordering::SeqCst)
                    || SERVICE_SESSION_CHANGED.load(Ordering::SeqCst)
                {
                    continue;
                }
                if let Some(ref c) = child {
                    let handles = [ev, c.process];
                    unsafe {
                        let _ = WaitForMultipleObjects(&handles, false, wait_ms);
                    }
                } else {
                    unsafe {
                        let _ = WaitForSingleObject(ev, wait_ms);
                    }
                }
            } else {
                std::thread::sleep(Duration::from_millis(400));
            }
        }

        if let Some(c) = child.take() {
            c.terminate_and_close();
        }
        // Synchronize handle removal with `signal_service_wake_event()` so the SCM control
        // callback can never invoke `SetEvent` after `CloseHandle`.
        let ev_to_close = SERVICE_WAKE_EVENT
            .lock()
            .ok()
            .and_then(|mut g| g.take())
            .map(|raw| HANDLE(raw as *mut c_void))
            .or(wake_event);
        if let Some(ev) = ev_to_close {
            unsafe {
                let _ = CloseHandle(ev);
            }
        }
        append_service_log(data_dir, "VersyxDeskHost SYSTEM service supervisor stopped");
    }
}

#[cfg(test)]
mod tests {
    use super::{
        SERVICE_VERSION_FILE, ServiceUpdateRequest, format_update_service_args,
        read_recorded_service_version, update_exit, validate_service_update_request_flags,
        validate_service_update_version,
    };
    use std::path::{Path, PathBuf};
    use versyxdesk_core::updater::SemVer;

    #[test]
    fn read_recorded_service_version_handles_valid_missing_and_oversized_files() {
        let tmp = std::env::temp_dir().join(format!(
            "versyxdesk-svc-ver-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        assert_eq!(read_recorded_service_version(&tmp), None);

        std::fs::write(tmp.join(SERVICE_VERSION_FILE), "0.1.5\n").unwrap();
        assert_eq!(
            read_recorded_service_version(&tmp),
            SemVer::parse("0.1.5")
        );

        // Oversized (>128B) file must fail closed without reading unbounded data.
        std::fs::write(tmp.join(SERVICE_VERSION_FILE), "0.1.5".repeat(60)).unwrap();
        assert_eq!(read_recorded_service_version(&tmp), None);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn validate_service_update_request_flags_rejects_invalid_combinations_and_unc() {
        let installed = SemVer::parse("0.1.4").unwrap();
        let valid_sha = "a".repeat(64);

        // Standalone CLI mode (all None) is valid.
        assert_eq!(
            validate_service_update_request_flags(&ServiceUpdateRequest::default(), Some(&installed))
                .expect("standalone mode ok"),
            None
        );

        // `--target-version` or `--expected-sha256` without `--staged` rejected.
        let err_tv = validate_service_update_request_flags(
            &ServiceUpdateRequest {
                target_version: Some("0.1.5".into()),
                staged_path: None,
                expected_sha256: None,
            },
            Some(&installed),
        )
        .unwrap_err();
        assert_eq!(err_tv.exit_code, update_exit::INVALID_REQUEST);

        let err_sha = validate_service_update_request_flags(
            &ServiceUpdateRequest {
                target_version: None,
                staged_path: None,
                expected_sha256: Some(valid_sha.clone()),
            },
            Some(&installed),
        )
        .unwrap_err();
        assert_eq!(err_sha.exit_code, update_exit::INVALID_REQUEST);

        // `--staged` without `--target-version` rejected.
        let err_no_ver = validate_service_update_request_flags(
            &ServiceUpdateRequest {
                target_version: None,
                staged_path: Some(PathBuf::from(r"C:\Temp\VersyxDesk-Host.exe")),
                expected_sha256: Some(valid_sha.clone()),
            },
            Some(&installed),
        )
        .unwrap_err();
        assert_eq!(err_no_ver.exit_code, update_exit::INVALID_REQUEST);

        // Bad `--expected-sha256` rejected.
        let err_bad_sha = validate_service_update_request_flags(
            &ServiceUpdateRequest {
                target_version: Some("0.1.5".into()),
                staged_path: Some(PathBuf::from(r"C:\Temp\VersyxDesk-Host.exe")),
                expected_sha256: Some("not-hex".into()),
            },
            Some(&installed),
        )
        .unwrap_err();
        assert_eq!(err_bad_sha.exit_code, update_exit::INVALID_REQUEST);

        // UNC / device paths / control characters rejected before touching disk.
        for bad_path in [
            r"\\attacker\share\VersyxDesk-Host.exe",
            r"\\?\UNC\attacker\share\VersyxDesk-Host.exe",
            r"\\.\pipe\VersyxDeskHostControl",
            "C:\\Temp\\host.exe\n--extra",
        ] {
            let err = validate_service_update_request_flags(
                &ServiceUpdateRequest {
                    target_version: Some("0.1.5".into()),
                    staged_path: Some(PathBuf::from(bad_path)),
                    expected_sha256: Some(valid_sha.clone()),
                },
                Some(&installed),
            )
            .expect_err(&format!("expected rejection for {bad_path:?}"));
            assert_eq!(err.exit_code, update_exit::INVALID_REQUEST);
        }

        // Valid staged request passes.
        assert_eq!(
            validate_service_update_request_flags(
                &ServiceUpdateRequest {
                    target_version: Some("0.1.5".into()),
                    staged_path: Some(PathBuf::from(r"C:\Temp\VersyxDesk-Host.exe")),
                    expected_sha256: Some(valid_sha),
                },
                Some(&installed),
            )
            .expect("valid staged request"),
            SemVer::parse("0.1.5")
        );
    }

    #[test]
    fn validate_service_update_version_enforces_stable_and_anti_downgrade() {
        let installed = SemVer::parse("0.1.4").unwrap();

        // Strictly newer stable versions pass
        assert_eq!(
            validate_service_update_version("v0.1.5", Some(&installed))
                .expect("0.1.5 > 0.1.4")
                .to_string(),
            "0.1.5"
        );
        assert_eq!(
            validate_service_update_version("0.2.0", None)
                .expect("no installed baseline")
                .to_string(),
            "0.2.0"
        );

        // Equal version, downgrade, pre-release, and invalid versions fail closed with INVALID_REQUEST
        for bad in ["0.1.4", "v0.1.4", "0.1.3", "0.0.9", "0.2.0-rc.1", "not-a-ver"] {
            let err = validate_service_update_version(bad, Some(&installed))
                .expect_err(&format!("expected rejection for {bad}"));
            assert_eq!(err.exit_code, update_exit::INVALID_REQUEST);
        }
    }

    #[test]
    fn update_exit_describe_covers_all_codes() {
        for code in [
            update_exit::SUCCESS,
            update_exit::NOT_ADMIN,
            update_exit::INVALID_REQUEST,
            update_exit::VERIFICATION_FAILED,
            update_exit::SWAP_FAILED,
            update_exit::HEALTH_CHECK_ROLLED_BACK,
            update_exit::ROLLBACK_FAILED,
            99,
        ] {
            assert!(!update_exit::describe(code).is_empty());
        }
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn format_update_service_args_quotes_paths_and_rejects_bad_inputs() {
        let valid_sha = "ABCDEF0123456789abcdef0123456789ABCDEF0123456789abcdef0123456789";
        let args = format_update_service_args(
            "v0.1.5",
            Path::new(r"C:/Users/Test User/AppData/Local/VersyxDesk-Host/updates/v0.1.5/VersyxDesk-Host.exe"),
            valid_sha,
        )
        .expect("valid update service args");
        assert!(args.starts_with("--update-service --target-version 0.1.5 --staged \""));
        assert!(args.contains(r"C:\Users\Test User\AppData\Local\VersyxDesk-Host\updates\v0.1.5\VersyxDesk-Host.exe"));
        assert!(args.ends_with(&format!("--expected-sha256 {}", valid_sha.to_ascii_lowercase())));

        // Drive root trailing backslash is escaped per Windows CommandLineToArgvW rules.
        let root_args = format_update_service_args("0.2.0", Path::new(r"C:\"), valid_sha)
            .expect("drive root quoting");
        assert!(root_args.contains(r#"--staged "C:\\""#));

        // Rejects pre-release, invalid SHA-256, and empty path.
        assert!(format_update_service_args("0.2.0-rc.1", Path::new(r"C:\a.exe"), valid_sha).is_err());
        assert!(format_update_service_args("0.2.0", Path::new(r"C:\a.exe"), "abcd").is_err());
        assert!(format_update_service_args("0.2.0", Path::new(""), valid_sha).is_err());
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn classify_elevated_shell_error_distinguishes_uac_cancel_from_other_errors() {
        use super::{ElevatedLaunchError, classify_elevated_shell_error};
        use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_CANCELLED};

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

    #[test]
    fn supervisor_respawn_backoff_ramps_and_caps_cleanly() {
        use super::supervisor_respawn_backoff_ms;
        assert_eq!(supervisor_respawn_backoff_ms(0), 0);
        assert_eq!(supervisor_respawn_backoff_ms(1), 500);
        assert_eq!(supervisor_respawn_backoff_ms(2), 1_000);
        assert_eq!(supervisor_respawn_backoff_ms(3), 2_000);
        assert_eq!(supervisor_respawn_backoff_ms(4), 3_000);
        assert_eq!(supervisor_respawn_backoff_ms(100), 3_000);
    }
}
