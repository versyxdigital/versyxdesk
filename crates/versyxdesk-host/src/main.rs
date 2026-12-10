mod capture;
mod clipboard;
mod input;

use crate::capture::{CaptureError, DesktopCapturer, EnumeratedMonitor, enumerate_monitors};
use crate::clipboard::HostClipboardSync;
use crate::input::{InputInjector, enable_per_monitor_dpi_awareness};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::net::{SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc as std_mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, watch};
use tokio_rustls::TlsAcceptor;
use versyxdesk_core::desktop::canvas::{RgbaCanvas, TextAlign};
use versyxdesk_core::desktop::native_proto::{
    AuthResultPayload, FileTransferAckPayload, MonitorsChangedPayload, NATIVE_DEFAULT_PORT,
    NATIVE_PROTOCOL_VERSION, NativeFrameUpdate, NativeMessage, ServerHelloPayload,
    build_server_tls_config, encode_dirty_tile_from_rgba, load_or_generate_host_cert,
    read_native_message, sanitize_native_filename, verify_auth_hmac, write_native_message,
};
use versyxdesk_core::types::MonitorInfo;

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
  --transfers-dir <PATH>  Directory where incoming uploaded files are saved
  -h, --help              Show this help message
"#
    );
}

fn resolve_host_data_dir() -> PathBuf {
    if let Ok(explicit) = std::env::var("VERSYXDESK_DATA_DIR") {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    if let Ok(exe_path) = std::env::current_exe() {
        for ancestor in exe_path.ancestors().skip(1).take(5) {
            if ancestor.join("Cargo.toml").is_file() && ancestor.join("crates").is_dir() {
                return ancestor.join(".versyxdesk");
            }
        }
        if let Some(exe_dir) = exe_path.parent() {
            let portable = exe_dir.join(".versyxdesk");
            if portable.is_dir() {
                return portable;
            }
        }
    }
    #[cfg(target_os = "windows")]
    if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
        let trimmed = local_app_data.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed).join("VersyxDesk");
        }
    }
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".versyxdesk")
}

fn generate_readable_token() -> String {
    // Unambiguous Crockford-like alphabet (no 0/O/1/I/L)
    const ALPHABET: &[u8] = b"23456789ABCDEFGHJKMNPQRSTUVWXYZ";
    let mut bytes = [0u8; 12];
    rand::rng().fill_bytes(&mut bytes);
    let chars: Vec<char> = bytes
        .iter()
        .map(|&b| ALPHABET[(b as usize) % ALPHABET.len()] as char)
        .collect();
    format!(
        "VXD-{}-{}-{}",
        chars[0..4].iter().collect::<String>(),
        chars[4..8].iter().collect::<String>(),
        chars[8..12].iter().collect::<String>(),
    )
}

