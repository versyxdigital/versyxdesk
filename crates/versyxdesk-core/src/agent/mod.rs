pub mod providers;
pub mod runner;
pub mod threads;
pub mod tools;

use std::net::IpAddr;
use std::sync::LazyLock;
use std::time::Duration;

/// Shared pooled HTTP client reused across all AI provider discovery and inference calls
/// (disables redirects to prevent redirect-based SSRF / credential leaks).
pub static SHARED_HTTP: LazyLock<reqwest::Client> = LazyLock::new(|| {
    crate::ensure_rustls_crypto_provider();
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .pool_idle_timeout(Duration::from_secs(90))
        .pool_max_idle_per_host(8)
        .tcp_keepalive(Duration::from_secs(30))
        .build()
        .expect("failed to build shared no-redirect HTTP client")
});

fn is_blocked_ssrf_ipv4(v4: std::net::Ipv4Addr) -> bool {
    v4.is_link_local()
        || v4.is_unspecified()
        || v4.is_multicast()
        || v4.is_broadcast()
        // Alibaba Cloud IMDS endpoint (`100.100.100.200`)
        || v4.octets() == [100, 100, 100, 200]
}

fn is_blocked_ssrf_ipv6(v6: std::net::Ipv6Addr) -> bool {
    let segs = v6.segments();
    let is_link_local = (segs[0] & 0xffc0) == 0xfe80;
    // AWS EC2 IPv6 IMDS (`fd00:ec2::254`)
    let is_aws_imds_v6 = segs == [0xfd00, 0x0ec2, 0, 0, 0, 0, 0, 0x0254];
    is_link_local
        || is_aws_imds_v6
        || v6.is_unspecified()
        || v6.is_multicast()
        || v6.to_ipv4_mapped().is_some_and(is_blocked_ssrf_ipv4)
        // Deprecated IPv4-compatible IPv6 (`::169.254.169.254` etc.), excluding loopback `::1`
        || (!v6.is_loopback() && v6.to_ipv4().is_some_and(is_blocked_ssrf_ipv4))
}

/// Returns the canonical origin `(scheme, lowercased_host_no_trailing_dot, effective_port)` for
/// cross-origin credential protection when switching provider base URLs.
pub fn normalized_url_origin(raw: &str) -> Option<(String, String, u16)> {
    let parsed = url::Url::parse(raw.trim()).ok()?;
    let host = parsed
        .host_str()?
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim_end_matches('.')
        .to_ascii_lowercase();
    let port = parsed.port_or_known_default()?;
    Some((parsed.scheme().to_ascii_lowercase(), host, port))
}

/// Validates an outbound AI provider base URL against SSRF to link-local / cloud metadata IPs,
/// rejects embedded credentials/fragments/control characters, disallows non-HTTP(S) schemes, and
/// returns the canonicalized URL string.
/// Loopback (`127.0.0.1`, `localhost`, `::1`) remains allowed for local Ollama/LM Studio/vLLM/LiteLLM servers.
pub fn validate_outbound_provider_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err("Provider URL cannot be empty.".into());
    }
    if trimmed.chars().any(char::is_control) {
        return Err("Provider URL contains invalid control characters.".into());
    }
    let parsed = url::Url::parse(trimmed)
        .map_err(|e| format!("Invalid provider URL \"{trimmed}\": {e}"))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err("Provider URL must use http:// or https://".into());
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("Provider URL must not include embedded credentials.".into());
    }
    if parsed.fragment().is_some() {
        return Err("Provider URL must not include a #fragment.".into());
    }
    let host = parsed
        .host_str()
        .ok_or_else(|| "Provider URL is missing a hostname".to_string())?;
    let host_norm = host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim_end_matches('.');
    if host_norm.is_empty() {
        return Err("Provider URL is missing a hostname".into());
    }
    if let Ok(ip) = host_norm.parse::<IpAddr>() {
        let blocked = match ip {
            IpAddr::V4(v4) => is_blocked_ssrf_ipv4(v4),
            IpAddr::V6(v6) => is_blocked_ssrf_ipv6(v6),
        };
        if blocked {
            return Err(format!(
                "Blocked provider URL pointing to link-local/metadata IP \"{ip}\"."
            ));
        }
    } else if matches!(
        host_norm.to_ascii_lowercase().as_str(),
        "metadata.google.internal"
            | "metadata.goog"
            | "metadata"
            | "instance-data"
            | "instance-data.ec2.internal"
    ) {
        return Err("Blocked cloud metadata hostname.".into());
    }
    Ok(parsed.as_str().trim_end_matches('/').to_string())
}
