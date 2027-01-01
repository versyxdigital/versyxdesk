//! Pure-Rust in-process SSH Jump-Host / Bastion tunneling (`russh` over `ring`).
//!
//! Opens an SSH `direct-tcpip` forwarding channel directly into an in-memory
//! [`tokio::io::DuplexStream`] — **zero** local listening TCP ports are ever bound, preventing
//! untrusted local processes from hijacking the tunnel.
//!
//! Host key verification is strictly **fail-closed**:
//! 1. If `pinned_host_key_sha256` is configured, the server host key's SHA-256 digest MUST match in
//!    constant time (`subtle::ConstantTimeEq`).
//! 2. Otherwise, if `use_known_hosts` is enabled, `~/.ssh/known_hosts` is checked (plain hosts,
//!    `[host]:port`, `@revoked`, and OpenSSH `|1|salt|hmac` hashed hostnames).
//! 3. Unknown or mismatched host keys are always rejected with an actionable error message and
//!    never silently auto-trusted.

use crate::desktop::native_proto::{
    NATIVE_DEFAULT_PORT, is_disallowed_reparse_path, validate_dir_chain_no_disallowed_reparse,
};
use crate::types::{HostConfig, HostProtocol, SshAuthMethod, SshTunnelConfig};
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD};
use russh::client::AuthResult;
use russh::keys::{HashAlg, PrivateKeyWithHashAlg, PublicKey, PublicKeyOrCertificate};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};
use subtle::ConstantTimeEq;
use tokio::io::{AsyncRead, AsyncWrite, DuplexStream, ReadBuf};
use tokio::net::TcpStream;
use tokio::sync::oneshot;
use zeroize::Zeroizing;

const SSH_DUPLEX_BUFFER_BYTES: usize = 256 * 1024;
pub const MAX_SSH_PRIVATE_KEY_BYTES: u64 = 1024 * 1024; // 1 MiB
const MAX_KNOWN_HOSTS_BYTES: u64 = 4 * 1024 * 1024; // 4 MiB

/// Result of probing an SSH jump host's presented host key (without authenticating).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SshHostKeyProbe {
    pub jump_host: String,
    pub jump_port: u16,
    pub algorithm: String,
    pub fingerprint_sha256: String,
}

/// Unified async stream transport supporting either a direct TCP socket or an in-memory SSH
/// `direct-tcpip` tunnel with zero local listening ports.
pub enum TransportStream {
    Tcp(TcpStream),
    Ssh(SshTunnelStream),
}

impl TransportStream {
    /// Returns the local socket address for direct TCP or `127.0.0.1:0` for in-memory SSH tunnels
    /// (required by `ironrdp`'s `ClientConnector::new`).
    pub fn local_addr_or_loopback(&self) -> SocketAddr {
        match self {
            Self::Tcp(tcp) => tcp
                .local_addr()
                .unwrap_or_else(|_| SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)),
            Self::Ssh(_) => SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
        }
    }

    pub fn is_ssh_tunneled(&self) -> bool {
        matches!(self, Self::Ssh(_))
    }
}

impl AsyncRead for TransportStream {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Tcp(tcp) => Pin::new(tcp).poll_read(cx, buf),
            Self::Ssh(ssh) => Pin::new(ssh).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for TransportStream {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        match self.get_mut() {
            Self::Tcp(tcp) => Pin::new(tcp).poll_write(cx, buf),
            Self::Ssh(ssh) => Pin::new(ssh).poll_write(cx, buf),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Tcp(tcp) => Pin::new(tcp).poll_flush(cx),
            Self::Ssh(ssh) => Pin::new(ssh).poll_flush(cx),
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Tcp(tcp) => Pin::new(tcp).poll_shutdown(cx),
            Self::Ssh(ssh) => Pin::new(ssh).poll_shutdown(cx),
        }
    }
}

/// In-memory `AsyncRead + AsyncWrite` stream backed by an authenticated `russh` `direct-tcpip`
/// channel. Dropping this stream signals the pump task to close the SSH channel and disconnect
/// the bastion session cleanly.
pub struct SshTunnelStream {
    duplex: DuplexStream,
    shutdown_tx: Option<oneshot::Sender<()>>,
}

impl Drop for SshTunnelStream {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
    }
}

impl AsyncRead for SshTunnelStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.duplex).poll_read(cx, buf)
    }
}

impl AsyncWrite for SshTunnelStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.duplex).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.duplex).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.duplex).poll_shutdown(cx)
    }
}

/// Formats `"user@jump-host:port"` (zero secrets) when a host has an enabled SSH jump host.
pub fn format_ssh_jump_via(host: &HostConfig) -> Option<String> {
    if host.protocol == HostProtocol::Sandbox {
        return None;
    }
    let cfg = host.ssh_tunnel.as_ref()?;
    if !cfg.enabled {
        return None;
    }
    let jump_host = clean_hostname(&cfg.jump_host);
    if jump_host.is_empty() {
        return None;
    }
    let port = if cfg.jump_port == 0 { 22 } else { cfg.jump_port };
    let host_part = format_host_port(&jump_host, port);
    let user = cfg.username.trim();
    if user.is_empty() {
        Some(host_part)
    } else {
        Some(format!("{user}@{host_part}"))
    }
}

