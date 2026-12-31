//! Cross-platform UniFFI Mobile SDK for VersyxDesk iOS (`Swift`) and Android (`Kotlin`).
//!
//! Wraps `versyxdesk-core` (`default-features = false`, pure-Rust `rustls` over `ring`, zero
//! OpenSSL/CMake/`aws-lc-rs`/Windows APIs) so mobile clients share one single source of truth for:
//! - Versyx Native v2 (TLS 1.3 + QUIC UDP w/ TCP fallback, pinned cert verification, mutual HMAC,
//!   Knock-to-Connect, auto-reconnect, raw Annex-B H.264/HEVC + lossless LZ4 tile overlays, Opus
//!   audio, cursor shapes, multi-touch `0x3F`, gamepad `0x3E`/`0x4C`, pen `0x37`, relative mouse
//!   `0x36`, pinch `0x38`, cellular ABR, privacy curtain, annotations, support chat, remote shell,
//!   file browser/transfer, and remote power)
//! - Direct RDP (`ironrdp` over `rustls-ring` on mobile) & Direct VNC
//! - In-process SSH jump-host tunneling (`russh` over `ring`, supporting in-memory Keychain PEMs)
//! - Opt-in Mobile AI Co-Pilot Companion Bridge (`TLS 1.3` + `VXDC-AUTH-V1`/`VXDC-SERVER-V1`
//!   channel-bound mutual HMAC, threads, playbooks, runs, Shared Board, Ghost Action Previews,
//!   Approve/Deny/Take-Over/Stop, real-time WS events, and fail-closed `423 Locked` Vault teardown)
//! - LAN mDNS discovery, `versyxdesk://pair` & `versyxdesk://companion` QR parsing, Wake-on-LAN,
//!   `.vxdbackup` decryption/preview, and the shared 12-locale `i18n` catalog engine.

uniffi::setup_scaffolding!();

pub mod audio;
pub mod companion;
pub mod error;
pub mod keymap;
pub mod session;
pub mod terminal;
pub mod types;
pub mod utils;
pub mod video;
pub mod viewport;

pub use audio::MobileOpusDecoder;
pub use companion::{
    MobileApprovalKind, MobileCompanionClient, MobileCompanionConfig, MobileCompanionObserver,
    MobileCompanionSessionMeta, MobileCompanionSnapshot,
};
pub use error::MobileError;
pub use keymap::*;
pub use session::{MobileDesktopSession, MobileFileTransferObserver, MobileSessionObserver};
pub use terminal::{
    MobileTerminalEmulator, MobileTerminalRow, MobileTerminalSnapshot, MobileTerminalStyleRun,
    encode_terminal_keystroke,
};
pub use types::*;
pub use utils::*;
pub use video::*;
pub use viewport::*;

use std::sync::OnceLock;

/// Shared multi-threaded Tokio runtime for spawning background session & event stream supervisors
/// cleanly when called from synchronous Swift/Kotlin UI threads.
pub(crate) fn mobile_runtime() -> &'static tokio::runtime::Runtime {
    static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RT.get_or_init(|| {
        versyxdesk_core::ensure_rustls_crypto_provider();
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .thread_name("vxd-mobile-rt")
            .build()
            .expect("failed creating VersyxDesk mobile Tokio runtime")
    })
}

/// Idempotently initializes the process-wide pure-Rust `ring` TLS crypto provider and returns the
/// `versyxdesk-core` engine version string. Safe to call multiple times from Swift/Kotlin startup.
#[uniffi::export]
pub fn init_mobile_core() -> String {
    versyxdesk_core::ensure_rustls_crypto_provider();
    let _ = mobile_runtime();
    versyxdesk_core::core_version().to_string()
}

/// Returns the semantic version string of `versyxdesk-mobile-core` / `versyxdesk-core`.
#[uniffi::export]
pub fn mobile_core_version() -> String {
    versyxdesk_core::core_version().to_string()
}
