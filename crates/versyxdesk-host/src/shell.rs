//! Opt-in Windows ConPTY Integrated Remote Shell (`0x3B`/`0x3C`/`0x49`/`0x4A`) for `versyxdesk-host`.
//!
//! Security & OS Hygiene Guarantees:
//! - Strictly opt-in (`allow_remote_shell`, default `false`) and strictly Owner-only (never AI/Guest/ViewOnly).
//! - Allowlisted shell executables ONLY (`pwsh.exe` in `%ProgramFiles%\PowerShell\7`,
//!   `<System32>\WindowsPowerShell\v1.0\powershell.exe`, or `<System32>\cmd.exe`).
//! - Under `NT AUTHORITY\SYSTEM` service mode, ALWAYS spawns under the active signed-in interactive
//!   console user's primary token (`WTSQueryUserToken` + `CreateEnvironmentBlock` +
//!   `CreateProcessAsUserW`) and fails closed when no interactive user is signed in — NEVER spawns
//!   an interactive `NT AUTHORITY\SYSTEM` shell.
//! - Every shell is bound suspended into a dedicated `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` Job Object
//!   (without `BREAKAWAY_OK`) BEFORE `ResumeThread` so closing, client disconnect, or policy disable
//!   immediately terminates the shell and its entire descendant process tree.
//! - Zero background threads when no shell is open (`0.0%` idle host CPU).

use crate::desktop_switch::{
    ActiveUserImpersonationGuard, resolve_interactive_user_profile_dir,
};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use tokio::sync::{mpsc, watch};
use versyxdesk_core::desktop::native_proto::{
    MAX_CONCURRENT_SHELLS_GLOBAL, MAX_CONCURRENT_SHELLS_PER_CLIENT, MAX_SHELL_IO_BYTES,
    NativeMessage, RemoteShellKind, SHELL_MAX_COLS, SHELL_MAX_ROWS, SHELL_MIN_COLS,
    SHELL_MIN_ROWS, ShellEventPayload, ShellIoPayload, sanitize_remote_browse_path,
    validate_dir_chain_no_disallowed_reparse,
};

const SHELL_INPUT_QUEUE_CAPACITY: usize = 64;
const SHELL_OUTPUT_READ_CHUNK: usize = 8 * 1024;

#[derive(Debug, Clone)]
pub struct ResolvedShellSpec {
    pub exe_path: PathBuf,
    pub command_line: String,
    pub label: String,
    pub kind: RemoteShellKind,
}

