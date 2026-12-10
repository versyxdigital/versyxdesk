use crate::desktop::native_proto::{
    ClientAuthPayload, NATIVE_DEFAULT_PORT, NATIVE_PROTOCOL_VERSION, NativeMessage,
    apply_frame_update_to_rgba, build_client_tls_config, compute_auth_hmac, read_native_message,
    write_native_message,
};
use crate::types::{HostConfig, MonitorInfo, RgbaFrame};
use rustls::pki_types::ServerName;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::sync::{mpsc, watch};
use tokio_rustls::TlsConnector;

const NATIVE_EVENT_CHANNEL_CAPACITY: usize = 32;

#[derive(Debug, Clone)]
pub enum DirectNativeEvent {
    Ready {
        width: u32,
        height: u32,
        name: String,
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

    let (mut reader, mut writer) = tokio::io::split(tls_stream);

    // 1. Read ServerHello
    let hello = match tokio::time::timeout(Duration::from_secs(10), read_native_message(&mut reader))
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
            "Incompatible VersyxDesk Native protocol version {} (expected {})",
            hello.version, NATIVE_PROTOCOL_VERSION
        ));
    }

    // 2. Send HMAC-SHA256 challenge-response Auth
    let secret = host.password.as_deref().unwrap_or("");
    let proof = compute_auth_hmac(secret, &hello.nonce);
    write_native_message(
        &mut writer,
        &NativeMessage::ClientAuth(ClientAuthPayload {
            hmac_sha256: proof,
            client_name: "VersyxDesk".to_string(),
            preferred_quality: 82,
        }),
    )
    .await?;

    // 3. Read AuthResult
    let auth = match tokio::time::timeout(Duration::from_secs(10), read_native_message(&mut reader))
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

    let mut cur_w = hello.width.max(1);
    let mut cur_h = hello.height.max(1);
    let mut rgba_buf = vec![0u8; (cur_w as usize) * (cur_h as usize) * 4];
    let mut frame_seq: u64 = 0;

    let _ = ev_tx
        .send(DirectNativeEvent::Ready {
            width: cur_w,
            height: cur_h,
            name: hello.host_name.clone(),
            monitors: hello.monitors.clone(),
            active_monitor: hello.active_monitor,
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
                    let Some(cmd) = maybe_out else {
                        break;
                    };
                    let wire_msg = match cmd {
                        NativeOutbound::Mouse { x, y, button_mask, wheel_delta_y, wheel_delta_x } => {
                            NativeMessage::MouseEvent { x, y, button_mask, wheel_delta_y, wheel_delta_x }
                        }
                        NativeOutbound::Key { keysym, pressed } => NativeMessage::KeyEvent { keysym, pressed },
                        NativeOutbound::Clipboard(text) => NativeMessage::ClipboardSet(text),
                        NativeOutbound::SelectMonitor(idx) => NativeMessage::SelectMonitor(idx),
                        NativeOutbound::RequestKeyframe => NativeMessage::RequestKeyframe,
                        NativeOutbound::FileUpload { filename, data } => NativeMessage::FileUpload { filename, data },
                        NativeOutbound::Close => break,
                    };
                    write_native_message(&mut writer, &wire_msg).await?;
                }
            }
        }
        Ok::<(), String>(())
    });

    // Dedicated cancel-safe reader task: ONLY calls read_native_message in a tight loop.
    let reader_ev_tx = ev_tx.clone();
    let reader_shutdown = shutdown_rx.clone();
    let reader_task = tokio::spawn(async move {
        loop {
            let msg = match read_native_message(&mut reader).await {
                Ok(m) => m,
                Err(err) => {
                    if *reader_shutdown.borrow() {
                        return Ok::<(), String>(());
                    }
                    return Err(err);
                }
            };
            match msg {
                NativeMessage::FrameUpdate(update) => {
                    apply_frame_update_to_rgba(&mut rgba_buf, &mut cur_w, &mut cur_h, &update)?;
                    frame_seq += 1;
                    let frame = Arc::new(RgbaFrame {
                        width: cur_w,
                        height: cur_h,
                        data: Arc::new(rgba_buf.clone()),
                        seq: frame_seq,
                    });
                    if reader_ev_tx.try_send(DirectNativeEvent::Frame(frame)).is_err() {
                        // Drop stale frame if consumer is temporarily saturated; framebuffer retains latest state
                    }
                }
                NativeMessage::MonitorsChanged(mc) => {
                    let _ = reader_ev_tx
                        .send(DirectNativeEvent::MonitorsChanged {
                            monitors: mc.monitors,
                            active_monitor: mc.active_monitor,
                            width: mc.width,
                            height: mc.height,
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
            writer_task.abort();
            reader_task.abort();
            Ok(())
        }
    };

    outcome
}
