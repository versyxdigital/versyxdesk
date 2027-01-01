use crate::desktop::native_proto::{NATIVE_DEFAULT_PORT, TokenRole};
use serde::{Deserialize, Serialize};
use socket2::{Domain, Protocol, Socket, Type};
use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};
use subtle::ConstantTimeEq;
use tokio::io::AsyncReadExt;
use tokio::net::TcpStream;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use url::{Url, form_urlencoded};

pub const MDNS_MULTICAST_V4: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 251);
pub const MDNS_PORT: u16 = 5353;
pub const MDNS_SERVICE_TYPE: &str = "_versyxdesk._tcp.local.";
pub const MDNS_DNS_SD_ENUM_TYPE: &str = "_services._dns-sd._udp.local.";
pub const MAX_MDNS_PACKET_BYTES: usize = 1500;
/// RFC 6762 §17 allows incoming LAN mDNS datagrams up to 9000 bytes (for example Apple
/// `mDNSResponder` queries carrying Known-Answer Suppression records on busy Wi-Fi networks).
pub const MAX_MDNS_RECV_PACKET_BYTES: usize = 9000;
pub const MAX_PAIRING_URI_BYTES: usize = 2048;
/// Default TLS 1.3 TCP port for the opt-in Mobile AI Co-Pilot Companion Bridge (`versyxdesk://companion`).
pub const COMPANION_DEFAULT_PORT: u16 = 4686;
/// Current schema version carried by `versyxdesk://companion?...&v=1` pairing URIs.
pub const COMPANION_PAIRING_URI_VERSION: u8 = 1;
/// Hard cap on selectable host pairing IP addresses returned by [`enumerate_host_pairing_addresses`].
pub const MAX_PAIRING_ADDRESS_OPTIONS: usize = 8;

const DNS_TYPE_A: u16 = 1;
const DNS_TYPE_PTR: u16 = 12;
const DNS_TYPE_TXT: u16 = 16;
const DNS_TYPE_SRV: u16 = 33;
const DNS_TYPE_ANY: u16 = 255;
const DNS_CLASS_IN: u16 = 1;
const DNS_CLASS_CACHE_FLUSH: u16 = 0x8000;
const DNS_QCLASS_UNICAST_RESPONSE: u16 = 0x8000;
const MAX_DNS_NAME_JUMPS: usize = 16;
const MAX_DNS_NAME_BYTES: usize = 255;
const MAX_DNS_RECORDS_PER_PACKET: usize = 128;
const MAX_DNS_QUESTIONS_PER_PACKET: usize = 64;
const MAX_DISCOVERED_HOSTS: usize = 64;
const MAX_TAILSCALE_PROBE_PEERS: usize = 24;
const MAX_TAILSCALE_CONCURRENT_PROBES: usize = 8;
const MAX_TAILSCALE_STDOUT_BYTES: usize = 4 * 1024 * 1024;
const TAILSCALE_PROBE_TIMEOUT_MS: u64 = 400;
const MAX_CERT_FINGERPRINT_INPUT_BYTES: usize = 128;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn is_bidi_char(c: char) -> bool {
    matches!(
        c,
        '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DiscoverySource {
    Lan,
    Tailscale,
}

/// Candidate VersyxDesk Native host discovered via LAN mDNS (`_versyxdesk._tcp.local.`)
/// or local Tailscale CLI peer status (`tailscale status --json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredHost {
    pub source: DiscoverySource,
    pub name: String,
    pub hostname: String,
    pub ip: String,
    pub port: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cert_fp_prefix: Option<String>,
    /// True when the discovered host advertises QUIC (UDP + TLS 1.3) support (`quic=1`).
    #[serde(default)]
    pub quic_enabled: bool,
    pub online: bool,
    pub host_ready: bool,
}

/// Parsed `versyxdesk://` pairing URI used for zero-typing host setup + pre-auth TLS pinning.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingUri {
    pub host: String,
    pub port: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<String>,
    /// Optional advisory token role hint (`role=`) emitted on scoped/QR pairing links.
    /// Always strictly advisory — the host enforces authoritative scope server-side post-auth.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<TokenRole>,
    /// Optional advisory Unix epoch expiry seconds (`exp=`) emitted on expiring guest links.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at_unix: Option<i64>,
}

impl Default for PairingUri {
    fn default() -> Self {
        Self {
            host: String::new(),
            port: NATIVE_DEFAULT_PORT,
            name: None,
            token: None,
            fingerprint: None,
            role: None,
            expires_at_unix: None,
        }
    }
}

impl std::fmt::Debug for PairingUri {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PairingUri")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("name", &self.name)
            .field("token", &self.token.as_ref().map(|_| "[REDACTED]"))
            .field("fingerprint", &self.fingerprint)
            .field("role", &self.role)
            .field("expires_at_unix", &self.expires_at_unix)
            .finish()
    }
}

/// Network classification for a selectable host/desktop pairing IP address in QR popovers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PairingAddressKind {
    Lan,
    Tailscale,
    Other,
    Loopback,
}

/// Selectable local IP address candidate surfaced in Host Card & Companion Bridge QR popovers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingAddressOption {
    pub ip: String,
    pub kind: PairingAddressKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adapter_label: Option<String>,
}

fn default_companion_uri_version() -> u8 {
    COMPANION_PAIRING_URI_VERSION
}

/// Parsed `versyxdesk://companion?...` pairing URI for the opt-in Mobile AI Co-Pilot Companion
/// Bridge (strict TLS 1.3 + mandatory SHA-256 certificate pin + device token).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompanionPairingUri {
    pub host: String,
    pub port: u16,
    pub fingerprint: String,
    pub token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    #[serde(default = "default_companion_uri_version")]
    pub version: u8,
    #[serde(default)]
    pub tunnel_ssh: bool,
}

impl std::fmt::Debug for CompanionPairingUri {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CompanionPairingUri")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("fingerprint", &self.fingerprint)
            .field("token", &"[REDACTED]")
            .field("name", &self.name)
            .field("device", &self.device)
            .field("version", &self.version)
            .field("tunnel_ssh", &self.tunnel_ssh)
            .finish()
    }
}

/// Unified result of scanning any `versyxdesk://` QR code or pasting any pairing link.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum VersyxPairingUri {
    Host(PairingUri),
    Companion(CompanionPairingUri),
}

/// Metadata advertised by `versyxdesk-host` over LAN mDNS (`_versyxdesk._tcp.local.`).
/// Intentionally excludes access tokens, monitor lists, and OS credentials.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MdnsServiceRecord {
    pub instance_name: String,
    pub hostname_local: String,
    pub ip: Ipv4Addr,
    pub port: u16,
    pub host_version: String,
    pub cert_fp_prefix: String,
    pub quic_enabled: bool,
}

/// Summary of a parsed mDNS query targeting `_versyxdesk._tcp.local.`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MdnsQueryMatch {
    pub wants_service_record: bool,
    pub wants_service_enum: bool,
    pub unicast_requested: bool,
}

fn strip_control_and_bidi(raw: &str, max_chars: usize) -> Option<String> {
    let filtered: String = raw
        .chars()
        .filter(|c| !c.is_control() && !is_bidi_char(*c))
        .collect();
    let cleaned: String = filtered.trim().chars().take(max_chars).collect();
    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned)
    }
}

fn sanitize_version_tag(raw: &str) -> Option<String> {
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+' | '_'))
        .take(32)
        .collect();
    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned)
    }
}

/// Normalizes a SHA-256 certificate fingerprint into canonical 64-char lowercase hex.
/// Accepts optional colons (`AA:BB:...`) and ASCII spaces `' '`; rejects control chars, BiDi chars,
/// newlines/tabs, and any other input.
pub fn normalize_cert_fingerprint_hex(raw: &str) -> Option<String> {
    if raw.len() > MAX_CERT_FINGERPRINT_INPUT_BYTES {
        return None;
    }
    let mut hex = String::with_capacity(64);
    for ch in raw.chars() {
        if ch == ':' || ch == ' ' {
            continue;
        }
        if !ch.is_ascii_hexdigit() {
            return None;
        }
        hex.push(ch.to_ascii_lowercase());
    }
    if hex.len() == 64 { Some(hex) } else { None }
}

/// Parses a 64-char hex (or colon-separated) SHA-256 certificate fingerprint into raw bytes.
pub fn parse_cert_fingerprint_bytes(raw: &str) -> Option<[u8; 32]> {
    let hex = normalize_cert_fingerprint_hex(raw)?;
    let bytes = hex.as_bytes();
    let mut out = [0u8; 32];
    for (idx, chunk) in bytes.as_chunks::<2>().0.iter().enumerate() {
        let hi = hex_nibble(chunk[0])?;
        let lo = hex_nibble(chunk[1])?;
        out[idx] = (hi << 4) | lo;
    }
    Some(out)
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Formats a normalized 64-char SHA-256 hex fingerprint as uppercase colon pairs (`AA:BB:...`).
pub fn format_cert_fingerprint_colon(raw: &str) -> Option<String> {
    let hex = normalize_cert_fingerprint_hex(raw)?;
    let upper = hex.to_ascii_uppercase();
    let mut out = String::with_capacity(95);
    for (i, chunk) in upper.as_bytes().as_chunks::<2>().0.iter().enumerate() {
        if i > 0 {
            out.push(':');
        }
        out.push(chunk[0] as char);
        out.push(chunk[1] as char);
    }
    Some(out)
}

/// Formats a short 16-hex-char fingerprint prefix (e.g. `AABB:CCDD:EEFF:0011`) for compact UI badges
/// or mDNS TXT `fp=` hints.
pub fn format_short_fingerprint(raw: &str) -> Option<String> {
    if raw.len() > MAX_CERT_FINGERPRINT_INPUT_BYTES {
        return None;
    }
    let cleaned: String = raw
        .chars()
        .filter(|c| *c != ':' && *c != ' ')
        .collect();
    if cleaned.len() < 8 || cleaned.len() > 64 || !cleaned.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let prefix: String = cleaned.chars().take(16).collect::<String>().to_ascii_uppercase();
    let mut out = String::with_capacity(prefix.len() + 3);
    for (i, ch) in prefix.chars().enumerate() {
        if i > 0 && i % 4 == 0 {
            out.push(':');
        }
        out.push(ch);
    }
    Some(out)
}

/// Returns the first 16 lowercase hex characters of a valid 64-hex SHA-256 certificate fingerprint
/// for non-secret mDNS TXT identification (`fp=<16-hex>`).
pub fn cert_fingerprint_prefix16(raw: &str) -> Option<String> {
    let hex = normalize_cert_fingerprint_hex(raw)?;
    Some(hex[..16].to_string())
}

/// Constant-time pre-auth verification of a pinned TLS server certificate SHA-256 fingerprint.
/// Fails closed if the configured pin is malformed or does not match the negotiated peer cert.
pub fn verify_pinned_cert_sha256(
    pinned_hex: &str,
    actual_cert_sha256: &[u8; 32],
) -> Result<(), String> {
    let expected = parse_cert_fingerprint_bytes(pinned_hex).ok_or_else(|| {
        "Invalid pinned TLS certificate fingerprint configured for this host (expected 64 hex characters)."
            .to_string()
    })?;
    if bool::from(expected.ct_eq(actual_cert_sha256)) {
        Ok(())
    } else {
        let actual_hex: String = actual_cert_sha256.iter().map(|b| format!("{b:02x}")).collect();
        let expected_short = format_short_fingerprint(pinned_hex).unwrap_or_default();
        let actual_short = format_short_fingerprint(&actual_hex).unwrap_or_default();
        Err(format!(
            "TLS certificate fingerprint mismatch (possible MITM or reinstalled host certificate): expected {expected_short}, host presented {actual_short}."
        ))
    }
}

fn validate_host_value(raw: &str) -> Result<String, String> {
    if raw.chars().any(|c| c.is_control() || is_bidi_char(c)) {
        return Err("Pairing link contains invalid control or directional characters in host address.".into());
    }
    let trimmed = raw.trim_matches(' ');
    let has_open_bracket = trimmed.starts_with('[');
    let has_close_bracket = trimmed.ends_with(']');
    if has_open_bracket != has_close_bracket {
        return Err("Pairing link contains unbalanced brackets in host address.".into());
    }
    let unbracketed = if has_open_bracket && has_close_bracket {
        &trimmed[1..trimmed.len() - 1]
    } else {
        trimmed
    };
    if unbracketed.is_empty() || unbracketed.len() > 253 {
        return Err("Pairing link is missing a valid host address.".into());
    }
    if has_open_bracket || unbracketed.contains(':') {
        let ipv6 = unbracketed.parse::<Ipv6Addr>().map_err(|_| {
            "Pairing link contains a malformed IPv6 or host:port value in host address.".to_string()
        })?;
        return Ok(ipv6.to_string());
    }
    if let Ok(ipv4) = unbracketed.parse::<Ipv4Addr>() {
        return Ok(ipv4.to_string());
    }
    // Validate RFC 1035 / RFC 1123 ASCII hostname labels (rejects brackets, `%`, spaces, punctuation).
    if unbracketed.starts_with('.') || unbracketed.ends_with('.') {
        return Err("Pairing link hostname cannot start or end with a dot.".into());
    }
    for label in unbracketed.split('.') {
        if label.is_empty()
            || label.len() > 63
            || label.starts_with('-')
            || label.ends_with('-')
            || !label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return Err("Pairing link contains invalid characters in host address.".into());
        }
    }
    Ok(unbracketed.to_string())
}

fn token_role_query_str(role: TokenRole) -> &'static str {
    match role {
        TokenRole::Owner => "owner",
        TokenRole::ViewOnly => "view_only",
        TokenRole::SupportGuest => "support_guest",
        TokenRole::AiAgent => "ai_agent",
        TokenRole::Custom => "custom",
    }
}

fn parse_token_role_query_str(raw: &str) -> Result<TokenRole, String> {
    if raw.chars().any(|c| c.is_control() || is_bidi_char(c)) {
        return Err("Pairing link role contains invalid control or directional characters.".into());
    }
    match raw.trim_matches(' ').to_ascii_lowercase().as_str() {
        "owner" => Ok(TokenRole::Owner),
        "view_only" => Ok(TokenRole::ViewOnly),
        "support_guest" => Ok(TokenRole::SupportGuest),
        "ai_agent" => Ok(TokenRole::AiAgent),
        "custom" => Ok(TokenRole::Custom),
        other => Err(format!("Unsupported token role \"{other}\" in pairing link.")),
    }
}

fn parse_positive_unix_exp(raw: &str) -> Result<i64, String> {
    if raw.chars().any(|c| c.is_control() || is_bidi_char(c)) {
        return Err("Pairing link expiry contains invalid control or directional characters.".into());
    }
    // Reject spaces as well as signs/non-digits (`url::Url::query_pairs()` decodes `+` to `' '`).
    if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!(
            "Invalid expiry timestamp \"{raw}\" in pairing link (expected positive Unix seconds)."
        ));
    }
    let val = raw
        .parse::<i64>()
        .map_err(|_| format!("Invalid expiry timestamp \"{raw}\" in pairing link."))?;
    if val <= 0 {
        return Err("Pairing link expiry timestamp must be a positive Unix epoch.".into());
    }
    Ok(val)
}

