#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod assets;
mod capture;
mod clipboard;
mod desktop_switch;
mod input;
mod ipc;
mod service;
mod tray;
mod ui;
mod update_ui;

use crate::capture::{CaptureError, DesktopCapturer, EnumeratedMonitor, enumerate_monitors};
use crate::clipboard::HostClipboardSync;
use crate::desktop_switch::{
    InputDesktopTracker, is_running_as_system, resolve_active_user_transfers_dir,
    restrict_service_data_dir,
};
use crate::input::{InputThreadHandle, enable_per_monitor_dpi_awareness};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc as std_mpsc;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Notify, Semaphore, broadcast, mpsc, watch};
use tokio_rustls::TlsAcceptor;
use versyxdesk_core::desktop::canvas::{RgbaCanvas, TextAlign};
use versyxdesk_core::desktop::native_proto::{
    AuthResultPayload, FileTransferAckPayload, MAX_PREAUTH_PACKET_BYTES, MonitorsChangedPayload,
    NATIVE_DEFAULT_PORT, NATIVE_PROTOCOL_VERSION, NativeFrameUpdate, NativeMessage,
    ServerHelloPayload, build_server_tls_config, cert_sha256_bytes, compute_server_auth_hmac,
    encode_dirty_tile_from_rgba, load_or_generate_host_cert, read_native_message_or_eof,
    read_native_message_with_limit, sanitize_native_filename, verify_client_auth_hmac,
    write_native_message,
};
use versyxdesk_core::store::config::restrict_path_to_owner;
use versyxdesk_core::types::MonitorInfo;
use versyxdesk_core::updater::{self, POST_UPDATE_WAIT_PID_FLAG, UpdateCheckOutcome, UpdateTarget};

const MAX_PREAUTH_CONCURRENT: usize = 16;
const MAX_AUTHENTICATED_CLIENTS: usize = 4;
const AUTH_MAX_FAILURES: u32 = 5;
const AUTH_FAILURE_WINDOW: Duration = Duration::from_secs(300);
const AUTH_LOCKOUT_DURATION: Duration = Duration::from_secs(60);
const CLIENT_READ_IDLE_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_LOG_FILE_BYTES: u64 = 10 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HostAgentConfig {
    bind: String,
    port: u16,
    token: String,
    fps: u32,
    #[serde(default)]
    transfers_dir: Option<String>,
}

#[derive(Debug, Clone)]
pub struct HostLaunchContext {
    pub data_dir: PathBuf,
    pub is_post_update: bool,
    pub relaunch_args: Vec<OsString>,
}

struct CliArgs {
    bind: Option<String>,
    port: Option<u16>,
    token: Option<String>,
    fps: Option<u32>,
    monitor: u32,
    data_dir: Option<PathBuf>,
    transfers_dir: Option<PathBuf>,
    migrate_from: Option<PathBuf>,
    reset_token: bool,
    headless: bool,
    minimized: bool,
    run_service: bool,
    session_worker: bool,
    install_service: bool,
    uninstall_service: bool,
    start_service: bool,
    stop_service: bool,
    service_status: bool,
    check_update: bool,
    update_service: bool,
    target_version: Option<String>,
    staged_path: Option<PathBuf>,
    expected_sha256: Option<String>,
    show_version: bool,
    show_help: bool,
}

fn parse_cli_args_from<I, S>(iter: I) -> CliArgs
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let mut out = CliArgs {
        bind: None,
        port: None,
        token: None,
        fps: None,
        monitor: 0,
        data_dir: None,
        transfers_dir: None,
        migrate_from: None,
        reset_token: false,
        headless: false,
        minimized: false,
        run_service: false,
        session_worker: false,
        install_service: false,
        uninstall_service: false,
        start_service: false,
        stop_service: false,
        service_status: false,
        check_update: false,
        update_service: false,
        target_version: None,
        staged_path: None,
        expected_sha256: None,
        show_version: false,
        show_help: false,
    };
    let args: Vec<String> = iter.into_iter().map(Into::into).collect();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => out.show_help = true,
            "-V" | "--version" => out.show_version = true,
            "--check-update" => out.check_update = true,
            "--update-service" => out.update_service = true,
            "--target-version" => {
                if let Some(v) = args.get(i + 1) {
                    out.target_version = Some(v.clone());
                    i += 1;
                }
            }
            "--staged" => {
                if let Some(v) = args.get(i + 1) {
                    out.staged_path = Some(PathBuf::from(v));
                    i += 1;
                }
            }
            "--expected-sha256" => {
                if let Some(v) = args.get(i + 1) {
                    out.expected_sha256 = Some(v.clone());
                    i += 1;
                }
            }
            flag if flag == POST_UPDATE_WAIT_PID_FLAG => {
                // Handled directly by `updater::handle_startup_update_handoff_in_dir`; skip its PID value here.
                if args.get(i + 1).is_some() {
                    i += 1;
                }
            }
            flag if flag.starts_with(POST_UPDATE_WAIT_PID_FLAG)
                && flag[POST_UPDATE_WAIT_PID_FLAG.len()..].starts_with('=') => {}
            "--reset-token" => out.reset_token = true,
            "--headless" => out.headless = true,
            "--minimized" | "--tray" => out.minimized = true,
            "--service" => out.run_service = true,
            "--session-worker" => out.session_worker = true,
            "--install-service" => out.install_service = true,
            "--uninstall-service" => out.uninstall_service = true,
            "--start-service" => out.start_service = true,
            "--stop-service" => out.stop_service = true,
            "--service-status" => out.service_status = true,
            "--migrate-from" => {
                if let Some(v) = args.get(i + 1) {
                    out.migrate_from = Some(PathBuf::from(v));
                    i += 1;
                }
            }
            "--bind" => {
                if let Some(v) = args.get(i + 1) {
                    out.bind = Some(v.clone());
                    i += 1;
                }
            }
            "--port" | "-p" => {
                if let Some(v) = args.get(i + 1).and_then(|s| s.parse::<u16>().ok()) {
                    out.port = Some(v);
                    i += 1;
                }
            }
            "--password" | "--token" => {
                if let Some(v) = args.get(i + 1) {
                    out.token = Some(v.clone());
                    i += 1;
                }
            }
            "--fps" => {
                if let Some(v) = args.get(i + 1).and_then(|s| s.parse::<u32>().ok()) {
                    out.fps = Some(v.clamp(5, 120));
                    i += 1;
                }
            }
            "--monitor" => {
                if let Some(v) = args.get(i + 1).and_then(|s| s.parse::<u32>().ok()) {
                    out.monitor = v;
                    i += 1;
                }
            }
            "--data-dir" => {
                if let Some(v) = args.get(i + 1) {
                    out.data_dir = Some(PathBuf::from(v));
                    i += 1;
                }
            }
            "--transfers-dir" => {
                if let Some(v) = args.get(i + 1) {
                    out.transfers_dir = Some(PathBuf::from(v));
                    i += 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    out
}

fn parse_cli_args() -> CliArgs {
    parse_cli_args_from(std::env::args().skip(1))
}

/// Builds the safe subset of CLI arguments to forward when standalone `VersyxDesk-Host.exe`
/// relaunches itself after an in-place update. Never forwards secrets (`--token`/`--password`) or
/// one-shot flags (`--reset-token`, `--post-update-wait-pid`).
fn build_safe_relaunch_args(cli: &CliArgs) -> Vec<OsString> {
    let mut out = Vec::new();
    if let Some(ref bind) = cli.bind {
        out.push(OsString::from("--bind"));
        out.push(OsString::from(bind));
    }
    if let Some(port) = cli.port {
        out.push(OsString::from("--port"));
        out.push(OsString::from(port.to_string()));
    }
    if let Some(fps) = cli.fps {
        out.push(OsString::from("--fps"));
        out.push(OsString::from(fps.to_string()));
    }
    if cli.monitor != 0 {
        out.push(OsString::from("--monitor"));
        out.push(OsString::from(cli.monitor.to_string()));
    }
    if let Some(ref data_dir) = cli.data_dir {
        out.push(OsString::from("--data-dir"));
        out.push(data_dir.as_os_str().to_os_string());
    }
    if let Some(ref transfers_dir) = cli.transfers_dir {
        out.push(OsString::from("--transfers-dir"));
        out.push(transfers_dir.as_os_str().to_os_string());
    }
    if cli.minimized {
        out.push(OsString::from("--minimized"));
    }
    out
}

fn print_help() {
    println!(
        r#"VersyxDesk Native Host — Lightweight Windows Remote Desktop Streaming Agent
Copyright (c) Versyx Digital

USAGE:
  versyxdesk-host [OPTIONS]

OPTIONS:
  --bind <IP>             Interface to listen on (default: 0.0.0.0)
  -p, --port <PORT>       TCP port to listen on (default: {NATIVE_DEFAULT_PORT})
  --token <SECRET>        Access token / password (persisted in host.json; auto-generated on first run)
  --password <SECRET>     Alias for --token
  --reset-token           Generate and save a fresh random access token
  --fps <5..120>          Target capture framerate (default: 60)
  --monitor <INDEX>       Default monitor index to stream (default: 0)
  --data-dir <PATH>       Override host config/cert/log directory (default: %LOCALAPPDATA%\VersyxDesk-Host)
  --transfers-dir <PATH>  Directory where incoming uploaded files are saved
  --minimized, --tray     Start minimized to the Windows system tray
  --headless              Run without the GUI card window or tray icon (CLI/service mode)
  --install-service       Install & start the SYSTEM Windows Service (enables UAC & Lock Screen)
  --uninstall-service     Stop & remove the SYSTEM Windows Service
  --start-service         Start the installed Windows Service
  --stop-service          Stop the installed Windows Service
  --service-status        Print the current Windows Service state
  --check-update          Check GitHub Releases for a newer VersyxDesk-Host version
  --update-service        Download, verify, and atomically update the installed SYSTEM Service
  -V, --version           Print VersyxDesk-Host version
  -h, --help              Show this help message
"#
    );
}

fn resolve_host_data_dir(cli_override: Option<&Path>) -> PathBuf {
    if let Some(p) = cli_override {
        return p.to_path_buf();
    }
    for key in ["VERSYXDESK_HOST_DATA_DIR", "VERSYXDESK_DATA_DIR"] {
        if let Ok(explicit) = std::env::var(key) {
            let trimmed = explicit.trim();
            if !trimmed.is_empty() {
                return PathBuf::from(trimmed);
            }
        }
    }
    if let Ok(exe_path) = std::env::current_exe() {
        for ancestor in exe_path.ancestors().skip(1).take(5) {
            if ancestor.join("Cargo.toml").is_file() && ancestor.join("crates").is_dir() {
                return ancestor.join(".versyxdesk-host");
            }
        }
    }
    #[cfg(target_os = "windows")]
    if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
        let trimmed = local_app_data.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed).join("VersyxDesk-Host");
        }
    }
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".versyxdesk-host")
}