fn load_or_create_host_config(data_dir: &Path, cli: &CliArgs) -> anyhow::Result<HostAgentConfig> {
    fs::create_dir_all(data_dir)?;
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
    if let Some(ref token) = cli.token {
        cfg.token = token.clone();
        dirty = true;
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
        let _ = fs::write(&cfg_path, json);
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

struct SharedHostState {
    host_name: String,
    access_token: String,
    fps: u32,
    default_monitor: u32,
    transfers_dir: PathBuf,
    input: Mutex<InputInjector>,
    clipboard: HostClipboardSync,
    active_clients: AtomicU64,
}

/// Non-blocking log writer that writes to `<data_dir>/host.log` AND sends to a dedicated
/// background stdout thread via `try_send`. This guarantees Windows Console Quick-Edit text
/// selection (e.g. highlighting the Access Token to copy it) can NEVER freeze Tokio or DXGI!
#[derive(Clone)]
struct NonBlockingHostLogMakeWriter {
    file: Arc<Mutex<Option<fs::File>>>,
    stdout_tx: std_mpsc::SyncSender<Vec<u8>>,
}

struct NonBlockingHostLogWriter {
    file: Arc<Mutex<Option<fs::File>>>,
    stdout_tx: std_mpsc::SyncSender<Vec<u8>>,
}

impl Write for NonBlockingHostLogWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if let Ok(mut guard) = self.file.lock()
            && let Some(ref mut f) = *guard
        {
            let _ = f.write_all(buf);
        }
        let _ = self.stdout_tx.try_send(buf.to_vec());
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        if let Ok(mut guard) = self.file.lock()
            && let Some(ref mut f) = *guard
        {
            let _ = f.flush();
        }
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for NonBlockingHostLogMakeWriter {
    type Writer = NonBlockingHostLogWriter;

    fn make_writer(&'a self) -> Self::Writer {
        NonBlockingHostLogWriter {
            file: self.file.clone(),
            stdout_tx: self.stdout_tx.clone(),
        }
    }
}

fn init_non_blocking_logging(data_dir: &Path) -> PathBuf {
    let _ = fs::create_dir_all(data_dir);
    let log_path = data_dir.join("host.log");
    let file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
        .ok();
    let (tx, rx) = std_mpsc::sync_channel::<Vec<u8>>(512);
    std::thread::spawn(move || {
        let stdout = std::io::stdout();
        while let Ok(chunk) = rx.recv() {
            let mut lock = stdout.lock();
            let _ = lock.write_all(&chunk);
            let _ = lock.flush();
        }
    });
    let make_writer = NonBlockingHostLogMakeWriter {
        file: Arc::new(Mutex::new(file)),
        stdout_tx: tx,
    };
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

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    enable_per_monitor_dpi_awareness();

    let cli = parse_cli_args();
    if cli.show_help {
        print_help();
        return Ok(());
    }

    let data_dir = resolve_host_data_dir();
    let log_path = init_non_blocking_logging(&data_dir);
    let cfg = load_or_create_host_config(&data_dir, &cli)?;
    let transfers_dir = default_transfers_dir(&data_dir, &cfg);
    let host_name = detect_machine_name();

    let (cert_der, key_der, cert_fp) = load_or_generate_host_cert(&data_dir)
        .map_err(|e| anyhow::anyhow!("TLS certificate setup failed: {e}"))?;
    let tls_cfg = build_server_tls_config(cert_der, key_der)
        .map_err(|e| anyhow::anyhow!("TLS server config failed: {e}"))?;
    let acceptor = TlsAcceptor::from(tls_cfg);

    let monitors = enumerate_monitors();
    let bind_addr = format!("{}:{}", cfg.bind, cfg.port);
    let listener = TcpListener::bind(&bind_addr).await?;
    let local_addr = listener.local_addr()?;

    let lan_ip = detect_primary_lan_ip().unwrap_or_else(|| "127.0.0.1".into());
    println!();
    println!("  ┌─────────────────────────────────────────────────────────────────────┐");
    println!("  │  VersyxDesk Native Host  ·  Pure-Rust DXGI Desktop Streaming Agent  │");
    println!("  └─────────────────────────────────────────────────────────────────────┘");
    println!("  Host Name      : {host_name}");
    println!("  Listening On   : {local_addr}  (LAN IP: {lan_ip}:{})", local_addr.port());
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
    println!("  Enter Host/IP ({lan_ip}), Port ({}), and the Access Token above.", local_addr.port());
    println!("  Press Ctrl+C to stop.");
    println!();

    let shared = Arc::new(SharedHostState {
        host_name,
        access_token: cfg.token,
        fps: cfg.fps,
        default_monitor: cli.monitor,
        transfers_dir,
        input: Mutex::new(InputInjector::new()),
        clipboard: HostClipboardSync::new(),
        active_clients: AtomicU64::new(0),
    });

    let ctrl_c = tokio::signal::ctrl_c();
    tokio::pin!(ctrl_c);

    loop {
        tokio::select! {
            _ = &mut ctrl_c => {
                tracing::info!("Shutting down VersyxDesk Native Host...");
                break;
            }
            accepted = listener.accept() => {
                match accepted {
                    Ok((stream, peer)) => {
                        let acceptor_c = acceptor.clone();
                        let shared_c = shared.clone();
                        tokio::spawn(async move {
                            if let Err(err) = handle_client(stream, peer, acceptor_c, shared_c).await {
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
) -> Result<(), String> {
    let _ = stream.set_nodelay(true);
    let tls_stream = tokio::time::timeout(Duration::from_secs(10), acceptor.accept(stream))
        .await
        .map_err(|_| "TLS handshake timed out".to_string())?
        .map_err(|e| format!("TLS handshake failed: {e}"))?;

    let (mut reader, mut writer) = tokio::io::split(tls_stream);

    // Enumerate monitors and choose initial monitor
    let initial_monitors = enumerate_monitors();
    let initial_idx = (shared.default_monitor as usize).min(initial_monitors.len().saturating_sub(1));
    let initial_mon = initial_monitors[initial_idx].clone();

    // Generate 32-byte per-connection random challenge nonce
    let mut nonce = [0u8; 32];
    rand::rng().fill_bytes(&mut nonce);

    // 1. Send ServerHello
    write_native_message(
        &mut writer,
        &NativeMessage::ServerHello(ServerHelloPayload {
            version: NATIVE_PROTOCOL_VERSION,
            host_name: shared.host_name.clone(),
            nonce,
            monitors: initial_monitors.iter().map(|m| m.info.clone()).collect(),
            active_monitor: initial_mon.info.index,
            width: initial_mon.info.width,
            height: initial_mon.info.height,
        }),
    )
    .await?;

    // 2. Read ClientAuth & verify constant-time HMAC-SHA256
    let auth_msg = tokio::time::timeout(Duration::from_secs(10), read_native_message(&mut reader))
        .await
        .map_err(|_| "Timed out waiting for ClientAuth".to_string())??;

    let client_auth = match auth_msg {
        NativeMessage::ClientAuth(c) => c,
        other => return Err(format!("Expected ClientAuth, got {other:?}")),
    };

    if !verify_auth_hmac(&shared.access_token, &nonce, &client_auth.hmac_sha256) {
        tracing::warn!("Rejected client {peer} ({}): invalid access token", client_auth.client_name);
        tokio::time::sleep(Duration::from_millis(350)).await;
        let _ = write_native_message(
            &mut writer,
            &NativeMessage::AuthResult(AuthResultPayload {
                ok: false,
                message: "Invalid VersyxDesk host access token/password.".into(),
            }),
        )
        .await;
        return Err("Authentication failed".into());
    }

    write_native_message(
        &mut writer,
        &NativeMessage::AuthResult(AuthResultPayload {
            ok: true,
            message: "Authenticated".into(),
        }),
    )
    .await?;

    let quality = client_auth.preferred_quality.clamp(40, 95);
    let client_num = shared.active_clients.fetch_add(1, Ordering::SeqCst) + 1;
    tracing::info!(
        "Client {peer} ({}) authenticated [active clients: {client_num}]",
        client_auth.client_name
    );

    let (tx, mut rx) = mpsc::channel::<NativeMessage>(16);
    let (shutdown_tx, shutdown_rx) = watch::channel(false);

    let active_monitor_idx = Arc::new(AtomicU32::new(initial_mon.info.index));
    let active_monitor_info = Arc::new(Mutex::new(initial_mon.info.clone()));
    let keyframe_flag = Arc::new(AtomicBool::new(true));

    // Task A: Outbound TLS writer
    let writer_shutdown = shutdown_tx.clone();
    let writer_task = tokio::spawn(async move {
        while let Some(msg) = rx.recv().await {
            if let Err(err) = write_native_message(&mut writer, &msg).await {
                tracing::debug!("Write error to {peer}: {err}");
                break;
            }
        }
        let _ = writer_shutdown.send(true);
    });

    // Task B: Blocking DXGI / GDI capture loop
    let cap_tx = tx.clone();
    let cap_shutdown = shutdown_rx.clone();
    let cap_mon_idx = active_monitor_idx.clone();
    let cap_mon_info = active_monitor_info.clone();
    let cap_keyframe = keyframe_flag.clone();
    let target_fps = shared.fps.clamp(5, 120);
    let capture_task = tokio::task::spawn_blocking(move || {
        run_capture_thread(
            cap_tx,
            cap_shutdown,
            cap_mon_idx,
            cap_mon_info,
            cap_keyframe,
            target_fps,
            quality,
        );
    });

    // Task C: Local Windows clipboard watcher
    let clip_tx = tx.clone();
    let mut clip_shutdown = shutdown_rx.clone();
    let clip_sync = shared.clipboard.clone();
    let clip_task = tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_millis(200));
        loop {
            tokio::select! {
                _ = clip_shutdown.changed() => {
                    if *clip_shutdown.borrow() {
                        break;
                    }
                }
                _ = tick.tick() => {
                    if let Some(text) = clip_sync.poll_local_change() {
                        let _ = clip_tx.try_send(NativeMessage::ClipboardUpdate(text));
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
    let reader_tx = tx.clone();
    let reader_shutdown_tx = shutdown_tx.clone();
    let reader_task = tokio::spawn(async move {
        let last_err: Option<String> = loop {
            match read_native_message(&mut reader).await {
                Ok(NativeMessage::MouseEvent {
                    x,
                    y,
                    button_mask,
                    wheel_delta_y,
                    wheel_delta_x,
                }) => {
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
                Ok(NativeMessage::KeyEvent { keysym, pressed }) => {
                    reader_shared.input.lock().unwrap().inject_key(keysym, pressed);
                }
                Ok(NativeMessage::ClipboardSet(text)) => {
                    reader_shared.clipboard.set_from_remote(&text);
                }
                Ok(NativeMessage::SelectMonitor(monitor_index)) => {
                    reader_mon_idx.store(monitor_index, Ordering::SeqCst);
                    reader_keyframe.store(true, Ordering::SeqCst);
                }
                Ok(NativeMessage::RequestKeyframe) => {
                    reader_keyframe.store(true, Ordering::SeqCst);
                }
                Ok(NativeMessage::FileUpload { filename, data }) => {
                    let ack = save_incoming_file(&reader_shared.transfers_dir, &filename, &data);
                    let _ = reader_tx.send(NativeMessage::FileTransferAck(ack)).await;
                }
                Ok(NativeMessage::Ping(seq)) => {
                    let _ = reader_tx.try_send(NativeMessage::Pong(seq));
                }
                Ok(_) => {}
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
    drop(tx);
    shared.input.lock().unwrap().release_all();
    let _ = capture_task.await;
    clip_task.abort();
    let remaining = shared.active_clients.fetch_sub(1, Ordering::SeqCst).saturating_sub(1);
    tracing::info!("Client {peer} closed cleanly [active clients: {remaining}]");

    if let Some(err) = read_err {
        return Err(err);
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
    match fs::write(&target, data) {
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

fn run_capture_thread(
    tx: mpsc::Sender<NativeMessage>,
    shutdown_rx: watch::Receiver<bool>,
    active_monitor_idx: Arc<AtomicU32>,
    active_monitor_info: Arc<Mutex<MonitorInfo>>,
    keyframe_flag: Arc<AtomicBool>,
    fps: u32,
    quality: u8,
) {
    let frame_timeout_ms = (1000 / fps.max(1)).clamp(8, 50);
    let mut monitors = enumerate_monitors();
    let mut current_idx = active_monitor_idx.load(Ordering::SeqCst);
    let mut current_mon = pick_monitor(&monitors, current_idx);
    current_idx = current_mon.info.index;
    *active_monitor_info.lock().unwrap() = current_mon.info.clone();

    let mut capturer = DesktopCapturer::open(&current_mon);
    let mut last_dxgi_retry = std::time::Instant::now();
    let mut dxgi_disabled_for_format = false;
    let mut frame_seq: u64 = 0;
    let mut paused_notice_sent = false;

    while !*shutdown_rx.borrow() {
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
            if tx.blocking_send(msg).is_err() {
                break;
            }
        }

        // Periodically try upgrading GDI fallback back to DXGI (e.g. after UAC/lock screen clears)
        if !dxgi_disabled_for_format
            && capturer.backend_name() == "GDI"
            && last_dxgi_retry.elapsed() >= Duration::from_secs(5)
        {
            last_dxgi_retry = std::time::Instant::now();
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
            Ok(Some((payload, is_keyframe))) => {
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
                // Keep backpressure tight: if writer channel is full on an incremental frame,
                // mark keyframe needed on next tick or wait briefly so latency never accumulates.
                if is_keyframe {
                    if tx.blocking_send(NativeMessage::FrameUpdate(payload)).is_err() {
                        break;
                    }
                } else {
                    match tx.try_send(NativeMessage::FrameUpdate(payload)) {
                        Ok(()) => {}
                        Err(mpsc::error::TrySendError::Full(_)) => {
                            // Drop stale incremental delta under severe congestion and trigger clean resync next tick
                            keyframe_flag.store(true, Ordering::SeqCst);
                            std::thread::sleep(Duration::from_millis(8));
                        }
                        Err(mpsc::error::TrySendError::Closed(_)) => break,
                    }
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
                    ) && tx.blocking_send(NativeMessage::FrameUpdate(placeholder)).is_err()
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
                    let _ = tx.blocking_send(NativeMessage::MonitorsChanged(MonitorsChangedPayload {
                        monitors: monitors.iter().map(|m| m.info.clone()).collect(),
                        active_monitor: current_idx,
                        width: current_mon.info.width,
                        height: current_mon.info.height,
                    }));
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