/// Resolves an allowlisted Windows shell executable strictly from trusted OS locations
/// (`%ProgramFiles%\PowerShell\7\pwsh.exe` / `<System32>\WindowsPowerShell\v1.0\powershell.exe` /
/// `<System32>\cmd.exe`) — never executing arbitrary client-supplied paths or untrusted `PATH` hits.
pub fn resolve_allowlisted_shell(kind: RemoteShellKind) -> Result<ResolvedShellSpec, String> {
    #[cfg(target_os = "windows")]
    {
        let system32 = crate::desktop_switch::resolve_system32_dir();
        let win_ps = system32
            .join("WindowsPowerShell")
            .join("v1.0")
            .join("powershell.exe");
        let cmd_exe = system32.join("cmd.exe");

        match kind {
            RemoteShellKind::PowerShell => {
                let pf = crate::desktop_switch::resolve_program_files_dir();
                let pwsh_candidates = [
                    pf.join("PowerShell").join("7").join("pwsh.exe"),
                    pf.join("PowerShell").join("7-preview").join("pwsh.exe"),
                ];
                for candidate in pwsh_candidates {
                    if candidate.is_file() {
                        let cmdline = format!("\"{}\" -NoLogo", candidate.to_string_lossy());
                        return Ok(ResolvedShellSpec {
                            exe_path: candidate,
                            command_line: cmdline,
                            label: "PowerShell 7".to_string(),
                            kind: RemoteShellKind::PowerShell,
                        });
                    }
                }
                if win_ps.is_file() {
                    let cmdline = format!("\"{}\" -NoLogo", win_ps.to_string_lossy());
                    return Ok(ResolvedShellSpec {
                        exe_path: win_ps,
                        command_line: cmdline,
                        label: "Windows PowerShell".to_string(),
                        kind: RemoteShellKind::WindowsPowerShell,
                    });
                }
                Err("PowerShell executable not found in trusted Windows system directories.".into())
            }
            RemoteShellKind::WindowsPowerShell => {
                if win_ps.is_file() {
                    let cmdline = format!("\"{}\" -NoLogo", win_ps.to_string_lossy());
                    Ok(ResolvedShellSpec {
                        exe_path: win_ps,
                        command_line: cmdline,
                        label: "Windows PowerShell".to_string(),
                        kind: RemoteShellKind::WindowsPowerShell,
                    })
                } else {
                    Err("Windows PowerShell executable not found in System32.".into())
                }
            }
            RemoteShellKind::Cmd => {
                if cmd_exe.is_file() {
                    let cmdline = format!("\"{}\"", cmd_exe.to_string_lossy());
                    Ok(ResolvedShellSpec {
                        exe_path: cmd_exe,
                        command_line: cmdline,
                        label: "Command Prompt".to_string(),
                        kind: RemoteShellKind::Cmd,
                    })
                } else {
                    Err("cmd.exe not found in System32.".into())
                }
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = kind;
        Err("ConPTY remote shell is only supported on Windows hosts.".into())
    }
}

/// Resolves and validates the initial working directory for a remote shell under user impersonation.
/// Falls back cleanly to the active user's profile directory if `requested_cwd` is absent or invalid.
fn resolve_validated_shell_cwd(requested_cwd: Option<&str>) -> Result<PathBuf, String> {
    let default_dir = resolve_interactive_user_profile_dir().ok_or_else(|| {
        "No interactive Windows user is signed in on the host. Sign in before opening a remote shell."
            .to_string()
    })?;
    let Some(raw) = requested_cwd.filter(|s| !s.trim().is_empty()) else {
        return Ok(default_dir);
    };
    let Ok(clean) = sanitize_remote_browse_path(raw) else {
        return Ok(default_dir);
    };
    let candidate = PathBuf::from(&clean);
    let _imp = ActiveUserImpersonationGuard::enter_for_interactive_user()?;
    if validate_dir_chain_no_disallowed_reparse(&candidate).is_ok()
        && std::fs::symlink_metadata(&candidate).is_ok_and(|m| m.is_dir())
    {
        Ok(candidate)
    } else {
        Ok(default_dir)
    }
}

/// Handle to a single live ConPTY shell instance.
pub struct ActiveShellHandle {
    input_tx: Mutex<Option<mpsc::Sender<Vec<u8>>>>,
    controller: Arc<Mutex<Option<PlatformShellController>>>,
    terminated: Arc<AtomicBool>,
    forced_terminated: Arc<AtomicBool>,
    exit_reason: Arc<Mutex<Option<String>>>,
}

impl ActiveShellHandle {
    pub fn try_send_input(&self, data: Vec<u8>) -> bool {
        if self.terminated.load(Ordering::Acquire) || data.is_empty() || data.len() > MAX_SHELL_IO_BYTES {
            return false;
        }
        let guard = self.input_tx.lock().unwrap_or_else(|e| e.into_inner());
        guard
            .as_ref()
            .is_some_and(|tx| tx.try_send(data).is_ok())
    }

    pub fn resize(&self, cols: u16, rows: u16) -> Result<(), String> {
        if self.terminated.load(Ordering::Acquire) {
            return Ok(());
        }
        let c = cols.clamp(SHELL_MIN_COLS, SHELL_MAX_COLS);
        let r = rows.clamp(SHELL_MIN_ROWS, SHELL_MAX_ROWS);
        let guard = self.controller.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(ref ctrl) = *guard {
            ctrl.resize(c, r)
        } else {
            Ok(())
        }
    }

    /// Terminates the shell process tree immediately and non-blockingly (`TerminateJobObject` +
    /// `TerminateProcess` synchronously), drops `input_tx` to wake `versyxdesk-pty-in`, and
    /// dispatches blocking `ClosePseudoConsole` strictly off-thread so GPUI/Tokio/IPC threads can
    /// never stall or deadlock.
    pub fn terminate(&self, reason: Option<String>) {
        if let Some(r) = reason
            && let Ok(mut slot) = self.exit_reason.lock()
            && slot.is_none()
        {
            *slot = Some(r);
        }
        self.forced_terminated.store(true, Ordering::Release);
        self.terminated.store(true, Ordering::Release);
        // Dropping `input_tx` immediately wakes `versyxdesk-pty-in` so it closes `pty_in_write`.
        let _ = self
            .input_tx
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        let ctrl = self
            .controller
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(c) = ctrl {
            c.terminate_nonblocking();
        }
    }
}

/// Host-wide registry of all active ConPTY shells across all connected clients.
/// Enforces global (`MAX_CONCURRENT_SHELLS_GLOBAL = 4`) and per-client
/// (`MAX_CONCURRENT_SHELLS_PER_CLIENT = 2`) caps and supports instant host-policy kill-all.
#[derive(Default)]
pub struct HostShellRegistry {
    shells: Mutex<HashMap<(u64, u32), Arc<ActiveShellHandle>>>,
}

impl HostShellRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn active_count(&self) -> u32 {
        self.shells
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .len() as u32
    }

    /// Performs a fast pre-spawn capacity check before dispatching `spawn_blocking`.
    /// Actual slot reservation happens atomically inside `register()` (which re-verifies caps and
    /// terminates the newly spawned shell if a concurrent open beat the limit).
    pub fn check_capacity(&self, client_id: u64, shell_id: u32) -> Result<(), String> {
        let guard = self.shells.lock().unwrap_or_else(|e| e.into_inner());
        if guard.contains_key(&(client_id, shell_id)) {
            return Err("Shell session ID is already active.".into());
        }
        if guard.len() >= MAX_CONCURRENT_SHELLS_GLOBAL {
            return Err(format!(
                "Host maximum of {MAX_CONCURRENT_SHELLS_GLOBAL} concurrent remote shells reached."
            ));
        }
        let client_count = guard.keys().filter(|(cid, _)| *cid == client_id).count();
        if client_count >= MAX_CONCURRENT_SHELLS_PER_CLIENT {
            return Err(format!(
                "Maximum of {MAX_CONCURRENT_SHELLS_PER_CLIENT} concurrent remote shells per connection reached."
            ));
        }
        Ok(())
    }

    pub fn register(
        &self,
        client_id: u64,
        shell_id: u32,
        handle: Arc<ActiveShellHandle>,
    ) -> Result<(), String> {
        let mut guard = self.shells.lock().unwrap_or_else(|e| e.into_inner());
        if guard.contains_key(&(client_id, shell_id)) {
            return Err("Shell session ID is already active.".into());
        }
        if guard.len() >= MAX_CONCURRENT_SHELLS_GLOBAL {
            return Err(format!(
                "Host maximum of {MAX_CONCURRENT_SHELLS_GLOBAL} concurrent remote shells reached."
            ));
        }
        let client_count = guard.keys().filter(|(cid, _)| *cid == client_id).count();
        if client_count >= MAX_CONCURRENT_SHELLS_PER_CLIENT {
            return Err(format!(
                "Maximum of {MAX_CONCURRENT_SHELLS_PER_CLIENT} concurrent remote shells per connection reached."
            ));
        }
        guard.insert((client_id, shell_id), handle);
        Ok(())
    }

    pub fn get(&self, client_id: u64, shell_id: u32) -> Option<Arc<ActiveShellHandle>> {
        self.shells
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&(client_id, shell_id))
            .cloned()
    }

    pub fn remove(&self, client_id: u64, shell_id: u32) -> Option<Arc<ActiveShellHandle>> {
        self.shells
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&(client_id, shell_id))
    }

    pub fn close_one(&self, client_id: u64, shell_id: u32, reason: Option<String>) -> bool {
        if let Some(handle) = self.remove(client_id, shell_id) {
            handle.terminate(reason);
            true
        } else {
            false
        }
    }

    pub fn terminate_client_shells(&self, client_id: u64, reason: &str) -> usize {
        let removed: Vec<Arc<ActiveShellHandle>> = {
            let mut guard = self.shells.lock().unwrap_or_else(|e| e.into_inner());
            let keys: Vec<(u64, u32)> = guard
                .keys()
                .copied()
                .filter(|(cid, _)| *cid == client_id)
                .collect();
            keys.into_iter()
                .filter_map(|k| guard.remove(&k))
                .collect()
        };
        let count = removed.len();
        for handle in removed {
            handle.terminate(Some(reason.to_string()));
        }
        count
    }

    pub fn terminate_all(&self, reason: &str) -> usize {
        let removed: Vec<Arc<ActiveShellHandle>> = {
            let mut guard = self.shells.lock().unwrap_or_else(|e| e.into_inner());
            guard.drain().map(|(_, v)| v).collect()
        };
        let count = removed.len();
        for handle in removed {
            handle.terminate(Some(reason.to_string()));
        }
        count
    }
}

