#[cfg(feature = "desktop-engine")]
pub mod agent;
pub mod companion;
pub mod desktop;
#[cfg(feature = "desktop-engine")]
pub mod diagnostics;
#[cfg(feature = "desktop-engine")]
pub mod fleet;
pub mod i18n;
pub mod licenses;
#[cfg(feature = "desktop-engine")]
pub mod mcp;
pub mod playbooks;
#[cfg(feature = "desktop-engine")]
pub mod recorder;
pub mod semver;
#[cfg(feature = "desktop-engine")]
pub mod server;
pub mod store;
pub mod types;
#[cfg(feature = "desktop-engine")]
pub mod updater;

pub fn core_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// Installs the pure-Rust `*ring*` `rustls` process-wide default [`rustls::crypto::CryptoProvider`]
/// once (idempotent).
///
/// Required on non-Windows targets where `ironrdp-tls` (`rustls-ring`) and `reqwest`
/// (`rustls-no-provider`) invoke `rustls::ClientConfig::builder()`, which panics if no process
/// default crypto provider has been registered. Safe to call repeatedly from any thread.
pub fn ensure_rustls_crypto_provider() {
    static INIT: std::sync::Once = std::sync::Once::new();
    INIT.call_once(|| {
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

/// Pins the process-wide Windows COM/WinRT Multithreaded Apartment (MTA) alive for the lifetime
/// of the process via `CoIncrementMTAUsage`.
///
/// `windows-core`'s `FactoryCache` stores agile WinRT activation factories (`OcrEngine`,
/// `SoftwareBitmap`, `DataWriter`, `UserConsentVerifier`) in process-global statics via
/// `mem::forget`. If a caller instead wraps WinRT calls in `CoInitializeEx(MTA)` +
/// `CoUninitialize()` (or `RoInitialize` + `RoUninitialize`), `RoGetActivationFactory` succeeds
/// without triggering `windows-core`'s internal `CoIncrementMTAUsage` fallback, and the matching
/// uninit can drop the process MTA refcount to 0 — tearing down the apartment and leaving
/// `FactoryCache` pointing at unloaded/freed factory vtables (`0xc0000005 STATUS_ACCESS_VIOLATION`
/// on subsequent WinRT calls).
///
/// Pinning the MTA once and intentionally keeping the returned cookie un-decremented guarantees
/// that cached WinRT factories remain valid even when unrelated COM callers (e.g. Media Foundation
/// `MfRuntimeGuard`) balance their own `CoInitializeEx`/`CoUninitialize` pairs, and lets any
/// uninitialized blocking thread join the implicit MTA without mutating thread-local COM state.
#[cfg(target_os = "windows")]
pub(crate) fn ensure_winrt_mta() -> Result<(), String> {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering};
    use windows::Win32::System::Com::CoIncrementMTAUsage;

    static PINNED: AtomicBool = AtomicBool::new(false);
    static INIT_LOCK: Mutex<()> = Mutex::new(());

    if PINNED.load(Ordering::Acquire) {
        return Ok(());
    }
    let _guard = INIT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if PINNED.load(Ordering::Acquire) {
        return Ok(());
    }
    unsafe { CoIncrementMTAUsage() }
        .map_err(|e| format!("CoIncrementMTAUsage failed: {e}"))?;
    PINNED.store(true, Ordering::Release);
    Ok(())
}