/// Normalizes a user-supplied SSH host key SHA-256 pin (`SHA256:<base64>` or 64-hex with optional
/// colons) into `(raw_32_bytes, canonical_SHA256_base64)`.
pub fn parse_and_normalize_ssh_host_key_pin(raw: &str) -> Result<([u8; 32], String), String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("SSH host key SHA-256 pin cannot be empty.".into());
    }

    // 1. Check for `SHA256:<base64>` (OpenSSH canonical format, with or without `=` padding)
    let stripped = trimmed
        .strip_prefix("SHA256:")
        .or_else(|| trimmed.strip_prefix("sha256:"))
        .or_else(|| trimmed.strip_prefix("Sha256:"));

    if let Some(rest) = stripped {
        let rest = rest.trim();
        // Try 64-hex (with optional `:` separators) first if it looks hex-only
        let hex_only: String = rest.chars().filter(|&c| c != ':').collect();
        if hex_only.len() == 64 && hex_only.chars().all(|c| c.is_ascii_hexdigit()) {
            let bytes = decode_hex_32(&hex_only)?;
            return Ok((bytes, format_ssh_sha256_fingerprint(&bytes)));
        }
        let unpadded = rest.trim_end_matches('=');
        let decoded = STANDARD_NO_PAD
            .decode(unpadded.as_bytes())
            .map_err(|_| {
                "Invalid SSH host key pin (expected 'SHA256:<base64>' or 64 hex chars).".to_string()
            })?;
        if decoded.len() != 32 {
            return Err(format!(
                "Invalid SSH host key pin length ({} bytes; expected 32-byte SHA-256).",
                decoded.len()
            ));
        }
        let mut out = [0u8; 32];
        out.copy_from_slice(&decoded);
        return Ok((out, format_ssh_sha256_fingerprint(&out)));
    }

    // 2. Bare 64-hex (with optional `:` separators)
    let hex_only: String = trimmed.chars().filter(|&c| c != ':').collect();
    if hex_only.len() == 64 && hex_only.chars().all(|c| c.is_ascii_hexdigit()) {
        let bytes = decode_hex_32(&hex_only)?;
        return Ok((bytes, format_ssh_sha256_fingerprint(&bytes)));
    }

    Err("Invalid SSH host key pin (expected 'SHA256:<base64>' or 64 hex chars).".into())
}

pub fn format_ssh_sha256_fingerprint(digest: &[u8; 32]) -> String {
    format!("SHA256:{}", STANDARD_NO_PAD.encode(digest))
}

fn decode_hex_32(hex: &str) -> Result<[u8; 32], String> {
    let mut out = [0u8; 32];
    let (chunks, rem) = hex.as_bytes().as_chunks::<2>();
    if !rem.is_empty() || chunks.len() != 32 {
        return Err("Invalid hex length in SSH host key pin.".into());
    }
    for (idx, chunk) in chunks.iter().enumerate() {
        let hi = (chunk[0] as char)
            .to_digit(16)
            .ok_or_else(|| "Invalid hex character in SSH host key pin.".to_string())?;
        let lo = (chunk[1] as char)
            .to_digit(16)
            .ok_or_else(|| "Invalid hex character in SSH host key pin.".to_string())?;
        out[idx] = ((hi << 4) | lo) as u8;
    }
    Ok(out)
}

fn clean_hostname(raw: &str) -> String {
    let trimmed = raw.trim();
    trimmed
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(trimmed)
        .to_string()
}

fn format_host_port(clean_host: &str, port: u16) -> String {
    match clean_host.parse::<IpAddr>() {
        Ok(ip) => SocketAddr::new(ip, port).to_string(),
        Err(_) if clean_host.contains(':') => format!("[{clean_host}]:{port}"),
        Err(_) => format!("{clean_host}:{port}"),
    }
}

fn effective_host_port(host: &HostConfig) -> u16 {
    if host.port != 0 {
        return host.port;
    }
    match host.protocol {
        HostProtocol::Native => NATIVE_DEFAULT_PORT,
        HostProtocol::Rdp | HostProtocol::Sandbox => 3389,
        HostProtocol::Vnc => 5900,
    }
}

fn validate_ssh_config(cfg: &SshTunnelConfig) -> Result<(String, u16, String), String> {
    let jump_host = clean_hostname(&cfg.jump_host);
    if jump_host.is_empty() || jump_host.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("Invalid SSH jump host address.".into());
    }
    let jump_port = if cfg.jump_port == 0 { 22 } else { cfg.jump_port };
    let username = cfg.username.trim().to_string();
    if username.is_empty() || username.chars().any(char::is_control) {
        return Err("Invalid SSH username (required for SSH jump host).".into());
    }
    Ok((jump_host, jump_port, username))
}