/// Spawns a live Windows ConPTY shell session, registers it in `registry`, emits
/// `ShellEventPayload::Opened` on `shell_out_tx` BEFORE starting stdout capture (guaranteeing FIFO
/// ordering), and returns `(ActiveShellHandle, shell_label, cwd)`.
/// Must be called inside `tokio::task::spawn_blocking` (never directly on an async worker).
#[allow(clippy::too_many_arguments)]
pub fn spawn_conpty_shell(
    registry: Arc<HostShellRegistry>,
    allow_remote_shell: Arc<AtomicBool>,
    shutdown_rx: watch::Receiver<bool>,
    client_id: u64,
    shell_id: u32,
    kind: RemoteShellKind,
    cols: u16,
    rows: u16,
    initial_cwd: Option<String>,
    ctrl_tx: mpsc::Sender<NativeMessage>,
    shell_out_tx: mpsc::Sender<NativeMessage>,
    on_exit_notify: Arc<dyn Fn() + Send + Sync>,
) -> Result<(Arc<ActiveShellHandle>, String, String), String> {
    if *shutdown_rx.borrow() {
        return Err("Session closed.".into());
    }
    if !allow_remote_shell.load(Ordering::Acquire) {
        return Err(
            "Remote shell is disabled on this host. Enable it in Host Card Settings.".into(),
        );
    }
    let spec = resolve_allowlisted_shell(kind)?;
    let cwd = resolve_validated_shell_cwd(initial_cwd.as_deref())?;
    let clean_cols = cols.clamp(SHELL_MIN_COLS, SHELL_MAX_COLS);
    let clean_rows = rows.clamp(SHELL_MIN_ROWS, SHELL_MAX_ROWS);

    platform_spawn_conpty(
        registry,
        allow_remote_shell,
        shutdown_rx,
        client_id,
        shell_id,
        spec,
        cwd,
        clean_cols,
        clean_rows,
        ctrl_tx,
        shell_out_tx,
        on_exit_notify,
    )
}