fn generate_readable_token() -> String {
    // Unambiguous 31-character alphabet (no 0/O/1/I/L) with unbiased rejection sampling (80-bit entropy).
    const ALPHABET: &[u8] = b"23456789ABCDEFGHJKMNPQRSTUVWXYZ";
    const LIMIT: u8 = (256u16 - (256u16 % ALPHABET.len() as u16)) as u8; // 248 (exact multiple of 31)
    let mut chars = [0u8; 16];
    let mut filled = 0usize;
    let mut rng = rand::rng();
    let mut buf = [0u8; 32];
    while filled < chars.len() {
        rng.fill_bytes(&mut buf);
        for &b in &buf {
            if b < LIMIT {
                chars[filled] = ALPHABET[(b as usize) % ALPHABET.len()];
                filled += 1;
                if filled == chars.len() {
                    break;
                }
            }
        }
    }
    let s = std::str::from_utf8(&chars).unwrap_or("23456789ABCDEFGH");
    format!("VXD-{}-{}-{}-{}", &s[0..4], &s[4..8], &s[8..12], &s[12..16])
}

fn atomic_write_file(target: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut rand_suffix = [0u8; 6];
    rand::rng().fill_bytes(&mut rand_suffix);
    let suffix_hex: String = rand_suffix.iter().map(|b| format!("{b:02x}")).collect();
    let tmp_name = format!(
        ".{}.{}.tmp",
        target
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("versyxdesk"),
        suffix_hex
    );
    let tmp_path = target.with_file_name(tmp_name);
    fs::write(&tmp_path, bytes)?;
    if let Err(err) = fs::rename(&tmp_path, target) {
        // On Windows, `rename` may fail if target already exists; fall back to replace.
        if target.exists() {
            let _ = fs::remove_file(target);
            if let Err(err2) = fs::rename(&tmp_path, target) {
                let _ = fs::remove_file(&tmp_path);
                return Err(err2);
            }
        } else {
            let _ = fs::remove_file(&tmp_path);
            return Err(err);
        }
    }
    Ok(())
}

fn sanitize_client_name(raw: &str) -> String {
    let clean: String = raw
        .chars()
        .filter(|c| !c.is_control())
        .take(64)
        .collect();
    let trimmed = clean.trim();
    if trimmed.is_empty() {
        "client".to_string()
    } else {
        trimmed.to_string()
    }
}

fn load_or_create_host_config(data_dir: &Path, cli: &CliArgs) -> anyhow::Result<HostAgentConfig> {
    fs::create_dir_all(data_dir)?;
    if let Err(err) = restrict_path_to_owner(data_dir) {
        tracing::warn!("Could not lock down NTFS/POSIX ACL on {}: {err}", data_dir.display());
    }
    let cfg_path = data_dir.join("host.json");
    let mut cfg = if cfg_path.is_file() {
        fs::read_to_string(&cfg_path)
            .ok()
            .and_then(|s| serde_json::from_str::<HostAgentConfig>(&s).ok())
            .unwrap_or(HostAgentConfig {
                bind: "0.0.0.0".into(),
                port: NATIVE_DEFAULT_PORT,
                token: String::new(),
                fps: 60,
                transfers_dir: None,
            })
    } else {
        HostAgentConfig {
            bind: "0.0.0.0".into(),
            port: NATIVE_DEFAULT_PORT,
            token: String::new(),
            fps: 60,
            transfers_dir: None,
        }
    };

    let mut dirty = !cfg_path.is_file();
    if cli.reset_token || cfg.token.trim().is_empty() {
        cfg.token = generate_readable_token();
        dirty = true;
    }
    if let Ok(env_token) = std::env::var("VERSYXDESK_HOST_TOKEN") {
        let trimmed = env_token.trim();
        if !trimmed.is_empty() {
            cfg.token = trimmed.to_string();
        }
    }
    if let Some(ref token) = cli.token {
        let trimmed = token.trim();
        if trimmed.is_empty() {
            anyhow::bail!("--token / --password cannot be empty or whitespace-only.");
        }
        cfg.token = trimmed.to_string();
        dirty = true;
    }
    if cfg.token.trim().is_empty() {
        anyhow::bail!("Host access token cannot be empty.");
    }
    if let Some(ref bind) = cli.bind {
        cfg.bind = bind.clone();
        dirty = true;
    }
    if let Some(port) = cli.port {
        cfg.port = port;
        dirty = true;
    }
    if let Some(fps) = cli.fps {
        cfg.fps = fps;
        dirty = true;
    }
    if let Some(ref dir) = cli.transfers_dir {
        cfg.transfers_dir = Some(dir.to_string_lossy().to_string());
        dirty = true;
    }

    if dirty && let Ok(json) = serde_json::to_string_pretty(&cfg) {
        let _ = atomic_write_file(&cfg_path, json.as_bytes());
    }
    if cfg_path.is_file() {
        let _ = restrict_path_to_owner(&cfg_path);
    }

    Ok(cfg)
}

fn detect_primary_lan_ip() -> Option<String> {
    let sock = UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("1.1.1.1:80").ok()?;
    Some(sock.local_addr().ok()?.ip().to_string())
}

fn detect_machine_name() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "Windows-PC".into())
}

fn default_transfers_dir(data_dir: &Path, cfg: &HostAgentConfig) -> PathBuf {
    if let Some(ref custom) = cfg.transfers_dir {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            let p = PathBuf::from(trimmed);
            let _ = fs::create_dir_all(&p);
            return p;
        }
    }
    if let Some(desktop) = dirs::desktop_dir() {
        let p = desktop.join("VersyxDesk Transfers");
        if fs::create_dir_all(&p).is_ok() {
            return p;
        }
    }
    let fallback = data_dir.join("incoming-transfers");
    let _ = fs::create_dir_all(&fallback);
    fallback
}

struct AuthAttemptState {
    failures: u32,
    window_start: Instant,
    locked_until: Option<Instant>,
}

#[derive(Default)]
struct AuthRateLimiter {
    entries: HashMap<IpAddr, AuthAttemptState>,
}

impl AuthRateLimiter {
    fn check_locked(&mut self, ip: IpAddr) -> Option<Duration> {
        let now = Instant::now();
        if let Some(st) = self.entries.get_mut(&ip)
            && let Some(until) = st.locked_until
        {
            if now < until {
                return Some(until.duration_since(now));
            }
            st.locked_until = None;
            st.failures = 0;
            st.window_start = now;
        }
        None
    }

    fn record_failure(&mut self, ip: IpAddr) -> bool {
        let now = Instant::now();
        if self.entries.len() > 256 {
            self.entries.retain(|_, st| {
                st.locked_until.is_some_and(|u| now < u)
                    || now.duration_since(st.window_start) < AUTH_FAILURE_WINDOW
            });
        }
        let st = self.entries.entry(ip).or_insert(AuthAttemptState {
            failures: 0,
            window_start: now,
            locked_until: None,
        });
        if now.duration_since(st.window_start) >= AUTH_FAILURE_WINDOW {
            st.failures = 0;
            st.window_start = now;
        }
        st.failures = st.failures.saturating_add(1);
        if st.failures >= AUTH_MAX_FAILURES {
            st.locked_until = Some(now + AUTH_LOCKOUT_DURATION);
            return true;
        }
        false
    }

    fn record_success(&mut self, ip: IpAddr) {
        self.entries.remove(&ip);
    }
}