/// Formats a `PairingUri` into a canonical `versyxdesk://pair?...` string.
/// Preserves exact legacy `v0.1.10+` byte output whenever `role` and `expires_at_unix` are `None`.
pub fn format_pairing_uri(uri: &PairingUri) -> Result<String, String> {
    let host = validate_host_value(&uri.host)?;
    if uri.port == 0 {
        return Err("Pairing link port must be between 1 and 65535.".into());
    }
    let fp_norm = match uri.fingerprint.as_deref() {
        Some(raw) if !raw.trim_matches(' ').is_empty() => Some(
            normalize_cert_fingerprint_hex(raw)
                .ok_or_else(|| "Invalid TLS certificate fingerprint (expected 64 hex characters).".to_string())?,
        ),
        _ => None,
    };
    if let Some(exp) = uri.expires_at_unix
        && exp <= 0
    {
        return Err("Pairing link expiry timestamp must be a positive Unix epoch.".into());
    }

    let mut qs = form_urlencoded::Serializer::new(String::new());
    qs.append_pair("host", &host);
    qs.append_pair("port", &uri.port.to_string());
    if let Some(name) = uri.name.as_deref().and_then(|s| strip_control_and_bidi(s, 80)) {
        qs.append_pair("name", &name);
    }
    if let Some(raw_tok) = uri.token.as_deref() {
        if raw_tok.chars().any(|c| c.is_control() || is_bidi_char(c)) {
            return Err("Pairing link access token contains invalid control characters.".into());
        }
        let token = raw_tok.trim_matches(' ');
        if token.len() > 256 {
            return Err("Pairing link access token exceeds maximum length.".into());
        }
        if !token.is_empty() {
            qs.append_pair("token", token);
        }
    }
    if let Some(fp) = fp_norm {
        qs.append_pair("fp", &fp);
    }
    if let Some(role) = uri.role {
        qs.append_pair("role", token_role_query_str(role));
    }
    if let Some(exp) = uri.expires_at_unix {
        qs.append_pair("exp", &exp.to_string());
    }
    let built = format!("versyxdesk://pair?{}", qs.finish());
    if built.len() > MAX_PAIRING_URI_BYTES {
        return Err("Pairing link exceeds maximum supported length.".into());
    }
    Ok(built)
}

/// Strictly parses a `versyxdesk://pair?...` or shorthand `versyxdesk://host:port?...` URI.
/// Explicitly rejects `versyxdesk://companion?...` so Companion Bridge links are never misparsed
/// as a DNS hostname.
pub fn parse_pairing_uri(raw: &str) -> Result<PairingUri, String> {
    let trimmed = raw
        .trim_matches(' ')
        .trim_matches(|c| matches!(c, '<' | '>' | '"' | '\''));
    if trimmed.is_empty() {
        return Err("Pairing link is empty.".into());
    }
    if trimmed.len() > MAX_PAIRING_URI_BYTES {
        return Err(format!(
            "Pairing link exceeds maximum length of {MAX_PAIRING_URI_BYTES} bytes."
        ));
    }
    // Reject raw ASCII control chars (\r, \n, \t, etc.) and BiDi controls BEFORE Url::parse,
    // because WHATWG URL parsing silently strips ASCII tabs/newlines.
    if trimmed.chars().any(|c| c.is_control() || is_bidi_char(c)) {
        return Err("Pairing link contains invalid control or directional characters.".into());
    }
    let parsed = Url::parse(trimmed).map_err(|_| {
        "Invalid pairing link. Expected format: versyxdesk://pair?host=...&port=4685&token=...".to_string()
    })?;
    if !parsed.scheme().eq_ignore_ascii_case("versyxdesk") {
        return Err(format!(
            "Unsupported pairing link scheme \"{}\": expected \"versyxdesk://\".",
            parsed.scheme()
        ));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("Pairing link must not include embedded authority credentials (user@host).".into());
    }

    let authority_host = parsed.host_str().unwrap_or("").trim_matches(' ');
    if authority_host.eq_ignore_ascii_case("companion") {
        return Err(
            "This is a Mobile Companion Bridge link (versyxdesk://companion), not a remote desktop host pairing link."
                .into(),
        );
    }

    let mut q_host: Option<String> = None;
    let mut q_port: Option<String> = None;
    let mut q_name: Option<String> = None;
    let mut q_token: Option<String> = None;
    let mut q_fp: Option<String> = None;
    let mut q_role: Option<String> = None;
    let mut q_exp: Option<String> = None;

    for (k, v) in parsed.query_pairs() {
        let val = v.into_owned();
        match k.to_ascii_lowercase().as_str() {
            "host" | "hostname" | "ip" => {
                if q_host.is_some() {
                    return Err("Pairing link contains duplicate host parameters.".into());
                }
                q_host = Some(val);
            }
            "port" => {
                if q_port.is_some() {
                    return Err("Pairing link contains duplicate port parameters.".into());
                }
                q_port = Some(val);
            }
            "name" | "label" => {
                if q_name.is_some() {
                    return Err("Pairing link contains duplicate name parameters.".into());
                }
                q_name = Some(val);
            }
            "token" | "access_token" | "password" => {
                if q_token.is_some() {
                    return Err("Pairing link contains duplicate token parameters.".into());
                }
                q_token = Some(val);
            }
            "fp" | "fingerprint" | "cert" => {
                if q_fp.is_some() {
                    return Err("Pairing link contains duplicate TLS fingerprint parameters.".into());
                }
                q_fp = Some(val);
            }
            "role" => {
                if q_role.is_some() {
                    return Err("Pairing link contains duplicate role parameters.".into());
                }
                q_role = Some(val);
            }
            "exp" => {
                if q_exp.is_some() {
                    return Err("Pairing link contains duplicate expiry parameters.".into());
                }
                q_exp = Some(val);
            }
            _ => {}
        }
    }

    let is_action_authority =
        authority_host.eq_ignore_ascii_case("pair") || authority_host.eq_ignore_ascii_case("connect");
    if is_action_authority && parsed.port().is_some() {
        return Err("Pairing link action authority (versyxdesk://pair) cannot include an authority port; use ?port=.".into());
    }

    let using_query_host = q_host.is_some();
    let raw_host = if let Some(h) = q_host.as_deref() {
        h
    } else if !is_action_authority && !authority_host.is_empty() {
        authority_host
    } else {
        return Err("Pairing link is missing a target host address.".into());
    };
    let host = validate_host_value(raw_host)?;

    let port = if let Some(p_str) = q_port.as_deref() {
        if p_str.chars().any(|c| c.is_control() || is_bidi_char(c)) {
            return Err("Pairing link port contains invalid control characters.".into());
        }
        let trimmed_p = p_str.trim_matches(' ');
        if trimmed_p.is_empty() {
            NATIVE_DEFAULT_PORT
        } else {
            let p = trimmed_p
                .parse::<u16>()
                .map_err(|_| format!("Invalid port \"{trimmed_p}\" in pairing link."))?;
            if p == 0 {
                return Err("Pairing link port must be between 1 and 65535.".into());
            }
            p
        }
    } else if !using_query_host && !is_action_authority {
        match parsed.port() {
            Some(0) => return Err("Pairing link port must be between 1 and 65535.".into()),
            Some(p) => p,
            None => NATIVE_DEFAULT_PORT,
        }
    } else {
        NATIVE_DEFAULT_PORT
    };

    let name = q_name.as_deref().and_then(|s| strip_control_and_bidi(s, 80));

    let token = match q_token {
        Some(raw_tok) => {
            if raw_tok.chars().any(|c| c.is_control() || is_bidi_char(c)) {
                return Err("Pairing link access token contains invalid control characters.".into());
            }
            let trimmed_tok = raw_tok.trim_matches(' ');
            if trimmed_tok.is_empty() {
                None
            } else if trimmed_tok.len() > 256 {
                return Err("Pairing link access token exceeds maximum length.".into());
            } else {
                Some(trimmed_tok.to_string())
            }
        }
        None => None,
    };

    let fingerprint = match q_fp {
        Some(raw_fp) => {
            if raw_fp.chars().any(|c| c.is_control() || is_bidi_char(c)) {
                return Err("Pairing link TLS certificate fingerprint contains invalid characters.".into());
            }
            if raw_fp.trim_matches(' ').is_empty() {
                None
            } else {
                Some(normalize_cert_fingerprint_hex(&raw_fp).ok_or_else(|| {
                    "Invalid TLS certificate fingerprint in pairing link (expected 64 hex characters)."
                        .to_string()
                })?)
            }
        }
        None => None,
    };

    let role = match q_role {
        Some(raw_role) => {
            if raw_role.trim_matches(' ').is_empty() {
                return Err("Pairing link role parameter cannot be empty.".into());
            }
            Some(parse_token_role_query_str(&raw_role)?)
        }
        None => None,
    };

    let expires_at_unix = match q_exp {
        Some(raw_exp) => Some(parse_positive_unix_exp(&raw_exp)?),
        None => None,
    };

    Ok(PairingUri {
        host,
        port,
        name,
        token,
        fingerprint,
        role,
        expires_at_unix,
    })
}

/// Formats a [`CompanionPairingUri`] into a canonical `versyxdesk://companion?...` string.
/// Enforces a mandatory normalized 64-hex SHA-256 certificate fingerprint and non-empty token.
pub fn format_companion_pairing_uri(uri: &CompanionPairingUri) -> Result<String, String> {
    let host = validate_host_value(&uri.host)?;
    if uri.port == 0 {
        return Err("Companion pairing link port must be between 1 and 65535.".into());
    }
    if uri.version != COMPANION_PAIRING_URI_VERSION {
        return Err(format!(
            "Unsupported Companion pairing URI version {} (expected {}).",
            uri.version, COMPANION_PAIRING_URI_VERSION
        ));
    }
    let fp = normalize_cert_fingerprint_hex(&uri.fingerprint).ok_or_else(|| {
        "Companion pairing link requires a valid 64-hex SHA-256 TLS certificate fingerprint."
            .to_string()
    })?;
    if uri.token.chars().any(|c| c.is_control() || is_bidi_char(c)) {
        return Err("Companion pairing link token contains invalid control characters.".into());
    }
    let token = uri.token.trim_matches(' ');
    if token.is_empty() {
        return Err("Companion pairing link requires a non-empty device token.".into());
    }
    if token.len() > 256 {
        return Err("Companion pairing link token exceeds maximum length.".into());
    }

    let mut qs = form_urlencoded::Serializer::new(String::new());
    qs.append_pair("host", &host);
    qs.append_pair("port", &uri.port.to_string());
    qs.append_pair("fp", &fp);
    qs.append_pair("token", token);
    if let Some(name) = uri.name.as_deref().and_then(|s| strip_control_and_bidi(s, 80)) {
        qs.append_pair("name", &name);
    }
    if let Some(device) = uri
        .device
        .as_deref()
        .and_then(|s| strip_control_and_bidi(s, 48))
    {
        qs.append_pair("device", &device);
    }
    qs.append_pair("v", &uri.version.to_string());
    if uri.tunnel_ssh {
        qs.append_pair("tunnel", "ssh");
    }

    let built = format!("versyxdesk://companion?{}", qs.finish());
    if built.len() > MAX_PAIRING_URI_BYTES {
        return Err("Companion pairing link exceeds maximum supported length.".into());
    }
    Ok(built)
}

