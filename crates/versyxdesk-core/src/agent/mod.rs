pub mod providers;
pub mod runner;
pub mod tools;

use std::sync::LazyLock;
use std::time::Duration;

/// Shared pooled HTTP client reused across all AI provider discovery and inference calls
/// (avoids rebuilding TLS roots and connection pools on every step).
pub static SHARED_HTTP: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .pool_idle_timeout(Duration::from_secs(90))
        .pool_max_idle_per_host(8)
        .tcp_keepalive(Duration::from_secs(30))
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
});
