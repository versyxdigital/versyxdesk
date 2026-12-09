use crate::guac::protocol::{
    GuacInstruction, GuacParser, encode_clipboard_stream, encode_instruction_owned,
};
use crate::types::{HostConfig, HostProtocol, RdpSecurity};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GuacdProbeResult {
    pub reachable: bool,
    pub host: String,
    pub port: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub protocol_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latency_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

pub async fn probe_guacd(host: &str, port: u16, timeout_ms: u64) -> GuacdProbeResult {
    let started = Instant::now();
    let addr = format!("{host}:{port}");
    let timeout = Duration::from_millis(timeout_ms.max(200));

    let res = tokio::time::timeout(timeout, async {
        let mut stream = TcpStream::connect(&addr).await.map_err(|e| e.to_string())?;
        let _ = stream.set_nodelay(true);
        let select = encode_instruction_owned("select", ["rdp"]);
        stream.write_all(select.as_bytes()).await.map_err(|e| e.to_string())?;

        let mut parser = GuacParser::new();
        let mut buf = vec![0u8; 4096];
        loop {
            let n = stream.read(&mut buf).await.map_err(|e| e.to_string())?;
            if n == 0 {
                return Err("guacd closed connection during probe".to_string());
            }
            let text = String::from_utf8_lossy(&buf[..n]);
            for instr in parser.receive(&text) {
                if instr.opcode == "args" {
                    let ver = instr
                        .args
                        .first()
                        .filter(|s| s.starts_with("VERSION_"))
                        .cloned()
                        .unwrap_or_else(|| "VERSION_1_0_0".to_string());
                    return Ok(ver);
                }
                if instr.opcode == "error" {
                    let msg = instr
                        .args
                        .first()
                        .cloned()
                        .unwrap_or_else(|| "guacd returned protocol error".to_string());
                    return Err(msg);
                }
            }
        }
    })
    .await;

    match res {
        Ok(Ok(ver)) => GuacdProbeResult {
            reachable: true,
            host: host.to_string(),
            port,
            protocol_version: Some(ver),
            latency_ms: Some(started.elapsed().as_millis() as u64),
            error: None,
        },
        Ok(Err(err)) => GuacdProbeResult {
            reachable: false,
            host: host.to_string(),
            port,
            protocol_version: None,
            latency_ms: None,
            error: Some(err),
        },
        Err(_) => GuacdProbeResult {
            reachable: false,
            host: host.to_string(),
            port,
            protocol_version: None,
            latency_ms: None,
            error: Some(format!("Timed out connecting to guacd at {host}:{port}")),
        },
    }
}

#[derive(Debug, Clone)]
pub enum GuacdEvent {
    Ready(String),
    ParsedInstruction(GuacInstruction),
    Resize { width: u32, height: u32 },
    Clipboard(String),
    Error(String),
    Closed,
}

#[derive(Clone)]
pub struct GuacdTcpHandle {
    write_tx: mpsc::UnboundedSender<String>,
    stream_seq: ArcSeq,
}

#[derive(Clone)]
struct ArcSeq(std::sync::Arc<std::sync::atomic::AtomicI32>);

impl GuacdTcpHandle {
    pub fn send_raw_instruction(&self, raw: String) {
        let _ = self.write_tx.send(raw);
    }

    pub fn send_size(&self, width: u32, height: u32) {
        self.send_raw_instruction(encode_instruction_owned(
            "size",
            [width.to_string(), height.to_string()],
        ));
    }

    pub fn send_clipboard(&self, text: &str) {
        let idx = self.stream_seq.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        for raw in encode_clipboard_stream(idx, text) {
            self.send_raw_instruction(raw);
        }
    }

    pub fn close(&self) {
        let _ = self.write_tx.send(encode_instruction_owned("disconnect", [""; 0]));
    }
}

/// Connects to Apache `guacd` over TCP and returns a handle plus a lossless event receiver
/// so high-FPS VNC/RDP image streams never suffer broadcast-lag drops.
pub fn connect_guacd(
    guacd_host: String,
    guacd_port: u16,
    host_config: HostConfig,
    width: u32,
    height: u32,
    dpi: u32,
    drive_path: Option<String>,
) -> (GuacdTcpHandle, mpsc::UnboundedReceiver<GuacdEvent>) {
    let (write_tx, mut write_rx) = mpsc::unbounded_channel::<String>();
    let (events_tx, events_rx) = mpsc::unbounded_channel::<GuacdEvent>();
    let handle = GuacdTcpHandle {
        write_tx,
        stream_seq: ArcSeq(std::sync::Arc::new(std::sync::atomic::AtomicI32::new(5000))),
    };

    tokio::spawn(async move {
        let addr = format!("{guacd_host}:{guacd_port}");
        let stream = match TcpStream::connect(&addr).await {
            Ok(s) => s,
            Err(err) => {
                let _ = events_tx.send(GuacdEvent::Error(format!(
                    "guacd connection failed ({guacd_host}:{guacd_port}): {err}"
                )));
                let _ = events_tx.send(GuacdEvent::Closed);
                return;
            }
        };
        let _ = stream.set_nodelay(true);
        let (mut reader, mut writer) = stream.into_split();

        let proto = if host_config.protocol == HostProtocol::Vnc {
            "vnc"
        } else {
            "rdp"
        };
        if let Err(err) = writer
            .write_all(encode_instruction_owned("select", [proto]).as_bytes())
            .await
        {
            let _ = events_tx.send(GuacdEvent::Error(err.to_string()));
            let _ = events_tx.send(GuacdEvent::Closed);
            return;
        }

        let (internal_tx, mut internal_rx) = mpsc::unbounded_channel::<String>();
        let (ready_tx, ready_rx) = tokio::sync::watch::channel(false);
        let writer_task = tokio::spawn(async move {
            let mut ready_rx = ready_rx;
            let mut handshake_ready = false;
            loop {
                if !handshake_ready {
                    tokio::select! {
                        Some(msg) = internal_rx.recv() => {
                            if writer.write_all(msg.as_bytes()).await.is_err() {
                                break;
                            }
                        }
                        res = ready_rx.changed() => {
                            if res.is_err() {
                                break;
                            }
                            handshake_ready = *ready_rx.borrow();
                        }
                        else => break,
                    }
                } else {
                    tokio::select! {
                        Some(msg) = internal_rx.recv() => {
                            if writer.write_all(msg.as_bytes()).await.is_err() {
                                break;
                            }
                        }
                        Some(msg) = write_rx.recv() => {
                            let is_disc = msg.ends_with(".disconnect;");
                            if writer.write_all(msg.as_bytes()).await.is_err() || is_disc {
                                break;
                            }
                        }
                        else => break,
                    }
                }
            }
        });

        let mut parser = GuacParser::new();
        let mut handshake_complete = false;
        let mut incoming_clipboard: HashMap<i32, Vec<u8>> = HashMap::new();
        let mut utf8_pending: Vec<u8> = Vec::new();
        let mut buf = vec![0u8; 64 * 1024];

        loop {
            match reader.read(&mut buf).await {
                Ok(0) => break,
                Ok(n) => {
                    utf8_pending.extend_from_slice(&buf[..n]);
                    let text = match std::str::from_utf8(&utf8_pending) {
                        Ok(valid) => {
                            let s = valid.to_string();
                            utf8_pending.clear();
                            s
                        }
                        Err(e) => {
                            let valid_up_to = e.valid_up_to();
                            let valid_str = String::from_utf8_lossy(&utf8_pending[..valid_up_to]).to_string();
                            if let Some(err_len) = e.error_len() {
                                // Invalid UTF-8 sequence inside stream; skip malformed bytes
                                utf8_pending.drain(..valid_up_to + err_len);
                            } else {
                                // Incomplete trailing multi-byte char; wait for next TCP chunk
                                utf8_pending.drain(..valid_up_to);
                            }
                            valid_str
                        }
                    };
                    if text.is_empty() {
                        continue;
                    }
                    for instr in parser.receive(&text) {
                        if !handshake_complete {
                            match instr.opcode.as_str() {
                                "args" => {
                                    let param_map = if host_config.protocol == HostProtocol::Vnc {
                                        build_vnc_param_map(&host_config)
                                    } else {
                                        build_rdp_param_map(
                                            &host_config,
                                            width,
                                            height,
                                            dpi,
                                            drive_path.as_deref(),
                                        )
                                    };
                                    let first_is_ver = instr
                                        .args
                                        .first()
                                        .map(|s| s.starts_with("VERSION_"))
                                        .unwrap_or(false);

                                    let _ = internal_tx.send(encode_instruction_owned(
                                        "size",
                                        [width.to_string(), height.to_string(), dpi.to_string()],
                                    ));
                                    if host_config.enable_audio.unwrap_or(false) {
                                        let _ = internal_tx
                                            .send(encode_instruction_owned("audio", ["audio/L16"]));
                                    } else {
                                        let _ = internal_tx
                                            .send(encode_instruction_owned("audio", [""; 0]));
                                    }
                                    let _ = internal_tx
                                        .send(encode_instruction_owned("video", [""; 0]));
                                    let _ = internal_tx.send(encode_instruction_owned(
                                        "image",
                                        ["image/png", "image/jpeg", "image/webp"],
                                    ));
                                    let _ = internal_tx
                                        .send(encode_instruction_owned("timezone", ["UTC"]));

                                    let connect_values: Vec<String> = instr
                                        .args
                                        .iter()
                                        .enumerate()
                                        .map(|(idx, name)| {
                                            if idx == 0 && first_is_ver {
                                                name.clone()
                                            } else {
                                                param_map.get(name.as_str()).cloned().unwrap_or_default()
                                            }
                                        })
                                        .collect();
                                    let _ = internal_tx
                                        .send(encode_instruction_owned("connect", connect_values));
                                }
                                "ready" => {
                                    handshake_complete = true;
                                    ready_tx.send_replace(true);
                                    let _ = events_tx.send(GuacdEvent::Ready(
                                        instr.args.first().cloned().unwrap_or_default(),
                                    ));
                                }
                                "error" => {
                                    let msg = instr
                                        .args
                                        .first()
                                        .cloned()
                                        .unwrap_or_else(|| "guacd RDP handshake rejected".into());
                                    let _ = events_tx.send(GuacdEvent::Error(msg));
                                    writer_task.abort();
                                    let _ = events_tx.send(GuacdEvent::Closed);
                                    return;
                                }
                                _ => {}
                            }
                        } else {
                            if instr.opcode == "size" && instr.args.first().map(|s| s.as_str()) == Some("0") {
                                if let (Some(Ok(w)), Some(Ok(h))) = (
                                    instr.args.get(1).map(|s| s.parse::<u32>()),
                                    instr.args.get(2).map(|s| s.parse::<u32>()),
                                )
                                    && w > 0 && h > 0 {
                                        let _ = events_tx.send(GuacdEvent::Resize { width: w, height: h });
                                    }
                            } else if instr.opcode == "clipboard" {
                                let idx = instr.args.first().and_then(|s| s.parse::<i32>().ok()).unwrap_or(0);
                                if instr.args.get(1).map(|s| s.starts_with("text/")).unwrap_or(false) {
                                    incoming_clipboard.insert(idx, Vec::new());
                                }
                            } else if instr.opcode == "blob" {
                                let idx = instr.args.first().and_then(|s| s.parse::<i32>().ok()).unwrap_or(0);
                                if let (Some(chunks), Some(b64)) = (incoming_clipboard.get_mut(&idx), instr.args.get(1))
                                    && let Ok(bytes) = STANDARD.decode(b64) {
                                        chunks.extend_from_slice(&bytes);
                                    }
                            } else if instr.opcode == "end" {
                                let idx = instr.args.first().and_then(|s| s.parse::<i32>().ok()).unwrap_or(0);
                                if let Some(bytes) = incoming_clipboard.remove(&idx) {
                                    let text = String::from_utf8_lossy(&bytes).to_string();
                                    let _ = events_tx.send(GuacdEvent::Clipboard(text));
                                }
                            } else if instr.opcode == "required" {
                                let missing = if instr.args.is_empty() {
                                    "credentials".to_string()
                                } else {
                                    instr.args.join(", ")
                                };
                                let _ = events_tx.send(GuacdEvent::Error(format!(
                                    "Remote host requires authentication ({missing}). Edit this host to enter credentials, then reconnect."
                                )));
                                let _ = internal_tx
                                    .send(encode_instruction_owned("disconnect", [""; 0]));
                                break;
                            } else if instr.opcode == "error" {
                                let msg = instr
                                    .args
                                    .first()
                                    .cloned()
                                    .unwrap_or_else(|| "Guacamole remote connection error".into());
                                let _ = events_tx.send(GuacdEvent::Error(msg));
                            }

                            // Single lossless event carrying both parsed args and `instr.raw` (zero clone!)
                            let _ = events_tx.send(GuacdEvent::ParsedInstruction(instr));
                        }
                    }
                }
                Err(err) => {
                    let _ = events_tx.send(GuacdEvent::Error(format!(
                        "guacd connection failed ({guacd_host}:{guacd_port}): {err}"
                    )));
                    break;
                }
            }
        }

        writer_task.abort();
        let _ = events_tx.send(GuacdEvent::Closed);
    });

    (handle, events_rx)
}

fn build_vnc_param_map(h: &HostConfig) -> HashMap<&'static str, String> {
    let mut m = HashMap::new();
    m.insert("hostname", h.hostname.clone());
    m.insert("port", (if h.port == 0 { 5900 } else { h.port }).to_string());
    m.insert("username", h.username.clone().unwrap_or_default());
    m.insert("password", h.password.clone().unwrap_or_default());
    m.insert("color-depth", h.color_depth.unwrap_or(24).to_string());
    m.insert("cursor", "local".into());
    m.insert("autoretry", "3".into());
    m.insert("clipboard-encoding", "UTF-8".into());
    m.insert("disable-copy", "false".into());
    m.insert("disable-paste", "false".into());
    m.insert("enable-audio", "false".into());
    m
}