/// Strictly parses a `versyxdesk://companion?host=...&port=...&fp=...&token=...&v=1[&tunnel=ssh]`
/// Mobile AI Co-Pilot Companion Bridge pairing URI.
pub fn parse_companion_pairing_uri(raw: &str) -> Result<CompanionPairingUri, String> {
    let trimmed = raw
        .trim_matches(' ')
        .trim_matches(|c| matches!(c, '<' | '>' | '"' | '\''));
    if trimmed.is_empty() {
        return Err("Companion pairing link is empty.".into());
    }
    if trimmed.len() > MAX_PAIRING_URI_BYTES {
        return Err(format!(
            "Companion pairing link exceeds maximum length of {MAX_PAIRING_URI_BYTES} bytes."
        ));
    }
    if trimmed.chars().any(|c| c.is_control() || is_bidi_char(c)) {
        return Err(
            "Companion pairing link contains invalid control or directional characters.".into(),
        );
    }
    let parsed = Url::parse(trimmed).map_err(|_| {
        "Invalid Companion pairing link. Expected format: versyxdesk://companion?host=...&port=4686&fp=...&token=...&v=1"
            .to_string()
    })?;
    if !parsed.scheme().eq_ignore_ascii_case("versyxdesk") {
        return Err(format!(
            "Unsupported Companion pairing link scheme \"{}\": expected \"versyxdesk://\".",
            parsed.scheme()
        ));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(
            "Companion pairing link must not include embedded authority credentials (user@host)."
                .into(),
        );
    }
    let authority_host = parsed.host_str().unwrap_or("").trim_matches(' ');
    if !authority_host.eq_ignore_ascii_case("companion") {
        return Err(
            "Invalid Companion pairing link authority (expected versyxdesk://companion?...).".into(),
        );
    }
    if parsed.port().is_some() {
        return Err(
            "Companion pairing link authority (versyxdesk://companion) cannot include a port; use ?port=."
                .into(),
        );
    }

    let mut q_host: Option<String> = None;
    let mut q_port: Option<String> = None;
    let mut q_fp: Option<String> = None;
    let mut q_token: Option<String> = None;
    let mut q_name: Option<String> = None;
    let mut q_device: Option<String> = None;
    let mut q_version: Option<String> = None;
    let mut q_tunnel: Option<String> = None;

    for (k, v) in parsed.query_pairs() {
        let val = v.into_owned();
        match k.to_ascii_lowercase().as_str() {
            "host" | "hostname" | "ip" => {
                if q_host.is_some() {
                    return Err("Companion pairing link contains duplicate host parameters.".into());
                }
                q_host = Some(val);
            }
            "port" => {
                if q_port.is_some() {
                    return Err("Companion pairing link contains duplicate port parameters.".into());
                }
                q_port = Some(val);
            }
            "fp" | "fingerprint" | "cert" => {
                if q_fp.is_some() {
                    return Err(
                        "Companion pairing link contains duplicate TLS fingerprint parameters."
                            .into(),
                    );
                }
                q_fp = Some(val);
            }
            "token" | "access_token" => {
                if q_token.is_some() {
                    return Err("Companion pairing link contains duplicate token parameters.".into());
                }
                q_token = Some(val);
            }
            "name" | "label" => {
                if q_name.is_some() {
                    return Err("Companion pairing link contains duplicate name parameters.".into());
                }
                q_name = Some(val);
            }
            "device" => {
                if q_device.is_some() {
                    return Err("Companion pairing link contains duplicate device parameters.".into());
                }
                q_device = Some(val);
            }
            "v" | "version" => {
                if q_version.is_some() {
                    return Err("Companion pairing link contains duplicate version parameters.".into());
                }
                q_version = Some(val);
            }
            "tunnel" => {
                if q_tunnel.is_some() {
                    return Err("Companion pairing link contains duplicate tunnel parameters.".into());
                }
                q_tunnel = Some(val);
            }
            _ => {}
        }
    }

    let raw_host = q_host
        .as_deref()
        .ok_or_else(|| "Companion pairing link is missing a target host address.".to_string())?;
    let host = validate_host_value(raw_host)?;

    let port = if let Some(p_str) = q_port.as_deref() {
        if p_str.chars().any(|c| c.is_control() || is_bidi_char(c)) {
            return Err("Companion pairing link port contains invalid control characters.".into());
        }
        if p_str.is_empty() {
            COMPANION_DEFAULT_PORT
        } else if !p_str.bytes().all(|b| b.is_ascii_digit()) {
            return Err(format!("Invalid port \"{p_str}\" in Companion pairing link."));
        } else {
            let p = p_str
                .parse::<u16>()
                .map_err(|_| format!("Invalid port \"{p_str}\" in Companion pairing link."))?;
            if p == 0 {
                return Err("Companion pairing link port must be between 1 and 65535.".into());
            }
            p
        }
    } else {
        COMPANION_DEFAULT_PORT
    };

    let raw_fp = q_fp.as_deref().ok_or_else(|| {
        "Companion pairing link is missing a mandatory 64-hex TLS certificate fingerprint (fp=)."
            .to_string()
    })?;
    if raw_fp.chars().any(|c| c.is_control() || is_bidi_char(c)) {
        return Err(
            "Companion pairing link TLS certificate fingerprint contains invalid characters.".into(),
        );
    }
    let fingerprint = normalize_cert_fingerprint_hex(raw_fp).ok_or_else(|| {
        "Invalid TLS certificate fingerprint in Companion pairing link (expected 64 hex characters)."
            .to_string()
    })?;

    let raw_tok = q_token.ok_or_else(|| {
        "Companion pairing link is missing a mandatory device token (token=).".to_string()
    })?;
    if raw_tok.chars().any(|c| c.is_control() || is_bidi_char(c)) {
        return Err("Companion pairing link token contains invalid control characters.".into());
    }
    let token = raw_tok.trim_matches(' ').to_string();
    if token.is_empty() {
        return Err("Companion pairing link device token cannot be empty.".into());
    }
    if token.len() > 256 {
        return Err("Companion pairing link token exceeds maximum length.".into());
    }

    let name = q_name.as_deref().and_then(|s| strip_control_and_bidi(s, 80));
    let device = q_device
        .as_deref()
        .and_then(|s| strip_control_and_bidi(s, 48));

    let version = match q_version.as_deref() {
        None => COMPANION_PAIRING_URI_VERSION,
        Some(raw_v) => {
            if raw_v.chars().any(|c| c.is_control() || is_bidi_char(c)) {
                return Err("Companion pairing link version contains invalid characters.".into());
            }
            if raw_v.is_empty() {
                COMPANION_PAIRING_URI_VERSION
            } else if !raw_v.bytes().all(|b| b.is_ascii_digit()) {
                return Err(format!(
                    "Invalid Companion pairing link version \"{raw_v}\"."
                ));
            } else {
                let parsed_v = raw_v.parse::<u8>().map_err(|_| {
                    format!("Invalid Companion pairing link version \"{raw_v}\".")
                })?;
                if parsed_v != COMPANION_PAIRING_URI_VERSION {
                    return Err(format!(
                        "Unsupported Companion pairing link version {parsed_v} (expected {COMPANION_PAIRING_URI_VERSION})."
                    ));
                }
                parsed_v
            }
        }
    };

    let tunnel_ssh = match q_tunnel.as_deref() {
        None => false,
        Some(raw_t) => {
            if raw_t.chars().any(|c| c.is_control() || is_bidi_char(c)) {
                return Err("Companion pairing link tunnel contains invalid characters.".into());
            }
            let trimmed_t = raw_t.trim_matches(' ');
            if trimmed_t.is_empty() {
                false
            } else if trimmed_t.eq_ignore_ascii_case("ssh") {
                true
            } else {
                return Err(format!(
                    "Unsupported Companion pairing link tunnel mode \"{trimmed_t}\" (expected \"ssh\")."
                ));
            }
        }
    };

    Ok(CompanionPairingUri {
        host,
        port,
        fingerprint,
        token,
        name,
        device,
        version,
        tunnel_ssh,
    })
}

/// Parses either a remote desktop host pairing link (`versyxdesk://pair?...` / shorthand) or a
/// Mobile AI Co-Pilot Companion Bridge pairing link (`versyxdesk://companion?...`).
pub fn parse_any_pairing_uri(raw: &str) -> Result<VersyxPairingUri, String> {
    let trimmed = raw
        .trim_matches(' ')
        .trim_matches(|c| matches!(c, '<' | '>' | '"' | '\''));
    if trimmed.is_empty() {
        return Err("Pairing link is empty.".into());
    }
    if trimmed.len() > MAX_PAIRING_URI_BYTES {
        return Err(format!(
            "Pairing link exceeds maximum length of {MAX_PAIRING_URI_BYTES} bytes."
        ));
    }
    if trimmed.chars().any(|c| c.is_control() || is_bidi_char(c)) {
        return Err("Pairing link contains invalid control or directional characters.".into());
    }
    if let Ok(parsed) = Url::parse(trimmed)
        && parsed.scheme().eq_ignore_ascii_case("versyxdesk")
        && parsed
            .host_str()
            .is_some_and(|h| h.trim_matches(' ').eq_ignore_ascii_case("companion"))
    {
        return parse_companion_pairing_uri(raw).map(VersyxPairingUri::Companion);
    }
    parse_pairing_uri(raw).map(VersyxPairingUri::Host)
}

fn classify_pairing_ip(ip: IpAddr) -> PairingAddressKind {
    if ip.is_loopback() {
        PairingAddressKind::Loopback
    } else if crate::desktop::quic_transport::is_tailscale_ip(ip) {
        PairingAddressKind::Tailscale
    } else if matches!(ip, IpAddr::V4(v4) if is_discoverable_lan_ipv4(v4)) {
        PairingAddressKind::Lan
    } else {
        PairingAddressKind::Other
    }
}

/// Detects a local Tailscale CGNAT IPv4 address (`100.64.0.0/10`) via OS route table lookup
/// (`UdpSocket::connect` sends zero network packets). Used as a cross-platform fallback when
/// adapter enumeration is unavailable (e.g. non-Windows).
fn detect_tailscale_ipv4() -> Option<Ipv4Addr> {
    let sock = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    sock.connect("100.100.100.100:80").ok()?;
    if let Ok(SocketAddr::V4(v4)) = sock.local_addr() {
        let ip = *v4.ip();
        if crate::desktop::quic_transport::is_tailscale_ip(IpAddr::V4(ip)) {
            return Some(ip);
        }
    }
    None
}

/// Pure selection & ordering logic behind [`enumerate_host_pairing_addresses`] (unit-testable
/// across OSes without real adapters).
pub(crate) fn select_host_pairing_addresses(
    listen_addr: SocketAddr,
    primary_lan: Option<Ipv4Addr>,
    tailscale_fallback: Option<Ipv4Addr>,
    adapters: &[crate::desktop::power::LocalIpv4Adapter],
) -> Vec<PairingAddressOption> {
    let bind_ip = listen_addr.ip();
    if !bind_ip.is_unspecified() {
        return vec![PairingAddressOption {
            ip: bind_ip.to_string(),
            kind: classify_pairing_ip(bind_ip),
            adapter_label: None,
        }];
    }

    let mut out: Vec<PairingAddressOption> = Vec::with_capacity(MAX_PAIRING_ADDRESS_OPTIONS);
    let mut seen: HashSet<String> = HashSet::new();
    let mut push_unique = |ip: IpAddr, kind: PairingAddressKind| {
        if out.len() >= MAX_PAIRING_ADDRESS_OPTIONS {
            return;
        }
        let s = ip.to_string();
        if seen.insert(s.clone()) {
            out.push(PairingAddressOption {
                ip: s,
                kind,
                adapter_label: None,
            });
        }
    };

    // 1. Preferred primary RFC-1918 / link-local LAN IPv4 first.
    if let Some(lan_ip) = primary_lan.filter(|ip| is_discoverable_lan_ipv4(*ip)) {
        push_unique(IpAddr::V4(lan_ip), PairingAddressKind::Lan);
    }

    // 2. Tailscale overlay CGNAT IPv4 (`100.64.0.0/10`) second — checked BEFORE filtering
    //    `is_virtual` because Windows marks Tailscale Wintun adapters as virtual NICs.
    let mut found_tailscale = false;
    for adapter in adapters {
        let ip = IpAddr::V4(adapter.ipv4);
        if crate::desktop::quic_transport::is_tailscale_ip(ip) {
            push_unique(ip, PairingAddressKind::Tailscale);
            found_tailscale = true;
        }
    }
    if !found_tailscale
        && let Some(ts_ip) = tailscale_fallback
            .filter(|ip| crate::desktop::quic_transport::is_tailscale_ip(IpAddr::V4(*ip)))
    {
        push_unique(IpAddr::V4(ts_ip), PairingAddressKind::Tailscale);
    }

    // 3. Remaining active non-virtual private LAN IPv4 adapters (filters Hyper-V/WSL/Docker/VM NICs).
    for adapter in adapters {
        if adapter.is_virtual {
            continue;
        }
        if is_discoverable_lan_ipv4(adapter.ipv4) {
            push_unique(IpAddr::V4(adapter.ipv4), PairingAddressKind::Lan);
        }
    }

    // 4. Any other non-virtual unicast IPv4 adapters (e.g. direct routed interfaces).
    for adapter in adapters {
        if adapter.is_virtual {
            continue;
        }
        let ip = adapter.ipv4;
        if !ip.is_loopback()
            && !ip.is_unspecified()
            && !ip.is_multicast()
            && !ip.is_broadcast()
            && !is_discoverable_lan_ipv4(ip)
            && !crate::desktop::quic_transport::is_tailscale_ip(IpAddr::V4(ip))
        {
            push_unique(IpAddr::V4(ip), PairingAddressKind::Other);
        }
    }

    // 5. Fallback to loopback if no routable interfaces are currently active.
    drop(push_unique);
    if out.is_empty() {
        let fallback_ip = match bind_ip {
            IpAddr::V4(_) => IpAddr::V4(Ipv4Addr::LOCALHOST),
            IpAddr::V6(_) => IpAddr::V6(Ipv6Addr::LOCALHOST),
        };
        out.push(PairingAddressOption {
            ip: fallback_ip.to_string(),
            kind: PairingAddressKind::Loopback,
            adapter_label: None,
        });
    }

    out
}

/// Enumerates selectable local pairing IP addresses (LAN first, Tailscale second, other active
/// physical NICs next, capped at [`MAX_PAIRING_ADDRESS_OPTIONS`]) for Host Card and Companion
/// Bridge QR popovers. Never spawns subprocesses; executes in `< 1 ms`.
pub fn enumerate_host_pairing_addresses(listen_addr: SocketAddr) -> Vec<PairingAddressOption> {
    if !listen_addr.ip().is_unspecified() {
        return select_host_pairing_addresses(listen_addr, None, None, &[]);
    }
    let adapters = crate::desktop::power::enumerate_local_ipv4_adapters();
    let primary_lan = detect_primary_lan_ipv4();
    let tailscale_fallback = if adapters
        .iter()
        .any(|a| crate::desktop::quic_transport::is_tailscale_ip(IpAddr::V4(a.ipv4)))
    {
        None
    } else {
        detect_tailscale_ipv4()
    };
    select_host_pairing_addresses(listen_addr, primary_lan, tailscale_fallback, &adapters)
}

/// Sanitizes an arbitrary host label into a valid RFC 6763 DNS-SD instance label (<= 63 UTF-8 bytes,
/// no control/BiDi chars or dots).
pub fn sanitize_mdns_instance_label(raw: &str) -> String {
    let filtered: String = raw
        .chars()
        .filter(|c| !c.is_control() && *c != '.' && !is_bidi_char(*c))
        .collect();
    let trimmed_input = filtered.trim();
    let mut bounded = String::new();
    for ch in trimmed_input.chars() {
        if bounded.len() + ch.len_utf8() > 63 {
            break;
        }
        bounded.push(ch);
    }
    let trimmed = bounded.trim().to_string();
    if trimmed.is_empty() {
        "VersyxDesk-Host".to_string()
    } else {
        trimmed
    }
}

/// Builds a valid `.local.` mDNS target hostname label from a Windows machine/display name.
pub fn build_mdns_local_hostname(raw: &str) -> String {
    let mut slug = String::new();
    let mut prev_dash = false;
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !slug.is_empty() {
            slug.push('-');
            prev_dash = true;
        }
        if slug.len() >= 48 {
            break;
        }
    }
    let label = slug.trim_matches('-');
    if label.is_empty() {
        "versyxdesk-host.local.".to_string()
    } else {
        format!("{label}.local.")
    }
}

fn encode_dns_name(out: &mut Vec<u8>, fqdn: &str) -> Result<(), String> {
    let mut total_len = 0usize;
    for label in fqdn.trim_end_matches('.').split('.') {
        if label.is_empty() {
            continue;
        }
        let mut bytes = label.as_bytes();
        if bytes.len() > 63 {
            let mut cut = 63;
            while cut > 0 && !label.is_char_boundary(cut) {
                cut -= 1;
            }
            bytes = &label.as_bytes()[..cut];
            if bytes.is_empty() {
                return Err("Invalid empty DNS label after truncation".into());
            }
        }
        total_len = total_len.saturating_add(1 + bytes.len());
        if total_len >= MAX_DNS_NAME_BYTES {
            return Err("DNS name exceeds 255-byte wire limit".into());
        }
        out.push(bytes.len() as u8);
        out.extend_from_slice(bytes);
    }
    out.push(0);
    Ok(())
}

/// Decodes a DNS wire name with strict bounds checking and strictly-decreasing compression pointers
/// (`12 <= ptr < pos && ptr < min_jump`, capped at `MAX_DNS_NAME_JUMPS` hops) so malformed/cyclic
/// LAN packets terminate in O(1) without jumping into the 12-byte DNS header or looping.
fn decode_dns_name(packet: &[u8], start_offset: usize) -> Option<(String, usize)> {
    let mut pos = start_offset;
    let mut next_offset: Option<usize> = None;
    let mut jumps = 0usize;
    let mut min_jump = packet.len();
    let mut wire_len = 0usize;
    let mut out = String::new();

    loop {
        if pos >= packet.len() {
            return None;
        }
        let len = packet[pos];
        if len == 0 {
            if wire_len.saturating_add(1) > MAX_DNS_NAME_BYTES {
                return None;
            }
            let after = next_offset.unwrap_or(pos + 1);
            return Some((out, after));
        }
        match len & 0xC0 {
            0x00 => {
                let label_len = len as usize;
                let end = pos.checked_add(1)?.checked_add(label_len)?;
                if end > packet.len() {
                    return None;
                }
                wire_len = wire_len.checked_add(1 + label_len)?;
                if wire_len.saturating_add(1) > MAX_DNS_NAME_BYTES {
                    return None;
                }
                if !out.is_empty() {
                    out.push('.');
                }
                let label = std::str::from_utf8(&packet[pos + 1..end]).ok()?;
                out.push_str(label);
                pos = end;
            }
            0xC0 => {
                if pos + 1 >= packet.len() {
                    return None;
                }
                let ptr = (((len & 0x3F) as usize) << 8) | (packet[pos + 1] as usize);
                // Strictly backward, non-header, monotonically-decreasing pointers eliminate loops in 1 hop.
                if ptr < 12 || ptr >= pos || ptr >= min_jump || ptr >= packet.len() {
                    return None;
                }
                min_jump = ptr;
                jumps += 1;
                if jumps > MAX_DNS_NAME_JUMPS {
                    return None;
                }
                if next_offset.is_none() {
                    next_offset = Some(pos + 2);
                }
                pos = ptr;
            }
            _ => return None,
        }
    }
}