#[cfg(target_os = "windows")]
mod win_conpty {
    use super::*;
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Foundation::{
        CloseHandle, HANDLE, HANDLE_FLAG_INHERIT, HANDLE_FLAGS, SetHandleInformation,
    };
    use windows::Win32::Security::{ImpersonateLoggedOnUser, RevertToSelf};
    use windows::Win32::Storage::FileSystem::{ReadFile, WriteFile};
    use windows::Win32::System::Console::{
        COORD, ClosePseudoConsole, CreatePseudoConsole, HPCON, ResizePseudoConsole,
    };
    use windows::Win32::System::Environment::{CreateEnvironmentBlock, DestroyEnvironmentBlock};
    use windows::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject, TerminateJobObject,
    };
    use windows::Win32::System::Pipes::CreatePipe;
    use windows::Win32::System::RemoteDesktop::{
        WTSGetActiveConsoleSessionId, WTSQueryUserToken,
    };
    use windows::Win32::System::Threading::{
        CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT, CreateProcessAsUserW, CreateProcessW,
        DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT, GetExitCodeProcess, INFINITE,
        InitializeProcThreadAttributeList, LPPROC_THREAD_ATTRIBUTE_LIST,
        PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE, PROCESS_INFORMATION, ResumeThread,
        STARTF_USESTDHANDLES, STARTUPINFOEXW, STARTUPINFOW, TerminateProcess,
        UpdateProcThreadAttribute, WaitForSingleObject,
    };
    use windows::core::{PCWSTR, PWSTR};

    /// Owned Win32 `HANDLE` RAII guard.
    struct OwnedHandle(HANDLE);
    // SAFETY: Win32 kernel handles (pipes, process, job) can be safely transferred between threads.
    unsafe impl Send for OwnedHandle {}

    impl OwnedHandle {
        fn raw(&self) -> HANDLE {
            self.0
        }

        fn into_raw(mut self) -> HANDLE {
            let h = self.0;
            self.0 = HANDLE::default();
            h
        }
    }

    impl Drop for OwnedHandle {
        fn drop(&mut self) {
            if !self.0.is_invalid() && !self.0.0.is_null() {
                unsafe {
                    let _ = CloseHandle(self.0);
                }
            }
        }
    }

    /// Owned `CreateEnvironmentBlock` pointer freed via `DestroyEnvironmentBlock`.
    struct OwnedEnvBlock(*mut c_void);
    impl Drop for OwnedEnvBlock {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    let _ = DestroyEnvironmentBlock(self.0);
                }
            }
        }
    }

    /// Owned `PROC_THREAD_ATTRIBUTE_LIST` buffer freed via `DeleteProcThreadAttributeList`.
    struct OwnedAttrList {
        _storage: Vec<u64>,
        ptr: LPPROC_THREAD_ATTRIBUTE_LIST,
    }

    impl OwnedAttrList {
        fn new_for_conpty(hpcon: HPCON) -> Result<Self, String> {
            let mut size = 0usize;
            let _ = unsafe { InitializeProcThreadAttributeList(None, 1, Some(0), &mut size) };
            if size == 0 || size > 65_536 {
                return Err("InitializeProcThreadAttributeList returned invalid size.".into());
            }
            let words = size.div_ceil(std::mem::size_of::<u64>());
            let mut storage = vec![0u64; words];
            let ptr = LPPROC_THREAD_ATTRIBUTE_LIST(storage.as_mut_ptr() as *mut c_void);
            unsafe { InitializeProcThreadAttributeList(Some(ptr), 1, Some(0), &mut size) }
                .map_err(|e| format!("InitializeProcThreadAttributeList failed: {e}"))?;
            let guard = Self {
                _storage: storage,
                ptr,
            };
            unsafe {
                UpdateProcThreadAttribute(
                    guard.ptr,
                    0,
                    PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as usize,
                    Some(hpcon.0 as *const c_void),
                    std::mem::size_of::<HPCON>(),
                    None,
                    None,
                )
            }
            .map_err(|e| format!("UpdateProcThreadAttribute(PSEUDOCONSOLE) failed: {e}"))?;
            Ok(guard)
        }
    }

    impl Drop for OwnedAttrList {
        fn drop(&mut self) {
            unsafe {
                DeleteProcThreadAttributeList(self.ptr);
            }
        }
    }

    pub struct PlatformShellController {
        hpcon: isize,
        job: usize,
        process: usize,
    }

    // SAFETY: Win32 HPCON, Job, and Process handles are synchronized behind a Mutex.
    unsafe impl Send for PlatformShellController {}

    impl PlatformShellController {
        pub fn resize(&self, cols: u16, rows: u16) -> Result<(), String> {
            if self.hpcon == 0 {
                return Ok(());
            }
            let coord = COORD {
                X: cols as i16,
                Y: rows as i16,
            };
            unsafe { ResizePseudoConsole(HPCON(self.hpcon), coord) }
                .map_err(|e| format!("ResizePseudoConsole failed: {e}"))
        }

        /// Immediately kills the Job Object + process (non-blocking) and closes `HPCON` on a
        /// dedicated background thread so callers on GPUI, Tokio, or IPC threads never block on
        /// `ClosePseudoConsole` pipe draining.
        pub fn terminate_nonblocking(mut self) {
            self.kill_handles_sync();
            let hpcon_raw = std::mem::take(&mut self.hpcon);
            if hpcon_raw != 0
                && std::thread::Builder::new()
                    .name("versyxdesk-pty-close".into())
                    .spawn(move || unsafe {
                        ClosePseudoConsole(HPCON(hpcon_raw));
                    })
                    .is_err()
            {
                unsafe {
                    ClosePseudoConsole(HPCON(hpcon_raw));
                }
            }
        }

        /// Synchronously kills the Job Object + process and closes `HPCON` on the calling thread.
        /// MUST ONLY be invoked from a dedicated background worker thread after `pty_out_read` is
        /// either actively draining on another thread or already closed!
        pub fn terminate_and_close_blocking(mut self) {
            self.kill_handles_sync();
            let hpcon_raw = std::mem::take(&mut self.hpcon);
            if hpcon_raw != 0 {
                unsafe {
                    ClosePseudoConsole(HPCON(hpcon_raw));
                }
            }
        }

        fn kill_handles_sync(&mut self) {
            let job_raw = std::mem::take(&mut self.job);
            if job_raw != 0 {
                let h = HANDLE(job_raw as *mut c_void);
                unsafe {
                    let _ = TerminateJobObject(h, 1);
                    let _ = CloseHandle(h);
                }
            }
            let proc_raw = std::mem::take(&mut self.process);
            if proc_raw != 0 {
                let h = HANDLE(proc_raw as *mut c_void);
                unsafe {
                    let _ = TerminateProcess(h, 1);
                    let _ = CloseHandle(h);
                }
            }
        }
    }

    impl Drop for PlatformShellController {
        fn drop(&mut self) {
            let job_raw = std::mem::take(&mut self.job);
            if job_raw != 0 {
                unsafe {
                    let _ = CloseHandle(HANDLE(job_raw as *mut c_void));
                }
            }
            let proc_raw = std::mem::take(&mut self.process);
            if proc_raw != 0 {
                unsafe {
                    let _ = CloseHandle(HANDLE(proc_raw as *mut c_void));
                }
            }
            let hpcon_raw = std::mem::take(&mut self.hpcon);
            if hpcon_raw != 0 {
                unsafe {
                    ClosePseudoConsole(HPCON(hpcon_raw));
                }
            }
        }
    }

    /// Scoped impersonation guard binding directly to an already-queried interactive user token
    /// (avoiding a second `WTSQueryUserToken` call or session-switch TOCTOU between pipe creation
    /// and `CreateProcessAsUserW`). `!Send` so impersonation always reverts on the same OS thread.
    struct TokenImpersonationGuard {
        _not_send: std::marker::PhantomData<*mut ()>,
    }

    impl TokenImpersonationGuard {
        fn enter(token: HANDLE) -> Result<Self, String> {
            unsafe { ImpersonateLoggedOnUser(token) }
                .map_err(|e| format!("ImpersonateLoggedOnUser failed: {e}"))?;
            Ok(Self {
                _not_send: std::marker::PhantomData,
            })
        }
    }

    impl Drop for TokenImpersonationGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = RevertToSelf();
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn platform_spawn_conpty(
        registry: Arc<HostShellRegistry>,
        allow_remote_shell: Arc<AtomicBool>,
        shutdown_rx: watch::Receiver<bool>,
        client_id: u64,
        shell_id: u32,
        spec: ResolvedShellSpec,
        cwd: PathBuf,
        cols: u16,
        rows: u16,
        ctrl_tx: mpsc::Sender<NativeMessage>,
        shell_out_tx: mpsc::Sender<NativeMessage>,
        on_exit_notify: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<(Arc<ActiveShellHandle>, String, String), String> {
        let running_as_system = crate::desktop_switch::is_running_as_system();

        // Under SYSTEM service mode, validate the signed-in interactive console user token &
        // environment block BEFORE creating pipes or a PseudoConsole so headless/locked-out calls
        // fail closed cleanly without allocating or leaking any ConPTY resources.
        let system_user_ctx: Option<(OwnedHandle, OwnedEnvBlock)> = if running_as_system {
            crate::desktop_switch::enable_token_spawn_privileges();
            let sid = unsafe { WTSGetActiveConsoleSessionId() };
            if sid == 0xFFFF_FFFF {
                return Err(
                    "No interactive Windows user is signed in on the host. Sign in before opening a remote shell."
                        .into(),
                );
            }
            let mut user_token_raw = HANDLE::default();
            if unsafe { WTSQueryUserToken(sid, &mut user_token_raw) }.is_err() {
                return Err(
                    "No interactive Windows user is signed in on the host. Sign in before opening a remote shell."
                        .into(),
                );
            }
            let user_token = OwnedHandle(user_token_raw);
            let mut env_ptr: *mut c_void = std::ptr::null_mut();
            unsafe { CreateEnvironmentBlock(&mut env_ptr, Some(user_token.raw()), false) }
                .map_err(|e| format!("CreateEnvironmentBlock failed: {e}"))?;
            Some((user_token, OwnedEnvBlock(env_ptr)))
        } else {
            None
        };

        let mut pty_in_read_raw = HANDLE::default();
        let mut pty_in_write_raw = HANDLE::default();
        let mut pty_out_read_raw = HANDLE::default();
        let mut pty_out_write_raw = HANDLE::default();

        // Under SYSTEM mode, briefly impersonate the exact validated `user_token` while creating
        // the ConPTY pipes so the pipe objects inherit that user's default DACL (preventing
        // cross-token ERROR_ACCESS_DENIED on Standard User accounts and eliminating any second
        // WTSQueryUserToken session-switch TOCTOU), then revert before CreatePseudoConsole.
        {
            let _pipe_imp = if let Some((ref user_token, _)) = system_user_ctx {
                Some(TokenImpersonationGuard::enter(user_token.raw())?)
            } else {
                None
            };
            unsafe {
                CreatePipe(&mut pty_in_read_raw, &mut pty_in_write_raw, None, 0)
                    .map_err(|e| format!("CreatePipe(stdin) failed: {e}"))?;
            }
            unsafe {
                if let Err(e) = CreatePipe(&mut pty_out_read_raw, &mut pty_out_write_raw, None, 0) {
                    let _ = CloseHandle(pty_in_read_raw);
                    let _ = CloseHandle(pty_in_write_raw);
                    return Err(format!("CreatePipe(stdout) failed: {e}"));
                }
            }
        }
        let pty_in_read = OwnedHandle(pty_in_read_raw);
        let pty_in_write = OwnedHandle(pty_in_write_raw);
        let pty_out_read = OwnedHandle(pty_out_read_raw);
        let pty_out_write = OwnedHandle(pty_out_write_raw);

        // Keep host-side pipe endpoints strictly non-inheritable.
        unsafe {
            let _ = SetHandleInformation(
                pty_in_write.raw(),
                HANDLE_FLAG_INHERIT.0,
                HANDLE_FLAGS(0),
            );
            let _ = SetHandleInformation(
                pty_out_read.raw(),
                HANDLE_FLAG_INHERIT.0,
                HANDLE_FLAGS(0),
            );
        }

        let hpcon = unsafe {
            CreatePseudoConsole(
                COORD {
                    X: cols as i16,
                    Y: rows as i16,
                },
                pty_in_read.raw(),
                pty_out_write.raw(),
                0,
            )
        }
        .map_err(|e| format!("CreatePseudoConsole failed: {e}"))?;

        // Close our copies of the ConPTY-side pipe endpoints right away so EOF propagates cleanly.
        drop(pty_in_read);
        drop(pty_out_write);

        // Build StartupInfoEx + Job Object (KILL_ON_JOB_CLOSE without BREAKAWAY_OK).
        let attr_list = match OwnedAttrList::new_for_conpty(hpcon) {
            Ok(a) => a,
            Err(err) => {
                drop(pty_out_read);
                unsafe { ClosePseudoConsole(hpcon) };
                return Err(err);
            }
        };

        let job_raw = match unsafe { CreateJobObjectW(None, PCWSTR::null()) } {
            Ok(j) => j,
            Err(e) => {
                drop(pty_out_read);
                unsafe { ClosePseudoConsole(hpcon) };
                return Err(format!("CreateJobObjectW failed: {e}"));
            }
        };
        let job_handle = OwnedHandle(job_raw);
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if let Err(e) = unsafe {
            SetInformationJobObject(
                job_handle.raw(),
                JobObjectExtendedLimitInformation,
                &limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION as *const c_void,
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        } {
            drop(pty_out_read);
            unsafe { ClosePseudoConsole(hpcon) };
            return Err(format!("SetInformationJobObject failed: {e}"));
        }

        let exe_wide: Vec<u16> = spec
            .exe_path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let mut cmdline_wide: Vec<u16> = spec
            .command_line
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let cwd_wide: Vec<u16> = cwd
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let mut desktop_wide: Vec<u16> = "winsta0\\default"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();

        // Explicitly set `STARTF_USESTDHANDLES` with null stdio handles alongside
        // `PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE` so child shells NEVER inherit redirected parent
        // pipes (e.g. under `cargo test`, SCM service mode, or piped launchers) and always bind
        // stdin/stdout/stderr directly to the attached Windows Pseudo Console.
        let mut si = STARTUPINFOEXW {
            StartupInfo: STARTUPINFOW {
                cb: std::mem::size_of::<STARTUPINFOEXW>() as u32,
                dwFlags: STARTF_USESTDHANDLES,
                ..Default::default()
            },
            lpAttributeList: attr_list.ptr,
        };
        let mut pi = PROCESS_INFORMATION::default();

        let spawn_res = if let Some((ref user_token, ref env_block)) = system_user_ctx {
            si.StartupInfo.lpDesktop = PWSTR(desktop_wide.as_mut_ptr());
            unsafe {
                CreateProcessAsUserW(
                    Some(user_token.raw()),
                    PCWSTR(exe_wide.as_ptr()),
                    Some(PWSTR(cmdline_wide.as_mut_ptr())),
                    None,
                    None,
                    false,
                    CREATE_SUSPENDED | EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT,
                    Some(env_block.0 as *const c_void),
                    PCWSTR(cwd_wide.as_ptr()),
                    &si.StartupInfo,
                    &mut pi,
                )
            }
        } else {
            unsafe {
                CreateProcessW(
                    PCWSTR(exe_wide.as_ptr()),
                    Some(PWSTR(cmdline_wide.as_mut_ptr())),
                    None,
                    None,
                    false,
                    CREATE_SUSPENDED | EXTENDED_STARTUPINFO_PRESENT,
                    None,
                    PCWSTR(cwd_wide.as_ptr()),
                    &si.StartupInfo,
                    &mut pi,
                )
            }
        };

        drop(attr_list);
        drop(system_user_ctx);

        if let Err(e) = spawn_res {
            drop(pty_out_read);
            unsafe { ClosePseudoConsole(hpcon) };
            return Err(format!("Failed spawning ConPTY shell process: {e}"));
        }

        let proc_handle = OwnedHandle(pi.hProcess);
        let thread_handle = OwnedHandle(pi.hThread);

        // Assign the suspended child process to its dedicated Job Object BEFORE resuming so
        // no descendant can ever escape cleanup!
        if let Err(e) = unsafe { AssignProcessToJobObject(job_handle.raw(), proc_handle.raw()) } {
            drop(pty_out_read);
            unsafe {
                let _ = TerminateProcess(proc_handle.raw(), 1);
                ClosePseudoConsole(hpcon);
            }
            return Err(format!("AssignProcessToJobObject failed: {e}"));
        }

        let resume = unsafe { ResumeThread(thread_handle.raw()) };
        drop(thread_handle);
        if resume == u32::MAX {
            drop(pty_out_read);
            unsafe {
                let _ = TerminateJobObject(job_handle.raw(), 1);
                ClosePseudoConsole(hpcon);
            }
            return Err("ResumeThread failed on ConPTY shell process.".into());
        }

        // Duplicate the process handle strictly (fail closed on error) so `versyxdesk-pty-wait`
        // reliably observes natural process exit and closes the PseudoConsole.
        let mut wait_proc_raw = HANDLE::default();
        let cur_proc = unsafe { windows::Win32::System::Threading::GetCurrentProcess() };
        if let Err(e) = unsafe {
            windows::Win32::Foundation::DuplicateHandle(
                cur_proc,
                proc_handle.raw(),
                cur_proc,
                &mut wait_proc_raw,
                0,
                false,
                windows::Win32::Foundation::DUPLICATE_SAME_ACCESS,
            )
        } {
            drop(pty_out_read);
            unsafe {
                let _ = TerminateJobObject(job_handle.raw(), 1);
                ClosePseudoConsole(hpcon);
            }
            return Err(format!("DuplicateHandle(process) failed: {e}"));
        }
        let wait_proc = OwnedHandle(wait_proc_raw);

        let controller = Arc::new(Mutex::new(Some(PlatformShellController {
            hpcon: hpcon.0,
            job: job_handle.into_raw().0 as usize,
            process: proc_handle.into_raw().0 as usize,
        })));
        let terminated = Arc::new(AtomicBool::new(false));
        let forced_terminated = Arc::new(AtomicBool::new(false));
        let exit_reason: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let (input_tx, mut input_rx) = mpsc::channel::<Vec<u8>>(SHELL_INPUT_QUEUE_CAPACITY);

        let handle = Arc::new(ActiveShellHandle {
            input_tx: Mutex::new(Some(input_tx)),
            controller: controller.clone(),
            terminated: terminated.clone(),
            forced_terminated: forced_terminated.clone(),
            exit_reason: exit_reason.clone(),
        });

        let cwd_display = crate::file_browser::strip_verbatim_prefix(&cwd);

        // Anti-TOCTOU session & policy re-check + atomic registration BEFORE spawning threads so
        // a fast process exit can never race `registry.remove` ahead of `register`, and client
        // disconnect or policy toggle-off during spawn never leaks an orphaned shell.
        if *shutdown_rx.borrow() {
            drop(pty_out_read);
            handle.terminate(None);
            return Err("Client disconnected while opening remote shell.".into());
        }
        if !allow_remote_shell.load(Ordering::Acquire) {
            drop(pty_out_read);
            handle.terminate(None);
            return Err("Remote shell was disabled by host policy.".into());
        }
        if let Err(err) = registry.register(client_id, shell_id, handle.clone()) {
            drop(pty_out_read);
            handle.terminate(None);
            return Err(err);
        }

        // Spawn stdin writer BEFORE emitting `ShellEvent::Opened` so OS thread-creation failures
        // return a clean `Error` without first telling the client `Opened`.
        let in_term = terminated.clone();
        if let Err(e) = std::thread::Builder::new()
            .name(format!("versyxdesk-pty-in-{client_id}-{shell_id}"))
            .spawn(move || {
                let _guard = pty_in_write;
                while let Some(bytes) = input_rx.blocking_recv() {
                    if in_term.load(Ordering::Acquire) {
                        break;
                    }
                    let mut off = 0usize;
                    while off < bytes.len() {
                        let mut written = 0u32;
                        let ok = unsafe {
                            WriteFile(
                                _guard.raw(),
                                Some(&bytes[off..]),
                                Some(&mut written),
                                None,
                            )
                        }
                        .is_ok();
                        if !ok || written == 0 {
                            return;
                        }
                        off += written as usize;
                    }
                }
            })
        {
            drop(pty_out_read);
            registry.remove(client_id, shell_id);
            handle.terminate(None);
            return Err(format!("Failed spawning ConPTY stdin thread: {e}"));
        }

        // Queue `ShellEvent::Opened` on `shell_out_tx` BEFORE starting stdout capture so
        // the client is guaranteed to see `Opened` strictly before any `ShellOutput` or `Exited`
        // on both TCP and QUIC (`QuicLaneId::Shell`).
        if shell_out_tx
            .blocking_send(NativeMessage::ShellEvent(ShellEventPayload::Opened {
                shell_id,
                shell_kind: spec.kind,
                shell_label: spec.label.clone(),
                cwd: Some(cwd_display.clone()),
            }))
            .is_err()
        {
            drop(pty_out_read);
            registry.remove(client_id, shell_id);
            handle.terminate(None);
            return Err("Client disconnected while opening remote shell.".into());
        }

        // Shared `(done, exit_code)` pair with Condvar so `pty-out` never misses the exit code
        // even if `conhost.exe` closes `pty_out_write` microseconds before `pty-wait` wakes.
        type ExitWaitState = Arc<(Mutex<(bool, Option<i32>)>, Condvar)>;
        let exit_state: ExitWaitState = Arc::new((Mutex::new((false, None)), Condvar::new()));

        // Dedicated process-exit monitor thread: when the child shell exits on its own (`exit`),
        // Windows ConPTY (`conhost.exe`) can keep `pty_out_write` open until `ClosePseudoConsole`
        // is called. Recording the exit code and closing the PseudoConsole here flushes final
        // output to `pty_out_read` and cleanly delivers EOF to the stdout reader thread!
        {
            let wait_ctrl = controller.clone();
            let wait_term = terminated.clone();
            let wait_state = exit_state.clone();
            let wait_reg = registry.clone();
            let wait_handle = handle.clone();
            if let Err(e) = std::thread::Builder::new()
                .name(format!("versyxdesk-pty-wait-{client_id}-{shell_id}"))
                .spawn(move || {
                    let _wp = wait_proc;
                    let _ = unsafe { WaitForSingleObject(_wp.raw(), INFINITE) };
                    let mut raw_code = 0u32;
                    let code = if unsafe { GetExitCodeProcess(_wp.raw(), &mut raw_code) }.is_ok()
                        && raw_code != 259
                    {
                        Some(raw_code as i32)
                    } else {
                        None
                    };
                    {
                        let (lock, cvar) = &*wait_state;
                        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                        *guard = (true, code);
                        cvar.notify_all();
                    }
                    wait_term.store(true, Ordering::Release);
                    let _ = wait_handle
                        .input_tx
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .take();
                    wait_reg.remove(client_id, shell_id);
                    if let Some(c) = wait_ctrl.lock().unwrap_or_else(|e| e.into_inner()).take() {
                        // Safe blocking close here because `versyxdesk-pty-out` is draining
                        // `pty_out_read` concurrently on its own thread!
                        c.terminate_and_close_blocking();
                    }
                })
            {
                drop(pty_out_read);
                registry.remove(client_id, shell_id);
                handle.terminate(None);
                return Err(format!("Failed spawning ConPTY exit-waiter thread: {e}"));
            }
        }

        // Dedicated blocking stdout reader thread (bounded backpressure aware of `out_term`,
        // explicit `drop(out_pipe)` BEFORE touching `ClosePseudoConsole` to guarantee zero
        // self-deadlock, and strictly FIFO `Exited` event queued behind the final output chunk!).
        let out_ctrl = controller.clone();
        let out_term = terminated.clone();
        let out_forced = forced_terminated.clone();
        let out_reason = exit_reason.clone();
        let out_state = exit_state.clone();
        let out_reg = registry.clone();
        let out_handle = handle.clone();
        let out_ctrl_tx = ctrl_tx.clone();
        if let Err(e) = std::thread::Builder::new()
            .name(format!("versyxdesk-pty-out-{client_id}-{shell_id}"))
            .spawn(move || {
                let out_pipe = pty_out_read;
                let mut buf = vec![0u8; SHELL_OUTPUT_READ_CHUNK];
                'read_loop: loop {
                    let mut read_n = 0u32;
                    let ok = unsafe {
                        ReadFile(
                            out_pipe.raw(),
                            Some(&mut buf[..]),
                            Some(&mut read_n),
                            None,
                        )
                    }
                    .is_ok();
                    if !ok || read_n == 0 {
                        break;
                    }
                    let mut pending = NativeMessage::ShellOutput(ShellIoPayload {
                        shell_id,
                        data: buf[..read_n as usize].to_vec(),
                    });
                    // Backpressure-aware send:
                    // - On forced kill/disconnect (`out_forced == true`), break immediately so
                    //   `out_pipe` drops and `ClosePseudoConsole` never hangs on a stalled peer.
                    // - On natural process exit (`out_term && !out_forced`), allow a bounded flush
                    //   budget (~600ms) so fast-exiting commands emitting >128 KiB don't lose tail
                    //   output while still capping wait time on a frozen peer.
                    let mut natural_exit_retries = 0u32;
                    loop {
                        match shell_out_tx.try_send(pending) {
                            Ok(()) => break,
                            Err(mpsc::error::TrySendError::Closed(_)) => break 'read_loop,
                            Err(mpsc::error::TrySendError::Full(msg)) => {
                                if out_forced.load(Ordering::Acquire) {
                                    break 'read_loop;
                                }
                                if out_term.load(Ordering::Acquire) {
                                    natural_exit_retries += 1;
                                    if natural_exit_retries > 40 {
                                        break 'read_loop;
                                    }
                                }
                                pending = msg;
                                std::thread::sleep(std::time::Duration::from_millis(15));
                            }
                        }
                    }
                }

                // CRITICAL: Drop `out_pipe` BEFORE calling `terminate_and_close_blocking()` so
                // `ClosePseudoConsole` can NEVER self-deadlock on a full pipe held by this thread!
                drop(out_pipe);

                out_term.store(true, Ordering::Release);
                let _ = out_handle
                    .input_tx
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .take();
                out_reg.remove(client_id, shell_id);
                if let Some(c) = out_ctrl.lock().unwrap_or_else(|e| e.into_inner()).take() {
                    c.terminate_and_close_blocking();
                }

                // Wait briefly for `versyxdesk-pty-wait` to record the exact child exit code.
                let exit_code = {
                    let (lock, cvar) = &*out_state;
                    let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                    if guard.0 {
                        guard.1
                    } else {
                        let (guard, _) = cvar
                            .wait_timeout_while(
                                guard,
                                std::time::Duration::from_millis(500),
                                |st| !st.0,
                            )
                            .unwrap_or_else(|e| e.into_inner());
                        guard.1
                    }
                };

                let reason = out_reason
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone();
                let mut pending_exit = Some(NativeMessage::ShellEvent(ShellEventPayload::Exited {
                    shell_id,
                    exit_code,
                    reason,
                }));
                // Queue Exited FIFO behind final output (bounded retry so frozen peer never leaks thread).
                for _ in 0..40 {
                    let Some(msg) = pending_exit.take() else {
                        break;
                    };
                    match shell_out_tx.try_send(msg) {
                        Ok(()) | Err(mpsc::error::TrySendError::Closed(_)) => break,
                        Err(mpsc::error::TrySendError::Full(returned)) => {
                            pending_exit = Some(returned);
                            std::thread::sleep(std::time::Duration::from_millis(15));
                        }
                    }
                }
                if let Some(msg) = pending_exit {
                    // Fallback to high-priority control channel if `shell_out_tx` stayed saturated
                    // so the client shell tab never hangs in "running" state after child exit.
                    let _ = out_ctrl_tx.try_send(msg);
                }
                on_exit_notify();
            })
        {
            registry.remove(client_id, shell_id);
            handle.terminate(None);
            return Err(format!("Failed spawning ConPTY stdout thread: {e}"));
        }

        Ok((handle, spec.label, cwd_display))
    }
}

