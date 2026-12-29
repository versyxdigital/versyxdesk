# Milestone 25 Implementation Plan — Mobile Core Engine, Cross-Platform Rust FFI, Host QR Pairing & Companion Bridge

**Roadmap Reference:** [docs/ROADMAP.md](../../ROADMAP.md) — **Section 25: Mobile Core Engine, Cross-Platform Rust FFI & Host QR Pairing**  
**Target Branch:** `develop` (post-`v0.2.0` foundation for Milestones 26–28)  
**Target Crates:** `versyxdesk-core`, `versyxdesk-host`, `versyxdesk-app`, `versyxdesk-mobile-core` *(new)*

---

## 1. Goals & Scope Boundaries

### In Scope
1. **Cross-Platform `versyxdesk-core` Extraction & UniFFI Mobile SDK (`versyxdesk-mobile-core`):**
   - Decouple client-facing `versyxdesk-core` modules behind a default `desktop-engine` Cargo feature (`axum`, `tower-http`, `reqwest`, `gif`, `image-webp`) so mobile builds (`default-features = false`) compile cleanly to `aarch64-apple-ios`, `aarch64-apple-ios-sim`, `aarch64-linux-android`, and `x86_64-linux-android` with zero `reqwest` / `rustls-platform-verifier` Android JNI coupling and zero OpenSSL/CMake/`aws-lc-rs`.
   - Use mutually exclusive target-specific `ironrdp-tls` (`native-tls` on Windows, `rustls-ring` on `not(windows)`) and `reqwest` (`native-tls,system-proxy` on Windows, `rustls-no-provider` on `not(windows)`), backed by an idempotent `versyxdesk_core::ensure_rustls_crypto_provider()` installing `rustls::crypto::ring::default_provider()`.
   - Add an external hardware video decoder & lossless LZ4 tile-overlay hook in [direct_native.rs](../../../crates/versyxdesk-core/src/desktop/direct_native.rs) (`NativeClientOptions`, `ExternalVideoConfig`, `RawVideoSinkSlot`, `TileOverlaySinkSlot`) so mobile VideoToolbox / MediaCodec receive raw Annex-B H.264/HEVC frames while keeping desktop Media Foundation unchanged.
   - Add zeroized, Vault-sealed, config-masked in-memory `private_key_pem: Option<String>` support to `SshTunnelConfig` for iOS Keychain / Android Keystore SSH jump-host credentials.
   - Add O(1) `MsgKey::from_key_str(&str)` to [keys.rs](../../../crates/versyxdesk-core/src/i18n/keys.rs) for cross-FFI 12-locale catalog lookup.
   - Introduce `crates/versyxdesk-mobile-core` (`lib`, `cdylib`, `staticlib`) using proc-macro UniFFI (`uniffi::setup_scaffolding!()`) plus an optional `--features cli` `uniffi-bindgen` binary target exposing `MobileDesktopSession`, `MobileCompanionClient`, `MobileOpusDecoder`, `MobileTerminalEmulator`, discovery/URI/WoL/SSH/`.vxdbackup`/12-locale `i18n` helpers, and full forward-compatible mobile input & control APIs for Milestones 26–27.
2. **Host Card QR Code Pairing (`versyxdesk://pair`) & Mobile Protocol Extensions:**
   - Add pure-Rust MIT-licensed `qrcodegen = "1.8"` (zero transitive deps) wrapped in shared [qr.rs](../../../crates/versyxdesk-core/src/desktop/qr.rs) (`QrMatrix`, `encode_qr_matrix`, `dark_row_spans`, `render_terminal_utf8`) reused by both `versyxdesk-host` and `versyxdesk-app`.
   - Extend `PairingUri` in [discovery.rs](../../../crates/versyxdesk-core/src/desktop/discovery.rs) with backward-compatible advisory `role=` and `exp=` fields, add `enumerate_host_pairing_addresses(...)` for LAN/Tailscale IP selection, and render a monochrome 1-click **Show QR Code** popover on `versyxdesk-host`'s Overview and Access tabs via `gpui::canvas` + `window.paint_quad` (zero `RenderImage` VRAM leaks, `Zeroizing<String>` secrets, auto-close on dismiss/rotate/revoke/expire/tray-hide).
   - Extend Versyx Native v2 ([native_proto.rs](../../../crates/versyxdesk-core/src/desktop/native_proto.rs), [quic_transport.rs](../../../crates/versyxdesk-core/src/desktop/quic_transport.rs), [input.rs](../../../crates/versyxdesk-host/src/input.rs), [gamepad.rs](../../../crates/versyxdesk-host/src/gamepad.rs) *(new in Phase 2)*, [video_encode.rs](../../../crates/versyxdesk-host/src/video_encode.rs)) with strictly post-auth negotiated, human-only mobile extensions:
     - `0x3F TouchEvent` (1–10 multi-touch contacts via `CreateSyntheticPointerDevice(PT_TOUCH)` with Secure Desktop mouse fallback)
     - `0x3E GamepadEvent` & `0x4C GamepadStatus` (opt-in `allow_gamepad` default `false`, primary Owner-only, zero hard driver dependency via runtime pure-Rust `ViGEmBus` IOCTL probing/abstraction + `MockGamepadBackend`)
     - Cellular-friendly ABR bounds in `0x34 VideoCodecConfigPayload` (`300 kbps` floor, `100 kbps` low-bitrate steps, hysteresis FPS scaling `15/24/30`, 4 s GOP, `1,500 ms` lossless polish debounce) while preserving exact desktop 4K60 byte-parity.