#[derive(Debug, Clone)]
pub struct ConnectedClientInfo {
    pub id: u64,
    pub peer: SocketAddr,
    pub client_name: String,
    pub connected_at: Instant,
}

pub struct SharedHostState {
    pub host_name: String,
    pub connect_ip: String,
    pub listen_port: u16,
    pub listen_addr: SocketAddr,
    pub cert_fp: String,
    pub data_dir: PathBuf,
    pub log_path: PathBuf,
    pub transfers_dir: PathBuf,
    transfers_dir_explicit: bool,
    pub fps: u32,
    pub monitors: Vec<MonitorInfo>,
    pub running_as_service: bool,
    pub active_desktop_name: RwLock<String>,

    access_token: RwLock<String>,
    config_snapshot: Mutex<HostAgentConfig>,
    cert_sha256: [u8; 32],
    default_monitor: u32,
    input: InputThreadHandle,
    clipboard: HostClipboardSync,
    clipboard_tx: broadcast::Sender<String>,
    active_clients: AtomicU64,
    next_client_id: AtomicU64,
    connected_clients: Mutex<Vec<ConnectedClientInfo>>,
    preauth_sem: Arc<Semaphore>,
    client_sem: Arc<Semaphore>,
    auth_limiter: Mutex<AuthRateLimiter>,

    // Live host-side permissions (toggled instantaneously from the Host Card GUI)
    pub allow_input: AtomicBool,
    pub allow_clipboard: AtomicBool,
    pub allow_files: AtomicBool,
    pub pause_screen: AtomicBool,

    disconnect_tx: broadcast::Sender<()>,
    shutdown_tx: watch::Sender<bool>,
    pub ui_notify: Arc<Notify>,
}

impl SharedHostState {
    pub fn current_token(&self) -> String {
        self.access_token.read().unwrap().clone()
    }

    pub fn current_transfers_dir(&self) -> PathBuf {
        if self.running_as_service
            && !self.transfers_dir_explicit
            && let Some(user_dir) = resolve_active_user_transfers_dir()
        {
            return user_dir;
        }
        self.transfers_dir.clone()
    }

    pub fn set_active_desktop_name(&self, name: &str) {
        let mut changed = false;
        if let Ok(mut slot) = self.active_desktop_name.write()
            && *slot != name
        {
            *slot = name.to_string();
            changed = true;
        }
        if changed {
            self.ui_notify.notify_waiters();
        }
    }

    pub fn connect_address(&self) -> String {
        format!("{}:{}", self.connect_ip, self.listen_port)
    }

    pub fn connected_clients_snapshot(&self) -> Vec<ConnectedClientInfo> {
        self.connected_clients.lock().unwrap().clone()
    }

    pub fn set_allow_input(&self, allow: bool) {
        self.allow_input.store(allow, Ordering::SeqCst);
        if !allow {
            self.input.release_all();
        }
    }

    pub fn set_allow_clipboard(&self, allow: bool) {
        self.allow_clipboard.store(allow, Ordering::SeqCst);
    }

    pub fn set_allow_files(&self, allow: bool) {
        self.allow_files.store(allow, Ordering::SeqCst);
    }

    pub fn set_pause_screen(&self, paused: bool) {
        self.pause_screen.store(paused, Ordering::SeqCst);
    }

    pub fn rotate_access_token(&self) -> Result<String, String> {
        self.regenerate_token()
    }

    pub fn regenerate_token(&self) -> Result<String, String> {
        let next = generate_readable_token();
        let cfg_path = self.data_dir.join("host.json");
        let json = {
            let mut cfg = self.config_snapshot.lock().unwrap();
            cfg.token = next.clone();
            serde_json::to_string_pretty(&*cfg).map_err(|e| format!("Serialize error: {e}"))?
        };
        atomic_write_file(&cfg_path, json.as_bytes())
            .map_err(|e| format!("Failed saving host.json: {e}"))?;
        if self.running_as_service {
            let _ = restrict_service_data_dir(&self.data_dir);
        } else {
            let _ = restrict_path_to_owner(&cfg_path);
        }
        *self.access_token.write().unwrap() = next.clone();
        self.ui_notify.notify_waiters();
        tracing::info!("Regenerated host access token via Host UI");
        Ok(next)
    }

    pub fn disconnect_all_clients(&self) {
        let count = self.connected_clients.lock().unwrap().len();
        if count > 0 {
            tracing::info!("Disconnecting {count} active client(s) via Host UI");
        }
        let _ = self.disconnect_tx.send(());
        self.input.release_all();
    }

    pub fn request_shutdown(&self) {
        tracing::info!("Shutting down VersyxDesk Native Host...");
        let _ = self.disconnect_tx.send(());
        let _ = self.shutdown_tx.send(true);
        self.input.release_all();
    }
}

/// Non-blocking log writer that forwards log bytes over a bounded channel to a single dedicated
/// background thread which handles BOTH `<data_dir>/host.log` (with 10 MiB rotation) AND stdout.
/// This guarantees neither disk I/O nor Windows Console Quick-Edit selection can ever stall Tokio or DXGI!
#[derive(Clone)]
struct NonBlockingHostLogMakeWriter {
    log_tx: std_mpsc::SyncSender<Vec<u8>>,
}

struct NonBlockingHostLogWriter {
    log_tx: std_mpsc::SyncSender<Vec<u8>>,
}

impl Write for NonBlockingHostLogWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let _ = self.log_tx.try_send(buf.to_vec());
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for NonBlockingHostLogMakeWriter {
    type Writer = NonBlockingHostLogWriter;

    fn make_writer(&'a self) -> Self::Writer {
        NonBlockingHostLogWriter {
            log_tx: self.log_tx.clone(),
        }
    }
}

fn init_non_blocking_logging(data_dir: &Path) -> PathBuf {
    let _ = fs::create_dir_all(data_dir);
    let log_path = data_dir.join("host.log");
    let log_path_bg = log_path.clone();
    let (tx, rx) = std_mpsc::sync_channel::<Vec<u8>>(512);
    std::thread::spawn(move || {
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path_bg)
            .ok();
        let mut written_bytes = file
            .as_ref()
            .and_then(|f| f.metadata().ok())
            .map(|m| m.len())
            .unwrap_or(0);
        let stdout = std::io::stdout();
        while let Ok(chunk) = rx.recv() {
            if written_bytes.saturating_add(chunk.len() as u64) > MAX_LOG_FILE_BYTES {
                drop(file.take());
                let rotated = log_path_bg.with_extension("log.1");
                let _ = fs::remove_file(&rotated);
                let _ = fs::rename(&log_path_bg, &rotated);
                file = OpenOptions::new()
                    .create(true)
                    .write(true)
                    .truncate(true)
                    .open(&log_path_bg)
                    .ok();
                written_bytes = 0;
            }
            if let Some(ref mut f) = file
                && f.write_all(&chunk).is_ok()
            {
                written_bytes = written_bytes.saturating_add(chunk.len() as u64);
            }
            let mut lock = stdout.lock();
            let _ = lock.write_all(&chunk);
            let _ = lock.flush();
        }
    });
    let make_writer = NonBlockingHostLogMakeWriter { log_tx: tx };
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| {
                tracing_subscriber::EnvFilter::new(
                    "info,gpui=warn,gpui_component=warn,blade_graphics=warn,naga=warn",
                )
            }),
        )
        .with_target(false)
        .with_ansi(false)
        .with_writer(make_writer)
        .init();
    log_path
}