fn public_key_sha256_bytes(key: &PublicKey) -> Result<[u8; 32], String> {
    let fp = key.fingerprint(HashAlg::Sha256);
    let raw = fp.as_bytes();
    if raw.len() != 32 {
        return Err("Unexpected SSH host key SHA-256 digest length.".into());
    }
    let mut out = [0u8; 32];
    out.copy_from_slice(raw);
    Ok(out)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KnownHostCheck {
    Matched,
    Unknown,
    Mismatch { line: usize },
    Revoked { line: usize },
}

/// Checks an SSH server public key against an OpenSSH `known_hosts` file with constant-time
/// SHA-256 fingerprint comparison, supporting plain hosts, `[host]:port`, comma-separated host
/// lists, `@revoked` markers, and OpenSSH `|1|salt|hmac` hashed hostnames.
pub fn check_known_hosts_file(
    host: &str,
    port: u16,
    presented_digest: &[u8; 32],
    path: &Path,
) -> Result<KnownHostCheck, String> {
    let file = match File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(KnownHostCheck::Unknown),
        Err(e) => {
            return Err(format!(
                "Could not read SSH known_hosts file {}: {e}",
                path.display()
            ));
        }
    };
    let reader = BufReader::new(file.take(MAX_KNOWN_HOSTS_BYTES));
    let clean_host = clean_hostname(host).to_ascii_lowercase();
    let host_port_token = if port == 22 {
        clean_host.clone()
    } else {
        format!("[{clean_host}]:{port}")
    };

    let mut matched_valid = false;
    let mut first_mismatch_line: Option<usize> = None;

    for (idx, line_res) in reader.lines().enumerate() {
        let line_no = idx + 1;
        let Ok(line) = line_res else {
            break;
        };
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let Some(first) = parts.next() else {
            continue;
        };

        let (is_revoked, hosts_field) = if first == "@revoked" {
            let Some(hf) = parts.next() else {
                continue;
            };
            (true, hf)
        } else if first.starts_with('@') {
            // Skip `@cert-authority` or future markers (fail-closed)
            continue;
        } else {
            (false, first)
        };

        let Some(_key_type) = parts.next() else {
            continue;
        };
        let Some(key_b64) = parts.next() else {
            continue;
        };

        if !known_hosts_pattern_matches(&host_port_token, &clean_host, port, hosts_field) {
            continue;
        }

        let Ok(recorded_key) = russh::keys::parse_public_key_base64(key_b64) else {
            // Skip unsupported/unparseable key lines (e.g. sk-ssh-* hardware keys)
            continue;
        };
        let Ok(recorded_digest) = public_key_sha256_bytes(&recorded_key) else {
            continue;
        };

        let equal = bool::from(presented_digest.ct_eq(&recorded_digest));
        if is_revoked {
            if equal {
                return Ok(KnownHostCheck::Revoked { line: line_no });
            }
            continue;
        }

        if equal {
            matched_valid = true;
        } else if first_mismatch_line.is_none() {
            first_mismatch_line = Some(line_no);
        }
    }

    if matched_valid {
        Ok(KnownHostCheck::Matched)
    } else if let Some(line) = first_mismatch_line {
        Ok(KnownHostCheck::Mismatch { line })
    } else {
        Ok(KnownHostCheck::Unknown)
    }
}

fn known_hosts_pattern_matches(
    host_port_token: &str,
    clean_host_lower: &str,
    port: u16,
    pattern_list: &str,
) -> bool {
    let mut matched_positive = false;
    for raw_entry in pattern_list.split(',') {
        let entry = raw_entry.trim();
        if entry.is_empty() {
            continue;
        }
        let (negated, pat) = match entry.strip_prefix('!') {
            Some(rest) => (true, rest),
            None => (false, entry),
        };
        let hits = if pat.starts_with("|1|") {
            match_openssh_hashed_host(host_port_token, pat)
                || (port == 22 && match_openssh_hashed_host(clean_host_lower, pat))
        } else {
            let pat_lower = pat.to_ascii_lowercase();
            pat_lower == host_port_token
                || (port == 22 && pat_lower == format!("[{clean_host_lower}]:22"))
        };
        if hits {
            if negated {
                return false;
            }
            matched_positive = true;
        }
    }
    matched_positive
}

/// Matches an OpenSSH `known_hosts` `|1|<base64-salt>|<base64-hmac-sha1>` hashed hostname entry.
fn match_openssh_hashed_host(host_token: &str, entry: &str) -> bool {
    let mut parts = entry.split('|');
    if parts.next() != Some("") || parts.next() != Some("1") {
        return false;
    }
    let Some(salt_b64) = parts.next() else {
        return false;
    };
    let Some(hash_b64) = parts.next() else {
        return false;
    };
    if parts.next().is_some() {
        return false;
    }
    let Ok(salt) = STANDARD.decode(salt_b64.as_bytes()) else {
        return false;
    };
    let Ok(expected) = STANDARD.decode(hash_b64.as_bytes()) else {
        return false;
    };
    if expected.len() != 20 {
        return false;
    }
    let actual = hmac_sha1_legacy(&salt, host_token.as_bytes());
    bool::from(actual.ct_eq(expected.as_slice()))
}

/// Pure-Rust RFC 2104 HMAC-SHA1 strictly for matching legacy OpenSSH `|1|salt|hash` `known_hosts`
/// hostname entries (never used for cryptographic protection or authentication).
fn hmac_sha1_legacy(key: &[u8], msg: &[u8]) -> [u8; 20] {
    let mut key_block = [0u8; 64];
    if key.len() > 64 {
        let hashed = sha1_legacy(key);
        key_block[..20].copy_from_slice(&hashed);
    } else {
        key_block[..key.len()].copy_from_slice(key);
    }
    let mut ipad = [0x36u8; 64];
    let mut opad = [0x5cu8; 64];
    for i in 0..64 {
        ipad[i] ^= key_block[i];
        opad[i] ^= key_block[i];
    }
    let mut inner = Vec::with_capacity(64 + msg.len());
    inner.extend_from_slice(&ipad);
    inner.extend_from_slice(msg);
    let inner_hash = sha1_legacy(&inner);

    let mut outer = [0u8; 84];
    outer[..64].copy_from_slice(&opad);
    outer[64..].copy_from_slice(&inner_hash);
    sha1_legacy(&outer)
}