3. **Opt-In Mobile AI Co-Pilot Companion Bridge (Authenticated TLS 1.3):**
   - Preserve `127.0.0.1:4680` and `security_guard_middleware` 100% untouched.
   - Add an opt-in, disabled-by-default (`enabled: false`, default bind `127.0.0.1:4686`) TLS 1.3 Companion Bridge listener (`COMPANION_BRIDGE` in `versyxdesk-core/src/server/companion/`) with dedicated ECDSA P-256 certificate + DPAPI-sealed key (`companion-key.sealed`), channel-bound mutual HMAC-SHA256 (`VXDC-AUTH-V1` / `VXDC-SERVER-V1`), zero pre-auth metadata disclosure, per-IP brute-force lockout, browser `Origin` rejection, individually revocable Vault-sealed mobile device tokens (`VXDC-...`, max 16, excluded from `/mcp` and `.vxdbackup`), and instant fail-closed `423 Locked` + WebSocket `4423` teardown whenever the desktop Security Vault locks.
   - Split cross-platform Companion protocol DTOs, HMAC helpers, and pure-Rust `CompanionBridgeClient` (`hyper` + `tokio-tungstenite` + `tokio-rustls` over TCP or `ssh_tunnel` `DuplexStream`) into `crates/versyxdesk-core/src/companion/` (always compiled in `--no-default-features`) so `versyxdesk-mobile-core` wraps it directly without duplicating crypto or parsing.
   - Surface a monochrome **Mobile Companion** 3rd tab inside `versyxdesk-app`'s `Security & Vault` drawer (plus headless `versyxdesk-server` CLI flags and `versyxdesk://companion?...` QR pairing), fully localized across all 12 locales.

### Strictly Preserved Boundaries (Unchanged)
- Strict loopback isolation on `127.0.0.1:4680` and `security_guard_middleware`.
- Zero pre-auth metadata disclosure in `ServerHello`, `AuthPending`, and `/companion/v1/auth/challenge`.
- Zero MCP exposure for `0x3E`/`0x3F`, Companion Bridge administration, pairing tokens, Vault lock/unlock, `.vxdbackup`, or SSH bastions.
- Machine-facing protocol/JSON/MCP/error/log contracts stay canonical English; all new desktop & host UI strings are externalized into `i18n/keys.rs` across all 12 locales.
- Desktop `THIRD_PARTY_LICENSES.txt` remains exact 1:1 for the 3 Windows EXEs while `scripts/audit-licenses.ps1 -Check` gains an additional mobile SPDX/MPL-2.0 audit pass for `versyxdesk-mobile-core` (with Mozilla `uniffi` MPL-2.0 §3.2 source-availability notice documented in `NOTICE`).

---

## 2. Phased Execution Plan

### Phase 1 — Cross-Platform `versyxdesk-core`, Shared QR/Pairing URIs & Mobile Native v2 Protocol
- **Part A (Core Extraction & Plan Archival):**
  - Archive this plan in `docs/history/plans/` and register in `docs/history/plans/README.md`.
  - Update root `Cargo.toml` and `crates/versyxdesk-core/Cargo.toml` (`desktop-engine` default feature, target-gated `ironrdp-tls`/`reqwest`, `qrcodegen = "1.8"`).
  - Extract `semver.rs` and `desktop/reconnect.rs`; add `ensure_rustls_crypto_provider()`; gate desktop-only modules behind `desktop-engine`; add Vault-sealed `SshTunnelConfig.private_key_pem`; add `MsgKey::from_key_str`.