fn push_dns_record(
    out: &mut Vec<u8>,
    name: &str,
    rtype: u16,
    rclass: u16,
    ttl: u32,
    rdata: &[u8],
) -> Result<(), String> {
    if rdata.len() > u16::MAX as usize {
        return Err("DNS RDATA exceeds 65535 bytes".into());
    }
    encode_dns_name(out, name)?;
    out.extend_from_slice(&rtype.to_be_bytes());
    out.extend_from_slice(&rclass.to_be_bytes());
    out.extend_from_slice(&ttl.to_be_bytes());
    out.extend_from_slice(&(rdata.len() as u16).to_be_bytes());
    out.extend_from_slice(rdata);
    Ok(())
}

/// Builds an RFC 6762 mDNS PTR query for `_versyxdesk._tcp.local.`.
/// When `request_unicast` is true, sets the RFC 6762 QU bit (`0x8000`) on QCLASS.
pub fn build_mdns_ptr_query(request_unicast: bool) -> Vec<u8> {
    let mut pkt = Vec::with_capacity(64);
    pkt.extend_from_slice(&0u16.to_be_bytes()); // ID
    pkt.extend_from_slice(&0u16.to_be_bytes()); // Flags (Standard query)
    pkt.extend_from_slice(&1u16.to_be_bytes()); // QDCOUNT = 1
    pkt.extend_from_slice(&0u16.to_be_bytes()); // ANCOUNT
    pkt.extend_from_slice(&0u16.to_be_bytes()); // NSCOUNT
    pkt.extend_from_slice(&0u16.to_be_bytes()); // ARCOUNT
    let _ = encode_dns_name(&mut pkt, MDNS_SERVICE_TYPE);
    pkt.extend_from_slice(&DNS_TYPE_PTR.to_be_bytes());
    let qclass = if request_unicast {
        DNS_CLASS_IN | DNS_QCLASS_UNICAST_RESPONSE
    } else {
        DNS_CLASS_IN
    };
    pkt.extend_from_slice(&qclass.to_be_bytes());
    pkt
}

/// Inspects an inbound UDP packet on `224.0.0.251:5353` and reports whether it is a valid mDNS query
/// asking for `_versyxdesk._tcp.local.` (or DNS-SD service enumeration).
pub fn parse_mdns_query_wants_versyxdesk(packet: &[u8]) -> Option<MdnsQueryMatch> {
    parse_mdns_query_for_host(packet, None, None)
}

/// Inspects an inbound mDNS query on `224.0.0.251:5353`, matching:
/// - `PTR`/`ANY` queries for `_versyxdesk._tcp.local.` (or `_services._dns-sd._udp.local.`),
/// - `SRV`/`TXT`/`ANY` resolve queries for `<instance>._versyxdesk._tcp.local.` (Apple Bonjour /
///   `mDNSResponder` two-stage service resolution), and
/// - `A`/`ANY` address queries for `<hostname>.local.` when resolving the service target host.
pub fn parse_mdns_query_for_host(
    packet: &[u8],
    instance_fqdn: Option<&str>,
    hostname_local: Option<&str>,
) -> Option<MdnsQueryMatch> {
    if packet.len() < 12 || packet.len() > MAX_MDNS_RECV_PACKET_BYTES {
        return None;
    }
    let flags = u16::from_be_bytes([packet[2], packet[3]]);
    // Must be a query (QR == 0) with opcode 0.
    if (flags & 0xF800) != 0 {
        return None;
    }
    let raw_qdcount = u16::from_be_bytes([packet[4], packet[5]]) as usize;
    if raw_qdcount == 0 || raw_qdcount > MAX_DNS_QUESTIONS_PER_PACKET {
        return None;
    }
    let mut off = 12usize;
    let mut matched = MdnsQueryMatch {
        wants_service_record: false,
        wants_service_enum: false,
        unicast_requested: false,
    };
    let svc_norm = MDNS_SERVICE_TYPE.trim_end_matches('.');
    let enum_norm = MDNS_DNS_SD_ENUM_TYPE.trim_end_matches('.');
    let inst_norm = instance_fqdn
        .map(|s| s.trim_end_matches('.'))
        .filter(|s| !s.is_empty());
    let host_norm = hostname_local
        .map(|s| s.trim_end_matches('.'))
        .filter(|s| !s.is_empty());

    for _ in 0..raw_qdcount {
        let (qname, next_off) = decode_dns_name(packet, off)?;
        if next_off + 4 > packet.len() {
            return None;
        }
        let qtype = u16::from_be_bytes([packet[next_off], packet[next_off + 1]]);
        let qclass_raw = u16::from_be_bytes([packet[next_off + 2], packet[next_off + 3]]);
        let qclass = qclass_raw & 0x7FFF;
        let qu = (qclass_raw & DNS_QCLASS_UNICAST_RESPONSE) != 0;
        off = next_off + 4;

        if qclass != DNS_CLASS_IN && qclass != DNS_TYPE_ANY {
            continue;
        }
        let norm = qname.trim_end_matches('.');
        if (qtype == DNS_TYPE_PTR || qtype == DNS_TYPE_ANY) && norm.eq_ignore_ascii_case(svc_norm) {
            matched.wants_service_record = true;
            matched.unicast_requested |= qu;
        } else if (qtype == DNS_TYPE_PTR || qtype == DNS_TYPE_ANY)
            && norm.eq_ignore_ascii_case(enum_norm)
        {
            matched.wants_service_enum = true;
            matched.unicast_requested |= qu;
        } else if (matches!(qtype, DNS_TYPE_SRV | DNS_TYPE_TXT | DNS_TYPE_ANY)
            && inst_norm.is_some_and(|i| norm.eq_ignore_ascii_case(i)))
            || (matches!(qtype, DNS_TYPE_A | DNS_TYPE_ANY)
                && host_norm.is_some_and(|h| norm.eq_ignore_ascii_case(h)))
        {
            matched.wants_service_record = true;
            matched.unicast_requested |= qu;
        }
    }

    if matched.wants_service_record || matched.wants_service_enum {
        Some(matched)
    } else {
        None
    }
}

/// Builds an RFC 6762 / 6763 mDNS response announcing a VersyxDesk Native host (`PTR` + `SRV` + `TXT` + `A`).
/// Pass `ttl_secs = 0` to emit an RFC 6762 goodbye packet when discovery is disabled or the host stops.
pub fn build_mdns_service_announcement(
    record: &MdnsServiceRecord,
    ttl_secs: u32,
) -> Result<Vec<u8>, String> {
    if !is_discoverable_lan_ipv4(record.ip) {
        return Err(format!(
            "Refusing to advertise non-LAN IPv4 address {} over mDNS",
            record.ip
        ));
    }
    if record.port == 0 {
        return Err("Refusing to advertise port 0 over mDNS".into());
    }
    let instance_label = sanitize_mdns_instance_label(&record.instance_name);
    let instance_fqdn = format!("{instance_label}.{MDNS_SERVICE_TYPE}");
    let raw_host_base = record
        .hostname_local
        .trim()
        .trim_end_matches('.')
        .strip_suffix(".local")
        .or_else(|| {
            record
                .hostname_local
                .trim()
                .trim_end_matches('.')
                .strip_suffix(".LOCAL")
        })
        .unwrap_or_else(|| record.hostname_local.trim().trim_end_matches('.'));
    let target_host = if raw_host_base.trim().is_empty() {
        build_mdns_local_hostname(&instance_label)
    } else {
        build_mdns_local_hostname(raw_host_base)
    };

    let mut pkt = Vec::with_capacity(384);
    pkt.extend_from_slice(&0u16.to_be_bytes()); // ID
    pkt.extend_from_slice(&0x8400u16.to_be_bytes()); // Flags: QR=1, AA=1
    pkt.extend_from_slice(&0u16.to_be_bytes()); // QDCOUNT
    pkt.extend_from_slice(&4u16.to_be_bytes()); // ANCOUNT = PTR + SRV + TXT + A
    pkt.extend_from_slice(&0u16.to_be_bytes()); // NSCOUNT
    pkt.extend_from_slice(&0u16.to_be_bytes()); // ARCOUNT

    // 1. PTR: _versyxdesk._tcp.local. -> <instance>._versyxdesk._tcp.local.
    let mut ptr_rdata = Vec::new();
    encode_dns_name(&mut ptr_rdata, &instance_fqdn)?;
    push_dns_record(
        &mut pkt,
        MDNS_SERVICE_TYPE,
        DNS_TYPE_PTR,
        DNS_CLASS_IN,
        ttl_secs,
        &ptr_rdata,
    )?;

    // 2. SRV: <instance>._versyxdesk._tcp.local. -> priority=0, weight=0, port, target
    let mut srv_rdata = Vec::with_capacity(64);
    srv_rdata.extend_from_slice(&0u16.to_be_bytes()); // priority
    srv_rdata.extend_from_slice(&0u16.to_be_bytes()); // weight
    srv_rdata.extend_from_slice(&record.port.to_be_bytes());
    encode_dns_name(&mut srv_rdata, &target_host)?;
    push_dns_record(
        &mut pkt,
        &instance_fqdn,
        DNS_TYPE_SRV,
        DNS_CLASS_IN | DNS_CLASS_CACHE_FLUSH,
        ttl_secs,
        &srv_rdata,
    )?;

    // 3. TXT: ver=<ver>, proto=2, fp=<16-hex-prefix>[, quic=1] (never includes tokens or monitors)
    let mut txt_rdata = Vec::with_capacity(64);
    let mut kv_entries = vec!["proto=2".to_string()];
    if let Some(ver) = sanitize_version_tag(&record.host_version) {
        kv_entries.push(format!("ver={ver}"));
    }
    if let Some(fp_prefix) = sanitize_txt_fp_prefix(&record.cert_fp_prefix) {
        kv_entries.push(format!("fp={fp_prefix}"));
    }
    if record.quic_enabled {
        kv_entries.push("quic=1".to_string());
    }
    for entry in kv_entries {
        let bytes = entry.as_bytes();
        if !bytes.is_empty() && bytes.len() <= 255 {
            txt_rdata.push(bytes.len() as u8);
            txt_rdata.extend_from_slice(bytes);
        }
    }
    if txt_rdata.is_empty() {
        txt_rdata.push(0);
    }
    push_dns_record(
        &mut pkt,
        &instance_fqdn,
        DNS_TYPE_TXT,
        DNS_CLASS_IN | DNS_CLASS_CACHE_FLUSH,
        ttl_secs,
        &txt_rdata,
    )?;

    // 4. A: <target_host> -> IPv4
    push_dns_record(
        &mut pkt,
        &target_host,
        DNS_TYPE_A,
        DNS_CLASS_IN | DNS_CLASS_CACHE_FLUSH,
        ttl_secs,
        &record.ip.octets(),
    )?;

    if pkt.len() > MAX_MDNS_PACKET_BYTES {
        return Err(format!(
            "mDNS announcement exceeded {MAX_MDNS_PACKET_BYTES} bytes ({})",
            pkt.len()
        ));
    }
    Ok(pkt)
}

fn sanitize_txt_fp_prefix(raw: &str) -> Option<String> {
    if raw.len() > MAX_CERT_FINGERPRINT_INPUT_BYTES {
        return None;
    }
    let cleaned: String = raw
        .chars()
        .filter(|c| *c != ':' && *c != ' ')
        .collect();
    if cleaned.len() >= 8
        && cleaned.len() <= 64
        && cleaned.bytes().all(|b| b.is_ascii_hexdigit())
    {
        Some(cleaned[..cleaned.len().min(16)].to_ascii_lowercase())
    } else {
        None
    }
}

/// Returns true strictly for private RFC 1918 (`10/8`, `172.16/12`, `192.168/16`) and link-local
/// RFC 3927 (`169.254/16`) LAN IPv4 addresses. Rejects public internet, CGNAT (`100.64/10`),
/// loopback, `0.0.0.0/8`, multicast, broadcast, and Class-E addresses.
pub fn is_discoverable_lan_ipv4(ip: Ipv4Addr) -> bool {
    ip.is_private() || ip.is_link_local()
}

struct ParsedMdnsPacket {
    hosts: Vec<DiscoveredHost>,
    goodbye_instances: HashSet<String>,
    goodbye_hosts: HashSet<String>,
}

/// Parses an untrusted mDNS response packet and extracts valid VersyxDesk Native hosts.
/// Silently rejects structurally malformed packets, goodbye records (`TTL == 0`), non-LAN IPs,
/// and unsupported protocol versions.
pub fn parse_mdns_response(packet: &[u8]) -> Vec<DiscoveredHost> {
    parse_mdns_response_detailed(packet).hosts
}

