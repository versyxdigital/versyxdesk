use crate::desktop::native_proto::{
    ClientAuthPayload, FrameDecodeScratch, MAX_NATIVE_FB_HEIGHT, MAX_NATIVE_FB_WIDTH,
    MAX_PREAUTH_PACKET_BYTES, NATIVE_DEFAULT_PORT, NATIVE_PROTOCOL_VERSION, NativeMessage,
    apply_frame_update_to_rgba_with_scratch, build_client_tls_config, cert_sha256_bytes,
    compute_client_auth_hmac, read_native_message_or_eof, read_native_message_with_limit,
    verify_server_auth_hmac, write_native_message,
};
use crate::types::{HostConfig, MonitorInfo, RgbaFrame};
use rand::RngCore;
use rustls::pki_types::ServerName;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, watch};
use tokio_rustls::TlsConnector;

const NATIVE_EVENT_CHANNEL_CAPACITY: usize = 4;
const MAX_HOST_VERSION_CHARS: usize = 32;

fn normalize_host_version(raw: &str) -> Option<String> {
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+' | '_'))
        .take(MAX_HOST_VERSION_CHARS)
        .collect();
    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned)
    }
}

#[derive(Debug, Clone)]
pub enum DirectNativeEvent {
    Ready {
        width: u32,
        height: u32,
        name: String,
        host_version: Option<String>,
        monitors: Vec<MonitorInfo>,
        active_monitor: u32,
    },
    Frame(Arc<RgbaFrame>),
    MonitorsChanged {
        monitors: Vec<MonitorInfo>,
        active_monitor: u32,
        width: u32,
        height: u32,
    },
    Clipboard(String),
    FileTransferAck {
        filename: String,
        ok: bool,
        saved_path: Option<String>,
        error: Option<String>,
    },
    Error(String),
    Closed,
}

#[derive(Debug)]
enum NativeOutbound {
    Mouse {
        x: i32,
        y: i32,
        button_mask: u8,
        wheel_delta_y: i16,
        wheel_delta_x: i16,
    },
    Key {
        keysym: u32,
        pressed: bool,
    },
    Clipboard(String),
    SelectMonitor(u32),
    RequestKeyframe,
    FileUpload {
        filename: String,
        data: Vec<u8>,
    },
    Close,
}

#[derive(Clone)]
pub struct DirectNativeHandle {
    tx: mpsc::UnboundedSender<NativeOutbound>,
    shutdown_tx: watch::Sender<bool>,
}

impl DirectNativeHandle {
    pub fn send_mouse(&self, x: i32, y: i32, mask: u32) {
        let _ = self.tx.send(NativeOutbound::Mouse {
            x,
            y,
            button_mask: (mask & 0x07) as u8,
            wheel_delta_y: 0,
            wheel_delta_x: 0,
        });
    }

    pub fn send_wheel(&self, x: i32, y: i32, mask: u32, delta_y: i16, delta_x: i16) {
        let _ = self.tx.send(NativeOutbound::Mouse {
            x,
            y,
            button_mask: (mask & 0x07) as u8,
            wheel_delta_y: delta_y,
            wheel_delta_x: delta_x,
        });
    }

    pub fn send_key(&self, keysym: u32, pressed: bool) {
        let _ = self.tx.send(NativeOutbound::Key { keysym, pressed });
    }

    pub fn send_clipboard(&self, text: &str) {
        let _ = self.tx.send(NativeOutbound::Clipboard(text.to_string()));
    }

    pub fn select_monitor(&self, monitor_index: u32) {
        let _ = self.tx.send(NativeOutbound::SelectMonitor(monitor_index));
    }

    pub fn request_keyframe(&self) {
        let _ = self.tx.send(NativeOutbound::RequestKeyframe);
    }

    pub fn send_file(&self, filename: String, data: Vec<u8>) {
        let _ = self.tx.send(NativeOutbound::FileUpload { filename, data });
    }