fn main() -> anyhow::Result<()> {
    enable_per_monitor_dpi_awareness();

    let cli = parse_cli_args();
    if cli.show_help {
        tray::attach_parent_console();
        print_help();
        return Ok(());
    }
    if cli.show_version {
        tray::attach_parent_console();
        println!("VersyxDesk-Host v{}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    if cli.service_status {
        tray::attach_parent_console();
        let st = service::query_service_state();
        println!("VersyxDeskHost service status: {}", st.label());
        return Ok(());
    }
    if cli.check_update {
        tray::attach_parent_console();
        let live_svc_ver = ipc::probe_service_ipc()
            .and_then(|s| updater::SemVer::parse(&s.host_version))
            .map(|v| v.to_string());
        let current_ver = live_svc_ver
            .as_deref()
            .unwrap_or(env!("CARGO_PKG_VERSION"));
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        match rt.block_on(updater::check_for_update(
            UpdateTarget::Host,
            current_ver,
            None,
            None,
        )) {
            Ok(res) => match res.outcome {
                UpdateCheckOutcome::UpToDate {
                    current_version, ..
                } => {
                    println!("VersyxDesk-Host is up to date (v{current_version}).");
                }
                UpdateCheckOutcome::UpdateAvailable(rel) => {
                    println!(
                        "Update available: v{current_ver} -> v{} ({})",
                        rel.version, rel.html_url
                    );
                    if service::query_service_state() != service::ServiceState::NotInstalled {
                        println!(
                            "Run elevated `VersyxDesk-Host.exe --update-service` to update the SYSTEM service."
                        );
                    }
                }
            },
            Err(err) => anyhow::bail!("Update check failed: {err}"),
        }
        return Ok(());
    }
    if cli.update_service {
        tray::attach_parent_console();
        let req = service::ServiceUpdateRequest {
            target_version: cli.target_version,
            staged_path: cli.staged_path,
            expected_sha256: cli.expected_sha256,
        };
        match service::update_installed_service(req) {
            Ok(msg) => {
                println!("{msg}");
                return Ok(());
            }
            Err(err) => {
                eprintln!("{err}");
                std::process::exit(err.exit_code as i32);
            }
        }
    }
    if cli.install_service {
        tray::attach_parent_console();
        let msg = service::install_and_start_service(cli.migrate_from.as_deref())?;
        println!("{msg}");
        return Ok(());
    }
    if cli.uninstall_service {
        tray::attach_parent_console();
        let msg = service::uninstall_service()?;
        println!("{msg}");
        return Ok(());
    }
    if cli.start_service {
        tray::attach_parent_console();
        let msg = service::start_service()?;
        println!("{msg}");
        return Ok(());
    }
    if cli.stop_service {
        tray::attach_parent_console();
        let msg = service::stop_service()?;
        println!("{msg}");
        return Ok(());
    }
    if cli.run_service {
        let data_dir = cli
            .data_dir
            .clone()
            .unwrap_or_else(service::service_data_dir);
        return service::run_windows_service(data_dir);
    }

    // Complete any post-update PID handoff, `.old` cleanup, and staging prune BEFORE probing IPC
    // or binding TCP port 4685 so relaunched standalone hosts and Host Cards never race locks.
    let handoff_data_dir = resolve_host_data_dir(cli.data_dir.as_deref());
    let user_handoff_dir = update_ui::resolve_user_data_dir(&handoff_data_dir);
    let is_post_update = if !cli.session_worker {
        updater::handle_startup_update_handoff_in_dir(&user_handoff_dir)
    } else {
        false
    };
    let launch_ctx = HostLaunchContext {
        data_dir: handoff_data_dir,
        is_post_update,
        relaunch_args: build_safe_relaunch_args(&cli),
    };

    // Normal desktop GUI launch with no custom port/bind overrides:
    // If the SYSTEM service is already active on the control pipe, attach the Host Card directly
    // to the running service instead of trying to bind port 4685 twice!
    let custom_standalone =
        cli.headless || cli.session_worker || cli.bind.is_some() || cli.port.is_some() || cli.data_dir.is_some();
    if !custom_standalone
        && let Some(snapshot) = ipc::probe_service_ipc()
    {
        let rt = Arc::new(
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()?,
        );
        ui::run_host_gui_service(snapshot, cli.minimized, rt, launch_ctx);
        return Ok(());
    }

    let is_headless = cli.headless || cli.session_worker;
    if cli.headless {
        tray::attach_parent_console();
    }

    let running_as_service = cli.session_worker || is_running_as_system();
    let data_dir = if cli.session_worker && cli.data_dir.is_none() {
        service::service_data_dir()
    } else {
        resolve_host_data_dir(cli.data_dir.as_deref())
    };
    let _ = fs::create_dir_all(&data_dir);
    if running_as_service {
        let _ = restrict_service_data_dir(&data_dir);
    } else {
        let _ = restrict_path_to_owner(&data_dir);
    }
    let log_path = init_non_blocking_logging(&data_dir);
    let cfg = load_or_create_host_config(&data_dir, &cli)?;
    let transfers_dir_explicit = cfg
        .transfers_dir
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty());
    let transfers_dir = if running_as_service && !transfers_dir_explicit {
        resolve_active_user_transfers_dir().unwrap_or_else(|| default_transfers_dir(&data_dir, &cfg))
    } else {
        default_transfers_dir(&data_dir, &cfg)
    };
    let host_name = detect_machine_name();

    let (cert_der, key_der, cert_fp) = load_or_generate_host_cert(&data_dir)
        .map_err(|e| anyhow::anyhow!("TLS certificate setup failed: {e}"))?;
    let cert_sha256 = cert_sha256_bytes(&cert_der);
    let tls_cfg = build_server_tls_config(cert_der, key_der)
        .map_err(|e| anyhow::anyhow!("TLS server config failed: {e}"))?;
    let acceptor = TlsAcceptor::from(tls_cfg);

    let rt = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(4)
            .enable_all()
            .build()?,
    );

    let monitors = enumerate_monitors();
    let bind_addr = format!("{}:{}", cfg.bind, cfg.port);
    let listener = if cli.session_worker {
        // Retry briefly if an older standalone host or previous session worker is still releasing the port.
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            match rt.block_on(TcpListener::bind(&bind_addr)) {
                Ok(l) => break l,
                Err(err)
                    if err.kind() == std::io::ErrorKind::AddrInUse
                        && Instant::now() < deadline =>
                {
                    tracing::warn!(
                        "Port {bind_addr} busy during service handoff; retrying in 400ms..."
                    );
                    std::thread::sleep(Duration::from_millis(400));
                }
                Err(err) => return Err(err.into()),
            }
        }
    } else if is_post_update {
        // After a standalone in-place update relaunch, retry transiently busy sockets up to ~3s.
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            match rt.block_on(TcpListener::bind(&bind_addr)) {
                Ok(l) => break l,
                Err(err)
                    if err.kind() == std::io::ErrorKind::AddrInUse
                        && Instant::now() < deadline =>
                {
                    tracing::warn!(
                        "Port {bind_addr} transiently busy during post-update relaunch; retrying..."
                    );
                    std::thread::sleep(Duration::from_millis(150));
                }
                Err(err) => return Err(err.into()),
            }
        }
    } else {
        rt.block_on(TcpListener::bind(&bind_addr))?
    };
    let local_addr = listener.local_addr()?;

    let connect_ip = if local_addr.ip().is_unspecified() {
        detect_primary_lan_ip().unwrap_or_else(|| "127.0.0.1".into())
    } else {
        local_addr.ip().to_string()
    };
    let listen_summary = if local_addr.ip().is_unspecified() {
        format!("{local_addr}  (LAN IP: {connect_ip}:{})", local_addr.port())
    } else {
        local_addr.to_string()
    };

    if cli.headless {
        println!();
        println!("  ┌─────────────────────────────────────────────────────────────────────┐");
        println!("  │  VersyxDesk Native Host  ·  Pure-Rust DXGI Desktop Streaming Agent  │");
        println!("  └─────────────────────────────────────────────────────────────────────┘");
        println!("  Host Name      : {host_name}");
        println!("  Listening On   : {listen_summary}");
        println!("  Access Token   : {}", cfg.token);
        println!("  TLS SHA-256    : {cert_fp}");
        println!("  Target FPS     : {} fps  (TLS 1.3 + GPU Dirty-Rects)", cfg.fps);
        println!("  Transfers Dir  : {}", transfers_dir.display());
        println!("  Config / Log   : {}  ({})", data_dir.display(), log_path.display());
        println!("  Monitors ({})   :", monitors.len());
        for m in &monitors {
            println!(
                "    [{}] {} — {}×{} at ({}, {})",
                m.info.index, m.info.name, m.info.width, m.info.height, m.info.x, m.info.y
            );
        }
        println!();
        println!("  In VersyxDesk Client -> Add Host -> Protocol: Versyx Native");
        println!("  Enter Host/IP ({connect_ip}), Port ({}), and the Access Token above.", local_addr.port());
        println!("  Press Ctrl+C to stop.");
        println!();
    } else {
        tracing::info!(
            "VersyxDesk Host listening on {} (TLS 1.3 · {} fps · {} display(s){})",
            listen_summary,
            cfg.fps,
            monitors.len(),
            if running_as_service {
                " · SYSTEM Service Worker"
            } else {
                ""
            }
        );
    }

    let (clipboard_tx, _) = broadcast::channel::<String>(16);
    let (disconnect_tx, _) = broadcast::channel::<()>(8);
    let (shutdown_tx, shutdown_rx) = watch::channel(false);

    let shared = Arc::new(SharedHostState {
        host_name,
        connect_ip,
        listen_port: local_addr.port(),
        listen_addr: local_addr,
        cert_fp,
        data_dir,
        log_path,
        transfers_dir,
        transfers_dir_explicit,
        fps: cfg.fps,
        monitors: monitors.iter().map(|m| m.info.clone()).collect(),
        running_as_service,
        active_desktop_name: RwLock::new("Default".to_string()),
        access_token: RwLock::new(cfg.token.clone()),
        config_snapshot: Mutex::new(cfg),
        cert_sha256,
        default_monitor: cli.monitor,
        input: InputThreadHandle::spawn(running_as_service),
        clipboard: HostClipboardSync::new(),
        clipboard_tx,
        active_clients: AtomicU64::new(0),
        next_client_id: AtomicU64::new(1),
        connected_clients: Mutex::new(Vec::new()),
        preauth_sem: Arc::new(Semaphore::new(MAX_PREAUTH_CONCURRENT)),
        client_sem: Arc::new(Semaphore::new(MAX_AUTHENTICATED_CLIENTS)),
        auth_limiter: Mutex::new(AuthRateLimiter::default()),
        allow_input: AtomicBool::new(true),
        allow_clipboard: AtomicBool::new(true),
        allow_files: AtomicBool::new(true),
        pause_screen: AtomicBool::new(false),
        disconnect_tx,
        shutdown_tx,
        ui_notify: Arc::new(Notify::new()),
    });

    // Expose the local Named Pipe IPC server when running as the SYSTEM session worker so
    // interactive tray cards attach cleanly without colliding on port 4685.
    if cli.session_worker {
        ipc::spawn_ipc_server(shared.clone(), shutdown_rx.clone());
    }

    // Single shared blocking clipboard watcher so multiple clients all receive local clipboard
    // updates without racing `poll_local_change()` and without calling Win32 OpenClipboard on Tokio.
    {
        let clip_shared = shared.clone();
        let clip_shutdown = shutdown_rx.clone();
        std::thread::Builder::new()
            .name("versyxdesk-host-clipboard".into())
            .spawn(move || {
                let mut tracker = InputDesktopTracker::new();
                while !*clip_shutdown.borrow() {
                    std::thread::sleep(Duration::from_millis(200));
                    if clip_shared.active_clients.load(Ordering::Relaxed) == 0
                        || !clip_shared.allow_clipboard.load(Ordering::Relaxed)
                    {
                        continue;
                    }
                    let _ = tracker.sync_to_input_desktop();
                    // Never read or broadcast clipboard while on Secure Desktop (UAC / Lock Screen)
                    if tracker.is_secure_desktop() {
                        continue;
                    }
                    if let Some(text) = clip_shared.clipboard.poll_local_change() {
                        let _ = clip_shared.clipboard_tx.send(text);
                    }
                }
            })
            .ok();
    }

    // Background TCP accept loop running on our 4-worker Tokio runtime
    let server_shared = shared.clone();
    let mut server_shutdown = shutdown_rx.clone();
    let server_task = rt.spawn(async move {
        let ctrl_c = tokio::signal::ctrl_c();
        tokio::pin!(ctrl_c);

        loop {
            tokio::select! {
                _ = &mut ctrl_c => {
                    server_shared.request_shutdown();
                    break;
                }
                _ = server_shutdown.changed() => {
                    if *server_shutdown.borrow() {
                        break;
                    }
                }
                accepted = listener.accept() => {
                    match accepted {
                        Ok((stream, peer)) => {
                            let Ok(preauth_permit) = server_shared.preauth_sem.clone().try_acquire_owned() else {
                                tracing::warn!("Dropping {peer}: pre-auth connection limit reached");
                                drop(stream);
                                continue;
                            };
                            let acceptor_c = acceptor.clone();
                            let shared_c = server_shared.clone();
                            tokio::spawn(async move {
                                if let Err(err) = handle_client(stream, peer, acceptor_c, shared_c, preauth_permit).await {
                                    tracing::warn!("Client {peer} disconnected: {err}");
                                }
                            });
                        }
                        Err(err) => {
                            tracing::error!("TCP accept error: {err}");
                        }
                    }
                }
            }
        }
    });

    if is_headless {
        rt.block_on(async {
            let _ = server_task.await;
        });
    } else {
        ui::run_host_gui_local(shared.clone(), cli.minimized, rt.clone(), launch_ctx);
        shared.request_shutdown();
        rt.block_on(async {
            let _ = tokio::time::timeout(Duration::from_secs(2), server_task).await;
        });
    }

    Ok(())
}