fn parse_mdns_response_detailed(packet: &[u8]) -> ParsedMdnsPacket {
    let empty = || ParsedMdnsPacket {
        hosts: Vec::new(),
        goodbye_instances: HashSet::new(),
        goodbye_hosts: HashSet::new(),
    };
    if packet.len() < 12 || packet.len() > MAX_MDNS_RECV_PACKET_BYTES {
        return empty();
    }
    let flags = u16::from_be_bytes([packet[2], packet[3]]);
    // Must be a response (QR == 1).
    if (flags & 0x8000) == 0 {
        return empty();
    }
    let raw_qdcount = u16::from_be_bytes([packet[4], packet[5]]) as usize;
    let ancount = u16::from_be_bytes([packet[6], packet[7]]) as usize;
    let nscount = u16::from_be_bytes([packet[8], packet[9]]) as usize;
    let arcount = u16::from_be_bytes([packet[10], packet[11]]) as usize;
    let total_rr = ancount.saturating_add(nscount).saturating_add(arcount);
    if raw_qdcount > MAX_DNS_QUESTIONS_PER_PACKET
        || total_rr == 0
        || total_rr > MAX_DNS_RECORDS_PER_PACKET
    {
        return empty();
    }

    let mut off = 12usize;
    for _ in 0..raw_qdcount {
        let Some((_, next_off)) = decode_dns_name(packet, off) else {
            return empty();
        };
        if next_off + 4 > packet.len() {
            return empty();
        }
        off = next_off + 4;
    }

    let svc_suffix = format!(".{}", MDNS_SERVICE_TYPE.trim_end_matches('.'));
    let svc_norm = MDNS_SERVICE_TYPE.trim_end_matches('.');

    struct MdnsTxtMeta {
        version: Option<String>,
        proto: Option<String>,
        fp_prefix: Option<String>,
        quic_enabled: bool,
    }

    let mut ptr_instances: Vec<String> = Vec::new();
    let mut srv_map: HashMap<String, (String, u16)> = HashMap::new();
    let mut txt_map: HashMap<String, MdnsTxtMeta> = HashMap::new();
    let mut a_map: HashMap<String, Ipv4Addr> = HashMap::new();
    let mut goodbye_instances: HashSet<String> = HashSet::new();
    let mut goodbye_hosts: HashSet<String> = HashSet::new();

    for _ in 0..total_rr {
        let Some((name, after_name)) = decode_dns_name(packet, off) else {
            return empty();
        };
        if after_name + 10 > packet.len() {
            return empty();
        }
        let rtype = u16::from_be_bytes([packet[after_name], packet[after_name + 1]]);
        let rclass = u16::from_be_bytes([packet[after_name + 2], packet[after_name + 3]]) & 0x7FFF;
        let ttl = u32::from_be_bytes([
            packet[after_name + 4],
            packet[after_name + 5],
            packet[after_name + 6],
            packet[after_name + 7],
        ]);
        let rdlength = u16::from_be_bytes([packet[after_name + 8], packet[after_name + 9]]) as usize;
        let rdata_start = after_name + 10;
        let Some(rdata_end) = rdata_start.checked_add(rdlength) else {
            return empty();
        };
        if rdata_end > packet.len() {
            return empty();
        }
        off = rdata_end;

        if rclass != DNS_CLASS_IN {
            continue;
        }

        let name_key = name.trim_end_matches('.').to_ascii_lowercase();
        if ttl == 0 {
            match rtype {
                DNS_TYPE_PTR if name_key.eq_ignore_ascii_case(svc_norm) => {
                    if let Some((target, after)) = decode_dns_name(packet, rdata_start)
                        && after == rdata_end
                    {
                        let key = target.trim_end_matches('.').to_ascii_lowercase();
                        if !key.is_empty() {
                            goodbye_instances.insert(key);
                        }
                    }
                }
                DNS_TYPE_SRV if name_key.ends_with(&svc_suffix) => {
                    goodbye_instances.insert(name_key);
                }
                DNS_TYPE_A => {
                    goodbye_hosts.insert(name_key);
                }
                _ => {}
            }
            continue;
        }

        match rtype {
            DNS_TYPE_PTR => {
                if name_key.eq_ignore_ascii_case(svc_norm)
                    && let Some((target, after)) = decode_dns_name(packet, rdata_start)
                    && after == rdata_end
                {
                    let clean_target = target.trim_end_matches('.').to_string();
                    if !clean_target.is_empty() {
                        ptr_instances.push(clean_target);
                    }
                }
            }
            DNS_TYPE_SRV => {
                if rdlength >= 7 {
                    let port = u16::from_be_bytes([packet[rdata_start + 4], packet[rdata_start + 5]]);
                    if port > 0
                        && let Some((target, after)) = decode_dns_name(packet, rdata_start + 6)
                        && after == rdata_end
                    {
                        let target_key = target.trim_end_matches('.').to_ascii_lowercase();
                        if !target_key.is_empty() {
                            srv_map.insert(name_key, (target_key, port));
                        }
                    }
                }
            }
            DNS_TYPE_TXT => {
                let mut pos = rdata_start;
                let mut ver: Option<String> = None;
                let mut proto: Option<String> = None;
                let mut fp: Option<String> = None;
                let mut quic_enabled = false;
                while pos < rdata_end {
                    let chunk_len = packet[pos] as usize;
                    pos += 1;
                    if chunk_len == 0 {
                        continue;
                    }
                    let Some(chunk_end) = pos.checked_add(chunk_len) else {
                        return empty();
                    };
                    if chunk_end > rdata_end {
                        return empty();
                    }
                    if let Ok(entry) = std::str::from_utf8(&packet[pos..chunk_end])
                        && let Some((k, v)) = entry.split_once('=')
                    {
                        match k.to_ascii_lowercase().as_str() {
                            "ver" => ver = sanitize_version_tag(v),
                            "proto" => proto = Some(v.trim().to_string()),
                            "fp" => fp = sanitize_txt_fp_prefix(v),
                            "quic" => quic_enabled = v.trim() == "1",
                            _ => {}
                        }
                    }
                    pos = chunk_end;
                }
                txt_map.insert(
                    name_key,
                    MdnsTxtMeta {
                        version: ver,
                        proto,
                        fp_prefix: fp,
                        quic_enabled,
                    },
                );
            }
            DNS_TYPE_A if rdlength == 4 => {
                let ip = Ipv4Addr::new(
                    packet[rdata_start],
                    packet[rdata_start + 1],
                    packet[rdata_start + 2],
                    packet[rdata_start + 3],
                );
                if is_discoverable_lan_ipv4(ip) {
                    a_map.insert(name_key, ip);
                }
            }
            _ => {}
        }
    }

    // If a responder omitted the PTR record and sent only SRV+A for `..._versyxdesk._tcp.local.`,
    // still accept it cleanly — unless the same instance was announced as a TTL=0 goodbye.
    if ptr_instances.is_empty() {
        for key in srv_map.keys() {
            if key.ends_with(&svc_suffix) && !goodbye_instances.contains(key) {
                ptr_instances.push(key.clone());
            }
        }
    }

    let mut out = Vec::new();
    let mut seen_keys: HashSet<(String, u16)> = HashSet::new();
    for raw_instance in ptr_instances {
        let key = raw_instance.trim_end_matches('.').to_ascii_lowercase();
        if goodbye_instances.contains(&key) {
            continue;
        }
        let Some((target_host, port)) = srv_map.get(&key) else {
            continue;
        };
        if goodbye_hosts.contains(target_host) {
            continue;
        }
        let Some(ip) = a_map.get(target_host) else {
            continue;
        };
        let (host_version, proto, cert_fp_prefix, quic_enabled) = match txt_map.get(&key) {
            Some(meta) => (
                meta.version.clone(),
                meta.proto.clone(),
                meta.fp_prefix.clone(),
                meta.quic_enabled,
            ),
            None => (None, None, None, false),
        };
        if let Some(p) = proto.as_deref()
            && p != "2"
        {
            continue;
        }
        let ip_str = ip.to_string();
        if !seen_keys.insert((ip_str.clone(), *port)) {
            continue;
        }
        let display_raw = if key.ends_with(&svc_suffix) && raw_instance.len() > svc_suffix.len() {
            &raw_instance[..raw_instance.len() - svc_suffix.len()]
        } else {
            raw_instance.as_str()
        };
        let display_name = strip_control_and_bidi(display_raw, 80)
            .unwrap_or_else(|| ip_str.clone());
        let hostname = strip_control_and_bidi(target_host, 128)
            .unwrap_or_else(|| ip_str.clone());

        out.push(DiscoveredHost {
            source: DiscoverySource::Lan,
            name: display_name,
            hostname,
            ip: ip_str,
            port: *port,
            host_version,
            cert_fp_prefix,
            quic_enabled,
            online: true,
            host_ready: true,
        });
    }

    ParsedMdnsPacket {
        hosts: out,
        goodbye_instances,
        goodbye_hosts,
    }
}

/// Pure physical-NIC-first selector for [`detect_primary_lan_ipv4`] so VirtualBox, WSL, Hyper-V,
/// and Docker virtual adapters never shadow a real Wi-Fi/Ethernet LAN IPv4 address.
pub(crate) fn select_primary_lan_ipv4(
    route_candidates: &[Ipv4Addr],
    adapters: &[crate::desktop::power::LocalIpv4Adapter],
) -> Option<Ipv4Addr> {
    let physical_lan: Vec<Ipv4Addr> = adapters
        .iter()
        .filter(|a| !a.is_virtual && is_discoverable_lan_ipv4(a.ipv4))
        .map(|a| a.ipv4)
        .collect();

    // 1. Prefer a route-probed IP that matches a real non-virtual LAN adapter.
    if !physical_lan.is_empty() {
        if let Some(&ip) = route_candidates.iter().find(|ip| physical_lan.contains(ip)) {
            return Some(ip);
        }
        // 2. Otherwise pick the first active non-virtual private LAN adapter (e.g. when a VPN
        //    or virtual switch hijacks default route probes).
        return Some(physical_lan[0]);
    }

    // 3. Fallback for non-Windows or bridged-only hypervisor setups: first valid LAN route probe.
    route_candidates
        .iter()
        .copied()
        .find(|ip| is_discoverable_lan_ipv4(*ip))
}

/// Detects the machine's preferred RFC 1918 / link-local LAN IPv4 address via OS route table lookup
/// (`UdpSocket::connect` sends zero network packets) cross-checked against active physical adapters
/// so VirtualBox/WSL/Docker/Tailscale virtual NICs do not shadow the real Wi-Fi/Ethernet adapter.
pub fn detect_primary_lan_ipv4() -> Option<Ipv4Addr> {
    let mut route_candidates: Vec<Ipv4Addr> = Vec::with_capacity(5);
    for probe in [
        "1.1.1.1:80",
        "192.0.2.1:80",
        "192.168.255.254:80",
        "10.255.255.254:80",
        "172.31.255.254:80",
    ] {
        let Ok(sock) = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)) else {
            continue;
        };
        if sock.connect(probe).is_ok()
            && let Ok(SocketAddr::V4(v4)) = sock.local_addr()
        {
            let ip = *v4.ip();
            if is_discoverable_lan_ipv4(ip) && !route_candidates.contains(&ip) {
                route_candidates.push(ip);
            }
        }
    }
    let adapters = crate::desktop::power::enumerate_local_ipv4_adapters();
    select_primary_lan_ipv4(&route_candidates, &adapters)
}

/// Creates a `SO_REUSEADDR` UDP multicast socket bound to `0.0.0.0:5353` and joined to
/// `224.0.0.251` across all active physical LAN IPv4 adapters (plus `0.0.0.0` fallback) so
/// multi-homed Windows machines with VirtualBox/WSL/Tailscale reliably receive and reply to
/// Apple Bonjour & LAN mDNS queries on Wi-Fi and Ethernet.
pub fn bind_mdns_multicast_socket(interface_ipv4: Option<Ipv4Addr>) -> Result<UdpSocket, String> {
    let sock = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))
        .map_err(|e| format!("Failed creating mDNS UDP socket: {e}"))?;
    sock.set_reuse_address(true)
        .map_err(|e| format!("Failed enabling SO_REUSEADDR on mDNS socket: {e}"))?;
    let bind_addr = SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, MDNS_PORT);
    sock.bind(&bind_addr.into())
        .map_err(|e| format!("Failed binding mDNS UDP port {MDNS_PORT}: {e}"))?;

    let primary_iface = interface_ipv4
        .filter(|ip| is_discoverable_lan_ipv4(*ip))
        .or_else(detect_primary_lan_ipv4);

    let mut joined = false;
    let mut joined_ifaces: HashSet<Ipv4Addr> = HashSet::new();
    if let Some(iface) = primary_iface {
        if sock.join_multicast_v4(&MDNS_MULTICAST_V4, &iface).is_ok() {
            joined = true;
            joined_ifaces.insert(iface);
        }
        let _ = sock.set_multicast_if_v4(&iface);
    }

    // Join all other active non-virtual LAN adapters (e.g. Wi-Fi + Ethernet simultaneously)
    // when binding wildcard discovery so queries on either physical NIC are always heard.
    if interface_ipv4.is_none() {
        for adapter in crate::desktop::power::enumerate_local_ipv4_adapters() {
            if !adapter.is_virtual
                && is_discoverable_lan_ipv4(adapter.ipv4)
                && joined_ifaces.insert(adapter.ipv4)
                && sock
                    .join_multicast_v4(&MDNS_MULTICAST_V4, &adapter.ipv4)
                    .is_ok()
            {
                joined = true;
            }
        }
    }

    if sock
        .join_multicast_v4(&MDNS_MULTICAST_V4, &Ipv4Addr::UNSPECIFIED)
        .is_ok()
    {
        joined = true;
    }
    if !joined {
        return Err(format!(
            "Failed joining mDNS multicast group {MDNS_MULTICAST_V4}"
        ));
    }
    let _ = sock.set_multicast_ttl_v4(255);
    let _ = sock.set_multicast_loop_v4(true);
    Ok(sock.into())
}

/// Performs a bounded on-demand LAN mDNS browse for `_versyxdesk._tcp.local.` hosts.
/// Never spawns background timers or consumes idle CPU after returning.
pub async fn discover_lan_mdns_hosts(timeout: Duration) -> Vec<DiscoveredHost> {
    let bounded = timeout.clamp(Duration::from_millis(300), Duration::from_secs(4));
    tokio::task::spawn_blocking(move || discover_lan_mdns_hosts_blocking(bounded))
        .await
        .unwrap_or_default()
}