/// Minimal pure-Rust RFC 3174 SHA-1 strictly for OpenSSH `known_hosts` `|1|` hostname hashing.
fn sha1_legacy(data: &[u8]) -> [u8; 20] {
    let mut h0: u32 = 0x6745_2301;
    let mut h1: u32 = 0xEFCD_AB89;
    let mut h2: u32 = 0x98BA_DCFE;
    let mut h3: u32 = 0x1032_5476;
    let mut h4: u32 = 0xC3D2_E1F0;

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity((data.len() + 9 + 63) & !63);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in padded.as_chunks::<64>().0 {
        let mut w = [0u32; 80];
        for (i, word) in chunk.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*word);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h0, h1, h2, h3, h4);
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h0 = h0.wrapping_add(a);
        h1 = h1.wrapping_add(b);
        h2 = h2.wrapping_add(c);
        h3 = h3.wrapping_add(d);
        h4 = h4.wrapping_add(e);
    }

    let mut out = [0u8; 20];
    out[0..4].copy_from_slice(&h0.to_be_bytes());
    out[4..8].copy_from_slice(&h1.to_be_bytes());
    out[8..12].copy_from_slice(&h2.to_be_bytes());
    out[12..16].copy_from_slice(&h3.to_be_bytes());
    out[16..20].copy_from_slice(&h4.to_be_bytes());
    out
}

fn default_known_hosts_path() -> Option<PathBuf> {
    dirs::home_dir().map(|h| h.join(".ssh").join("known_hosts"))
}

fn expand_tilde_path(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed
        .strip_prefix("~/")
        .or_else(|| trimmed.strip_prefix("~\\"))
        && let Some(home) = dirs::home_dir()
    {
        return home.join(rest);
    }
    PathBuf::from(trimmed)
}

/// Safely decodes an in-memory OpenSSH/PEM/PKCS#8/PPK private key string (e.g. loaded from iOS
/// Keychain or Android Keystore) while enforcing the 1 MiB ceiling and zeroizing temporary copies.
pub fn decode_ssh_private_key_pem(
    raw_pem: &str,
    passphrase: Option<&str>,
) -> Result<russh::keys::PrivateKey, String> {
    if raw_pem.trim().is_empty() {
        return Err("SSH private key PEM is empty.".into());
    }
    if raw_pem.len() as u64 > MAX_SSH_PRIVATE_KEY_BYTES {
        return Err("SSH private key exceeds maximum supported size (1 MiB).".into());
    }
    let key_text = Zeroizing::new(raw_pem.to_string());
    let pass_opt = passphrase.filter(|p| !p.is_empty());
    russh::keys::decode_secret_key(&key_text, pass_opt).map_err(|err| match err {
        russh::keys::Error::KeyIsEncrypted => {
            "SSH private key is encrypted — enter the key passphrase.".to_string()
        }
        other => format!("Invalid SSH private key or wrong key passphrase: {other}"),
    })
}

/// Safely loads and decodes an OpenSSH/PEM/PKCS#8/PPK private key file, rejecting symlinks,
/// NTFS junctions, non-regular files, and oversized files (> 1 MiB).
pub fn load_ssh_private_key_safe(
    raw_path: &str,
    passphrase: Option<&str>,
) -> Result<russh::keys::PrivateKey, String> {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() {
        return Err("SSH private key path is required for Private Key authentication.".into());
    }
    let path = expand_tilde_path(trimmed);
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        validate_dir_chain_no_disallowed_reparse(parent)?;
    }
    let meta = std::fs::symlink_metadata(&path)
        .map_err(|e| format!("SSH private key not found or inaccessible ({}): {e}", path.display()))?;
    if is_disallowed_reparse_path(&path).unwrap_or(true) || !meta.is_file() {
        return Err(
            "Refusing to load SSH private key from a symlink, junction, or non-regular file."
                .into(),
        );
    }
    if meta.len() > MAX_SSH_PRIVATE_KEY_BYTES {
        return Err("SSH private key file exceeds maximum supported size (1 MiB).".into());
    }
    let file = File::open(&path)
        .map_err(|e| format!("Could not open SSH private key {}: {e}", path.display()))?;
    let mut raw_bytes = Zeroizing::new(Vec::with_capacity(
        meta.len().min(MAX_SSH_PRIVATE_KEY_BYTES) as usize,
    ));
    file.take(MAX_SSH_PRIVATE_KEY_BYTES + 1)
        .read_to_end(&mut raw_bytes)
        .map_err(|e| format!("Failed reading SSH private key: {e}"))?;
    if raw_bytes.len() as u64 > MAX_SSH_PRIVATE_KEY_BYTES {
        return Err("SSH private key file exceeds maximum supported size (1 MiB).".into());
    }
    let key_text = Zeroizing::new(
        String::from_utf8(std::mem::take(&mut *raw_bytes))
            .map_err(|_| "SSH private key file is not valid UTF-8 PEM/OpenSSH text.".to_string())?,
    );
    decode_ssh_private_key_pem(&key_text, passphrase)
}

struct VerifiedSshClientHandler {
    jump_host: String,
    jump_port: u16,
    pinned_host_key: Option<([u8; 32], String)>,
    use_known_hosts: bool,
    known_hosts_path: Option<PathBuf>,
    rejection_reason: Arc<Mutex<Option<String>>>,
}

impl VerifiedSshClientHandler {
    fn set_rejection(&self, msg: String) {
        if let Ok(mut guard) = self.rejection_reason.lock() {
            *guard = Some(msg);
        }
    }
}