async fn handle_client(
    stream: TcpStream,
    peer: SocketAddr,
    acceptor: TlsAcceptor,
    shared: Arc<SharedHostState>,
    preauth_permit: tokio::sync::OwnedSemaphorePermit,
) -> Result<(), String> {
    if let Some(remaining) = shared.auth_limiter.lock().unwrap().check_locked(peer.ip()) {
        return Err(format!(
            "Rate limited after repeated auth failures ({}s remaining)",
            remaining.as_secs().max(1)
        ));
    }

    let _ = stream.set_nodelay(true);
    let tls_stream = tokio::time::timeout(Duration::from_secs(10), acceptor.accept(stream))
        .await
        .map_err(|_| "TLS handshake timed out".to_string())?
        .map_err(|e| format!("TLS handshake failed: {e}"))?;

    let (read_half, mut writer) = tokio::io::split(tls_stream);
    let mut reader = BufReader::with_capacity(64 * 1024, read_half);

    // Generate 32-byte per-connection random challenge nonce.
    // Do NOT enumerate monitors or disclose host_name/resolutions before authentication!
    let mut nonce = [0u8; 32];
    rand::rng().fill_bytes(&mut nonce);

    // 1. Send minimal pre-auth ServerHello (protocol version + challenge nonce only)
    write_native_message(
        &mut writer,
        &NativeMessage::ServerHello(ServerHelloPayload {
            version: NATIVE_PROTOCOL_VERSION,
            host_name: String::new(),
            nonce,
            monitors: Vec::new(),
            active_monitor: 0,
            width: 0,
            height: 0,
        }),
    )
    .await?;

    // 2. Read ClientAuth with strict 8 KiB pre-auth cap & verify channel-bound V2 HMAC-SHA256
    let auth_msg = tokio::time::timeout(
        Duration::from_secs(10),
        read_native_message_with_limit(&mut reader, MAX_PREAUTH_PACKET_BYTES),
    )
    .await
    .map_err(|_| "Timed out waiting for ClientAuth".to_string())??;

    let client_auth = match auth_msg {
        NativeMessage::ClientAuth(c) => c,
        other => return Err(format!("Expected ClientAuth, got {other:?}")),
    };
    let safe_client_name = sanitize_client_name(&client_auth.client_name);

    if client_auth.client_nonce == [0u8; 32] {
        tracing::warn!(
            "Rejected client {peer} ({safe_client_name}): missing or zero client_nonce (v{NATIVE_PROTOCOL_VERSION} mutual auth required)"
        );
        let _ = write_native_message(
            &mut writer,
            &NativeMessage::AuthResult(AuthResultPayload {
                ok: false,
                message: format!(
                    "VersyxDesk Native v{NATIVE_PROTOCOL_VERSION} mutual auth required. Update your VersyxDesk client."
                ),
                server_hmac: [0u8; 32],
                host_name: String::new(),
                host_version: String::new(),
                monitors: Vec::new(),
                active_monitor: 0,
                width: 0,
                height: 0,
            }),
        )
        .await;
        return Err("Missing or invalid client nonce".into());
    }

    let current_token = shared.current_token();
    if !verify_client_auth_hmac(
        &current_token,
        &shared.cert_sha256,
        &nonce,
        &client_auth.client_nonce,
        &client_auth.hmac_sha256,
    ) {
        let locked = shared.auth_limiter.lock().unwrap().record_failure(peer.ip());
        tracing::warn!(
            "Rejected client {peer} ({safe_client_name}): invalid access token{}",
            if locked { " (IP temporarily locked out)" } else { "" }
        );
        tokio::time::sleep(Duration::from_millis(350)).await;
        let _ = write_native_message(
            &mut writer,
            &NativeMessage::AuthResult(AuthResultPayload {
                ok: false,
                message: "Invalid VersyxDesk host access token/password.".into(),
                server_hmac: [0u8; 32],
                host_name: String::new(),
                host_version: String::new(),
                monitors: Vec::new(),
                active_monitor: 0,
                width: 0,
                height: 0,
            }),
        )
        .await;
        return Err("Authentication failed".into());
    }

    shared.auth_limiter.lock().unwrap().record_success(peer.ip());

    // Acquire authenticated client slot before completing handshake
    let _client_permit = match shared.client_sem.clone().try_acquire_owned() {
        Ok(p) => p,
        Err(_) => {
            let _ = write_native_message(
                &mut writer,
                &NativeMessage::AuthResult(AuthResultPayload {
                    ok: false,
                    message: format!(
                        "Host reached maximum of {MAX_AUTHENTICATED_CLIENTS} concurrent clients."
                    ),
                    server_hmac: [0u8; 32],
                    host_name: String::new(),
                    host_version: String::new(),
                    monitors: Vec::new(),
                    active_monitor: 0,
                    width: 0,
                    height: 0,
                }),
            )
            .await;
            return Err("Max authenticated clients reached".into());
        }
    };
    drop(preauth_permit);

    // Post-auth only: enumerate monitors and return host metadata alongside mutual-auth proof
    let initial_monitors = enumerate_monitors();
    let initial_idx = (shared.default_monitor as usize).min(initial_monitors.len().saturating_sub(1));
    let initial_mon = initial_monitors[initial_idx].clone();

    let server_hmac = compute_server_auth_hmac(
        &current_token,
        &shared.cert_sha256,
        &nonce,
        &client_auth.client_nonce,
    );
    write_native_message(
        &mut writer,
        &NativeMessage::AuthResult(AuthResultPayload {
            ok: true,
            message: "Authenticated".into(),
            server_hmac,
            host_name: shared.host_name.clone(),
            host_version: env!("CARGO_PKG_VERSION").to_string(),
            monitors: initial_monitors.iter().map(|m| m.info.clone()).collect(),
            active_monitor: initial_mon.info.index,
            width: initial_mon.info.width,
            height: initial_mon.info.height,
        }),
    )
    .await?;

    let quality = client_auth.preferred_quality.clamp(40, 95);
    let client_id = shared.next_client_id.fetch_add(1, Ordering::SeqCst);
    {
        let mut list = shared.connected_clients.lock().unwrap();
        list.push(ConnectedClientInfo {
            id: client_id,
            peer,
            client_name: safe_client_name.clone(),
            connected_at: Instant::now(),
        });
    }
    let client_num = shared.active_clients.fetch_add(1, Ordering::SeqCst) + 1;
    shared.ui_notify.notify_waiters();
    tracing::info!(
        "Client {peer} ({safe_client_name}) authenticated [active clients: {client_num}]"
    );

    // Dual priority outbound queues: high-priority control packets never stall behind video frames!
    let (ctrl_tx, mut ctrl_rx) = mpsc::channel::<NativeMessage>(32);
    let (frame_tx, mut frame_rx) = mpsc::channel::<NativeMessage>(2);
    let (shutdown_tx, shutdown_rx) = watch::channel(false);

    let active_monitor_idx = Arc::new(AtomicU32::new(initial_mon.info.index));
    let active_monitor_info = Arc::new(Mutex::new(initial_mon.info.clone()));
    let keyframe_flag = Arc::new(AtomicBool::new(true));

    // Task A: Outbound TLS writer (biased select prioritizes control messages over video frames)
    let writer_shutdown = shutdown_tx.clone();
    let writer_task = tokio::spawn(async move {
        loop {
            let msg = tokio::select! {
                biased;
                opt = ctrl_rx.recv() => match opt {
                    Some(m) => m,
                    None => break,
                },
                opt = frame_rx.recv() => match opt {
                    Some(m) => m,
                    None => break,
                },
            };
            if let Err(err) = write_native_message(&mut writer, &msg).await {
                tracing::debug!("Write error to {peer}: {err}");
                break;
            }
        }
        let _ = tokio::time::timeout(Duration::from_millis(250), writer.shutdown()).await;
        let _ = writer_shutdown.send(true);
    });

    // Task B: Blocking DXGI / GDI capture loop
    let cap_frame_tx = frame_tx.clone();
    let cap_ctrl_tx = ctrl_tx.clone();
    let cap_shutdown = shutdown_rx.clone();
    let cap_shared = shared.clone();
    let cap_mon_idx = active_monitor_idx.clone();
    let cap_mon_info = active_monitor_info.clone();
    let cap_keyframe = keyframe_flag.clone();
    let target_fps = shared.fps.clamp(5, 120);
    let capture_task = tokio::task::spawn_blocking(move || {
        run_capture_thread(
            cap_frame_tx,
            cap_ctrl_tx,
            cap_shutdown,
            cap_shared,
            cap_mon_idx,
            cap_mon_info,
            cap_keyframe,
            target_fps,
            quality,
        );
    });

    // Task C: Per-client subscriber to the single shared local Windows clipboard broadcast
    let clip_ctrl_tx = ctrl_tx.clone();
    let mut clip_shutdown = shutdown_rx.clone();
    let mut clip_rx = shared.clipboard_tx.subscribe();
    let clip_task = tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = clip_shutdown.changed() => {
                    if *clip_shutdown.borrow() {
                        break;
                    }
                }
                res = clip_rx.recv() => {
                    match res {
                        Ok(text) => {
                            let _ = clip_ctrl_tx.try_send(NativeMessage::ClipboardUpdate(text));
                        }
                        Err(broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(broadcast::error::RecvError::Closed) => break,
                    }
                }
            }
        }
    });

    // Task D: Dedicated cancel-safe inbound reader (never cancelled mid-packet!)
    let reader_shared = shared.clone();
    let reader_mon_idx = active_monitor_idx.clone();
    let reader_mon_info = active_monitor_info.clone();
    let reader_keyframe = keyframe_flag.clone();
    let reader_ctrl_tx = ctrl_tx.clone();
    let reader_shutdown_tx = shutdown_tx.clone();
    let reader_task = tokio::spawn(async move {
        let last_err: Option<String> = loop {
            let next_msg = match tokio::time::timeout(
                CLIENT_READ_IDLE_TIMEOUT,
                read_native_message_or_eof(&mut reader),
            )
            .await
            {
                Ok(res) => res,
                Err(_) => break Some("Client keepalive timed out (30s idle)".into()),
            };
            match next_msg {
                Ok(None) => break None,
                Ok(Some(NativeMessage::MouseEvent {
                    x,
                    y,
                    button_mask,
                    wheel_delta_y,
                    wheel_delta_x,
                })) => {
                    if reader_shared.allow_input.load(Ordering::Relaxed) {
                        let mon = reader_mon_info.lock().unwrap().clone();
                        reader_shared.input.send_mouse(
                            mon,
                            x,
                            y,
                            button_mask,
                            wheel_delta_y,
                            wheel_delta_x,
                        );
                    }
                }
                Ok(Some(NativeMessage::KeyEvent { keysym, pressed })) => {
                    if reader_shared.allow_input.load(Ordering::Relaxed) {
                        reader_shared.input.send_key(keysym, pressed);
                    }
                }
                Ok(Some(NativeMessage::ClipboardSet(text))) => {
                    if reader_shared.allow_clipboard.load(Ordering::Relaxed) {
                        let cb = reader_shared.clipboard.clone();
                        let _ = tokio::task::spawn_blocking(move || {
                            let mut tracker = InputDesktopTracker::new();
                            let _ = tracker.sync_to_input_desktop();
                            if !tracker.is_secure_desktop() {
                                cb.set_from_remote(&text);
                            }
                        })
                        .await;
                    }
                }
                Ok(Some(NativeMessage::SelectMonitor(monitor_index))) => {
                    reader_mon_idx.store(monitor_index, Ordering::SeqCst);
                    reader_keyframe.store(true, Ordering::SeqCst);
                }
                Ok(Some(NativeMessage::RequestKeyframe)) => {
                    reader_keyframe.store(true, Ordering::SeqCst);
                }
                Ok(Some(NativeMessage::FileUpload { filename, data })) => {
                    if !reader_shared.allow_files.load(Ordering::Relaxed) {
                        let _ = reader_ctrl_tx
                            .send(NativeMessage::FileTransferAck(FileTransferAckPayload {
                                filename,
                                ok: false,
                                saved_path: None,
                                error: Some("File transfers are disabled by the host.".into()),
                            }))
                            .await;
                        continue;
                    }
                    let dir = reader_shared.current_transfers_dir();
                    let ack = tokio::task::spawn_blocking(move || {
                        save_incoming_file(&dir, &filename, &data)
                    })
                    .await
                    .unwrap_or_else(|e| FileTransferAckPayload {
                        filename: "upload".into(),
                        ok: false,
                        saved_path: None,
                        error: Some(format!("File save task failed: {e}")),
                    });
                    let _ = reader_ctrl_tx.send(NativeMessage::FileTransferAck(ack)).await;
                }
                Ok(Some(NativeMessage::Ping(seq))) => {
                    let _ = reader_ctrl_tx.try_send(NativeMessage::Pong(seq));
                }
                Ok(Some(_)) => {}
                Err(err) => break Some(err),
            }
        };
        let _ = reader_shutdown_tx.send(true);
        last_err
    });

    let mut host_disconnect_rx = shared.disconnect_tx.subscribe();

    tokio::pin!(reader_task);
    tokio::pin!(writer_task);

    let read_err = tokio::select! {
        res = &mut reader_task => {
            let _ = shutdown_tx.send(true);
            writer_task.abort();
            res.ok().flatten()
        }
        _ = &mut writer_task => {
            let _ = shutdown_tx.send(true);
            reader_task.abort();
            None
        }
        _ = host_disconnect_rx.recv() => {
            let _ = shutdown_tx.send(true);
            reader_task.abort();
            drop(ctrl_tx);
            drop(frame_tx);
            let _ = tokio::time::timeout(Duration::from_millis(350), &mut writer_task).await;
            writer_task.abort();
            // Return directly through shared cleanup below
            let _ = capture_task.await;
            clip_task.abort();
            shared.input.release_all();
            shared.connected_clients.lock().unwrap().retain(|c| c.id != client_id);
            let remaining = shared.active_clients.fetch_sub(1, Ordering::SeqCst).saturating_sub(1);
            shared.ui_notify.notify_waiters();
            tracing::info!("Client {peer} disconnected by host [active clients: {remaining}]");
            return Ok(());
        }
    };

    // Clean teardown: stop capture/clipboard/writer and release any held keys or mouse buttons!
    let _ = shutdown_tx.send(true);
    drop(ctrl_tx);
    drop(frame_tx);
    shared.input.release_all();
    let _ = capture_task.await;
    clip_task.abort();
    shared.connected_clients.lock().unwrap().retain(|c| c.id != client_id);
    let remaining = shared.active_clients.fetch_sub(1, Ordering::SeqCst).saturating_sub(1);
    shared.ui_notify.notify_waiters();
    match read_err {
        None => tracing::info!("Client {peer} closed cleanly [active clients: {remaining}]"),
        Some(err) => {
            tracing::warn!("Client {peer} disconnected: {err} [active clients: {remaining}]")
        }
    }
    Ok(())
}