    pub fn close(&self) {
        let _ = self.shutdown_tx.send(true);
        let _ = self.tx.send(NativeOutbound::Close);
    }
}

pub fn connect_direct_native(
    host: HostConfig,
) -> (DirectNativeHandle, mpsc::Receiver<DirectNativeEvent>) {
    let (ev_tx, ev_rx) = mpsc::channel(NATIVE_EVENT_CHANNEL_CAPACITY);
    let (out_tx, out_rx) = mpsc::unbounded_channel();
    let (shutdown_tx, shutdown_rx) = watch::channel(false);

    tokio::spawn(async move {
        if let Err(err) = run_direct_native_loop(host, ev_tx.clone(), out_rx, shutdown_rx).await {
            let _ = ev_tx.send(DirectNativeEvent::Error(err)).await;
        }
        let _ = ev_tx.send(DirectNativeEvent::Closed).await;
    });

    (
        DirectNativeHandle {
            tx: out_tx,
            shutdown_tx,
        },
        ev_rx,
    )
}

async fn run_direct_native_loop(
    host: HostConfig,
    ev_tx: mpsc::Sender<DirectNativeEvent>,
    mut out_rx: mpsc::UnboundedReceiver<NativeOutbound>,
    mut shutdown_rx: watch::Receiver<bool>,
) -> Result<(), String> {
    let port = if host.port == 0 {
        NATIVE_DEFAULT_PORT
    } else {
        host.port
    };
    let addr = format!("{}:{}", host.hostname, port);
    let tcp = tokio::time::timeout(Duration::from_secs(10), TcpStream::connect(&addr))
        .await
        .map_err(|_| format!("Timed out connecting to VersyxDesk Native host at {addr}"))?
        .map_err(|e| format!("Failed connecting to VersyxDesk Native host at {addr}: {e}"))?;
    let _ = tcp.set_nodelay(true);

    let tls_cfg = build_client_tls_config();
    let connector = TlsConnector::from(tls_cfg);
    let server_name = if let Ok(ip) = host.hostname.parse::<IpAddr>() {
        ServerName::IpAddress(ip.into())
    } else {
        ServerName::try_from(host.hostname.clone())
            .unwrap_or_else(|_| ServerName::try_from("versyxdesk.local".to_string()).unwrap())
    };

    let tls_stream = tokio::time::timeout(
        Duration::from_secs(10),
        connector.connect(server_name, tcp),
    )
    .await
    .map_err(|_| format!("TLS handshake timed out with {addr}"))?
    .map_err(|e| format!("TLS handshake failed with {addr}: {e}"))?;

    // Extract exact negotiated TLS server certificate SHA-256 for channel-bound mutual auth
    let server_cert_sha256 = {
        let (_, tls_conn) = tls_stream.get_ref();
        let leaf = tls_conn
            .peer_certificates()
            .and_then(|certs| certs.first())
            .ok_or_else(|| "VersyxDesk Native host presented no TLS certificate".to_string())?;
        cert_sha256_bytes(leaf.as_ref())
    };

    let (raw_reader, mut writer) = tokio::io::split(tls_stream);
    let mut reader = BufReader::with_capacity(64 * 1024, raw_reader);

    // 1. Read ServerHello (strict pre-auth packet size cap)
    let hello = match tokio::time::timeout(
        Duration::from_secs(10),
        read_native_message_with_limit(&mut reader, MAX_PREAUTH_PACKET_BYTES * 8),
    )
    .await
    .map_err(|_| "Timed out waiting for VersyxDesk Native ServerHello".to_string())??
    {
        NativeMessage::ServerHello(h) => h,
        other => {
            return Err(format!(
                "Expected ServerHello from VersyxDesk Native host, got {other:?}"
            ));
        }
    };

    if hello.version != NATIVE_PROTOCOL_VERSION {
        return Err(format!(
            "Incompatible VersyxDesk Native protocol version {} (expected {}). Update VersyxDesk and VersyxDesk-Host to matching versions.",
            hello.version, NATIVE_PROTOCOL_VERSION
        ));
    }

    // 2. Send Channel-Bound Mutual HMAC-SHA256 Auth (bound to TLS leaf cert + both nonces)
    let secret = host.password.as_deref().unwrap_or("");
    if secret.trim().is_empty() {
        return Err(
            "Access token / password is required for VersyxDesk Native connections.".into(),
        );
    }
    let mut client_nonce = [0u8; 32];
    rand::rng().fill_bytes(&mut client_nonce);
    let proof = compute_client_auth_hmac(secret, &server_cert_sha256, &hello.nonce, &client_nonce);
    write_native_message(
        &mut writer,
        &NativeMessage::ClientAuth(ClientAuthPayload {
            hmac_sha256: proof,
            client_nonce,
            client_name: "VersyxDesk".to_string(),
            preferred_quality: 82,
        }),
    )
    .await?;

    // 3. Read AuthResult & verify mutual server proof (post-auth host metadata lives here)
    let auth = match tokio::time::timeout(
        Duration::from_secs(10),
        read_native_message_with_limit(&mut reader, MAX_PREAUTH_PACKET_BYTES * 8),
    )
    .await
    .map_err(|_| "Timed out waiting for authentication response".to_string())??
    {
        NativeMessage::AuthResult(r) => r,
        other => return Err(format!("Expected AuthResult, got {other:?}")),
    };
    if !auth.ok {
        return Err(if auth.message.is_empty() {
            "Authentication rejected by VersyxDesk Native host (check access token/password).".into()
        } else {
            auth.message
        });
    }
    if !verify_server_auth_hmac(
        secret,
        &server_cert_sha256,
        &hello.nonce,
        &client_nonce,
        &auth.server_hmac,
    ) {
        return Err(
            "VersyxDesk Native host failed mutual TLS certificate authentication (possible MITM or mismatched host)."
                .into(),
        );
    }

    let init_host_version = normalize_host_version(&auth.host_version);

    // Prefer post-auth metadata from AuthResult (falls back to ServerHello for mock servers).
    let (init_w, init_h, init_name, init_monitors, init_active_mon) =
        if auth.width > 0 && auth.height > 0 {
            (
                auth.width,
                auth.height,
                if auth.host_name.is_empty() {
                    hello.host_name.clone()
                } else {
                    auth.host_name.clone()
                },
                auth.monitors.clone(),
                auth.active_monitor,
            )
        } else {
            (
                hello.width,
                hello.height,
                hello.host_name.clone(),
                hello.monitors.clone(),
                hello.active_monitor,
            )
        };

    if init_w == 0
        || init_h == 0
        || init_w > MAX_NATIVE_FB_WIDTH
        || init_h > MAX_NATIVE_FB_HEIGHT
    {
        return Err(format!(
            "VersyxDesk Native host reported invalid display dimensions {init_w}x{init_h}"
        ));
    }
    let mut cur_w = init_w;
    let mut cur_h = init_h;
    let fb_bytes = (cur_w as usize)
        .checked_mul(cur_h as usize)
        .and_then(|p| p.checked_mul(4))
        .ok_or_else(|| "Native display dimensions overflow".to_string())?;
    let mut rgba_buf = vec![0u8; fb_bytes];
    let mut frame_seq: u64 = 0;

    let _ = ev_tx
        .send(DirectNativeEvent::Ready {
            width: cur_w,
            height: cur_h,
            name: init_name,
            host_version: init_host_version,
            monitors: init_monitors,
            active_monitor: init_active_mon,
        })
        .await;

    // Dedicated writer task (never shares select! with read_native_message so large multi-chunk
    // TLS frames can NEVER be cancelled mid-packet by keepalives or mouse input!).
    let mut writer_shutdown = shutdown_rx.clone();
    let writer_task = tokio::spawn(async move {
        let first_tick = tokio::time::Instant::now() + Duration::from_secs(5);
        let mut keepalive = tokio::time::interval_at(first_tick, Duration::from_secs(5));
        keepalive.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

        loop {
            tokio::select! {
                _ = writer_shutdown.changed() => {
                    if *writer_shutdown.borrow() {
                        break;
                    }
                }
                _ = keepalive.tick() => {
                    let ts = chrono::Utc::now().timestamp_millis().max(0) as u64;
                    write_native_message(&mut writer, &NativeMessage::Ping(ts)).await?;
                }
                maybe_out = out_rx.recv() => {
                    let Some(mut cmd) = maybe_out else {
                        break;
                    };
                    // Coalesce burst pure-motion mouse moves (same button_mask, zero wheel) into latest coords!
                    let mut trailing_cmd: Option<NativeOutbound> = None;
                    if let NativeOutbound::Mouse { button_mask: mask0, wheel_delta_y: 0, wheel_delta_x: 0, .. } = cmd {
                        while let Ok(next_cmd) = out_rx.try_recv() {
                            if let NativeOutbound::Mouse { button_mask: m2, wheel_delta_y: 0, wheel_delta_x: 0, .. } = next_cmd
                                && m2 == mask0
                            {
                                cmd = next_cmd;
                                continue;
                            }
                            trailing_cmd = Some(next_cmd);
                            break;
                        }
                    }
                    let mut pending = [Some(cmd), trailing_cmd];
                    for slot in &mut pending {
                        let Some(item) = slot.take() else { continue };
                        let wire_msg = match item {
                            NativeOutbound::Mouse { x, y, button_mask, wheel_delta_y, wheel_delta_x } => {
                                NativeMessage::MouseEvent { x, y, button_mask, wheel_delta_y, wheel_delta_x }
                            }
                            NativeOutbound::Key { keysym, pressed } => NativeMessage::KeyEvent { keysym, pressed },
                            NativeOutbound::Clipboard(text) => NativeMessage::ClipboardSet(text),
                            NativeOutbound::SelectMonitor(idx) => NativeMessage::SelectMonitor(idx),
                            NativeOutbound::RequestKeyframe => NativeMessage::RequestKeyframe,
                            NativeOutbound::FileUpload { filename, data } => NativeMessage::FileUpload { filename, data },
                            NativeOutbound::Close => {
                                let _ = tokio::time::timeout(
                                    Duration::from_millis(250),
                                    writer.shutdown(),
                                )
                                .await;
                                return Ok::<(), String>(());
                            }
                        };
                        write_native_message(&mut writer, &wire_msg).await?;
                    }
                }
            }
        }
        // Send TLS close_notify so the host sees a clean EOF instead of unexpected-eof.
        let _ = tokio::time::timeout(Duration::from_millis(250), writer.shutdown()).await;
        Ok::<(), String>(())
    });

    // Dedicated cancel-safe reader task: ONLY calls read_native_message_or_eof in a tight loop.
    // Client sends Ping every 5s and host replies Pong immediately, so 30s of total silence indicates
    // a dead/half-open TCP link and cleanly drops the stale session instead of hanging forever.
    let reader_ev_tx = ev_tx.clone();
    let reader_shutdown = shutdown_rx.clone();
    let reader_task = tokio::spawn(async move {
        let mut decode_scratch = FrameDecodeScratch::default();
        loop {
            let next_msg = match tokio::time::timeout(
                Duration::from_secs(30),
                read_native_message_or_eof(&mut reader),
            )
            .await
            {
                Ok(res) => res,
                Err(_) => {
                    if *reader_shutdown.borrow() {
                        return Ok::<(), String>(());
                    }
                    return Err("Connection timed out (host stopped responding to keepalive).".into());
                }
            };
            let msg = match next_msg {
                Ok(Some(m)) => m,
                Ok(None) => return Ok::<(), String>(()),
                Err(err) => {
                    if *reader_shutdown.borrow() {
                        return Ok::<(), String>(());
                    }
                    return Err(err);
                }
            };
            match msg {
                NativeMessage::FrameUpdate(update) => {
                    apply_frame_update_to_rgba_with_scratch(
                        &mut rgba_buf,
                        &mut cur_w,
                        &mut cur_h,
                        &update,
                        &mut decode_scratch,
                    )?;
                    frame_seq += 1;
                    // Check channel capacity BEFORE cloning the 8-33 MB RGBA buffer!
                    if let Ok(permit) = reader_ev_tx.try_reserve() {
                        let frame = Arc::new(RgbaFrame {
                            width: cur_w,
                            height: cur_h,
                            data: Arc::new(rgba_buf.clone()),
                            seq: frame_seq,
                        });
                        permit.send(DirectNativeEvent::Frame(frame));
                    }
                }
                NativeMessage::MonitorsChanged(mc) => {
                    let mw = mc.width.clamp(1, MAX_NATIVE_FB_WIDTH);
                    let mh = mc.height.clamp(1, MAX_NATIVE_FB_HEIGHT);
                    let _ = reader_ev_tx
                        .send(DirectNativeEvent::MonitorsChanged {
                            monitors: mc.monitors,
                            active_monitor: mc.active_monitor,
                            width: mw,
                            height: mh,
                        })
                        .await;
                }
                NativeMessage::ClipboardUpdate(text) => {
                    let _ = reader_ev_tx.send(DirectNativeEvent::Clipboard(text)).await;
                }
                NativeMessage::FileTransferAck(ack) => {
                    let _ = reader_ev_tx
                        .send(DirectNativeEvent::FileTransferAck {
                            filename: ack.filename,
                            ok: ack.ok,
                            saved_path: ack.saved_path,
                            error: ack.error,
                        })
                        .await;
                }
                NativeMessage::Pong(_) => {}
                _ => {}
            }
        }
    });

    tokio::pin!(writer_task);
    tokio::pin!(reader_task);

    let outcome = tokio::select! {
        res = &mut reader_task => {
            writer_task.abort();
            match res {
                Ok(inner) => inner,
                Err(_) => Ok(()),
            }
        }
        res = &mut writer_task => {
            reader_task.abort();
            match res {
                Ok(inner) => inner,
                Err(_) => Ok(()),
            }
        }
        _ = shutdown_rx.changed() => {
            // Allow writer_task to flush TLS close_notify cleanly before tearing down.
            let _ = tokio::time::timeout(Duration::from_millis(300), &mut writer_task).await;
            writer_task.abort();
            reader_task.abort();
            Ok(())
        }
    };

    outcome
}