- **Part B (QR, Pairing URIs & Mobile Protocol Extensions):**
  - Add `desktop/qr.rs`, extend `desktop/discovery.rs` (`PairingUri` `role`/`exp`, `enumerate_host_pairing_addresses`, `CompanionPairingUri`, `VersyxPairingUri`).
  - Extend `desktop/native_proto.rs`, `desktop/quic_transport.rs`, and `desktop/direct_native.rs` (`0x3E`/`0x3F`/`0x4C`, cellular ABR fields, external raw Annex-B video & tile-overlay hooks).
- **Verification & Review:** `cargo check --locked -p versyxdesk-core --no-default-features`, `cargo clippy --locked --workspace --all-targets -- -D warnings`, `cargo test --locked -p versyxdesk-core`, read-only review loop.

### Phase 2 — Host Card QR Pairing Popover, Multi-Touch, Opt-In Virtual Gamepad & Cellular ABR (`versyxdesk-host`)
- **Scope:** Wire `HostIcon::QrCode` (`qr-code.svg`), monochrome QR modal popover on Overview & Access tabs, `HostSnapshot` / Named Pipe IPC extensions (`pairing_addresses`, `allow_gamepad`, `vigembus_installed`, `active_gamepads`, `PermissionKind::Gamepad`), `MultiTouchInjectionState` + `PT_TOUCH`/Secure-Desktop fallback (`input.rs`), `gamepad.rs` (`GamepadBackend` + pure-Rust `WinViGEmBackend` + `MockGamepadBackend`), cellular ABR floor/FPS hysteresis (`video_encode.rs`, `main.rs`), and 19 new `i18n` keys across all 12 locales.
- **Verification & Review:** `cargo clippy --locked --workspace --all-targets -- -D warnings`, `cargo test --locked -p versyxdesk-host -p versyxdesk-core`, read-only review loop.

### Phase 3 — Opt-In Mobile AI Co-Pilot Companion Bridge (`versyxdesk-core`, `versyxdesk-app`, `versyxdesk-server`)
- **Scope:** Implement cross-platform `crates/versyxdesk-core/src/companion/{mod,proto,client}.rs` and `desktop-engine` server `crates/versyxdesk-core/src/server/companion/{mod,auth,routes,events}.rs`, `AppConfig.companion_bridge` Vault sealing & `.vxdbackup` exclusion, `versyxdesk-app` `Security & Vault → Mobile Companion` tab with shared QR canvas, `versyxdesk-server` `--companion-*` CLI flags, shared Ghost Action Preview helper, and localized UI copy across all 12 locales.
- **Verification & Review:** Comprehensive TLS 1.3 / pin / mutual HMAC / rate-limit / `423 Locked` / least-privilege `404` / end-to-end thread+approval+Take-Over+Stop tests, read-only security & code review loop.

### Phase 4 — `versyxdesk-mobile-core` UniFFI SDK, License Audit, Docs & Final Verification
- **Scope:** Add workspace member `crates/versyxdesk-mobile-core` (`lib`, `cdylib`, `staticlib`, proc-macro UniFFI + `--features cli` `uniffi-bindgen`), wire `MobileDesktopSession`, `MobileCompanionClient`, `MobileOpusDecoder`, `MobileTerminalEmulator`, and utility/i18n exports, add loopback Native v2 (TCP + QUIC) / VNC / Companion Bridge / i18n / `.vxdbackup` integration tests, update `scripts/audit-licenses.ps1` + `NOTICE` + `THIRD_PARTY_LICENSES.txt`, run Swift & Kotlin `uniffi-bindgen` smoke generation, synchronize `AGENTS.md`, `docs/ARCHITECTURE.md`, `docs/NATIVE-PROTOCOL.md`, `docs/AGENT-API.md`, `docs/UI-GUIDE.md`, `docs/ROADMAP.md`, and `.agents/skills/security-audit-versyxdesk/SKILL.md`, and clean up build/temp artifacts (`cargo clean --profile dev`).
- **Verification & Review:** Full workspace CI (`cargo check --locked --workspace`, `cargo check --locked -p versyxdesk-core --no-default-features`, `cargo clippy --locked --workspace --all-targets -- -D warnings`, `cargo test --locked --workspace`, `pwsh -File scripts/audit-licenses.ps1 -Check`), isolated smoke QA (`smoke-test-versyxdesk`), `security-audit-versyxdesk`, final holistic read-only review (`APPROVE`).
