use crate::types::MonitorInfo;
use hmac::{Hmac, Mac};
use image::codecs::jpeg::JpegEncoder;
use image::{ColorType, ImageEncoder, ImageFormat};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::Cursor;
use std::path::Path;
use std::sync::Arc;
use subtle::ConstantTimeEq;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub const NATIVE_DEFAULT_PORT: u16 = 4685;
pub const NATIVE_PROTOCOL_VERSION: u16 = 1;
pub const MAX_NATIVE_PACKET_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_NATIVE_FILE_BYTES: usize = 25 * 1024 * 1024;
/// Tiles up to 65,536 pixels (e.g. 256×256) use lossless LZ4 for razor-sharp text;
/// larger motion regions use fast JPEG for silky 60fps scrolling/video over LAN & Tailscale.
pub const LZ4_TILE_PIXEL_THRESHOLD: usize = 65_536;

type HmacSha256 = Hmac<Sha256>;

// Message type tags on the framed TLS wire
const TAG_SERVER_HELLO: u8 = 0x01;
const TAG_CLIENT_AUTH: u8 = 0x02;
const TAG_AUTH_RESULT: u8 = 0x03;
const TAG_FRAME_UPDATE: u8 = 0x10;
const TAG_MONITORS_CHANGED: u8 = 0x11;
const TAG_CLIPBOARD_UPDATE: u8 = 0x12;
const TAG_FILE_TRANSFER_ACK: u8 = 0x13;
const TAG_PONG: u8 = 0x14;
const TAG_MOUSE_EVENT: u8 = 0x20;
const TAG_KEY_EVENT: u8 = 0x21;
const TAG_CLIPBOARD_SET: u8 = 0x22;
const TAG_SELECT_MONITOR: u8 = 0x23;
const TAG_REQUEST_KEYFRAME: u8 = 0x24;
const TAG_FILE_UPLOAD: u8 = 0x25;
const TAG_PING: u8 = 0x26;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum TileEncoding {
    Lz4Rgba = 1,
    Jpeg = 2,
    RawRgba = 3,
}