#[cfg(not(target_os = "windows"))]
mod win_conpty {
    use super::*;

    pub struct PlatformShellController;

    impl PlatformShellController {
        pub fn resize(&self, _cols: u16, _rows: u16) -> Result<(), String> {
            Ok(())
        }
        pub fn terminate_nonblocking(self) {}
    }

    #[allow(clippy::too_many_arguments)]
    pub fn platform_spawn_conpty(
        _registry: Arc<HostShellRegistry>,
        _allow_remote_shell: Arc<AtomicBool>,
        _shutdown_rx: watch::Receiver<bool>,
        _client_id: u64,
        _shell_id: u32,
        _spec: ResolvedShellSpec,
        _cwd: PathBuf,
        _cols: u16,
        _rows: u16,
        _ctrl_tx: mpsc::Sender<NativeMessage>,
        _shell_out_tx: mpsc::Sender<NativeMessage>,
        _on_exit_notify: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<(Arc<ActiveShellHandle>, String, String), String> {
        Err("ConPTY remote shell is only supported on Windows hosts.".into())
    }
}

use win_conpty::{PlatformShellController, platform_spawn_conpty};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allowlisted_shell_resolution_finds_trusted_windows_binaries() {
        #[cfg(target_os = "windows")]
        {
            let ps = resolve_allowlisted_shell(RemoteShellKind::PowerShell).expect("PowerShell");
            assert!(ps.exe_path.is_file());
            assert!(ps.command_line.contains("-NoLogo"));

            let win_ps =
                resolve_allowlisted_shell(RemoteShellKind::WindowsPowerShell).expect("WinPS");
            assert!(win_ps.exe_path.is_file());

            let cmd = resolve_allowlisted_shell(RemoteShellKind::Cmd).expect("CMD");
            assert!(cmd.exe_path.is_file());
            assert_eq!(cmd.label, "Command Prompt");
        }
    }