fn build_rdp_param_map(
    h: &HostConfig,
    width: u32,
    height: u32,
    dpi: u32,
    drive_path: Option<&str>,
) -> HashMap<&'static str, String> {
    let mut m = HashMap::new();
    m.insert("hostname", h.hostname.clone());
    m.insert("port", (if h.port == 0 { 3389 } else { h.port }).to_string());
    m.insert("username", h.username.clone().unwrap_or_default());
    m.insert("password", h.password.clone().unwrap_or_default());
    m.insert("domain", h.domain.clone().unwrap_or_default());
    let sec = match h.security.unwrap_or(RdpSecurity::Any) {
        RdpSecurity::Any => "any",
        RdpSecurity::Nla => "nla",
        RdpSecurity::Tls => "tls",
        RdpSecurity::Rdp => "rdp",
        RdpSecurity::Vmconnect => "vmconnect",
    };
    m.insert("security", sec.into());
    m.insert("ignore-cert", if h.ignore_cert.unwrap_or(true) { "true" } else { "false" }.into());
    m.insert("width", width.to_string());
    m.insert("height", height.to_string());
    m.insert("dpi", dpi.to_string());
    m.insert("color-depth", h.color_depth.unwrap_or(24).to_string());
    let resize_m = match h.resize_method {
        Some(crate::types::ResizeMethod::Reconnect) => "reconnect",
        _ => "display-update",
    };
    m.insert("resize-method", resize_m.into());
    m.insert("enable-wallpaper", if h.enable_wallpaper.unwrap_or(true) { "true" } else { "false" }.into());
    m.insert("enable-theming", "true".into());
    m.insert("enable-font-smoothing", if h.enable_font_smoothing.unwrap_or(true) { "true" } else { "false" }.into());
    m.insert("enable-full-window-drag", "true".into());
    m.insert("enable-desktop-composition", if h.enable_desktop_composition.unwrap_or(true) { "true" } else { "false" }.into());
    m.insert("enable-menu-animations", "false".into());
    m.insert("disable-audio", if h.enable_audio.unwrap_or(false) { "false" } else { "true" }.into());
    m.insert("disable-copy", "false".into());
    m.insert("disable-paste", "false".into());
    m.insert("server-layout", "en-us-qwerty".into());
    m.insert("client-name", "AgentGuac".into());
    if let Some(dp) = drive_path {
        m.insert("enable-drive", "true".into());
        m.insert("drive-name", "AgentGuac".into());
        m.insert("drive-path", dp.to_string());
        m.insert("create-drive-path", "true".into());
    }
    m
}
