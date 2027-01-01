//! Cross-platform Mobile AI Co-Pilot Companion Bridge protocol DTOs, channel-bound
//! mutual HMAC-SHA256 primitives, and pure-Rust TLS 1.3 client.
//!
//! Always compiled (even with `--no-default-features`, zero `axum`/`reqwest`) so both desktop
//! (`versyxdesk-core` server + integration tests) and `versyxdesk-mobile-core` (UniFFI for iOS
//! and Android) share one single source of truth for Companion Bridge cryptography and wire types.

pub mod client;
pub mod proto;

pub use client::*;
pub use proto::*;