impl russh::client::Handler for VerifiedSshClientHandler {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        server_public_key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        let key = match server_public_key {
            PublicKeyOrCertificate::PublicKey { key, .. } => key,
            PublicKeyOrCertificate::Certificate(_) => {
                self.set_rejection(format!(
                    "SSH host key mismatch for {}:{} — server presented an OpenSSH host certificate, which is not supported by fingerprint pinning.",
                    self.jump_host, self.jump_port
                ));
                return Ok(false);
            }
        };

        let digest = match public_key_sha256_bytes(key) {
            Ok(d) => d,
            Err(e) => {
                self.set_rejection(format!("Invalid SSH host key presented by server: {e}"));
                return Ok(false);
            }
        };
        let actual_fp = format_ssh_sha256_fingerprint(&digest);
        let key_alg = key.algorithm().as_str().to_string();
        let target_label = format_host_port(&self.jump_host, self.jump_port);

        // 1. Authoritative pinned SHA-256 host key check (constant-time)
        if let Some((expected_digest, expected_fp)) = &self.pinned_host_key {
            if bool::from(digest.ct_eq(expected_digest)) {
                return Ok(true);
            }
            self.set_rejection(format!(
                "SSH host key mismatch for {target_label} (possible MITM) — server presented {actual_fp} ({key_alg}), expected {expected_fp}."
            ));
            return Ok(false);
        }

        // 2. Fallback to ~/.ssh/known_hosts when enabled (run disk I/O on spawn_blocking)
        if self.use_known_hosts {
            let Some(kh_path) = self
                .known_hosts_path
                .clone()
                .or_else(default_known_hosts_path)
            else {
                self.set_rejection(format!(
                    "Unknown SSH host key for {target_label} ({key_alg} {actual_fp}) — home directory unavailable for ~/.ssh/known_hosts. Pin the fingerprint in Host settings."
                ));
                return Ok(false);
            };
            let jhost = self.jump_host.clone();
            let jport = self.jump_port;
            let kh_res = tokio::task::spawn_blocking(move || {
                check_known_hosts_file(&jhost, jport, &digest, &kh_path)
            })
            .await
            .map_err(|e| format!("known_hosts worker failed: {e}"))
            .and_then(|r| r);
            match kh_res {
                Ok(KnownHostCheck::Matched) => return Ok(true),
                Ok(KnownHostCheck::Revoked { line }) => {
                    self.set_rejection(format!(
                        "SSH host key mismatch for {target_label} — server key {actual_fp} ({key_alg}) is marked @revoked in ~/.ssh/known_hosts (line {line})."
                    ));
                    return Ok(false);
                }
                Ok(KnownHostCheck::Mismatch { line }) => {
                    self.set_rejection(format!(
                        "SSH host key mismatch for {target_label} (possible MITM) — server presented {actual_fp} ({key_alg}), which differs from ~/.ssh/known_hosts (line {line})."
                    ));
                    return Ok(false);
                }
                Ok(KnownHostCheck::Unknown) => {
                    self.set_rejection(format!(
                        "Unknown SSH host key for {target_label} ({key_alg} {actual_fp}). Click 'Probe & Pin' in Host settings or add it to ~/.ssh/known_hosts."
                    ));
                    return Ok(false);
                }
                Err(e) => {
                    self.set_rejection(format!(
                        "SSH host key verification failed for {target_label}: {e}"
                    ));
                    return Ok(false);
                }
            }
        }

        // 3. Fail closed: neither pinned nor known_hosts enabled
        self.set_rejection(format!(
            "Unknown SSH host key for {target_label} ({key_alg} {actual_fp}). Pin the host key SHA-256 fingerprint or enable ~/.ssh/known_hosts."
        ));
        Ok(false)
    }
}

struct ProbeHostKeyHandler {
    jump_host: String,
    jump_port: u16,
    captured: Arc<Mutex<Option<SshHostKeyProbe>>>,
    rejection_note: Arc<Mutex<Option<String>>>,
}

impl russh::client::Handler for ProbeHostKeyHandler {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        server_public_key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        match server_public_key {
            PublicKeyOrCertificate::PublicKey { key, .. } => {
                if let Ok(digest) = public_key_sha256_bytes(key)
                    && let Ok(mut guard) = self.captured.lock()
                {
                    *guard = Some(SshHostKeyProbe {
                        jump_host: self.jump_host.clone(),
                        jump_port: self.jump_port,
                        algorithm: key.algorithm().as_str().to_string(),
                        fingerprint_sha256: format_ssh_sha256_fingerprint(&digest),
                    });
                }
            }
            PublicKeyOrCertificate::Certificate(_) => {
                if let Ok(mut guard) = self.rejection_note.lock() {
                    *guard = Some(
                        "SSH server presented a host certificate; standard public host key required for fingerprint pinning."
                            .into(),
                    );
                }
            }
        }
        // Always abort immediately after capturing the host key — never authenticate during probe.
        Ok(false)
    }
}

fn build_russh_client_config() -> Arc<russh::client::Config> {
    let mut cfg = russh::client::Config::default();
    cfg.nodelay = true;
    cfg.inactivity_timeout = None;
    cfg.keepalive_interval = Some(Duration::from_secs(20));
    cfg.keepalive_max = 3;
    cfg.window_size = 4 * 1024 * 1024;
    cfg.maximum_packet_size = 32768;
    Arc::new(cfg)
}