fn discover_lan_mdns_hosts_blocking(timeout: Duration) -> Vec<DiscoveredHost> {
    let (sock, request_unicast) = match bind_mdns_multicast_socket(None) {
        Ok(s) => (s, false),
        Err(_) => {
            // Fallback when port 5353 cannot be shared: ephemeral UDP socket with RFC 6762 QU bit
            // so compliant responders send direct unicast answers back to our ephemeral port.
            let Ok(s) = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP)) else {
                return Vec::new();
            };
            if s.bind(&SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0).into())
                .is_err()
            {
                return Vec::new();
            }
            if let Some(iface) = detect_primary_lan_ipv4() {
                let _ = s.set_multicast_if_v4(&iface);
            }
            let _ = s.set_multicast_ttl_v4(255);
            let _ = s.set_multicast_loop_v4(true);
            (UdpSocket::from(s), true)
        }
    };

    let _ = sock.set_read_timeout(Some(Duration::from_millis(120)));
    let target = SocketAddrV4::new(MDNS_MULTICAST_V4, MDNS_PORT);
    let query = build_mdns_ptr_query(request_unicast);
    if sock.send_to(&query, target).is_err() {
        return Vec::new();
    }

    const MDNS_BROWSE_RECV_BUF_BYTES: usize = 9216;
    const WSAECONNRESET_RAW: i32 = 10054;
    const WSAEMSGSIZE_RAW: i32 = 10040;

    let start = Instant::now();
    let mut resent = false;
    let mut buf = vec![0u8; MDNS_BROWSE_RECV_BUF_BYTES];
    let mut by_key: HashMap<(String, u16), DiscoveredHost> = HashMap::new();
    let mut evicted_hosts: HashSet<String> = HashSet::new();
    let mut evicted_instances: HashSet<String> = HashSet::new();

    while start.elapsed() < timeout {
        if !resent && start.elapsed() >= Duration::from_millis(350) {
            resent = true;
            let _ = sock.send_to(&query, target);
        }
        match sock.recv_from(&mut buf) {
            Ok((n, _src)) if n > 0 && n <= MAX_MDNS_RECV_PACKET_BYTES => {
                let parsed = parse_mdns_response_detailed(&buf[..n]);
                if !parsed.goodbye_hosts.is_empty() || !parsed.goodbye_instances.is_empty() {
                    evicted_hosts.extend(parsed.goodbye_hosts.iter().cloned());
                    evicted_instances.extend(parsed.goodbye_instances.iter().cloned());
                    by_key.retain(|_, existing| {
                        let host_lc = existing.hostname.to_ascii_lowercase();
                        let inst_lc = format!(
                            "{}.{}",
                            existing.name.to_ascii_lowercase(),
                            MDNS_SERVICE_TYPE.trim_end_matches('.')
                        );
                        !evicted_hosts.contains(&host_lc)
                            && !evicted_instances.contains(&inst_lc)
                    });
                }
                for host in parsed.hosts {
                    let host_lc = host.hostname.to_ascii_lowercase();
                    let inst_lc = format!(
                        "{}.{}",
                        host.name.to_ascii_lowercase(),
                        MDNS_SERVICE_TYPE.trim_end_matches('.')
                    );
                    if evicted_hosts.contains(&host_lc) || evicted_instances.contains(&inst_lc) {
                        continue;
                    }
                    let key = (host.ip.clone(), host.port);
                    match by_key.get_mut(&key) {
                        Some(existing) => {
                            existing.quic_enabled |= host.quic_enabled;
                            if existing.host_version.is_none() {
                                existing.host_version = host.host_version;
                            }
                            if existing.cert_fp_prefix.is_none() {
                                existing.cert_fp_prefix = host.cert_fp_prefix;
                            }
                        }
                        None => {
                            if by_key.len() >= MAX_DISCOVERED_HOSTS {
                                break;
                            }
                            by_key.insert(key, host);
                        }
                    }
                }
            }
            Ok(_) => {}
            Err(err)
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::WouldBlock
                        | std::io::ErrorKind::TimedOut
                        | std::io::ErrorKind::Interrupted
                        | std::io::ErrorKind::ConnectionReset
                ) || matches!(err.raw_os_error(), Some(WSAECONNRESET_RAW | WSAEMSGSIZE_RAW)) => {}
            Err(_) => break,
        }
    }

    by_key.into_values().collect()
}

/// Parses `tailscale status --json` output into Windows `DiscoveredHost` candidates.
/// Pure function suitable for offline unit testing without the Tailscale daemon installed.
pub fn parse_tailscale_status_json(raw_json: &str) -> Vec<DiscoveredHost> {
    if raw_json.len() > MAX_TAILSCALE_STDOUT_BYTES {
        return Vec::new();
    }
    let Ok(val) = serde_json::from_str::<serde_json::Value>(raw_json) else {
        return Vec::new();
    };
    let Some(peers) = val.get("Peer").and_then(|v| v.as_object()) else {
        return Vec::new();
    };

    let mut out = Vec::new();
    let mut seen_ips: HashSet<String> = HashSet::new();
    for peer in peers.values() {
        let os = peer
            .get("OS")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if !os.eq_ignore_ascii_case("windows") {
            continue;
        }
        let ips = peer
            .get("TailscaleIPs")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str())
                    .filter_map(|s| s.trim().parse::<IpAddr>().ok())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        // Prefer unicast non-loopback IPv4 Tailscale address (100.x.y.z), fall back to unicast IPv6.
        let selected_ip = ips
            .iter()
            .find_map(|ip| match ip {
                IpAddr::V4(v4)
                    if !v4.is_loopback()
                        && !v4.is_unspecified()
                        && !v4.is_multicast()
                        && !v4.is_broadcast() =>
                {
                    Some(*ip)
                }
                _ => None,
            })
            .or_else(|| {
                ips.iter()
                    .find(|ip| !ip.is_loopback() && !ip.is_unspecified() && !ip.is_multicast())
                    .copied()
            });
        let Some(ip) = selected_ip else {
            continue;
        };
        let ip_str = ip.to_string();
        if !seen_ips.insert(ip_str.clone()) {
            continue;
        }

        let online = peer
            .get("Online")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let raw_dns = peer
            .get("DNSName")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().trim_end_matches('.'))
            .filter(|s| !s.is_empty());
        let raw_hostname = peer
            .get("HostName")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let name = raw_hostname
            .and_then(|s| strip_control_and_bidi(s, 80))
            .or_else(|| {
                raw_dns
                    .and_then(|d| d.split('.').next())
                    .and_then(|s| strip_control_and_bidi(s, 80))
            })
            .unwrap_or_else(|| ip_str.clone());
        let hostname = raw_dns
            .and_then(|s| strip_control_and_bidi(s, 128))
            .unwrap_or_else(|| ip_str.clone());

        out.push(DiscoveredHost {
            source: DiscoverySource::Tailscale,
            name,
            hostname,
            ip: ip_str,
            port: NATIVE_DEFAULT_PORT,
            host_version: None,
            cert_fp_prefix: None,
            quic_enabled: false,
            online,
            host_ready: false,
        });
    }
    // Prioritize online peers BEFORE truncating to MAX_DISCOVERED_HOSTS so large tailnets never drop online nodes.
    out.sort_by(|a, b| {
        b.online
            .cmp(&a.online)
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
            .then_with(|| a.ip.cmp(&b.ip))
    });
    out.truncate(MAX_DISCOVERED_HOSTS);
    out
}

fn tailscale_binary_candidates() -> Vec<String> {
    let mut candidates = vec!["tailscale".to_string()];
    #[cfg(target_os = "windows")]
    {
        if let Ok(pf) = std::env::var("ProgramFiles") {
            let trimmed = pf.trim();
            if !trimmed.is_empty() {
                let path = std::path::Path::new(trimmed)
                    .join("Tailscale")
                    .join("tailscale.exe");
                // Do not call sync `Path::is_file()` on an async worker thread; spawn skips NotFound cleanly.
                candidates.push(path.to_string_lossy().into_owned());
            }
        }
    }
    candidates
}