impl TileEncoding {
    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            1 => Some(Self::Lz4Rgba),
            2 => Some(Self::Jpeg),
            3 => Some(Self::RawRgba),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoveRect {
    pub src_x: i32,
    pub src_y: i32,
    pub dst_x: i32,
    pub dst_y: i32,
    pub w: u32,
    pub h: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirtyTile {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    pub encoding: TileEncoding,
    pub payload: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeFrameUpdate {
    pub seq: u64,
    pub width: u32,
    pub height: u32,
    pub monitor_index: u32,
    pub moves: Vec<MoveRect>,
    pub tiles: Vec<DirtyTile>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerHelloPayload {
    pub version: u16,
    pub host_name: String,
    pub nonce: [u8; 32],
    pub monitors: Vec<MonitorInfo>,
    pub active_monitor: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientAuthPayload {
    pub hmac_sha256: [u8; 32],
    pub client_name: String,
    pub preferred_quality: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthResultPayload {
    pub ok: bool,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitorsChangedPayload {
    pub monitors: Vec<MonitorInfo>,
    pub active_monitor: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileTransferAckPayload {
    pub filename: String,
    pub ok: bool,
    pub saved_path: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub enum NativeMessage {
    ServerHello(ServerHelloPayload),
    ClientAuth(ClientAuthPayload),
    AuthResult(AuthResultPayload),
    FrameUpdate(NativeFrameUpdate),
    MonitorsChanged(MonitorsChangedPayload),
    ClipboardUpdate(String),
    FileTransferAck(FileTransferAckPayload),
    Pong(u64),
    MouseEvent {
        x: i32,
        y: i32,
        button_mask: u8,
        wheel_delta_y: i16,
        wheel_delta_x: i16,
    },
    KeyEvent {
        keysym: u32,
        pressed: bool,
    },
    ClipboardSet(String),
    SelectMonitor(u32),
    RequestKeyframe,
    FileUpload {
        filename: String,
        data: Vec<u8>,
    },
    Ping(u64),
}

/// Computes `HMAC-SHA256(secret, "VDXP-AUTH-V1" || nonce)` for challenge-response auth.
pub fn compute_auth_hmac(secret: &str, nonce: &[u8; 32]) -> [u8; 32] {
    let mut mac =
        HmacSha256::new_from_slice(secret.as_bytes()).expect("HMAC accepts any key length");
    mac.update(b"VDXP-AUTH-V1");
    mac.update(nonce);
    let result = mac.finalize().into_bytes();
    let mut out = [0u8; 32];
    out.copy_from_slice(&result);
    out
}

/// Constant-time verification of the client's HMAC-SHA256 auth proof.
pub fn verify_auth_hmac(secret: &str, nonce: &[u8; 32], candidate: &[u8; 32]) -> bool {
    let expected = compute_auth_hmac(secret, nonce);
    bool::from(expected.ct_eq(candidate))
}

/// Computes a human-readable colon-separated SHA-256 fingerprint for a DER certificate.
pub fn cert_sha256_fingerprint(der: &[u8]) -> String {
    let digest = Sha256::digest(der);
    digest
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(":")
}

/// Generates or reloads a persistent self-signed ECDSA TLS certificate for `versyxdesk-host`.
pub fn load_or_generate_host_cert(cert_dir: &Path) -> Result<(Vec<u8>, Vec<u8>, String), String> {
    let cert_path = cert_dir.join("host-cert.der");
    let key_path = cert_dir.join("host-key.der");
    if cert_path.is_file()
        && key_path.is_file()
        && let (Ok(cert_der), Ok(key_der)) = (std::fs::read(&cert_path), std::fs::read(&key_path))
        && !cert_der.is_empty()
        && !key_der.is_empty()
    {
        let fp = cert_sha256_fingerprint(&cert_der);
        return Ok((cert_der, key_der, fp));
    }

    let _ = std::fs::create_dir_all(cert_dir);
    let certified = rcgen::generate_simple_self_signed(vec![
        "versyxdesk.local".to_string(),
        "localhost".to_string(),
    ])
    .map_err(|e| format!("Failed generating host TLS certificate: {e}"))?;

    let cert_der = certified.cert.der().to_vec();
    let key_der = certified.key_pair.serialize_der();
    let _ = std::fs::write(&cert_path, &cert_der);
    let _ = std::fs::write(&key_path, &key_der);
    let fp = cert_sha256_fingerprint(&cert_der);
    Ok((cert_der, key_der, fp))
}

/// Builds a TLS 1.3/1.2 `ServerConfig` backed by `ring` from DER cert & PKCS#8 key bytes.
pub fn build_server_tls_config(
    cert_der: Vec<u8>,
    key_der: Vec<u8>,
) -> Result<Arc<rustls::ServerConfig>, String> {
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let certs = vec![CertificateDer::from(cert_der)];
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key_der));
    let cfg = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| format!("TLS protocol config error: {e}"))?
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .map_err(|e| format!("TLS server certificate error: {e}"))?;
    Ok(Arc::new(cfg))
}

#[derive(Debug)]
struct SelfSignedCertVerifier {
    provider: Arc<rustls::crypto::CryptoProvider>,
}

impl ServerCertVerifier for SelfSignedCertVerifier {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        // VersyxDesk Native hosts use self-signed peer certs over TLS 1.3 + HMAC-SHA256 shared-secret auth.
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// Builds a TLS 1.3/1.2 `ClientConfig` backed by `ring` accepting VersyxDesk self-signed host certs.
pub fn build_client_tls_config() -> Arc<rustls::ClientConfig> {
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let verifier = Arc::new(SelfSignedCertVerifier {
        provider: provider.clone(),
    });
    let cfg = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("default TLS versions")
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_no_client_auth();
    Arc::new(cfg)
}

/// Writes one length-prefixed framed `NativeMessage` onto an async stream.
pub async fn write_native_message<W: AsyncWrite + Unpin>(
    writer: &mut W,
    msg: &NativeMessage,
) -> Result<(), String> {
    let (tag, payload) = encode_native_payload(msg)?;
    let total_len = payload
        .len()
        .checked_add(1)
        .ok_or_else(|| "Packet length overflow".to_string())?;
    if total_len > MAX_NATIVE_PACKET_BYTES {
        return Err(format!(
            "Outbound native packet exceeds {} bytes ({total_len})",
            MAX_NATIVE_PACKET_BYTES
        ));
    }
    let mut header = [0u8; 5];
    header[0..4].copy_from_slice(&(total_len as u32).to_be_bytes());
    header[4] = tag;
    writer
        .write_all(&header)
        .await
        .map_err(|e| format!("Native write header failed: {e}"))?;
    if !payload.is_empty() {
        writer
            .write_all(&payload)
            .await
            .map_err(|e| format!("Native write payload failed: {e}"))?;
    }
    writer
        .flush()
        .await
        .map_err(|e| format!("Native flush failed: {e}"))?;
    Ok(())
}

/// Reads one length-prefixed framed `NativeMessage` from an async stream.
pub async fn read_native_message<R: AsyncRead + Unpin>(
    reader: &mut R,
) -> Result<NativeMessage, String> {
    let mut len_buf = [0u8; 4];
    reader
        .read_exact(&mut len_buf)
        .await
        .map_err(|e| format!("Native read length failed: {e}"))?;
    let total_len = u32::from_be_bytes(len_buf) as usize;
    if total_len == 0 || total_len > MAX_NATIVE_PACKET_BYTES {
        return Err(format!("Invalid native packet length: {total_len}"));
    }
    let mut body = vec![0u8; total_len];
    reader
        .read_exact(&mut body)
        .await
        .map_err(|e| format!("Native read body failed: {e}"))?;
    decode_native_payload(body[0], &body[1..])
}

pub fn encode_native_payload(msg: &NativeMessage) -> Result<(u8, Vec<u8>), String> {
    match msg {
        NativeMessage::ServerHello(p) => Ok((
            TAG_SERVER_HELLO,
            serde_json::to_vec(p).map_err(|e| e.to_string())?,
        )),
        NativeMessage::ClientAuth(p) => Ok((
            TAG_CLIENT_AUTH,
            serde_json::to_vec(p).map_err(|e| e.to_string())?,
        )),
        NativeMessage::AuthResult(p) => Ok((
            TAG_AUTH_RESULT,
            serde_json::to_vec(p).map_err(|e| e.to_string())?,
        )),
        NativeMessage::MonitorsChanged(p) => Ok((
            TAG_MONITORS_CHANGED,
            serde_json::to_vec(p).map_err(|e| e.to_string())?,
        )),
        NativeMessage::ClipboardUpdate(text) => Ok((TAG_CLIPBOARD_UPDATE, text.as_bytes().to_vec())),
        NativeMessage::FileTransferAck(p) => Ok((
            TAG_FILE_TRANSFER_ACK,
            serde_json::to_vec(p).map_err(|e| e.to_string())?,
        )),
        NativeMessage::Pong(ts) => Ok((TAG_PONG, ts.to_be_bytes().to_vec())),
        NativeMessage::Ping(ts) => Ok((TAG_PING, ts.to_be_bytes().to_vec())),
        NativeMessage::ClipboardSet(text) => Ok((TAG_CLIPBOARD_SET, text.as_bytes().to_vec())),
        NativeMessage::SelectMonitor(idx) => Ok((TAG_SELECT_MONITOR, idx.to_be_bytes().to_vec())),
        NativeMessage::RequestKeyframe => Ok((TAG_REQUEST_KEYFRAME, Vec::new())),
        NativeMessage::MouseEvent {
            x,
            y,
            button_mask,
            wheel_delta_y,
            wheel_delta_x,
        } => {
            let mut out = Vec::with_capacity(13);
            out.extend_from_slice(&x.to_be_bytes());
            out.extend_from_slice(&y.to_be_bytes());
            out.push(*button_mask);
            out.extend_from_slice(&wheel_delta_y.to_be_bytes());
            out.extend_from_slice(&wheel_delta_x.to_be_bytes());
            Ok((TAG_MOUSE_EVENT, out))
        }
        NativeMessage::KeyEvent { keysym, pressed } => {
            let mut out = Vec::with_capacity(5);
            out.extend_from_slice(&keysym.to_be_bytes());
            out.push(u8::from(*pressed));
            Ok((TAG_KEY_EVENT, out))
        }
        NativeMessage::FileUpload { filename, data } => {
            let name_bytes = filename.as_bytes();
            if name_bytes.len() > u16::MAX as usize {
                return Err("Filename too long".into());
            }
            if data.len() > MAX_NATIVE_FILE_BYTES {
                return Err(format!("File exceeds {} MB limit", MAX_NATIVE_FILE_BYTES / (1024 * 1024)));
            }
            let mut out = Vec::with_capacity(2 + name_bytes.len() + data.len());
            out.extend_from_slice(&(name_bytes.len() as u16).to_be_bytes());
            out.extend_from_slice(name_bytes);
            out.extend_from_slice(data);
            Ok((TAG_FILE_UPLOAD, out))
        }
        NativeMessage::FrameUpdate(fu) => {
            let moves_cap = fu.moves.len().min(u16::MAX as usize);
            let tiles_cap = fu.tiles.len().min(u16::MAX as usize);
            let payload_est: usize = 24
                + moves_cap * 24
                + fu.tiles
                    .iter()
                    .take(tiles_cap)
                    .map(|t| 21 + t.payload.len())
                    .sum::<usize>();
            let mut out = Vec::with_capacity(payload_est);
            out.extend_from_slice(&fu.seq.to_be_bytes());
            out.extend_from_slice(&fu.width.to_be_bytes());
            out.extend_from_slice(&fu.height.to_be_bytes());
            out.extend_from_slice(&fu.monitor_index.to_be_bytes());
            out.extend_from_slice(&(moves_cap as u16).to_be_bytes());
            out.extend_from_slice(&(tiles_cap as u16).to_be_bytes());
            for m in fu.moves.iter().take(moves_cap) {
                out.extend_from_slice(&m.src_x.to_be_bytes());
                out.extend_from_slice(&m.src_y.to_be_bytes());
                out.extend_from_slice(&m.dst_x.to_be_bytes());
                out.extend_from_slice(&m.dst_y.to_be_bytes());
                out.extend_from_slice(&m.w.to_be_bytes());
                out.extend_from_slice(&m.h.to_be_bytes());
            }
            for t in fu.tiles.iter().take(tiles_cap) {
                out.extend_from_slice(&t.x.to_be_bytes());
                out.extend_from_slice(&t.y.to_be_bytes());
                out.extend_from_slice(&t.w.to_be_bytes());
                out.extend_from_slice(&t.h.to_be_bytes());
                out.push(t.encoding as u8);
                out.extend_from_slice(&(t.payload.len() as u32).to_be_bytes());
                out.extend_from_slice(&t.payload);
            }
            Ok((TAG_FRAME_UPDATE, out))
        }
    }
}

pub fn decode_native_payload(tag: u8, data: &[u8]) -> Result<NativeMessage, String> {
    match tag {
        TAG_SERVER_HELLO => Ok(NativeMessage::ServerHello(
            serde_json::from_slice(data).map_err(|e| format!("Invalid ServerHello: {e}"))?,
        )),
        TAG_CLIENT_AUTH => Ok(NativeMessage::ClientAuth(
            serde_json::from_slice(data).map_err(|e| format!("Invalid ClientAuth: {e}"))?,
        )),
        TAG_AUTH_RESULT => Ok(NativeMessage::AuthResult(
            serde_json::from_slice(data).map_err(|e| format!("Invalid AuthResult: {e}"))?,
        )),
        TAG_MONITORS_CHANGED => Ok(NativeMessage::MonitorsChanged(
            serde_json::from_slice(data).map_err(|e| format!("Invalid MonitorsChanged: {e}"))?,
        )),
        TAG_CLIPBOARD_UPDATE => Ok(NativeMessage::ClipboardUpdate(
            String::from_utf8_lossy(data).into_owned(),
        )),
        TAG_FILE_TRANSFER_ACK => Ok(NativeMessage::FileTransferAck(
            serde_json::from_slice(data).map_err(|e| format!("Invalid FileTransferAck: {e}"))?,
        )),
        TAG_PONG => {
            if data.len() < 8 {
                return Err("Truncated Pong".into());
            }
            Ok(NativeMessage::Pong(u64::from_be_bytes(
                data[0..8].try_into().unwrap(),
            )))
        }
        TAG_PING => {
            if data.len() < 8 {
                return Err("Truncated Ping".into());
            }
            Ok(NativeMessage::Ping(u64::from_be_bytes(
                data[0..8].try_into().unwrap(),
            )))
        }
        TAG_CLIPBOARD_SET => Ok(NativeMessage::ClipboardSet(
            String::from_utf8_lossy(data).into_owned(),
        )),
        TAG_SELECT_MONITOR => {
            if data.len() < 4 {
                return Err("Truncated SelectMonitor".into());
            }
            Ok(NativeMessage::SelectMonitor(u32::from_be_bytes(
                data[0..4].try_into().unwrap(),
            )))
        }
        TAG_REQUEST_KEYFRAME => Ok(NativeMessage::RequestKeyframe),
        TAG_MOUSE_EVENT => {
            if data.len() < 13 {
                return Err("Truncated MouseEvent".into());
            }
            Ok(NativeMessage::MouseEvent {
                x: i32::from_be_bytes(data[0..4].try_into().unwrap()),
                y: i32::from_be_bytes(data[4..8].try_into().unwrap()),
                button_mask: data[8],
                wheel_delta_y: i16::from_be_bytes(data[9..11].try_into().unwrap()),
                wheel_delta_x: i16::from_be_bytes(data[11..13].try_into().unwrap()),
            })
        }
        TAG_KEY_EVENT => {
            if data.len() < 5 {
                return Err("Truncated KeyEvent".into());
            }
            Ok(NativeMessage::KeyEvent {
                keysym: u32::from_be_bytes(data[0..4].try_into().unwrap()),
                pressed: data[4] != 0,
            })
        }
        TAG_FILE_UPLOAD => {
            if data.len() < 2 {
                return Err("Truncated FileUpload".into());
            }
            let name_len = u16::from_be_bytes(data[0..2].try_into().unwrap()) as usize;
            if data.len() < 2 + name_len {
                return Err("Truncated FileUpload filename".into());
            }
            let filename = String::from_utf8_lossy(&data[2..2 + name_len]).into_owned();
            let file_bytes = data[2 + name_len..].to_vec();
            if file_bytes.len() > MAX_NATIVE_FILE_BYTES {
                return Err("FileUpload exceeds 25 MB limit".into());
            }
            Ok(NativeMessage::FileUpload {
                filename,
                data: file_bytes,
            })
        }
        TAG_FRAME_UPDATE => {
            if data.len() < 24 {
                return Err("Truncated FrameUpdate header".into());
            }
            let seq = u64::from_be_bytes(data[0..8].try_into().unwrap());
            let width = u32::from_be_bytes(data[8..12].try_into().unwrap());
            let height = u32::from_be_bytes(data[12..16].try_into().unwrap());
            let monitor_index = u32::from_be_bytes(data[16..20].try_into().unwrap());
            let move_count = u16::from_be_bytes(data[20..22].try_into().unwrap()) as usize;
            let tile_count = u16::from_be_bytes(data[22..24].try_into().unwrap()) as usize;

            let mut off = 24usize;
            let mut moves = Vec::with_capacity(move_count.min(256));
            for _ in 0..move_count {
                if off + 24 > data.len() {
                    return Err("Truncated MoveRect".into());
                }
                moves.push(MoveRect {
                    src_x: i32::from_be_bytes(data[off..off + 4].try_into().unwrap()),
                    src_y: i32::from_be_bytes(data[off + 4..off + 8].try_into().unwrap()),
                    dst_x: i32::from_be_bytes(data[off + 8..off + 12].try_into().unwrap()),
                    dst_y: i32::from_be_bytes(data[off + 12..off + 16].try_into().unwrap()),
                    w: u32::from_be_bytes(data[off + 16..off + 20].try_into().unwrap()),
                    h: u32::from_be_bytes(data[off + 20..off + 24].try_into().unwrap()),
                });
                off += 24;
            }

            let mut tiles = Vec::with_capacity(tile_count.min(512));
            for _ in 0..tile_count {
                if off + 21 > data.len() {
                    return Err("Truncated DirtyTile header".into());
                }
                let x = u32::from_be_bytes(data[off..off + 4].try_into().unwrap());
                let y = u32::from_be_bytes(data[off + 4..off + 8].try_into().unwrap());
                let w = u32::from_be_bytes(data[off + 8..off + 12].try_into().unwrap());
                let h = u32::from_be_bytes(data[off + 12..off + 16].try_into().unwrap());
                let encoding = TileEncoding::from_u8(data[off + 16])
                    .ok_or_else(|| format!("Unknown tile encoding {}", data[off + 16]))?;
                let len = u32::from_be_bytes(data[off + 17..off + 21].try_into().unwrap()) as usize;
                off += 21;
                if off + len > data.len() {
                    return Err("Truncated DirtyTile payload".into());
                }
                tiles.push(DirtyTile {
                    x,
                    y,
                    w,
                    h,
                    encoding,
                    payload: data[off..off + len].to_vec(),
                });
                off += len;
            }

            Ok(NativeMessage::FrameUpdate(NativeFrameUpdate {
                seq,
                width,
                height,
                monitor_index,
                moves,
                tiles,
            }))
        }
        other => Err(format!("Unknown native message tag 0x{other:02x}")),
    }
}

/// Encodes a dirty rectangle directly from a DXGI/GDI BGRA8888 surface (with arbitrary row pitch),
/// automatically selecting lossless LZ4 for sharp small/UI rects and fast JPEG for large motion rects.
#[allow(clippy::too_many_arguments)]
pub fn encode_dirty_tile_from_bgra(
    bgra: &[u8],
    row_pitch: usize,
    fb_w: u32,
    fb_h: u32,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    jpeg_quality: u8,
) -> Option<DirtyTile> {
    if x >= fb_w || y >= fb_h || w == 0 || h == 0 {
        return None;
    }
    let cw = w.min(fb_w - x);
    let ch = h.min(fb_h - y);
    let pixel_count = (cw as usize).checked_mul(ch as usize)?;
    if pixel_count == 0 {
        return None;
    }

    let use_jpeg = pixel_count > LZ4_TILE_PIXEL_THRESHOLD && jpeg_quality > 0 && jpeg_quality < 100;
    if use_jpeg {
        let mut rgb = Vec::with_capacity(pixel_count * 3);
        for row in 0..ch as usize {
            let row_start = (y as usize + row) * row_pitch + (x as usize) * 4;
            let row_end = row_start + (cw as usize) * 4;
            if row_end > bgra.len() {
                return None;
            }
            for px4 in bgra[row_start..row_end].as_chunks::<4>().0 {
                rgb.extend_from_slice(&[px4[2], px4[1], px4[0]]);
            }
        }
        let mut out = Vec::with_capacity((pixel_count / 4).max(1024));
        let enc = JpegEncoder::new_with_quality(Cursor::new(&mut out), jpeg_quality.clamp(40, 95));
        if enc.write_image(&rgb, cw, ch, ColorType::Rgb8.into()).is_ok() {
            return Some(DirtyTile {
                x,
                y,
                w: cw,
                h: ch,
                encoding: TileEncoding::Jpeg,
                payload: out,
            });
        }
    }

    let mut rgba = Vec::with_capacity(pixel_count * 4);
    for row in 0..ch as usize {
        let row_start = (y as usize + row) * row_pitch + (x as usize) * 4;
        let row_end = row_start + (cw as usize) * 4;
        if row_end > bgra.len() {
            return None;
        }
        for px4 in bgra[row_start..row_end].as_chunks::<4>().0 {
            rgba.extend_from_slice(&[px4[2], px4[1], px4[0], 255]);
        }
    }
    let compressed = lz4_flex::compress_prepend_size(&rgba);
    if compressed.len() < rgba.len() {
        Some(DirtyTile {
            x,
            y,
            w: cw,
            h: ch,
            encoding: TileEncoding::Lz4Rgba,
            payload: compressed,
        })
    } else {
        Some(DirtyTile {
            x,
            y,
            w: cw,
            h: ch,
            encoding: TileEncoding::RawRgba,
            payload: rgba,
        })
    }
}

/// Encodes a dirty rectangle from a tightly-packed RGBA8888 framebuffer (useful for tests & non-DXGI sources).
#[allow(clippy::too_many_arguments)]
pub fn encode_dirty_tile_from_rgba(
    rgba_src: &[u8],
    fb_w: u32,
    fb_h: u32,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    jpeg_quality: u8,
) -> Option<DirtyTile> {
    if x >= fb_w || y >= fb_h || w == 0 || h == 0 {
        return None;
    }
    let cw = w.min(fb_w - x);
    let ch = h.min(fb_h - y);
    let pixel_count = (cw as usize).checked_mul(ch as usize)?;
    let row_pitch = (fb_w as usize) * 4;

    let use_jpeg = pixel_count > LZ4_TILE_PIXEL_THRESHOLD && jpeg_quality > 0 && jpeg_quality < 100;
    if use_jpeg {
        let mut rgb = Vec::with_capacity(pixel_count * 3);
        for row in 0..ch as usize {
            let row_start = (y as usize + row) * row_pitch + (x as usize) * 4;
            let row_end = row_start + (cw as usize) * 4;
            if row_end > rgba_src.len() {
                return None;
            }
            for px4 in rgba_src[row_start..row_end].as_chunks::<4>().0 {
                rgb.extend_from_slice(&[px4[0], px4[1], px4[2]]);
            }
        }
        let mut out = Vec::with_capacity((pixel_count / 4).max(1024));
        let enc = JpegEncoder::new_with_quality(Cursor::new(&mut out), jpeg_quality.clamp(40, 95));
        if enc.write_image(&rgb, cw, ch, ColorType::Rgb8.into()).is_ok() {
            return Some(DirtyTile {
                x,
                y,
                w: cw,
                h: ch,
                encoding: TileEncoding::Jpeg,
                payload: out,
            });
        }
    }

    let mut tile = Vec::with_capacity(pixel_count * 4);
    for row in 0..ch as usize {
        let row_start = (y as usize + row) * row_pitch + (x as usize) * 4;
        let row_end = row_start + (cw as usize) * 4;
        if row_end > rgba_src.len() {
            return None;
        }
        tile.extend_from_slice(&rgba_src[row_start..row_end]);
    }
    let compressed = lz4_flex::compress_prepend_size(&tile);
    if compressed.len() < tile.len() {
        Some(DirtyTile {
            x,
            y,
            w: cw,
            h: ch,
            encoding: TileEncoding::Lz4Rgba,
            payload: compressed,
        })
    } else {
        Some(DirtyTile {
            x,
            y,
            w: cw,
            h: ch,
            encoding: TileEncoding::RawRgba,
            payload: tile,
        })
    }
}

/// Applies a decoded `NativeFrameUpdate` (`MoveRect`s + `DirtyTile`s) directly into a client RGBA8888 framebuffer.
pub fn apply_frame_update_to_rgba(
    buf: &mut Vec<u8>,
    cur_w: &mut u32,
    cur_h: &mut u32,
    update: &NativeFrameUpdate,
) -> Result<(), String> {
    let w = update.width.clamp(1, 7680);
    let h = update.height.clamp(1, 4320);
    let expected_fb_bytes = (w as usize)
        .checked_mul(h as usize)
        .and_then(|p| p.checked_mul(4))
        .ok_or_else(|| "Framebuffer dimensions overflow".to_string())?;

    if *cur_w != w || *cur_h != h || buf.len() != expected_fb_bytes {
        buf.clear();
        buf.resize(expected_fb_bytes, 0);
        for px4 in buf.as_chunks_mut::<4>().0 {
            px4[3] = 255;
        }
        *cur_w = w;
        *cur_h = h;
    }

    let stride = (w as usize) * 4;

    // 1. Apply GPU MoveRects (safe against overlapping source/destination regions)
    for m in &update.moves {
        if m.w == 0 || m.h == 0 || m.src_x < 0 || m.src_y < 0 || m.dst_x < 0 || m.dst_y < 0 {
            continue;
        }
        let sx = m.src_x as u32;
        let sy = m.src_y as u32;
        let dx = m.dst_x as u32;
        let dy = m.dst_y as u32;
        if sx >= w || sy >= h || dx >= w || dy >= h {
            continue;
        }
        let cw = m.w.min(w - sx).min(w - dx) as usize;
        let ch = m.h.min(h - sy).min(h - dy) as usize;
        if cw == 0 || ch == 0 {
            continue;
        }
        let row_bytes = cw * 4;
        let mut scratch = vec![0u8; row_bytes * ch];
        for row in 0..ch {
            let s_off = (sy as usize + row) * stride + (sx as usize) * 4;
            scratch[row * row_bytes..(row + 1) * row_bytes]
                .copy_from_slice(&buf[s_off..s_off + row_bytes]);
        }
        for row in 0..ch {
            let d_off = (dy as usize + row) * stride + (dx as usize) * 4;
            buf[d_off..d_off + row_bytes]
                .copy_from_slice(&scratch[row * row_bytes..(row + 1) * row_bytes]);
        }
    }

    // 2. Apply DirtyTiles
    for tile in &update.tiles {
        if tile.x >= w || tile.y >= h || tile.w == 0 || tile.h == 0 {
            continue;
        }
        let expected_tile_bytes = (tile.w as usize)
            .checked_mul(tile.h as usize)
            .and_then(|p| p.checked_mul(4))
            .ok_or_else(|| "DirtyTile dimensions overflow".to_string())?;
        if expected_tile_bytes > 64 * 1024 * 1024 {
            return Err("DirtyTile exceeds 64 MB uncompressed safety cap".into());
        }

        let decoded: Vec<u8> = match tile.encoding {
            TileEncoding::RawRgba => {
                if tile.payload.len() < expected_tile_bytes {
                    continue;
                }
                tile.payload[..expected_tile_bytes].to_vec()
            }
            TileEncoding::Lz4Rgba => {
                if tile.payload.len() < 4 {
                    continue;
                }
                let declared = u32::from_le_bytes(tile.payload[0..4].try_into().unwrap()) as usize;
                if declared > expected_tile_bytes.saturating_add(64) {
                    return Err(format!(
                        "LZ4 tile declared {declared} bytes > expected {expected_tile_bytes}"
                    ));
                }
                let raw = lz4_flex::decompress_size_prepended(&tile.payload)
                    .map_err(|e| format!("LZ4 tile decode failed: {e}"))?;
                if raw.len() < expected_tile_bytes {
                    continue;
                }
                raw
            }
            TileEncoding::Jpeg => {
                let img = image::load_from_memory_with_format(&tile.payload, ImageFormat::Jpeg)
                    .map_err(|e| format!("JPEG tile decode failed: {e}"))?;
                img.to_rgba8().into_raw()
            }
        };

        let copy_w = tile.w.min(w - tile.x) as usize;
        let copy_h = tile.h.min(h - tile.y) as usize;
        let tile_stride = (tile.w as usize) * 4;
        let copy_bytes = copy_w * 4;
        for row in 0..copy_h {
            let s_off = row * tile_stride;
            let d_off = (tile.y as usize + row) * stride + (tile.x as usize) * 4;
            if s_off + copy_bytes <= decoded.len() && d_off + copy_bytes <= buf.len() {
                buf[d_off..d_off + copy_bytes].copy_from_slice(&decoded[s_off..s_off + copy_bytes]);
            }
        }
    }

    Ok(())
}

/// Strictly validates a filename for direct native file upload (blocks path traversal & reserved names).
pub fn sanitize_native_filename(raw: &str) -> Result<String, String> {
    if raw.ends_with('.') || raw.ends_with(' ') {
        return Err("Trailing dots or spaces are not permitted in Windows filenames.".into());
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 200 {
        return Err("Invalid filename length.".into());
    }
    if trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
        || trimmed.contains('\0')
        || trimmed.contains(':')
    {
        return Err("Filename contains disallowed path characters.".into());
    }
    let clean: String = trimmed
        .chars()
        .filter(|c| !matches!(c, '<' | '>' | '"' | '|' | '?' | '*') && !c.is_control())
        .collect();
    if clean.is_empty() || clean == "." || clean == ".." || clean.ends_with('.') || clean.ends_with(' ') {
        return Err("Invalid filename.".into());
    }
    let stem_upper = clean
        .split('.')
        .next()
        .unwrap_or("")
        .to_ascii_uppercase();
    if matches!(
        stem_upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    ) {
        return Err("Reserved Windows filename.".into());
    }
    Ok(clean)
}