/// Connects to an SSH jump host strictly to inspect and return its presented host key algorithm
/// and canonical `SHA256:<base64>` fingerprint, disconnecting immediately before authentication.
pub async fn probe_ssh_host_key(
    jump_host: &str,
    jump_port: u16,
    timeout: Duration,
) -> Result<SshHostKeyProbe, String> {
    let clean_jump = clean_hostname(jump_host);
    if clean_jump.is_empty() || clean_jump.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("Jump host address is required.".into());
    }
    let port = if jump_port == 0 { 22 } else { jump_port };
    let addr = format_host_port(&clean_jump, port);

    let captured: Arc<Mutex<Option<SshHostKeyProbe>>> = Arc::new(Mutex::new(None));
    let rejection_note: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let handler = ProbeHostKeyHandler {
        jump_host: clean_jump.clone(),
        jump_port: port,
        captured: captured.clone(),
        rejection_note: rejection_note.clone(),
    };

    let fut = async {
        let tcp = TcpStream::connect(&addr)
            .await
            .map_err(|e| format!("Failed connecting to SSH jump host {addr}: {e}"))?;
        let _ = tcp.set_nodelay(true);

        let cfg = build_russh_client_config();
        let res = russh::client::connect_stream(cfg, tcp, handler).await;
        if let Ok(ref handle) = res {
            let _ = handle
                .disconnect(russh::Disconnect::ByApplication, "probe complete", "en")
                .await;
        }
        if let Some(probe) = captured.lock().ok().and_then(|mut g| g.take()) {
            return Ok(probe);
        }
        if let Some(note) = rejection_note.lock().ok().and_then(|mut g| g.take()) {
            return Err(note);
        }
        match res {
            Err(err) => Err(format!("SSH host key probe failed for {addr}: {err}")),
            Ok(_) => Err(format!("SSH jump host {addr} did not present a host key.")),
        }
    };

    tokio::time::timeout(timeout, fut)
        .await
        .map_err(|_| format!("Timed out probing SSH host key on {addr}"))?
}

/// Opens an authenticated in-process SSH `direct-tcpip` tunnel to `(target_host, target_port)`
/// via `ssh_cfg` with optional `known_hosts_override` (used by unit/integration tests).
pub async fn open_ssh_tunnel_with_known_hosts(
    ssh_cfg: &SshTunnelConfig,
    target_host: &str,
    target_port: u16,
    timeout: Duration,
    known_hosts_override: Option<PathBuf>,
) -> Result<SshTunnelStream, String> {
    let (jump_host, jump_port, username) = validate_ssh_config(ssh_cfg)?;
    let clean_target = clean_hostname(target_host);
    if clean_target.is_empty() {
        return Err("Target host address is required for SSH tunnel forwarding.".into());
    }
    if target_port == 0 {
        return Err("Target port must be greater than 0 for SSH tunnel forwarding.".into());
    }

    let pinned_host_key = match ssh_cfg.pinned_host_key_sha256.as_deref() {
        Some(raw) if !raw.trim().is_empty() => Some(parse_and_normalize_ssh_host_key_pin(raw)?),
        _ => None,
    };

    // Load private key off the async executor before initiating network handshake.
    let loaded_key = match ssh_cfg.auth_method {
        SshAuthMethod::PrivateKey => {
            let key_pem = ssh_cfg
                .private_key_pem
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .map(|s| Zeroizing::new(s.to_string()));
            let key_path = ssh_cfg.private_key_path.clone().unwrap_or_default();
            let key_pass = ssh_cfg.key_passphrase.clone().map(Zeroizing::new);
            let key = tokio::task::spawn_blocking(move || {
                let pass = key_pass.as_deref().map(String::as_str);
                if let Some(pem) = key_pem {
                    decode_ssh_private_key_pem(pem.as_str(), pass)
                } else {
                    load_ssh_private_key_safe(&key_path, pass)
                }
            })
            .await
            .map_err(|e| format!("SSH key loader worker failed: {e}"))??;
            Some(Arc::new(key))
        }
        SshAuthMethod::Password => {
            if ssh_cfg
                .password
                .as_deref()
                .is_none_or(|p| p.is_empty())
            {
                return Err(
                    "Invalid SSH credentials — password is required for SSH Password authentication."
                        .into(),
                );
            }
            None
        }
    };

    let jump_addr = format_host_port(&jump_host, jump_port);
    let rejection_reason: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let handler = VerifiedSshClientHandler {
        jump_host: jump_host.clone(),
        jump_port,
        pinned_host_key,
        use_known_hosts: ssh_cfg.use_known_hosts,
        known_hosts_path: known_hosts_override,
        rejection_reason: rejection_reason.clone(),
    };

    let connect_fut = async {
        let tcp = TcpStream::connect(&jump_addr)
            .await
            .map_err(|e| format!("Failed connecting to SSH jump host {jump_addr}: {e}"))?;
        let _ = tcp.set_nodelay(true);

        let cfg = build_russh_client_config();
        let mut handle = match russh::client::connect_stream(cfg, tcp, handler).await {
            Ok(h) => h,
            Err(err) => {
                if let Some(reason) = rejection_reason.lock().ok().and_then(|mut g| g.take()) {
                    return Err(reason);
                }
                return Err(format!("SSH handshake failed with {jump_addr}: {err}"));
            }
        };

        let auth_result = match ssh_cfg.auth_method {
            SshAuthMethod::PrivateKey => {
                let key = loaded_key.expect("private key loaded above");
                let rsa_hash = if key.algorithm().is_rsa() {
                    match handle.best_supported_rsa_hash().await {
                        Ok(Some(explicit)) => explicit,
                        _ => Some(HashAlg::Sha256),
                    }
                } else {
                    None
                };
                let key_with_alg = PrivateKeyWithHashAlg::new(key, rsa_hash);
                handle
                    .authenticate_publickey(&username, key_with_alg)
                    .await
                    .map_err(|e| {
                        format!(
                            "SSH authentication failed for user '{username}' on {jump_addr}: {e}"
                        )
                    })?
            }
            SshAuthMethod::Password => {
                let pw = Zeroizing::new(ssh_cfg.password.clone().unwrap_or_default());
                handle
                    .authenticate_password(&username, pw.as_str())
                    .await
                    .map_err(|e| {
                        format!(
                            "SSH authentication failed for user '{username}' on {jump_addr}: {e}"
                        )
                    })?
            }
        };

        if !matches!(auth_result, AuthResult::Success) {
            let _ = handle
                .disconnect(russh::Disconnect::ByApplication, "auth rejected", "en")
                .await;
            let method_lbl = match ssh_cfg.auth_method {
                SshAuthMethod::PrivateKey => "public key rejected",
                SshAuthMethod::Password => "password rejected",
            };
            return Err(format!(
                "SSH authentication failed for user '{username}' on {jump_addr} ({method_lbl})."
            ));
        }

        let channel = match handle
            .channel_open_direct_tcpip(&clean_target, u32::from(target_port), "127.0.0.1", 0)
            .await
        {
            Ok(ch) => ch,
            Err(e) => {
                let _ = handle
                    .disconnect(russh::Disconnect::ByApplication, "channel open failed", "en")
                    .await;
                return Err(format!(
                    "SSH jump host {jump_addr} refused forwarding to {clean_target}:{target_port}: {e}"
                ));
            }
        };

        let (client_duplex, mut tunnel_duplex) = tokio::io::duplex(SSH_DUPLEX_BUFFER_BYTES);
        let mut channel_stream = channel.into_stream();
        let (shutdown_tx, mut shutdown_rx) = oneshot::channel::<()>();

        tokio::spawn(async move {
            tokio::select! {
                _ = tokio::io::copy_bidirectional(&mut tunnel_duplex, &mut channel_stream) => {}
                _ = &mut shutdown_rx => {}
            }
            drop(channel_stream);
            drop(tunnel_duplex);
            let _ = tokio::time::timeout(
                Duration::from_millis(500),
                handle.disconnect(russh::Disconnect::ByApplication, "tunnel closed", "en"),
            )
            .await;
        });

        Ok(SshTunnelStream {
            duplex: client_duplex,
            shutdown_tx: Some(shutdown_tx),
        })
    };

    tokio::time::timeout(timeout, connect_fut)
        .await
        .map_err(|_| {
            format!(
                "Timed out establishing SSH tunnel via {jump_addr} to {clean_target}:{target_port}"
            )
        })?
}

