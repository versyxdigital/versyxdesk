mod capture;
mod clipboard;
mod input;

use crate::capture::{CaptureError, DesktopCapturer, EnumeratedMonitor, enumerate_monitors};
use crate::clipboard::HostClipboardSync;
use crate::input::{InputInjector, enable_per_monitor_dpi_awareness};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc as std_mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Semaphore, broadcast, mpsc, watch};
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

const MAX_PREAUTH_CONCURRENT: usize = 16;
const MAX_AUTHENTICATED_CLIENTS: usize = 4;
const AUTH_MAX_FAILURES: u32 = 5;
const AUTH_FAILURE_WINDOW: Duration = Duration::from_secs(300);
const AUTH_LOCKOUT_DURATION: Duration = Duration::from_secs(60);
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

struct CliArgs {
    bind: Option<String>,
    port: Option<u16>,
    token: Option<String>,
    fps: Option<u32>,
    monitor: u32,
    data_dir: Option<PathBuf>,
    transfers_dir: Option<PathBuf>,
    reset_token: bool,
    show_help: bool,
}

fn parse_cli_args() -> CliArgs {
    let mut out = CliArgs {
        bind: None,
        port: None,
        token: None,
        fps: None,
        monitor: 0,
        data_dir: None,
        transfers_dir: None,
        reset_token: false,
        show_help: false,
    };
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => out.show_help = true,
            "--reset-token" => out.reset_token = true,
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

struct SharedHostState {
    host_name: String,
    access_token: String,
    cert_sha256: [u8; 32],
    fps: u32,
    default_monitor: u32,
    transfers_dir: PathBuf,
    input: Mutex<InputInjector>,
    clipboard: HostClipboardSync,
    clipboard_tx: broadcast::Sender<String>,
    active_clients: AtomicU64,
    preauth_sem: Arc<Semaphore>,
    client_sem: Arc<Semaphore>,
    auth_limiter: Mutex<AuthRateLimiter>,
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
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .with_target(false)
        .with_ansi(false)
        .with_writer(make_writer)
        .init();
    log_path
}

#[tokio::main(flavor = "multi_thread", worker_threads = 4)]
async fn main() -> anyhow::Result<()> {
    enable_per_monitor_dpi_awareness();

    let cli = parse_cli_args();
    if cli.show_help {
        print_help();
        return Ok(());
    }

    let data_dir = resolve_host_data_dir(cli.data_dir.as_deref());
    let _ = fs::create_dir_all(&data_dir);
    let _ = restrict_path_to_owner(&data_dir);
    let log_path = init_non_blocking_logging(&data_dir);
    let cfg = load_or_create_host_config(&data_dir, &cli)?;
    let transfers_dir = default_transfers_dir(&data_dir, &cfg);
    let host_name = detect_machine_name();

    let (cert_der, key_der, cert_fp) = load_or_generate_host_cert(&data_dir)
        .map_err(|e| anyhow::anyhow!("TLS certificate setup failed: {e}"))?;
    let cert_sha256 = cert_sha256_bytes(&cert_der);
    let tls_cfg = build_server_tls_config(cert_der, key_der)
        .map_err(|e| anyhow::anyhow!("TLS server config failed: {e}"))?;
    let acceptor = TlsAcceptor::from(tls_cfg);

    let monitors = enumerate_monitors();
    let bind_addr = format!("{}:{}", cfg.bind, cfg.port);
    let listener = TcpListener::bind(&bind_addr).await?;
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

    let (clipboard_tx, _) = broadcast::channel::<String>(16);
    let shared = Arc::new(SharedHostState {
        host_name,
        access_token: cfg.token,
        cert_sha256,
        fps: cfg.fps,
        default_monitor: cli.monitor,
        transfers_dir,
        input: Mutex::new(InputInjector::new()),
        clipboard: HostClipboardSync::new(),
        clipboard_tx,
        active_clients: AtomicU64::new(0),
        preauth_sem: Arc::new(Semaphore::new(MAX_PREAUTH_CONCURRENT)),
        client_sem: Arc::new(Semaphore::new(MAX_AUTHENTICATED_CLIENTS)),
        auth_limiter: Mutex::new(AuthRateLimiter::default()),
    });

    // Single shared blocking clipboard watcher so multiple clients all receive local clipboard
    // updates without racing `poll_local_change()` and without calling Win32 OpenClipboard on Tokio.
    let host_shutdown = Arc::new(AtomicBool::new(false));
    {
        let clip_shared = shared.clone();
        let clip_stop = host_shutdown.clone();
        std::thread::spawn(move || {
            while !clip_stop.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(200));
                if clip_shared.active_clients.load(Ordering::Relaxed) == 0 {
                    continue;
                }
                if let Some(text) = clip_shared.clipboard.poll_local_change() {
                    let _ = clip_shared.clipboard_tx.send(text);
                }
            }
        });
    }

    let ctrl_c = tokio::signal::ctrl_c();
    tokio::pin!(ctrl_c);

    loop {
        tokio::select! {
            _ = &mut ctrl_c => {
                tracing::info!("Shutting down VersyxDesk Native Host...");
                host_shutdown.store(true, Ordering::SeqCst);
                if let Ok(mut inp) = shared.input.lock() {
                    inp.release_all();
                }
                break;
            }
            accepted = listener.accept() => {
                match accepted {
                    Ok((stream, peer)) => {
                        let Ok(preauth_permit) = shared.preauth_sem.clone().try_acquire_owned() else {
                            tracing::warn!("Dropping {peer}: pre-auth connection limit reached");
                            drop(stream);
                            continue;
                        };
                        let acceptor_c = acceptor.clone();
                        let shared_c = shared.clone();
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
                monitors: Vec::new(),
                active_monitor: 0,
                width: 0,
                height: 0,
            }),
        )
        .await;
        return Err("Missing or invalid client nonce".into());
    }

    if !verify_client_auth_hmac(
        &shared.access_token,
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
        &shared.access_token,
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
            monitors: initial_monitors.iter().map(|m| m.info.clone()).collect(),
            active_monitor: initial_mon.info.index,
            width: initial_mon.info.width,
            height: initial_mon.info.height,
        }),
    )
    .await?;

    let quality = client_auth.preferred_quality.clamp(40, 95);
    let client_num = shared.active_clients.fetch_add(1, Ordering::SeqCst) + 1;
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
    let cap_mon_idx = active_monitor_idx.clone();
    let cap_mon_info = active_monitor_info.clone();
    let cap_keyframe = keyframe_flag.clone();
    let target_fps = shared.fps.clamp(5, 120);
    let capture_task = tokio::task::spawn_blocking(move || {
        run_capture_thread(
            cap_frame_tx,
            cap_ctrl_tx,
            cap_shutdown,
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
            match read_native_message_or_eof(&mut reader).await {
                Ok(None) => break None,
                Ok(Some(NativeMessage::MouseEvent {
                    x,
                    y,
                    button_mask,
                    wheel_delta_y,
                    wheel_delta_x,
                })) => {
                    let mon = reader_mon_info.lock().unwrap().clone();
                    reader_shared.input.lock().unwrap().inject_mouse(
                        &mon,
                        x,
                        y,
                        button_mask,
                        wheel_delta_y,
                        wheel_delta_x,
                    );
                }
                Ok(Some(NativeMessage::KeyEvent { keysym, pressed })) => {
                    reader_shared.input.lock().unwrap().inject_key(keysym, pressed);
                }
                Ok(Some(NativeMessage::ClipboardSet(text))) => {
                    let cb = reader_shared.clipboard.clone();
                    let _ = tokio::task::spawn_blocking(move || cb.set_from_remote(&text)).await;
                }
                Ok(Some(NativeMessage::SelectMonitor(monitor_index))) => {
                    reader_mon_idx.store(monitor_index, Ordering::SeqCst);
                    reader_keyframe.store(true, Ordering::SeqCst);
                }
                Ok(Some(NativeMessage::RequestKeyframe)) => {
                    reader_keyframe.store(true, Ordering::SeqCst);
                }
                Ok(Some(NativeMessage::FileUpload { filename, data })) => {
                    let dir = reader_shared.transfers_dir.clone();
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
    };

    // Clean teardown: stop capture/clipboard/writer and release any held keys or mouse buttons!
    let _ = shutdown_tx.send(true);
    drop(ctrl_tx);
    drop(frame_tx);
    shared.input.lock().unwrap().release_all();
    let _ = capture_task.await;
    clip_task.abort();
    let remaining = shared.active_clients.fetch_sub(1, Ordering::SeqCst).saturating_sub(1);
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
    active_monitor_idx: Arc<AtomicU32>,
    active_monitor_info: Arc<Mutex<MonitorInfo>>,
    keyframe_flag: Arc<AtomicBool>,
    fps: u32,
    quality: u8,
) {
    let target_fps = fps.clamp(5, 120);
    let frame_interval = Duration::from_micros(1_000_000 / target_fps as u64);
    let frame_timeout_ms = (1000 / target_fps).clamp(8, 50);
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
    let mut next_frame_deadline = Instant::now();

    while !*shutdown_rx.borrow() {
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

        // Periodically try upgrading GDI fallback back to DXGI (e.g. after UAC/lock screen clears)
        if !dxgi_disabled_for_format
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
                let wait_ms = if paused_notice_sent { 1000 } else { 250 };
                for _ in 0..(wait_ms / 50) {
                    if *shutdown_rx.borrow() {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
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
