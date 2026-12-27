# Milestone #2 Implementation Plan — Rich Clipboard, Live Telemetry & Auto-Reconnect (`v0.1.8`)

This plan implements Roadmap Section 2 across `versyxdesk-core`, `versyxdesk-host`, and `versyxdesk-app` on `develop` with **zero new external crate dependencies** (reusing existing `arboard`, `image`, `sha2`, and Windows Win32 APIs) and strict **4-way backward compatibility** (`v0.1.7` ↔ `v0.1.8`). Each phase concludes with an independent `review-versyxdesk-pr` pass where all blockers, warnings, suggestions, and nits are resolved before moving on.

---

## Locked Design Decisions

1. **Rich Clipboard Sync (Text + Images):** Automatic bidirectional sync while an active session is connected (0% idle CPU via `GetClipboardSequenceNumber()` + SHA-256 echo suppression), paired with an **Auto-Sync** toggle in the Clipboard popover (`UiPreferences.clipboard_auto_sync`, default `true`) and manual sync/copy controls + image metadata card.
2. **Live Telemetry Strip & Host CPU/RAM:** Compact inline TopBar readout (`RTT · FPS · Bandwidth`) on wide windows + clickable **Telemetry Popover** displaying full breakdown including **Host CPU %** and **Host RAM** (enabled by default on `versyxdesk-host` with `--no-telemetry` opt-out and 0% idle CPU when no telemetry-capable clients are connected).
3. **Auto-Reconnect Across Reboots & Blips:** Covers **all remote protocols** (Versyx Native, Direct RDP, Direct VNC) with exponential backoff (`1s → 2s → 4s → 8s → 15s` cap with ±15% jitter) for up to **5 minutes**, immediately halting on non-recoverable auth/cert/protocol errors, with a live countdown HUD + **Retry Now** / **Cancel** controls.

---

## Phase 1 — Core Protocol, Clipboard Image Codec, Telemetry & Auto-Reconnect Engine (`versyxdesk-core`)

### 1.1 Wire Protocol Extensions (`crates/versyxdesk-core/src/desktop/native_proto.rs`)
- **Backward-compatible capability negotiation** (preserving `NATIVE_PROTOCOL_VERSION = 2` and zero pre-auth disclosure in `ServerHelloPayload` and rejected `AuthResultPayload`):
  - `ClientAuthPayload`: `#[serde(default)] pub clipboard_image_capable: bool`, `#[serde(default)] pub telemetry_capable: bool`.
  - `AuthResultPayload`: `#[serde(default)] pub clipboard_image_supported: bool`, `#[serde(default)] pub telemetry_supported: bool`.
- **New message tags & security bounds:**
  - `0x17 ClipboardImageUpdate(NativeClipboardImage)` (Host → Client; emitted only when client negotiated `clipboard_image_capable`)
  - `0x28 ClipboardImageSet(NativeClipboardImage)` (Client → Host; emitted only when host negotiated `clipboard_image_supported`)
  - `0x18 HostTelemetry(HostTelemetryPayload)` (Host → Client; JSON ≤ `1,024 B`; emitted only when client negotiated `telemetry_capable`)
  - Strict caps: `MAX_NATIVE_CLIPBOARD_IMAGE_BYTES = 10 MiB` compressed PNG, dimensions `1..=7680` × `1..=4320`, decoded RGBA ≤ `64 MiB` (blocks PNG decompression bombs before full decode), mandatory PNG magic header check, NaN/Inf sanitization on telemetry floats.

### 1.2 Pure-Rust Clipboard Image Helper (`crates/versyxdesk-core/src/desktop/clipboard_image.rs`)
- Pure-Rust (zero OS clipboard deps in `versyxdesk-core`):
  - `encode_rgba_to_clipboard_png(width, height, rgba) -> Result<NativeClipboardImage, String>` (fast PNG compression, strict bounds).
  - `decode_clipboard_png_to_rgba(img: &NativeClipboardImage) -> Result<(u32, u32, Vec<u8>), String>` (bounded `image::Limits` max width/height/alloc, exact header match, panic-free on malformed input).
  - `clipboard_image_sha256(width, height, rgba) -> [u8; 32]` (canonical hash across Windows DIB round-trips).

### 1.3 Live RTT, FPS & Bandwidth in Transports (`direct_native.rs`, `session_manager.rs`)
- Switch `direct_native.rs` keepalive `Ping` from wall-clock `Utc::now()` to monotonic session-elapsed milliseconds every **2s**, measuring live `rtt_ms` on `Pong` (works against `v0.1.6`/`v0.1.7` hosts too).
- Track incoming wire bytes (`rx_bytes_per_sec`, `audio_bytes_per_sec`) and video `fps` over a 1-second rolling window, publishing `SessionTelemetry` at ≤ 1 Hz.
- Track render/stream `fps` for RDP, VNC, and Sandbox sessions inside `DesktopSession`.

### 1.4 Exponential-Backoff Auto-Reconnect (`session_manager.rs`, `types.rs`, `store/config.rs`)
- Add `SessionTelemetry`, `ClipboardImageMeta`, `ReconnectStatus`, and `SessionStreamEvent::ClipboardImageUpdate` to `types.rs`.
- Add `UiPreferences.clipboard_auto_sync: bool` (default `true`) + `ConfigStore::set_clipboard_auto_sync`.
- Implement `DesktopSession` auto-reconnect supervisor:
  - Triggers only for previously-connected remote sessions (`Native`, `Rdp`, `Vnc`) on recoverable network/EOF/timeout drops.
  - Immediately halts on non-recoverable errors (bad token/password, CredSSP/auth failure, IP lockout, TLS cert pin mismatch, protocol mismatch) or explicit `cancel_auto_reconnect()` / `dispose()`.
  - Backoff schedule: `1s → 2s → 4s → 8s → 15s` cap (±15% jitter) up to 300s (5 minutes), exposing `reconnect_now()` and `cancel_auto_reconnect()`.