/// Connects to `host` either directly via TCP or transparently through its configured SSH jump
/// host (`direct-tcpip`), returning an async stream ready for Versyx Native TLS 1.3, Direct RDP,
/// or Direct VNC.
pub async fn connect_host_transport(
    host: &HostConfig,
    timeout: Duration,
) -> Result<TransportStream, String> {
    let port = effective_host_port(host);
    let clean_target = clean_hostname(&host.hostname);
    if clean_target.is_empty() {
        return Err("Host address is empty.".into());
    }

    if let Some(ref ssh_cfg) = host.ssh_tunnel
        && ssh_cfg.enabled
    {
        let stream =
            open_ssh_tunnel_with_known_hosts(ssh_cfg, &clean_target, port, timeout, None).await?;
        return Ok(TransportStream::Ssh(stream));
    }

    let addr = format_host_port(&clean_target, port);
    let tcp = tokio::time::timeout(timeout, TcpStream::connect(&addr))
        .await
        .map_err(|_| format!("Timed out connecting to {addr}"))?
        .map_err(|e| format!("Failed connecting to {addr}: {e}"))?;
    let _ = tcp.set_nodelay(true);
    Ok(TransportStream::Tcp(tcp))
}

/// Probes reachability of `host` over its configured transport (direct TCP or full SSH jump-host
/// `direct-tcpip` channel open), returning `(reachable, latency_ms, error)`.
pub async fn probe_host_transport(
    host: &HostConfig,
    timeout: Duration,
) -> (bool, Option<u64>, Option<String>) {
    let started = Instant::now();
    match connect_host_transport(host, timeout).await {
        Ok(stream) => {
            let elapsed = started.elapsed().as_millis() as u64;
            drop(stream);
            (true, Some(elapsed), None)
        }
        Err(err) => (false, None, Some(err)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn ssh_pin_normalization_accepts_openssh_base64_and_hex() {
        let digest = [0xABu8; 32];
        let b64_no_pad = format!("SHA256:{}", STANDARD_NO_PAD.encode(digest));
        let b64_padded = format!("sha256:{}", STANDARD.encode(digest));
        let hex_plain = "ab".repeat(32);
        let hex_colon = vec!["AB"; 32].join(":");

        for candidate in [&b64_no_pad, &b64_padded, &hex_plain, &hex_colon] {
            let (parsed, canon) = parse_and_normalize_ssh_host_key_pin(candidate).unwrap();
            assert_eq!(parsed, digest);
            assert_eq!(canon, b64_no_pad);
        }

        assert!(parse_and_normalize_ssh_host_key_pin("").is_err());
        assert!(parse_and_normalize_ssh_host_key_pin("SHA256:not-valid-base64!!!").is_err());
        assert!(parse_and_normalize_ssh_host_key_pin("deadbeef").is_err());
    }

    #[test]
    fn known_hosts_supports_plain_ports_hashed_revoked_and_mismatch() {
        let dir = std::env::temp_dir().join(format!(
            "versyxdesk-known-hosts-test-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        let _ = std::fs::create_dir_all(&dir);
        let kh_path = dir.join("known_hosts");

        let k1_b64 = "AAAAC3NzaC1lZDI1NTE5AAAAIJdD7y3aLq454yWBdwLWbieU1ebz9/cu7/QEXn9OIeZJ";
        let k2_b64 = "AAAAC3NzaC1lZDI1NTE5AAAAILIG2T/B0l0gaqj3puu510tu9N1OkQ4znY3LYuEm5zCF";
        let k3_b64 = "AAAAC3NzaC1lZDI1NTE5AAAAIA6rWI3G1sz07DnfFlrouTcysQlj2P+jpNSOEWD9OJ3X";

        {
            let mut f = File::create(&kh_path).unwrap();
            writeln!(f, "# comment line").unwrap();
            writeln!(f, "[bastion.example]:2222 ssh-ed25519 {k1_b64}").unwrap();
            writeln!(
                f,
                "|1|O33ESRMWPVkMYIwJ1Uw+n877jTo=|nuuC5vEqXlEZ/8BXQR7m619W6Ak= ssh-ed25519 {k2_b64}"
            )
            .unwrap();
            writeln!(f, "@revoked revoked.example ssh-ed25519 {k3_b64}").unwrap();
            writeln!(f, "multi.example,192.0.2.10\tssh-ed25519\t{k3_b64}").unwrap();
        }

        let d1 = public_key_sha256_bytes(&russh::keys::parse_public_key_base64(k1_b64).unwrap())
            .unwrap();
        let d2 = public_key_sha256_bytes(&russh::keys::parse_public_key_base64(k2_b64).unwrap())
            .unwrap();
        let d3 = public_key_sha256_bytes(&russh::keys::parse_public_key_base64(k3_b64).unwrap())
            .unwrap();

        // Non-standard port matches exact key, rejects wrong key
        assert_eq!(
            check_known_hosts_file("bastion.example", 2222, &d1, &kh_path).unwrap(),
            KnownHostCheck::Matched
        );
        assert!(matches!(
            check_known_hosts_file("bastion.example", 2222, &d2, &kh_path).unwrap(),
            KnownHostCheck::Mismatch { line: 2 }
        ));
        // Wrong port is Unknown (fail-closed)
        assert_eq!(
            check_known_hosts_file("bastion.example", 22, &d1, &kh_path).unwrap(),
            KnownHostCheck::Unknown
        );

        // OpenSSH `|1|` hashed hostname (`example.com` standard test vector)
        assert_eq!(
            check_known_hosts_file("example.com", 22, &d2, &kh_path).unwrap(),
            KnownHostCheck::Matched
        );

        // Comma-separated tab-delimited entry
        assert_eq!(
            check_known_hosts_file("192.0.2.10", 22, &d3, &kh_path).unwrap(),
            KnownHostCheck::Matched
        );

        // @revoked key must fail closed
        assert!(matches!(
            check_known_hosts_file("revoked.example", 22, &d3, &kh_path).unwrap(),
            KnownHostCheck::Revoked { line: 4 }
        ));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_private_key_rejects_oversized_and_missing_files() {
        let dir = std::env::temp_dir().join(format!(
            "versyxdesk-sshkey-test-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        let _ = std::fs::create_dir_all(&dir);

        let huge_path = dir.join("huge.key");
        std::fs::write(&huge_path, vec![b'A'; (MAX_SSH_PRIVATE_KEY_BYTES as usize) + 64]).unwrap();
        let err = load_ssh_private_key_safe(huge_path.to_str().unwrap(), None).unwrap_err();
        assert!(err.contains("maximum supported size"), "got: {err}");

        let missing = dir.join("does_not_exist.key");
        let err = load_ssh_private_key_safe(missing.to_str().unwrap(), None).unwrap_err();
        assert!(err.contains("not found") || err.contains("inaccessible"), "got: {err}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn decode_private_key_pem_handles_plain_encrypted_empty_and_oversized() {
        let mut rng = russh::keys::key::safe_rng();
        let priv_key =
            russh::keys::PrivateKey::random(&mut rng, russh::keys::Algorithm::Ed25519).unwrap();
        let pem = priv_key
            .to_openssh(russh::keys::ssh_key::LineEnding::LF)
            .unwrap();
        let decoded = decode_ssh_private_key_pem(pem.as_str(), None).unwrap();
        assert_eq!(decoded.public_key(), priv_key.public_key());

        let encrypted = priv_key.encrypt(&mut rng, "mobile-pass-123").unwrap();
        let enc_pem = encrypted
            .to_openssh(russh::keys::ssh_key::LineEnding::LF)
            .unwrap();
        let err_missing_pass = decode_ssh_private_key_pem(enc_pem.as_str(), None).unwrap_err();
        assert!(err_missing_pass.contains("encrypted"), "got: {err_missing_pass}");
        let decoded_enc =
            decode_ssh_private_key_pem(enc_pem.as_str(), Some("mobile-pass-123")).unwrap();
        assert_eq!(decoded_enc.public_key(), priv_key.public_key());

        assert!(decode_ssh_private_key_pem("   ", None).is_err());
        let huge = "A".repeat((MAX_SSH_PRIVATE_KEY_BYTES as usize) + 16);
        let err_huge = decode_ssh_private_key_pem(&huge, None).unwrap_err();
        assert!(err_huge.contains("maximum supported size"), "got: {err_huge}");
    }
}