fn save_incoming_file(dir: &Path, raw_filename: &str, data: &[u8]) -> FileTransferAckPayload {
    let clean = match sanitize_native_filename(raw_filename) {
        Ok(c) => c,
        Err(err) => {
            return FileTransferAckPayload {
                filename: raw_filename.to_string(),
                ok: false,
                saved_path: None,
                error: Some(err),
            };
        }
    };
    if let Err(err) = fs::create_dir_all(dir) {
        return FileTransferAckPayload {
            filename: clean,
            ok: false,
            saved_path: None,
            error: Some(format!("Failed creating transfers dir: {err}")),
        };
    }
    let target = dir.join(&clean);
    if let Ok(meta) = fs::symlink_metadata(&target)
        && (meta.file_type().is_symlink() || meta.is_dir())
    {
        return FileTransferAckPayload {
            filename: clean,
            ok: false,
            saved_path: None,
            error: Some("Refusing to overwrite symlink or directory in transfers folder.".into()),
        };
    }
    if let (Ok(canon_dir), Some(parent)) = (fs::canonicalize(dir), target.parent())
        && let Ok(canon_parent) = fs::canonicalize(parent)
        && canon_parent != canon_dir
    {
        return FileTransferAckPayload {
            filename: clean,
            ok: false,
            saved_path: None,
            error: Some("Resolved transfer target outside configured transfers directory.".into()),
        };
    }
    match atomic_write_file(&target, data) {
        Ok(()) => {
            tracing::info!("Saved incoming file ({} bytes) -> {}", data.len(), target.display());
            FileTransferAckPayload {
                filename: clean,
                ok: true,
                saved_path: Some(target.to_string_lossy().to_string()),
                error: None,
            }
        }
        Err(err) => FileTransferAckPayload {
            filename: clean,
            ok: false,
            saved_path: None,
            error: Some(format!("Write failed: {err}")),
        },
    }
}