#[cfg(test)]
mod tests {
    use super::normalize_host_version;

    #[test]
    fn normalize_host_version_trims_sanitizes_and_bounds() {
        assert_eq!(normalize_host_version(""), None);
        assert_eq!(normalize_host_version("   \r\n\t  "), None);
        assert_eq!(normalize_host_version("\x1b\0\x07"), None);
        assert_eq!(normalize_host_version("\u{202E}\u{200F}\u{200B}🚀日本語"), None);
        assert_eq!(
            normalize_host_version("  0.1.5 \r\n"),
            Some("0.1.5".to_string())
        );
        assert_eq!(
            normalize_host_version("v0.1.5\0\x1b"),
            Some("v0.1.5".to_string())
        );
        // Unicode Cf/BiDi overrides (e.g. RLO U+202E) and non-ASCII/punctuation are stripped
        assert_eq!(
            normalize_host_version("\u{202E}v0.1.5+build_1-rc.2\u{202C} é 🚀 <>\""),
            Some("v0.1.5+build_1-rc.2".to_string())
        );

        let long = format!("0.1.5-{}", "a".repeat(64));
        let normalized = normalize_host_version(&long).expect("should keep bounded version");
        assert_eq!(normalized.chars().count(), 32);
        assert!(normalized.starts_with("0.1.5-"));
    }
}
