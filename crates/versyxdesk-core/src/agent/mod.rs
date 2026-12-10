pub mod providers;
pub mod runner;
pub mod tools;

use std::net::IpAddr;
use std::sync::LazyLock;
use std::time::Duration;

/// Shared pooled HTTP client reused across all AI provider discovery and inference calls
/// (disables redirects to prevent redirect-based SSRF / credential leaks).
pub static SHARED_HTTP: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .pool_idle_timeout(Duration::from_secs(90))
        .pool_max_idle_per_host(8)
        .tcp_keepalive(Duration::from_secs(30))
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
});

/// Validates an outbound AI provider base URL against SSRF to link-local / cloud metadata IPs
/// and disallows non-HTTP(S) schemes.
pub fn validate_outbound_provider_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim().trim_end_matches('/');
    let parsed = url::Url::parse(trimmed)
        .map_err(|e| format!("Invalid provider URL \"{trimmed}\": {e}"))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err("Provider URL must use http:// or https://".into());
    }
    let host = parsed
        .host_str()
        .ok_or_else(|| "Provider URL is missing a hostname".to_string())?;
    let host_unbracketed = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = host_unbracketed.parse::<IpAddr>() {
        let is_link_local = match ip {
            IpAddr::V4(v4) => v4.is_link_local() || v4.is_unspecified(),
            IpAddr::V6(v6) => {
                (v6.segments()[0] & 0xffc0) == 0xfe80
                    || v6.is_unspecified()
                    || v6.to_ipv4_mapped().is_some_and(|v4| v4.is_link_local())
            }
        };
        if is_link_local {
            return Err(format!(
                "Blocked provider URL pointing to link-local/metadata IP \"{ip}\"."
            ));
        }
    } else if host_unbracketed.eq_ignore_ascii_case("metadata.google.internal") {
        return Err("Blocked cloud metadata hostname.".into());
    }
    Ok(trimmed.to_string())
}