    #[test]
    fn conpty_shell_roundtrips_cmd_echo_resize_and_clean_exit() {
        #[cfg(target_os = "windows")]
        {
            let registry = Arc::new(HostShellRegistry::new());
            let allow_shell = Arc::new(AtomicBool::new(true));
            let (_sh_tx, sh_rx) = watch::channel(false);
            let (ctrl_tx, _ctrl_rx) = mpsc::channel::<NativeMessage>(16);
            let (out_tx, mut out_rx) = mpsc::channel::<NativeMessage>(64);
            let notified = Arc::new(AtomicBool::new(false));
            let n2 = notified.clone();
            let (handle, label, cwd) = spawn_conpty_shell(
                registry.clone(),
                allow_shell,
                sh_rx,
                1,
                1,
                RemoteShellKind::Cmd,
                80,
                24,
                None,
                ctrl_tx,
                out_tx,
                Arc::new(move || {
                    n2.store(true, Ordering::SeqCst);
                }),
            )
            .expect("spawn cmd ConPTY");
            assert_eq!(label, "Command Prompt");
            assert!(!cwd.is_empty());
            assert_eq!(registry.active_count(), 1);
            match out_rx.try_recv() {
                Ok(NativeMessage::ShellEvent(ShellEventPayload::Opened {
                    shell_id,
                    shell_label,
                    ..
                })) => {
                    assert_eq!(shell_id, 1);
                    assert_eq!(shell_label, "Command Prompt");
                }
                other => panic!("expected ShellEvent::Opened on shell_out_tx, got: {other:?}"),
            }

            // Resize must succeed live
            handle.resize(100, 30).expect("resize ConPTY");

            // Send echo + exit
            assert!(handle.try_send_input(b"echo VXD_CONPTY_OK_15 && exit 0\r".to_vec()));

            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            let mut captured = Vec::new();
            let mut saw_exited = false;
            while std::time::Instant::now() < deadline {
                match out_rx.try_recv() {
                    Ok(NativeMessage::ShellOutput(io)) => {
                        assert_eq!(io.shell_id, 1);
                        captured.extend_from_slice(&io.data);
                    }
                    Ok(NativeMessage::ShellEvent(ShellEventPayload::Exited {
                        shell_id,
                        exit_code,
                        ..
                    })) => {
                        assert_eq!(shell_id, 1);
                        assert_eq!(exit_code, Some(0));
                        saw_exited = true;
                        break;
                    }
                    Ok(_) => {}
                    Err(mpsc::error::TryRecvError::Empty) => {
                        std::thread::sleep(std::time::Duration::from_millis(25));
                    }
                    Err(mpsc::error::TryRecvError::Disconnected) => break,
                }
            }
            let text = String::from_utf8_lossy(&captured);
            assert!(
                text.contains("VXD_CONPTY_OK_15"),
                "expected ConPTY echo marker, got: {text:?}"
            );
            assert!(saw_exited, "expected clean ShellEvent::Exited");
            assert_eq!(registry.active_count(), 0);
            assert!(notified.load(Ordering::SeqCst));
        }
    }
}