fn pick_monitor(monitors: &[EnumeratedMonitor], requested: u32) -> EnumeratedMonitor {
    monitors
        .iter()
        .find(|m| m.info.index == requested)
        .or_else(|| monitors.first())
        .cloned()
        .unwrap_or(EnumeratedMonitor {
            info: MonitorInfo {
                index: 0,
                name: "Display 1 (Primary)".into(),
                width: 1280,
                height: 720,
                x: 0,
                y: 0,
                primary: true,
            },
            adapter_index: 0,
            output_index: 0,
        })
}

#[allow(clippy::too_many_arguments)]
fn run_capture_thread(
    frame_tx: mpsc::Sender<NativeMessage>,
    ctrl_tx: mpsc::Sender<NativeMessage>,
    shutdown_rx: watch::Receiver<bool>,
    shared: Arc<SharedHostState>,
    active_monitor_idx: Arc<AtomicU32>,
    active_monitor_info: Arc<Mutex<MonitorInfo>>,
    keyframe_flag: Arc<AtomicBool>,
    fps: u32,
    quality: u8,
) {
    let target_fps = fps.clamp(5, 120);
    let frame_interval = Duration::from_micros(1_000_000 / target_fps as u64);
    let frame_timeout_ms = (1000 / target_fps).clamp(8, 50);

    // Attach this dedicated capture thread to the active Windows input desktop (`Default` or
    // `Winlogon` for UAC / Lock Screen) before initializing DXGI / GDI.
    let mut desktop_tracker = InputDesktopTracker::new();
    if desktop_tracker.sync_to_input_desktop().is_ok() {
        shared.set_active_desktop_name(desktop_tracker.current_desktop_name());
    }
    let mut last_desktop_check = Instant::now();

    let mut monitors = enumerate_monitors();
    let mut current_idx = active_monitor_idx.load(Ordering::SeqCst);
    let mut current_mon = pick_monitor(&monitors, current_idx);
    current_idx = current_mon.info.index;
    *active_monitor_info.lock().unwrap() = current_mon.info.clone();

    let mut capturer = DesktopCapturer::open(&current_mon);
    let mut last_dxgi_retry = Instant::now();
    let mut dxgi_disabled_for_format = false;
    let mut frame_seq: u64 = 0;
    let mut paused_notice_sent = false;
    let mut user_paused_notice_sent = false;
    let mut consecutive_secure_reinits: u32 = 0;
    let mut next_frame_deadline = Instant::now();

    while !*shutdown_rx.borrow() {
        // Proactively detect Windows desktop transitions (Default <-> Winlogon UAC / Lock Screen)
        // when running as SYSTEM so we reattach DXGI/GDI within milliseconds without pausing!
        if last_desktop_check.elapsed() >= Duration::from_millis(250) {
            last_desktop_check = Instant::now();
            if let Ok(true) = desktop_tracker.sync_to_input_desktop() {
                let dname = desktop_tracker.current_desktop_name().to_string();
                shared.set_active_desktop_name(&dname);
                tracing::info!("Capture thread switched to Windows input desktop '{dname}'");
                // Drop previous DXGI duplication BEFORE opening on the new desktop.
                drop(capturer);
                monitors = enumerate_monitors();
                current_mon = pick_monitor(&monitors, current_idx);
                current_idx = current_mon.info.index;
                *active_monitor_info.lock().unwrap() = current_mon.info.clone();
                capturer = DesktopCapturer::open_quiet(&current_mon);
                keyframe_flag.store(true, Ordering::SeqCst);
                paused_notice_sent = false;
            }
        }
        // Host-side Pause Screen permission toggle (instant privacy shield without disconnecting)
        if shared.pause_screen.load(Ordering::Relaxed) {
            if !user_paused_notice_sent {
                user_paused_notice_sent = true;
                frame_seq = frame_seq.wrapping_add(1);
                if let Some(placeholder) = render_paused_desktop_frame(
                    frame_seq,
                    current_mon.info.index,
                    current_mon.info.width,
                    current_mon.info.height,
                ) && frame_tx
                    .blocking_send(NativeMessage::FrameUpdate(placeholder))
                    .is_err()
                {
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(80));
            continue;
        } else if user_paused_notice_sent {
            user_paused_notice_sent = false;
            keyframe_flag.store(true, Ordering::SeqCst);
        }

        // Real FPS pacer so 144Hz/240Hz displays never spin past target FPS
        let now = Instant::now();
        if now < next_frame_deadline && !keyframe_flag.load(Ordering::Relaxed) {
            let wait = (next_frame_deadline - now).min(Duration::from_millis(25));
            std::thread::sleep(wait);
            continue;
        }
        next_frame_deadline = Instant::now() + frame_interval;

        // Check if client requested a different monitor
        let wanted_idx = active_monitor_idx.load(Ordering::SeqCst);
        if wanted_idx != current_idx {
            monitors = enumerate_monitors();
            current_mon = pick_monitor(&monitors, wanted_idx);
            current_idx = current_mon.info.index;
            active_monitor_idx.store(current_idx, Ordering::SeqCst);
            *active_monitor_info.lock().unwrap() = current_mon.info.clone();
            dxgi_disabled_for_format = false;
            capturer = DesktopCapturer::open(&current_mon);
            keyframe_flag.store(true, Ordering::SeqCst);
            paused_notice_sent = false;

            let msg = NativeMessage::MonitorsChanged(MonitorsChangedPayload {
                monitors: monitors.iter().map(|m| m.info.clone()).collect(),
                active_monitor: current_idx,
                width: current_mon.info.width,
                height: current_mon.info.height,
            });
            if ctrl_tx.blocking_send(msg).is_err() {
                break;
            }
        }

        // Periodically try upgrading GDI fallback back to DXGI once back on Default desktop
        if !dxgi_disabled_for_format
            && !desktop_tracker.is_secure_desktop()
            && capturer.backend_name() == "GDI"
            && last_dxgi_retry.elapsed() >= Duration::from_secs(5)
        {
            last_dxgi_retry = Instant::now();
            monitors = enumerate_monitors();
            current_mon = pick_monitor(&monitors, current_idx);
            let upgraded = DesktopCapturer::open_quiet(&current_mon);
            if upgraded.backend_name() == "DXGI" {
                tracing::info!(
                    "Upgraded capture back to DXGI Desktop Duplication ({}×{})",
                    current_mon.info.width,
                    current_mon.info.height
                );
                capturer = upgraded;
                keyframe_flag.store(true, Ordering::SeqCst);
            }
        }

        let force_kf = keyframe_flag.swap(false, Ordering::SeqCst);
        let next_seq = frame_seq.wrapping_add(1);

        match capturer.capture_frame(next_seq, frame_timeout_ms, quality, force_kf) {
            Ok(Some((payload, _is_keyframe))) => {
                consecutive_secure_reinits = 0;
                if paused_notice_sent {
                    tracing::info!(
                        "Desktop capture resumed ({} {}×{})",
                        capturer.backend_name(),
                        current_mon.info.width,
                        current_mon.info.height
                    );
                    paused_notice_sent = false;
                }
                frame_seq = next_seq;
                // Natural DXGI backpressure via tight capacity-2 `frame_tx`: if the network is
                // momentarily busy, DXGI accumulates dirty rects on the GPU while `blocking_send`
                // waits — zero dropped deltas and zero congestion keyframe storms!
                if frame_tx.blocking_send(NativeMessage::FrameUpdate(payload)).is_err() {
                    break;
                }
            }
            Ok(None) => {}
            Err(CaptureError::FallbackToGdi(reason)) => {
                tracing::warn!("{reason}");
                dxgi_disabled_for_format = true;
                capturer = DesktopCapturer::open_gdi(&current_mon);
                keyframe_flag.store(true, Ordering::SeqCst);
            }
            Err(CaptureError::ReinitRequired(reason)) => {
                // First attempt immediate desktop reattachment: when running as SYSTEM, Windows
                // triggers DXGI_ERROR_ACCESS_LOST at the exact instant UAC or Lock Screen opens.
                // Switching this thread onto Winlogon and re-opening capture streams UAC seamlessly!
                if let Ok(switched) = desktop_tracker.sync_to_input_desktop() {
                    let dname = desktop_tracker.current_desktop_name().to_string();
                    shared.set_active_desktop_name(&dname);
                    if switched {
                        consecutive_secure_reinits = 0;
                    }
                    if (switched || desktop_tracker.is_secure_desktop())
                        && consecutive_secure_reinits < 2
                    {
                        consecutive_secure_reinits += 1;
                        tracing::info!(
                            "Reattaching desktop capture on '{dname}' after {reason} (attempt {consecutive_secure_reinits})"
                        );
                        drop(capturer);
                        std::thread::sleep(Duration::from_millis(60));
                        monitors = enumerate_monitors();
                        let next_mon = pick_monitor(&monitors, current_idx);
                        current_mon = next_mon;
                        current_idx = current_mon.info.index;
                        *active_monitor_info.lock().unwrap() = current_mon.info.clone();
                        capturer = if consecutive_secure_reinits == 1 {
                            DesktopCapturer::open_quiet(&current_mon)
                        } else {
                            DesktopCapturer::open_gdi(&current_mon)
                        };
                        keyframe_flag.store(true, Ordering::SeqCst);
                        paused_notice_sent = false;
                        continue;
                    }
                }

                if !paused_notice_sent {
                    tracing::warn!(
                        "Desktop capture paused ({reason}) — lock screen, UAC prompt, or inactive desktop. Waiting to resume..."
                    );
                    frame_seq = frame_seq.wrapping_add(1);
                    if let Some(placeholder) = render_paused_desktop_frame(
                        frame_seq,
                        current_mon.info.index,
                        current_mon.info.width,
                        current_mon.info.height,
                    ) && frame_tx
                        .blocking_send(NativeMessage::FrameUpdate(placeholder))
                        .is_err()
                    {
                        break;
                    }
                    paused_notice_sent = true;
                }
                // Sleep cleanly in short chunks so disconnect/shutdown exits promptly
                let wait_ms = if paused_notice_sent { 600 } else { 250 };
                for _ in 0..(wait_ms / 50) {
                    if *shutdown_rx.borrow() {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                drop(capturer);
                let _ = desktop_tracker.sync_to_input_desktop();
                shared.set_active_desktop_name(desktop_tracker.current_desktop_name());
                monitors = enumerate_monitors();
                let next_mon = pick_monitor(&monitors, current_idx);
                let dims_changed = next_mon.info.width != current_mon.info.width
                    || next_mon.info.height != current_mon.info.height;
                current_mon = next_mon;
                current_idx = current_mon.info.index;
                *active_monitor_info.lock().unwrap() = current_mon.info.clone();
                capturer = DesktopCapturer::open_quiet(&current_mon);
                keyframe_flag.store(true, Ordering::SeqCst);
                if dims_changed {
                    let _ = ctrl_tx.blocking_send(NativeMessage::MonitorsChanged(
                        MonitorsChangedPayload {
                            monitors: monitors.iter().map(|m| m.info.clone()).collect(),
                            active_monitor: current_idx,
                            width: current_mon.info.width,
                            height: current_mon.info.height,
                        },
                    ));
                }
            }
        }
    }
}

/// Renders a clean dark VersyxDesk placeholder frame when Windows temporarily denies desktop
/// capture (e.g. UAC admin prompt, lock screen, or inactive desktop) so the viewer stays informed
/// and automatically resumes the live stream once the desktop is accessible again.
fn render_paused_desktop_frame(
    seq: u64,
    monitor_index: u32,
    width: u32,
    height: u32,
) -> Option<NativeFrameUpdate> {
    let w = width.clamp(320, 3840);
    let h = height.clamp(240, 2160);
    let mut canvas = RgbaCanvas::new_filled(w, h, [10, 10, 12, 255]);
    let card_w = (w / 2).clamp(320, 680) as i32;
    let card_h = (h / 4).clamp(130, 190) as i32;
    let cx0 = (w as i32 - card_w) / 2;
    let cy0 = (h as i32 - card_h) / 2;

    // Card background, border, and top amber status bar
    canvas.fill_rect(cx0, cy0, card_w, card_h, [20, 20, 24, 255]);
    canvas.fill_rect(cx0, cy0, card_w, 1, [46, 46, 54, 255]);
    canvas.fill_rect(cx0, cy0 + card_h - 1, card_w, 1, [46, 46, 54, 255]);
    canvas.fill_rect(cx0, cy0, 1, card_h, [46, 46, 54, 255]);
    canvas.fill_rect(cx0 + card_w - 1, cy0, 1, card_h, [46, 46, 54, 255]);
    canvas.fill_rect(cx0 + 1, cy0 + 1, card_w - 2, 3, [245, 158, 11, 255]);

    let mid_x = (w / 2) as i32;
    let title_y = cy0 + card_h / 2 - 36;
    canvas.draw_text(
        "REMOTE DISPLAY PAUSED",
        mid_x,
        title_y,
        2,
        [245, 245, 247, 255],
        TextAlign::Center,
    );
    canvas.draw_text(
        "Lock screen, UAC prompt, or inactive desktop",
        mid_x,
        title_y + 32,
        2,
        [168, 168, 178, 255],
        TextAlign::Center,
    );
    canvas.draw_text(
        "VersyxDesk Native Host will resume automatically",
        mid_x,
        title_y + 62,
        2,
        [118, 118, 130, 255],
        TextAlign::Center,
    );

    let tile = encode_dirty_tile_from_rgba(&canvas.data, w, h, 0, 0, w, h, 82)?;
    Some(NativeFrameUpdate {
        seq,
        width: w,
        height: h,
        monitor_index,
        moves: Vec::new(),
        tiles: vec![tile],
    })
}

#[cfg(test)]
mod tests {
    use super::{build_safe_relaunch_args, parse_cli_args_from};
    use std::ffi::OsString;
    use std::path::PathBuf;

    #[test]
    fn parse_cli_args_update_flags_and_safe_relaunch_args() {
        let sha = "a".repeat(64);
        let parsed = parse_cli_args_from([
            "--update-service",
            "--target-version",
            "0.1.5",
            "--staged",
            r"C:\Temp\VersyxDesk-Host.exe",
            "--expected-sha256",
            &sha,
        ]);
        assert!(parsed.update_service);
        assert!(!parsed.show_version);
        assert_eq!(parsed.target_version.as_deref(), Some("0.1.5"));
        assert_eq!(
            parsed.staged_path,
            Some(PathBuf::from(r"C:\Temp\VersyxDesk-Host.exe"))
        );
        assert_eq!(parsed.expected_sha256.as_deref(), Some(sha.as_str()));

        let ver_cli = parse_cli_args_from(["-V"]);
        assert!(ver_cli.show_version);
        let check_cli = parse_cli_args_from(["--check-update"]);
        assert!(check_cli.check_update);

        // Safe relaunch args preserve runtime options and strictly drop secrets & one-shot flags.
        let standalone = parse_cli_args_from([
            "--bind",
            "127.0.0.1",
            "--port",
            "14685",
            "--fps",
            "30",
            "--monitor",
            "1",
            "--data-dir",
            r"C:\Temp\host-data",
            "--transfers-dir",
            r"C:\Temp\transfers",
            "--minimized",
            "--token",
            "VXD-SECRET-TOKEN-DO-NOT-FORWARD",
            "--reset-token",
            "--post-update-wait-pid",
            "4242",
        ]);
        let relaunch = build_safe_relaunch_args(&standalone);
        assert_eq!(
            relaunch,
            vec![
                OsString::from("--bind"),
                OsString::from("127.0.0.1"),
                OsString::from("--port"),
                OsString::from("14685"),
                OsString::from("--fps"),
                OsString::from("30"),
                OsString::from("--monitor"),
                OsString::from("1"),
                OsString::from("--data-dir"),
                OsString::from(r"C:\Temp\host-data"),
                OsString::from("--transfers-dir"),
                OsString::from(r"C:\Temp\transfers"),
                OsString::from("--minimized"),
            ]
        );
        assert!(
            !relaunch
                .iter()
                .any(|a| a.to_string_lossy().contains("SECRET")
                    || a == "--token"
                    || a == "--password"
                    || a == "--reset-token"
                    || a == "--post-update-wait-pid")
        );
    }
}