- **Tests:** Comprehensive unit & integration tests in `clipboard_image.rs`, `native_proto.rs`, `direct_native.rs`, and `engine_tests.rs`.
- **Gate:** Run `review-versyxdesk-pr` on Phase 1 and fix all findings.

---

## Phase 2 — Host Rich Clipboard (Images) & Host CPU/RAM Telemetry (`versyxdesk-host`)

### 2.1 Rich Clipboard Sync (`crates/versyxdesk-host/src/clipboard.rs` & `main.rs`)
- Extend `HostClipboardSync` to detect both UTF-8 text and Windows DIB/screenshot images (`arboard::Clipboard::get_image()` / `set_image()`), with `GetClipboardSequenceNumber()` fast-path, SHA-256 echo suppression, and clean `Text ↔ Image` state transitions.
- Preserve Secure Desktop (`Winlogon`) suppression and live `allow_clipboard` permission enforcement for both text and images.
- Add a dedicated bounded `clip_img_tx(2)` outbound priority tier in `main.rs`'s biased TLS writer (`ctrl_rx > audio_out_rx > clip_img_rx > frame_rx`) so large PNG clipboard images never stall keepalives or audio frames.

### 2.2 Optional Host CPU/RAM Telemetry (`crates/versyxdesk-host/src/telemetry.rs`, `Cargo.toml`, `main.rs`)
- Enable `"Win32_System_SystemInformation"` on `windows = "0.61"` in `versyxdesk-host/Cargo.toml`.
- Collect CPU % (`GetSystemTimes` kernel/user/idle deltas) and RAM usage (`GlobalMemoryStatusEx`) every **2s** on a dedicated condvar-parked sampler (**0.0% idle CPU** when zero telemetry-capable clients are connected).
- Add `--no-telemetry` CLI flag + `HostAgentConfig.allow_telemetry: bool` (default `true`, backward-compatible `host.json`, forwarded in safe relaunch args).
- Never send `0x17` or `0x18` to legacy `<= v0.1.7` clients.
- **Tests:** Unit tests for telemetry math, clipboard echo suppression, `--no-telemetry`, and legacy client capability gating.
- **Gate:** Run `review-versyxdesk-pr` on Phase 2 and fix all findings.

---

## Phase 3 — Client Bidirectional Clipboard Watcher, TopBar Telemetry Strip/Popover & Auto-Reconnect HUD (`versyxdesk-app`)

### 3.1 Client Bidirectional Clipboard Watcher (`crates/versyxdesk-app/src/clipboard.rs`, `state.rs`, `topbar.rs`)
- Dedicated `versyxdesk-app-clipboard` OS thread (zero Win32 `OpenClipboard` calls on GPUI/Tokio threads) watching `GetClipboardSequenceNumber()` only while an active session is connected and `clipboard_auto_sync == true` (condvar-parked at 0% idle CPU otherwise).
- SHA-256 / text echo suppression prevents remote ↔ local loops; incoming remote text & PNG images apply cleanly to the local Windows clipboard off-thread.
- Upgrade the **Clipboard Popover**: add persistent **Auto-Sync** toggle pill, image metadata summary card (`W×H · KB PNG`) with **Copy Image**, and extend **Sync Local → PC** to handle both local text and local screenshots (`Win+Shift+S`).

### 3.2 Live Telemetry Strip & Popover (`topbar.rs`, `state.rs`)
- Add compact inline tabular-mono telemetry readout to the left TopBar metadata strip (`1920×1080 · 12ms · 60fps · 1.4MB/s` on wide viewports; compact RTT pill on medium viewports; preserved `1080px` minimum width clearance for `Min`/`Max`/`Close`).
- Clicking opens `popover-telemetry` showing RTT, FPS, Bandwidth breakdown (Total / Video / Audio), and Host CPU % + RAM progress bars (or graceful note on `< v0.1.8` / `--no-telemetry` hosts).

### 3.3 Auto-Reconnect Countdown HUD (`viewport.rs`, `state.rs`, `topbar.rs`)
- Upgrade disconnected viewport card when `info.reconnect` is active: live countdown (`"Reconnecting in 3s… (Attempt 2)"`), last error context, **[Retry Now]**, **[Cancel]**, and **[Mission Control]** buttons.
- TopBar status indicator reflects reconnecting state (amber dot); successful recovery cleanly re-attaches audio & clipboard and notifies via subtle toast.
- **Gate:** Run `review-versyxdesk-pr` on Phase 3 and fix all findings.

---

## Phase 4 — Docs, Security Audit, Full-Diff Review & Live Smoke Verification

- Update `docs/NATIVE-PROTOCOL.md`, `docs/ARCHITECTURE.md`, `docs/AGENT-API.md`, `README.md`, and `docs/ROADMAP.md`.
- Run full-diff `review-versyxdesk-pr` + `security-audit-versyxdesk` across all 3 trust boundaries and resolve every finding.
- Run isolated live Windows smoke & borderless visual verification (loopback Native telemetry + rich clipboard PNG roundtrip + host restart auto-reconnect + `1080px` & wide TopBar layout + Sandbox regression check).