async fn run_tailscale_status_json(deadline: tokio::time::Instant) -> Option<String> {
    for bin in tailscale_binary_candidates() {
        if tokio::time::Instant::now() >= deadline {
            return None;
        }
        let mut cmd = tokio::process::Command::new(&bin);
        cmd.args(["status", "--json"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        #[cfg(target_os = "windows")]
        {
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let Ok(mut child) = cmd.spawn() else {
            continue;
        };
        let Some(stdout) = child.stdout.take() else {
            let _ = child.kill().await;
            return None;
        };
        let mut limited = stdout.take((MAX_TAILSCALE_STDOUT_BYTES as u64) + 1);
        let mut buf = Vec::new();
        let read_res = tokio::time::timeout_at(deadline, limited.read_to_end(&mut buf)).await;
        let Ok(Ok(_)) = read_res else {
            let _ = child.kill().await;
            return None;
        };
        if buf.is_empty() || buf.len() > MAX_TAILSCALE_STDOUT_BYTES {
            let _ = child.kill().await;
            return None;
        }
        let status_res = tokio::time::timeout_at(deadline, child.wait()).await;
        let Ok(Ok(status)) = status_res else {
            let _ = child.kill().await;
            return None;
        };
        if !status.success() {
            return None;
        }
        return String::from_utf8(buf).ok();
    }
    None
}

/// Discovers Windows peers from the local `tailscale` CLI (`CREATE_NO_WINDOW`) and runs bounded
/// concurrent TCP `:4685` reachability probes on online peers to flag `host_ready`.
/// Shares a single strict deadline across both the CLI call and all TCP reachability probes.
pub async fn discover_tailscale_peers(timeout: Duration) -> Vec<DiscoveredHost> {
    let bounded = timeout.clamp(Duration::from_millis(300), Duration::from_secs(4));
    let deadline = tokio::time::Instant::now() + bounded;
    let cli_deadline = deadline.min(tokio::time::Instant::now() + Duration::from_secs(2));
    let Some(raw_json) = run_tailscale_status_json(cli_deadline).await else {
        return Vec::new();
    };
    let mut peers = parse_tailscale_status_json(&raw_json);
    if peers.is_empty() || tokio::time::Instant::now() >= deadline {
        return peers;
    }

    let sem = Arc::new(Semaphore::new(MAX_TAILSCALE_CONCURRENT_PROBES));
    let mut join_set = JoinSet::new();
    for (idx, peer) in peers
        .iter()
        .enumerate()
        .filter(|(_, p)| p.online)
        .take(MAX_TAILSCALE_PROBE_PEERS)
    {
        let Ok(ip) = peer.ip.parse::<IpAddr>() else {
            continue;
        };
        let port = peer.port;
        let sem = sem.clone();
        join_set.spawn(async move {
            let Ok(_permit) = sem.acquire_owned().await else {
                return (idx, false);
            };
            let probe_deadline = deadline.min(
                tokio::time::Instant::now() + Duration::from_millis(TAILSCALE_PROBE_TIMEOUT_MS),
            );
            let addr = SocketAddr::new(ip, port);
            let ready = tokio::time::timeout_at(probe_deadline, TcpStream::connect(addr))
                .await
                .is_ok_and(|res| res.is_ok());
            (idx, ready)
        });
    }

    let _ = tokio::time::timeout_at(deadline, async {
        while let Some(res) = join_set.join_next().await {
            if let Ok((idx, ready)) = res
                && let Some(peer) = peers.get_mut(idx)
            {
                peer.host_ready = ready;
            }
        }
    })
    .await;
    join_set.abort_all();

    peers
}

/// Merges, deduplicates, and deterministically sorts LAN mDNS and Tailscale discovery results.
pub fn merge_discovered_hosts(
    lan: Vec<DiscoveredHost>,
    tailscale: Vec<DiscoveredHost>,
) -> Vec<DiscoveredHost> {
    let mut by_key: HashMap<(String, u16), DiscoveredHost> = HashMap::new();
    for host in lan.into_iter().chain(tailscale) {
        let key = (host.ip.clone(), host.port);
        match by_key.get_mut(&key) {
            Some(existing) => {
                existing.online |= host.online;
                existing.host_ready |= host.host_ready;
                existing.quic_enabled |= host.quic_enabled;
                if existing.host_version.is_none() {
                    existing.host_version = host.host_version;
                }
                if existing.cert_fp_prefix.is_none() {
                    existing.cert_fp_prefix = host.cert_fp_prefix;
                }
            }
            None => {
                by_key.insert(key, host);
            }
        }
    }
    let mut merged: Vec<DiscoveredHost> = by_key.into_values().collect();
    merged.sort_by(|a, b| {
        b.host_ready
            .cmp(&a.host_ready)
            .then_with(|| b.online.cmp(&a.online))
            .then_with(|| {
                let rank = |s: DiscoverySource| match s {
                    DiscoverySource::Lan => 0u8,
                    DiscoverySource::Tailscale => 1u8,
                };
                rank(a.source).cmp(&rank(b.source))
            })
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
            .then_with(|| a.ip.cmp(&b.ip))
    });
    merged.truncate(MAX_DISCOVERED_HOSTS);
    merged
}

/// Runs an on-demand concurrent LAN mDNS + Tailscale peer scan bounded by `timeout`.
pub async fn discover_nearby_hosts(timeout: Duration) -> Vec<DiscoveredHost> {
    let bounded = timeout.clamp(Duration::from_millis(300), Duration::from_secs(4));
    let (lan, tailscale) = tokio::join!(
        discover_lan_mdns_hosts(bounded),
        discover_tailscale_peers(bounded),
    );
    merge_discovered_hosts(lan, tailscale)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cert_fingerprint_normalization_and_constant_time_verification() {
        let raw_bytes = [0xABu8; 32];
        let hex_lower = "ab".repeat(32);
        let hex_colon = vec!["AB"; 32].join(":");

        assert_eq!(normalize_cert_fingerprint_hex(&hex_colon).as_deref(), Some(hex_lower.as_str()));
        assert_eq!(parse_cert_fingerprint_bytes(&hex_colon), Some(raw_bytes));
        assert_eq!(format_cert_fingerprint_colon(&hex_lower).as_deref(), Some(hex_colon.as_str()));
        assert_eq!(cert_fingerprint_prefix16(&hex_colon).as_deref(), Some("abababababababab"));
        assert_eq!(
            format_short_fingerprint(&hex_lower).as_deref(),
            Some("ABAB:ABAB:ABAB:ABAB")
        );

        assert!(verify_pinned_cert_sha256(&hex_colon, &raw_bytes).is_ok());

        let mut wrong = raw_bytes;
        wrong[31] ^= 0x01;
        let err = verify_pinned_cert_sha256(&hex_lower, &wrong).unwrap_err();
        assert!(err.to_ascii_lowercase().contains("fingerprint mismatch"));
        assert!(crate::desktop::reconnect::is_non_recoverable_disconnect_error(&err));

        // Malformed pins fail closed
        assert!(normalize_cert_fingerprint_hex("not-hex").is_none());
        assert!(normalize_cert_fingerprint_hex("abcd").is_none());
        assert!(verify_pinned_cert_sha256("abcd", &raw_bytes).is_err());
    }

    #[test]
    fn pairing_uri_round_trip_shorthand_and_validation() {
        let fp = "0123456789abcdef".repeat(4);
        let original = PairingUri {
            host: "192.0.2.42".into(),
            port: 4685,
            name: Some("Studio PC & Render".into()),
            token: Some("VXD-DEMO-1234-ABCD".into()),
            fingerprint: Some(fp.clone()),
            role: None,
            expires_at_unix: None,
        };
        let encoded = format_pairing_uri(&original).expect("format pairing uri");
        assert!(encoded.starts_with("versyxdesk://pair?"));
        assert!(!encoded.contains("role=") && !encoded.contains("exp="));
        let decoded = parse_pairing_uri(&encoded).expect("parse formatted uri");
        assert_eq!(decoded, original);
        // Debug representation must always redact tokens
        let dbg = format!("{original:?}");
        assert!(dbg.contains("[REDACTED]") && !dbg.contains("VXD-DEMO-1234-ABCD"));

        // Shorthand form `versyxdesk://host:port?...` + colon-separated uppercase fp
        let colon_fp = format_cert_fingerprint_colon(&fp).unwrap();
        let shorthand = format!(
            "  <versyxdesk://198.51.100.7:14685?name=Lab%20Rig&token=VXD-DEMO-9999&fp={colon_fp}>  "
        );
        let parsed_short = parse_pairing_uri(&shorthand).expect("shorthand uri");
        assert_eq!(parsed_short.host, "198.51.100.7");
        assert_eq!(parsed_short.port, 14685);
        assert_eq!(parsed_short.name.as_deref(), Some("Lab Rig"));
        assert_eq!(parsed_short.token.as_deref(), Some("VXD-DEMO-9999"));
        assert_eq!(parsed_short.fingerprint.as_deref(), Some(fp.as_str()));

        // IPv6 literal shorthand
        let v6 = parse_pairing_uri("versyxdesk://[2001:db8::10]:4685?token=VXD-DEMO-V6").unwrap();
        assert_eq!(v6.host, "2001:db8::10");
        assert_eq!(v6.port, 4685);

        // Reject invalid & security-sensitive inputs cleanly
        assert!(parse_pairing_uri("").is_err());
        assert!(parse_pairing_uri("https://192.0.2.10:4685").is_err());
        assert!(parse_pairing_uri("versyxdesk://pair?port=4685").is_err());
        assert!(parse_pairing_uri("versyxdesk://pair:4685?host=192.0.2.10").is_err());
        assert!(parse_pairing_uri("versyxdesk://pair?host=192.0.2.10&port=0").is_err());
        assert!(parse_pairing_uri("versyxdesk://pair?host=192.0.2.10&fp=badhex").is_err());
        assert!(parse_pairing_uri("versyxdesk://pair?host=192.0.2.10%0d%0a&port=4685").is_err());
        // Raw CRLF/tab/BiDi rejected BEFORE Url::parse
        assert!(parse_pairing_uri("versyxdesk://pair?host=192.0.2.10\r\n&token=VXD-\r\nDEMO").is_err());
        assert!(parse_pairing_uri(&format!("versyxdesk://pair?host=192.0.2.10&fp={}%0d%0a", &fp[..64])).is_err());
        assert!(parse_pairing_uri("versyxdesk://pair?host=192.0.2.10%E2%80%AE.trusted.local").is_err());
        assert!(parse_pairing_uri("versyxdesk://pair?host=192.0.2.10\u{200F}").is_err());
        // Authority userinfo spoofing rejected
        assert!(parse_pairing_uri("versyxdesk://office-pc@203.0.113.99:4685?token=VXD-DEMO").is_err());
        // Malformed host:port / unbalanced brackets / zone-id rejected
        assert!(parse_pairing_uri("versyxdesk://pair?host=192.0.2.10:9999").is_err());
        assert!(parse_pairing_uri("versyxdesk://pair?host=[2001:db8::10").is_err());
        assert!(parse_pairing_uri("versyxdesk://pair?host=2001:db8::1%25eth0").is_err());
        // Duplicate fp= downgrade & duplicate host= rejected
        assert!(parse_pairing_uri(&format!("versyxdesk://pair?host=192.0.2.10&fp={fp}&fp=")).is_err());
        assert!(parse_pairing_uri("versyxdesk://pair?host=192.0.2.10&host=198.51.100.1").is_err());
        // Non-action authority port is NOT inherited when query ?host= overrides authority
        let overridden = parse_pairing_uri("versyxdesk://192.0.2.10:9999?host=198.51.100.5").unwrap();
        assert_eq!(overridden.host, "198.51.100.5");
        assert_eq!(overridden.port, NATIVE_DEFAULT_PORT);
        // format_pairing_uri rejects raw CRLF in token rather than silently trimming
        assert!(
            format_pairing_uri(&PairingUri {
                host: "192.0.2.10".into(),
                port: 4685,
                name: None,
                token: Some("VXD-DEMO\r\n".into()),
                fingerprint: None,
                role: None,
                expires_at_unix: None,
            })
            .is_err()
        );
        // BiDi/control-only names collapse to None after post-filter re-trim
        assert_eq!(strip_control_and_bidi("\u{202E}   \u{200F}\x07", 80), None);
        assert!(normalize_cert_fingerprint_hex(&format!("{fp}\r\n")).is_none());
    }

    #[test]
    fn mdns_query_and_announcement_round_trip_and_dos_rejection() {
        // Strict LAN IPv4 scope: only RFC 1918 private + RFC 3927 link-local
        assert!(is_discoverable_lan_ipv4(Ipv4Addr::new(10, 0, 0, 12)));
        assert!(is_discoverable_lan_ipv4(Ipv4Addr::new(172, 16, 4, 8)));
        assert!(is_discoverable_lan_ipv4(Ipv4Addr::new(192, 168, 1, 55)));
        assert!(is_discoverable_lan_ipv4(Ipv4Addr::new(169, 254, 10, 20)));
        for non_lan in [
            Ipv4Addr::new(8, 8, 8, 8),
            Ipv4Addr::new(192, 0, 2, 55),
            Ipv4Addr::new(100, 64, 0, 10),
            Ipv4Addr::new(0, 0, 0, 1),
            Ipv4Addr::new(240, 0, 0, 1),
            Ipv4Addr::LOCALHOST,
            MDNS_MULTICAST_V4,
            Ipv4Addr::BROADCAST,
        ] {
            assert!(!is_discoverable_lan_ipv4(non_lan), "{non_lan} must not be LAN-discoverable");
        }

        let query = build_mdns_ptr_query(true);
        let qm = parse_mdns_query_wants_versyxdesk(&query).expect("query should match");
        assert!(qm.wants_service_record);
        assert!(qm.unicast_requested);

        // Apple Bonjour two-stage resolution sends SRV/TXT for the service instance and A for
        // `<hostname>.local.` — verify `parse_mdns_query_for_host` matches all three while
        // ignoring unrelated `.local.` queries.
        let mut srv_query = vec![0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
        encode_dns_name(&mut srv_query, "STUDIO-PC._versyxdesk._tcp.local.").unwrap();
        srv_query.extend_from_slice(&DNS_TYPE_SRV.to_be_bytes());
        srv_query.extend_from_slice(&(DNS_CLASS_IN | DNS_QCLASS_UNICAST_RESPONSE).to_be_bytes());
        let srv_match = parse_mdns_query_for_host(
            &srv_query,
            Some("STUDIO-PC._versyxdesk._tcp.local."),
            Some("studio-pc.local."),
        )
        .expect("SRV resolve query should match");
        assert!(srv_match.wants_service_record);
        assert!(srv_match.unicast_requested);

        let mut txt_query = vec![0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
        encode_dns_name(&mut txt_query, "STUDIO-PC._versyxdesk._tcp.local.").unwrap();
        txt_query.extend_from_slice(&DNS_TYPE_TXT.to_be_bytes());
        txt_query.extend_from_slice(&DNS_CLASS_IN.to_be_bytes());
        let txt_match = parse_mdns_query_for_host(
            &txt_query,
            Some("STUDIO-PC._versyxdesk._tcp.local."),
            Some("studio-pc.local."),
        )
        .expect("TXT resolve query should match");
        assert!(txt_match.wants_service_record);
        assert!(!txt_match.unicast_requested);

        let mut a_query = vec![0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
        encode_dns_name(&mut a_query, "studio-pc.local.").unwrap();
        a_query.extend_from_slice(&DNS_TYPE_A.to_be_bytes());
        a_query.extend_from_slice(&DNS_CLASS_IN.to_be_bytes());
        let a_match = parse_mdns_query_for_host(
            &a_query,
            Some("STUDIO-PC._versyxdesk._tcp.local."),
            Some("studio-pc.local."),
        )
        .expect("A resolve query should match");
        assert!(a_match.wants_service_record);
        assert!(!a_match.unicast_requested);

        let mut other_a = vec![0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
        encode_dns_name(&mut other_a, "printer.local.").unwrap();
        other_a.extend_from_slice(&DNS_TYPE_A.to_be_bytes());
        other_a.extend_from_slice(&DNS_CLASS_IN.to_be_bytes());
        assert!(parse_mdns_query_for_host(
            &other_a,
            Some("STUDIO-PC._versyxdesk._tcp.local."),
            Some("studio-pc.local."),
        )
        .is_none());

        let record = MdnsServiceRecord {
            instance_name: "STUDIO-PC".into(),
            hostname_local: "studio-pc.local.".into(),
            ip: Ipv4Addr::new(192, 168, 0, 55),
            port: 4685,
            host_version: "0.1.10".into(),
            cert_fp_prefix: "aabbccddeeff0011".into(),
            quic_enabled: true,
        };
        let pkt = build_mdns_service_announcement(&record, 120).expect("build announcement");
        let found = parse_mdns_response(&pkt);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].source, DiscoverySource::Lan);
        assert_eq!(found[0].name, "STUDIO-PC");
        assert_eq!(found[0].hostname, "studio-pc.local");
        assert_eq!(found[0].ip, "192.168.0.55");
        assert_eq!(found[0].port, 4685);
        assert_eq!(found[0].host_version.as_deref(), Some("0.1.10"));
        assert_eq!(found[0].cert_fp_prefix.as_deref(), Some("aabbccddeeff0011"));
        assert!(found[0].quic_enabled);
        assert!(found[0].host_ready);

        // Legacy mDNS record without `quic=1` decodes with `quic_enabled == false`
        let mut legacy_rec = record.clone();
        legacy_rec.quic_enabled = false;
        let legacy_pkt = build_mdns_service_announcement(&legacy_rec, 120).expect("legacy pkt");
        let legacy_found = parse_mdns_response(&legacy_pkt);
        assert_eq!(legacy_found.len(), 1);
        assert!(!legacy_found[0].quic_enabled);

        // Explicit `quic=0` TXT entry also parses as `quic_enabled == false`
        let mut quic0_pkt = pkt.clone();
        if let Some(pos) = quic0_pkt.windows(6).position(|w| w == b"quic=1") {
            quic0_pkt[pos + 5] = b'0';
        }
        let quic0_found = parse_mdns_response(&quic0_pkt);
        assert_eq!(quic0_found.len(), 1);
        assert!(!quic0_found[0].quic_enabled);

        // Goodbye packet (TTL = 0) MUST NOT surface a discovered host
        let goodbye = build_mdns_service_announcement(&record, 0).expect("build goodbye");
        assert!(parse_mdns_response(&goodbye).is_empty());

        // RFC 6762 §10.1 PTR goodbye (PTR TTL=0 + SRV/A TTL=120) MUST NOT resurrect via SRV fallback
        let mut mixed_goodbye = Vec::new();
        mixed_goodbye.extend_from_slice(&0u16.to_be_bytes());
        mixed_goodbye.extend_from_slice(&0x8400u16.to_be_bytes());
        mixed_goodbye.extend_from_slice(&0u16.to_be_bytes());
        mixed_goodbye.extend_from_slice(&3u16.to_be_bytes());
        mixed_goodbye.extend_from_slice(&0u16.to_be_bytes());
        mixed_goodbye.extend_from_slice(&0u16.to_be_bytes());
        let inst = format!("STUDIO-PC.{MDNS_SERVICE_TYPE}");
        let mut ptr_r = Vec::new();
        encode_dns_name(&mut ptr_r, &inst).unwrap();
        push_dns_record(&mut mixed_goodbye, MDNS_SERVICE_TYPE, DNS_TYPE_PTR, DNS_CLASS_IN, 0, &ptr_r).unwrap();
        let mut srv_r = Vec::new();
        srv_r.extend_from_slice(&0u16.to_be_bytes());
        srv_r.extend_from_slice(&0u16.to_be_bytes());
        srv_r.extend_from_slice(&4685u16.to_be_bytes());
        encode_dns_name(&mut srv_r, "studio-pc.local.").unwrap();
        push_dns_record(&mut mixed_goodbye, &inst, DNS_TYPE_SRV, DNS_CLASS_IN, 120, &srv_r).unwrap();
        push_dns_record(&mut mixed_goodbye, "studio-pc.local.", DNS_TYPE_A, DNS_CLASS_IN, 120, &[192, 168, 0, 55]).unwrap();
        assert!(parse_mdns_response(&mixed_goodbye).is_empty());

        // Malformed hostname_local (dots/control chars) gets sanitized safely
        let mut dirty_host_rec = record.clone();
        dirty_host_rec.hostname_local = "...\x07\u{202E}.local.".into();
        let dirty_pkt = build_mdns_service_announcement(&dirty_host_rec, 120).expect("sanitized host");
        let dirty_found = parse_mdns_response(&dirty_pkt);
        assert_eq!(dirty_found.len(), 1);
        assert_eq!(dirty_found[0].hostname, "versyxdesk-host.local");

        // TXT fp= with trailing garbage MUST be rejected (not truncated to valid 16-hex prefix)
        assert_eq!(sanitize_txt_fp_prefix("0123456789abcdef<injected>"), None);
        assert_eq!(sanitize_txt_fp_prefix("0123456789ABCDEF"), Some("0123456789abcdef".into()));

        // Loopback & public IPv4 MUST be refused by builder
        let mut loop_rec = record.clone();
        loop_rec.ip = Ipv4Addr::LOCALHOST;
        assert!(build_mdns_service_announcement(&loop_rec, 120).is_err());
        let mut pub_rec = record.clone();
        pub_rec.ip = Ipv4Addr::new(8, 8, 8, 8);
        assert!(build_mdns_service_announcement(&pub_rec, 120).is_err());

        // Cyclic, header-pointing (< 12), forward-pointer, qdcount > 32, and truncated PTR RDATA MUST fail cleanly
        let cyclic = vec![
            0x00, 0x00, 0x84, 0x00, // ID=0, QR=1
            0x00, 0x00, 0x00, 0x01, // ANCOUNT=1
            0x00, 0x00, 0x00, 0x00,
            0xC0, 0x0C, // self-pointing compression pointer at offset 12 -> 12
            0x00, 0x0C, 0x00, 0x01, 0x00, 0x00, 0x00, 0x78, 0x00, 0x02, 0xC0, 0x0C,
        ];
        assert!(parse_mdns_response(&cyclic).is_empty());
        assert!(parse_mdns_query_wants_versyxdesk(&cyclic).is_none());

        let header_ptr = vec![
            0x00, 0x00, 0x00, 0x00,
            0x00, 0x01, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00,
            0xC0, 0x04, 0x00, 0x0C, 0x00, 0x01, // pointer to offset 4 (inside 12-byte DNS header)
        ];
        assert!(decode_dns_name(&header_ptr, 12).is_none());

        let loop_2hop = vec![
            0x00, 0x00, 0x00, 0x00,
            0x00, 0x01, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00,
            0x01, b'a', 0xC0, 0x0C, // label 'a' at 12, then jump back to 12
        ];
        assert!(decode_dns_name(&loop_2hop, 12).is_none());

        let forward_ptr = vec![
            0x00, 0x00, 0x00, 0x00,
            0x00, 0x01, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00,
            0xC0, 0x0E, 0xC0, 0x0C, 0x00, 0x0C, 0x00, 0x01,
        ];
        assert!(parse_mdns_query_wants_versyxdesk(&forward_ptr).is_none());

        // qdcount > MAX_DNS_QUESTIONS_PER_PACKET MUST be rejected outright (never clamped)
        let mut bad_qd = pkt.clone();
        bad_qd[4] = 0x00;
        bad_qd[5] = 40;
        assert!(parse_mdns_response(&bad_qd).is_empty());

        // Truncated packet MUST return empty (not partial records)
        let truncated = &pkt[..pkt.len() - 2];
        assert!(parse_mdns_response(truncated).is_empty());
    }

    #[test]
    fn tailscale_status_json_filters_windows_peers_and_merges_cleanly() {
        let sample = r#"{
            "Peer": {
                "node-win-1": {
                    "HostName": "Workstation-A",
                    "DNSName": "workstation-a.tailnet.ts.net.",
                    "OS": "windows",
                    "Online": true,
                    "TailscaleIPs": ["100.64.0.10", "fd7a:115c:a1e0::10"]
                },
                "node-linux": {
                    "HostName": "homelab-box",
                    "DNSName": "homelab-box.tailnet.ts.net.",
                    "OS": "linux",
                    "Online": true,
                    "TailscaleIPs": ["100.64.0.20"]
                },
                "node-win-offline": {
                    "HostName": "Laptop-B",
                    "DNSName": "laptop-b.tailnet.ts.net.",
                    "OS": "Windows",
                    "Online": false,
                    "TailscaleIPs": ["100.64.0.30"]
                }
            }
        }"#;
        let ts = parse_tailscale_status_json(sample);
        assert_eq!(ts.len(), 2);
        let online_peer = ts.iter().find(|h| h.ip == "100.64.0.10").unwrap();
        assert_eq!(online_peer.source, DiscoverySource::Tailscale);
        assert_eq!(online_peer.name, "Workstation-A");
        assert_eq!(online_peer.hostname, "workstation-a.tailnet.ts.net");
        assert!(online_peer.online);
        assert!(!online_peer.host_ready);

        let lan = vec![DiscoveredHost {
            source: DiscoverySource::Lan,
            name: "Studio LAN".into(),
            hostname: "studio.local".into(),
            ip: "192.0.2.15".into(),
            port: 4685,
            host_version: Some("0.1.10".into()),
            cert_fp_prefix: Some("0123456789abcdef".into()),
            quic_enabled: true,
            online: true,
            host_ready: true,
        }];
        let merged = merge_discovered_hosts(lan, ts);
        assert_eq!(merged.len(), 3);
        // Host-ready LAN comes first, then online Tailscale, then offline Tailscale
        assert_eq!(merged[0].ip, "192.0.2.15");
        assert!(merged[0].quic_enabled);
        assert_eq!(merged[1].ip, "100.64.0.10");
        assert_eq!(merged[2].ip, "100.64.0.30");

        // Deduplicating matching (ip, port) entries preserves `quic_enabled` regardless of order
        let a = vec![DiscoveredHost {
            source: DiscoverySource::Lan,
            name: "Studio".into(),
            hostname: "studio.local".into(),
            ip: "192.0.2.15".into(),
            port: 4685,
            host_version: None,
            cert_fp_prefix: None,
            quic_enabled: false,
            online: true,
            host_ready: true,
        }];
        let b = vec![DiscoveredHost {
            source: DiscoverySource::Tailscale,
            name: "Studio".into(),
            hostname: "studio.ts.net".into(),
            ip: "192.0.2.15".into(),
            port: 4685,
            host_version: Some("0.1.29".into()),
            cert_fp_prefix: Some("0123456789abcdef".into()),
            quic_enabled: true,
            online: true,
            host_ready: true,
        }];
        let dedup = merge_discovered_hosts(a, b);
        assert_eq!(dedup.len(), 1);
        assert!(dedup[0].quic_enabled);
    }

    #[test]
    fn pairing_uri_scoped_role_exp_companion_uri_and_unified_parser() {
        let fp = "0123456789abcdef".repeat(4);

        // Scoped pairing URI with advisory role + exp round-trip
        let scoped = PairingUri {
            host: "198.51.100.7".into(),
            port: 4685,
            name: Some("Support Guest".into()),
            token: Some("VXD-DEMO-GUEST-1111".into()),
            fingerprint: Some(fp.clone()),
            role: Some(TokenRole::SupportGuest),
            expires_at_unix: Some(1_900_000_000),
        };
        let scoped_encoded = format_pairing_uri(&scoped).expect("format scoped uri");
        assert!(scoped_encoded.contains("role=support_guest"));
        assert!(scoped_encoded.contains("exp=1900000000"));
        assert_eq!(
            parse_pairing_uri(&scoped_encoded).expect("parse scoped uri"),
            scoped
        );

        // Reject invalid role/exp and duplicates
        assert!(
            parse_pairing_uri("versyxdesk://pair?host=192.0.2.1&role=admin").is_err()
        );
        assert!(
            parse_pairing_uri("versyxdesk://pair?host=192.0.2.1&role=").is_err()
        );
        assert!(
            parse_pairing_uri("versyxdesk://pair?host=192.0.2.1&role=owner&role=view_only")
                .is_err()
        );
        assert!(parse_pairing_uri("versyxdesk://pair?host=192.0.2.1&exp=0").is_err());
        assert!(parse_pairing_uri("versyxdesk://pair?host=192.0.2.1&exp=-50").is_err());
        assert!(parse_pairing_uri("versyxdesk://pair?host=192.0.2.1&exp=+100").is_err());
        assert!(parse_pairing_uri("versyxdesk://pair?host=192.0.2.1&exp=abc").is_err());
        assert!(
            parse_pairing_uri("versyxdesk://pair?host=192.0.2.1&exp=100&exp=200").is_err()
        );
        assert!(
            format_pairing_uri(&PairingUri {
                host: "192.0.2.1".into(),
                port: 4685,
                expires_at_unix: Some(0),
                ..Default::default()
            })
            .is_err()
        );

        // Companion Bridge URI format, round-trip, token redaction & strict validation
        let companion = CompanionPairingUri {
            host: "192.0.2.20".into(),
            port: COMPANION_DEFAULT_PORT,
            fingerprint: fp.clone(),
            token: "VXDC-DEMO-7777-8888".into(),
            name: Some("Studio Desktop".into()),
            device: Some("iPhone 16 Pro".into()),
            version: COMPANION_PAIRING_URI_VERSION,
            tunnel_ssh: true,
        };
        let comp_encoded =
            format_companion_pairing_uri(&companion).expect("format companion uri");
        assert!(comp_encoded.starts_with("versyxdesk://companion?"));
        assert!(comp_encoded.contains("v=1"));
        assert!(comp_encoded.contains("tunnel=ssh"));
        assert_eq!(
            parse_companion_pairing_uri(&comp_encoded).expect("parse companion uri"),
            companion
        );
        let comp_dbg = format!("{companion:?}");
        assert!(comp_dbg.contains("[REDACTED]") && !comp_dbg.contains("VXDC-DEMO-7777-8888"));

        // parse_pairing_uri MUST explicitly reject `versyxdesk://companion?...`
        assert!(parse_pairing_uri(&comp_encoded).is_err());
        assert!(
            parse_pairing_uri(&format!(
                "versyxdesk://COMPANION?host=192.0.2.20&fp={fp}&token=VXDC-DEMO"
            ))
            .is_err()
        );

        // Default port & colon-separated uppercase fingerprint normalization on Companion URI
        let colon_fp = format_cert_fingerprint_colon(&fp).unwrap();
        let minimal_comp = parse_companion_pairing_uri(&format!(
            "versyxdesk://companion?host=192.0.2.21&fp={colon_fp}&token=VXDC-DEMO-MIN"
        ))
        .expect("parse minimal companion uri");
        assert_eq!(minimal_comp.port, COMPANION_DEFAULT_PORT);
        assert_eq!(minimal_comp.fingerprint, fp);
        assert_eq!(minimal_comp.version, 1);
        assert!(!minimal_comp.tunnel_ssh);

        // Companion URI strict rejections (missing fp, missing token, bad version/tunnel, authority port, wrong authority)
        assert!(
            parse_companion_pairing_uri("versyxdesk://companion?host=192.0.2.20&token=VXDC-DEMO")
                .is_err()
        );
        assert!(
            parse_companion_pairing_uri(&format!(
                "versyxdesk://companion?host=192.0.2.20&fp={fp}"
            ))
            .is_err()
        );
        assert!(
            parse_companion_pairing_uri(&format!(
                "versyxdesk://companion?host=192.0.2.20&fp={fp}&token=VXDC-DEMO&v=2"
            ))
            .is_err()
        );
        assert!(
            parse_companion_pairing_uri(&format!(
                "versyxdesk://companion?host=192.0.2.20&fp={fp}&token=VXDC-DEMO&tunnel=udp"
            ))
            .is_err()
        );
        assert!(
            parse_companion_pairing_uri(&format!(
                "versyxdesk://companion:4686?host=192.0.2.20&fp={fp}&token=VXDC-DEMO"
            ))
            .is_err()
        );
        // Reject signed/URL-decoded `+` or whitespace in ?port= and ?v=
        assert!(
            parse_companion_pairing_uri(&format!(
                "versyxdesk://companion?host=192.0.2.20&port=+4686&fp={fp}&token=VXDC-DEMO"
            ))
            .is_err()
        );
        assert!(
            parse_companion_pairing_uri(&format!(
                "versyxdesk://companion?host=192.0.2.20&port=%2B4686&fp={fp}&token=VXDC-DEMO"
            ))
            .is_err()
        );
        assert!(
            parse_companion_pairing_uri(&format!(
                "versyxdesk://companion?host=192.0.2.20&fp={fp}&token=VXDC-DEMO&v=+1"
            ))
            .is_err()
        );
        assert!(
            parse_companion_pairing_uri(&format!(
                "versyxdesk://companion?host=192.0.2.20&fp={fp}&token=VXDC-DEMO&v=%2B1"
            ))
            .is_err()
        );
        assert!(parse_companion_pairing_uri(&scoped_encoded).is_err());

        // Unified `parse_any_pairing_uri` dispatches both host & companion URIs cleanly
        assert_eq!(
            parse_any_pairing_uri(&scoped_encoded).expect("any host"),
            VersyxPairingUri::Host(scoped)
        );
        assert_eq!(
            parse_any_pairing_uri(&comp_encoded).expect("any companion"),
            VersyxPairingUri::Companion(companion)
        );
    }

    #[test]
    fn select_host_pairing_addresses_prioritizes_lan_tailscale_and_filters_virtual_nics() {
        use crate::desktop::power::LocalIpv4Adapter;

        // 1. Explicit non-unspecified bind returns ONLY the exact bound address & classification
        let explicit_lan = select_host_pairing_addresses(
            SocketAddr::new(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 20)), 4685),
            Some(Ipv4Addr::new(10, 0, 0, 5)),
            None,
            &[],
        );
        assert_eq!(explicit_lan.len(), 1);
        assert_eq!(explicit_lan[0].ip, "192.168.1.20");
        assert_eq!(explicit_lan[0].kind, PairingAddressKind::Lan);

        let explicit_ts = select_host_pairing_addresses(
            SocketAddr::new(IpAddr::V4(Ipv4Addr::new(100, 64, 0, 12)), 4685),
            None,
            None,
            &[],
        );
        assert_eq!(explicit_ts.len(), 1);
        assert_eq!(explicit_ts[0].kind, PairingAddressKind::Tailscale);

        let explicit_loop = select_host_pairing_addresses(
            SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 4685),
            None,
            None,
            &[],
        );
        assert_eq!(explicit_loop.len(), 1);
        assert_eq!(explicit_loop[0].kind, PairingAddressKind::Loopback);

        // 2. Wildcard bind orders: primary LAN -> Tailscale (even though is_virtual=true!) ->
        //    other physical LAN -> other physical NIC, excluding Hyper-V/WSL virtual adapters.
        let mk_adapter = |ip: Ipv4Addr, is_virtual: bool| LocalIpv4Adapter {
            ipv4: ip,
            broadcast: Ipv4Addr::BROADCAST,
            mac: None,
            is_virtual,
        };
        let adapters = vec![
            mk_adapter(Ipv4Addr::new(172, 24, 0, 1), true), // WSL virtual NIC (must be skipped)
            mk_adapter(Ipv4Addr::new(10, 0, 0, 42), false), // Secondary physical LAN
            mk_adapter(Ipv4Addr::new(100, 99, 1, 2), true), // Tailscale Wintun (must be kept!)
            mk_adapter(Ipv4Addr::new(192, 168, 1, 50), false), // Primary LAN (deduped)
            mk_adapter(Ipv4Addr::new(198, 51, 100, 9), false), // Routed non-RFC1918 physical NIC
        ];
        let wildcard = select_host_pairing_addresses(
            SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 4685),
            Some(Ipv4Addr::new(192, 168, 1, 50)),
            None,
            &adapters,
        );
        let summary: Vec<(&str, PairingAddressKind)> =
            wildcard.iter().map(|a| (a.ip.as_str(), a.kind)).collect();
        assert_eq!(
            summary,
            vec![
                ("192.168.1.50", PairingAddressKind::Lan),
                ("100.99.1.2", PairingAddressKind::Tailscale),
                ("10.0.0.42", PairingAddressKind::Lan),
                ("198.51.100.9", PairingAddressKind::Other),
            ]
        );

        // 3. Offline wildcard falls back to loopback cleanly
        let offline = select_host_pairing_addresses(
            SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 4685),
            None,
            None,
            &[],
        );
        assert_eq!(offline.len(), 1);
        assert_eq!(offline[0].ip, "127.0.0.1");
        assert_eq!(offline[0].kind, PairingAddressKind::Loopback);
    }

    #[test]
    fn select_primary_lan_ipv4_prefers_physical_nic_over_virtualbox_and_wsl() {
        let vbox = crate::desktop::power::LocalIpv4Adapter {
            ipv4: Ipv4Addr::new(192, 168, 56, 1),
            broadcast: Ipv4Addr::new(192, 168, 56, 255),
            mac: None,
            is_virtual: true,
        };
        let wsl = crate::desktop::power::LocalIpv4Adapter {
            ipv4: Ipv4Addr::new(172, 18, 64, 1),
            broadcast: Ipv4Addr::new(172, 18, 79, 255),
            mac: None,
            is_virtual: true,
        };
        let wifi = crate::desktop::power::LocalIpv4Adapter {
            ipv4: Ipv4Addr::new(10, 200, 10, 42),
            broadcast: Ipv4Addr::new(10, 200, 15, 255),
            mac: Some([0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF]),
            is_virtual: false,
        };
        let picked = select_primary_lan_ipv4(
            &[vbox.ipv4, wsl.ipv4, wifi.ipv4],
            &[vbox.clone(), wsl.clone(), wifi.clone()],
        );
        assert_eq!(picked, Some(wifi.ipv4));

        let picked_vpn = select_primary_lan_ipv4(
            &[vbox.ipv4],
            &[vbox.clone(), wsl.clone(), wifi.clone()],
        );
        assert_eq!(picked_vpn, Some(wifi.ipv4));

        assert_eq!(
            select_primary_lan_ipv4(&[Ipv4Addr::new(192, 168, 1, 20)], &[]),
            Some(Ipv4Addr::new(192, 168, 1, 20))
        );
    }

    #[test]
    fn mdns_accepts_large_rfc6762_queries_with_known_answers_and_rejects_oversized() {
        let mut large_query = build_mdns_ptr_query(true);
        // Simulate an Apple mDNSResponder query with trailing Known-Answer records (> 1500 B).
        large_query.resize(2400, 0);
        let qm = parse_mdns_query_wants_versyxdesk(&large_query)
            .expect("RFC 6762 §17 query > 1500 B must be accepted");
        assert!(qm.wants_service_record);
        assert!(qm.unicast_requested);

        let mut oversized = build_mdns_ptr_query(true);
        oversized.resize(MAX_MDNS_RECV_PACKET_BYTES + 1, 0);
        assert!(parse_mdns_query_wants_versyxdesk(&oversized).is_none());
    }
}
