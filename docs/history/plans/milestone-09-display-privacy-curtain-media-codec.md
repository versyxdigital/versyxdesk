# Milestone 9 Implementation Plan — Advanced Display, Privacy & Media Codec (`v0.1.17`)

> **Roadmap Reorder:** Swaps **Advanced Display, Privacy & Media Codec** into **Milestone 9** (`v0.1.17`) and moves **Windows Installer, Code Signing & Distribution** to **Milestone 10** until an Authenticode code-signing certificate is ready.
>
> **Review Contract:** Every phase ends with an explicit `review-versyxdesk-pr` review gate — all **blockers, warnings, suggestions, and nits** are fixed and re-verified before proceeding to the next phase, followed by a final full-diff `review-versyxdesk-pr` + `security-audit-versyxdesk` pass.

---

## Executive Summary & Key Decisions

| Area | Design Decision |
| :--- | :--- |
| **Roadmap Order** | Swap M9 ↔ M10 in `docs/ROADMAP.md` (and `versyx.digital` interactive roadmap) before coding so **Advanced Display, Privacy & Media Codec** is M9 and **Installer & Signing** is M10. |
| **Direct RDP Audio (`RDPSND`)** | Wire `ironrdp-rdpsnd = "0.11.1"` (exact match for workspace `ironrdp-svc 0.10.1` / `ironrdp-pdu 0.11.1`) into `direct_rdp.rs` and route decoded/resampled 48 kHz stereo PCM directly into the shared `cpal` `AudioJitterRing` in `versyxdesk-app/src/audio.rs` so TopBar mute, volume, and active-session audio focus work identically for Native and RDP. |
| **Display Resize & Headless VDD** | Dynamic, non-registry Win32 `ChangeDisplaySettingsExW` + DisplayConfig DPI scaling with `CDS_TEST` validation, 15s **Keep / Revert** confirmation, and guaranteed **auto-restore on disconnect**. Integrates cleanly with already-installed Windows Virtual Display Drivers (MikeTheTech VDD, Parsec VDD, IddSampleDriver) via detection + Host Card quick-setup hint — zero bundled unsigned third-party drivers. |
| **Privacy Curtain & Knock to Connect** | Zero-driver `WDA_EXCLUDEFROMCAPTURE` full-screen blackout overlay(s) (verified fail-closed so DXGI keeps streaming the real desktop at 60 FPS) + optional local physical mouse/keyboard suppression (`WH_KEYBOARD_LL`/`WH_MOUSE_LL` ignoring injected `SendInput`, with unconditional `Ctrl+Alt+Del` & local escape). Attended **Knock to Connect** runs strictly **post-HMAC** so unauthenticated LAN scanners cannot spam prompts, with Host Card Approve/Deny + 30s countdown and zero MCP bypass. |
| **Adaptive Video Codec (H.264 + Optional HW HEVC)** | Pure Windows Media Foundation (`Win32_Media_MediaFoundation`, zero bundled DLLs or LGPL/GPL FFmpeg static links). **H.264** supports hardware MFTs (NVENC / QuickSync / AMF) + Windows built-in software fallback. **HEVC (H.265)** is probed lazily **only when a hardware encoder MFT exists on host AND a decoder MFT exists on client** (~30–40% WAN bitrate savings at 1440p/4K60, zero sluggish software HEVC risk). Automatic fallback (`HEVC → H.264 → LZ4/JPEG Tiles`) + **Lossless LZ4 Text Refinement** ~180 ms after motion stops so code and UI text stay 100% pixel-exact. |

---

## Protocol & Security Guardrails (Non-Negotiable)

1. **Wire Opcode Namespace (`native_proto.rs`):**
   - Client → Host (`0x32..=0x34`, unused inside `0x20..=0x3F`):
     - `0x32 DisplayModeRequest` (max `512 B`)
     - `0x33 PrivacyCurtainRequest` (max `128 B`)
     - `0x34 VideoCodecConfig` (max `256 B`)
   - Host → Client (`0x41..=0x45`, unused inside `0x40..=0x5F`):
     - `0x41 AuthPending` (max `256 B`, sent **only** after valid HMAC-SHA256)
     - `0x42 DisplayModeResponse` (max `8 KiB`)
     - `0x43 PrivacyCurtainStatus` (max `512 B`)
     - `0x44 VideoFrame` (binary header + Annex-B access unit, max `4 MiB`)
     - `0x45 VideoCodecStatus` (max `512 B`)
2. **Backwards Compatibility:** Every new feature is capability-gated via `#[serde(default)]` fields on `ClientAuthPayload` and `AuthResultPayload`. Legacy `<= v0.1.16` hosts and clients never receive unknown tags and automatically stay on LZ4/JPEG tiles.
3. **Zero Pre-Auth Disclosure:** `0x41 AuthPending` carries only `{ timeout_secs, pending_id }` — host name, monitors, resolutions, and VDD status remain strictly withheld until the host user clicks **Approve** and `0x03 AuthResult { ok: true, ... }` is sent.
4. **Strict MCP / AI Exclusion:** Display resolution changes, Privacy Curtain control, and Knock-to-Connect approval are **strictly human-only** — never exposed as MCP tools and never bypassable by `desktop_connect_host`.
5. **Opt-In Host Policies (Default Off):** `allow_display_resize`, `allow_privacy_curtain`, and `require_approval_to_connect` all default to `false` in `host.json` and persist atomically via existing `HostAgentConfig` + Named Pipe IPC (`PermissionKind`).
6. **Zero Idle Overhead:** Neither Media Foundation codec probing nor Privacy Curtain hooks run at idle — the Host tray stays at `0.0%` CPU between sessions.

---

## Phase 0 — Branch Sync & Roadmap Reorder

- Fast-forward `develop` to `origin/main` (`v0.1.16`).
- Update `docs/ROADMAP.md`: swap Milestone 9 (*Windows Installer, Code Signing & Distribution*) and Milestone 10 (*Advanced Display, Privacy & Media Codec*), and mark the new **Milestone 9** items `[~]` In Progress.
- *(Optional, if you'd like it updated immediately rather than at release)* Sync the M9 ↔ M10 order on `versyx.digital`'s interactive roadmap too.

---

## Phase 1 — Direct RDP Audio Playback (`RDPSND`)

**Target crates:** `versyxdesk-core`, `versyxdesk-app`

### Architecture & Changes
1. **Workspace Dependency (`Cargo.toml`, `crates/versyxdesk-core/Cargo.toml`):**
   - Add `ironrdp-rdpsnd = "0.11.1"` (verified exact match for workspace `ironrdp-core 0.3`, `ironrdp-svc 0.10.1`, `ironrdp-dvc 0.10.1`, `ironrdp-pdu 0.11.1`).
2. **Shared Client Audio Pipeline (`crates/versyxdesk-core/src/desktop/audio.rs`, `session_manager.rs`, `crates/versyxdesk-app/src/audio.rs`):**
   - Introduce a lightweight `SessionAudioPacket` enum (`Opus(NativeAudioFrame)` | `PcmStereo48k { seq: u64, samples: Arc<Vec<f32>> }`) so Direct RDP decoded PCM bypasses unnecessary Opus re-encoding and feeds straight into `AudioJitterRing` in `versyxdesk-app/src/audio.rs` with zero extra latency.
   - Keep TopBar Mute, Volume slider (perceptual curve), and Active-Session Audio Focus identical across Native and RDP sessions.
3. **RDP Audio Channel (`crates/versyxdesk-core/src/desktop/direct_rdp.rs`):**
   - Implement `VersyxRdpsndHandler` (`ironrdp_rdpsnd::client::RdpsndClientHandler`):
     - Advertise safe PCM `AudioFormat` entries (48 kHz / 44.1 kHz / 22.05 kHz, 16-bit PCM & 32-bit IEEE float, 2ch & 1ch).
     - Decode incoming `Wave` PDUs via existing `decode_pcm_bytes_to_f32` → `mix_to_stereo_f32` → `LinearStereoResampler` (48 kHz stereo), enforcing a strict `MAX_RDP_AUDIO_PDU_BYTES` (`256 KiB`) cap and dropping silently when the client audio queue is full or muted.
     - Attach `RdpsndClient` static virtual channel (and `AUDIO_PLAYBACK_DVC` when negotiated) only when `host.enable_audio` is `true`; leave completely detached when `false` (`0%` overhead).
   - Emit `DirectRdpEvent::AudioPcm` and `DirectRdpEvent::AudioStatus` into `SessionManager`.
4. **Client UI (`crates/versyxdesk-app/src/topbar.rs`, `host_modal.rs`, `sidebar/controls_tab.rs`):**
   - Surface TopBar speaker/volume controls and Controls-tab audio state for Direct RDP sessions when `enable_audio` is enabled (matching Versyx Native UX).
   - Update Host Modal audio toggle helper copy to note support for both Versyx Native and Direct RDP.

### Verification & Review Gate
- Unit tests in `crates/versyxdesk-core/tests/engine_tests.rs`: RDPSND format negotiation, 16-bit/float mono/stereo wave decoding + resampling to 48 kHz stereo, oversized/malformed PDU rejection, silence handling, and `enable_audio: false` channel omission.
- `cargo check --locked --workspace`, `cargo clippy --locked --workspace --all-targets -- -D warnings`, `cargo test --locked --workspace`.
- **Gate:** Invoke `review-versyxdesk-pr` on Phase 1 diff → resolve all blockers, warnings, suggestions, and nits.

---

## Phase 2 — Dynamic Display Resolution / DPI Matching & Headless Virtual Display Support

**Target crates:** `versyxdesk-core`, `versyxdesk-host`, `versyxdesk-app`

### Architecture & Changes
1. **Protocol (`crates/versyxdesk-core/src/desktop/native_proto.rs`, `direct_native.rs`, `session_manager.rs`):**
   - Add `DisplayModeEntry { width, height, refresh_hz }`, `HeadlessDisplayStatus { has_physical_monitor, vdd_detected, vdd_name, virtual_monitor_active }`, `DisplayModeRequestPayload` (`0x32`), and `DisplayModeResponsePayload` (`0x42`).
   - Add `display_mode_capable` to `ClientAuthPayload` and `display_resize_supported`, `display_resize_allowed`, `headless_status` to `AuthResultPayload`.
   - Expose typed `DirectNativeHandle::query_display_modes`, `apply_display_mode`, `confirm_display_mode`, and `restore_display_mode` (strictly excluded from MCP).
2. **Host Display Engine (`crates/versyxdesk-host/src/display.rs` — new module):**
   - **VDD Detection:** Enumerate Windows display adapters (`EnumDisplayDevicesW` + DXGI adapter descriptions) to detect installed Indirect Display Drivers (**Virtual Display Driver / MikeTheTech VDD**, **Parsec VDD**, **IddSampleDriver**, generic **UMDF Indirect Display**) and distinguish physical vs. virtual attached displays.
   - **Mode Enumeration:** Query discrete supported modes per monitor via `EnumDisplaySettingsExW`, deduplicate `(width, height)` picking the highest standard refresh rate (`>= 60 Hz` preferred), filter to `[800×600 ..= 7680×4320]`, cap at 32 entries.
   - **Safe Dynamic Resolution & DPI Apply:**
     - Dry-run validate with `ChangeDisplaySettingsExW(..., CDS_TEST)` first.
     - Capture the monitor's original `(width, height, refresh_hz, dpi_scale_pct)` in `SharedHostState` on the **first** resize of a session (preserving the true pre-session baseline across multiple resizes!).
     - Apply resolution using dynamic non-registry flags (`CDS_TYPE(0)`) so a host reboot or power loss never leaves a permanent bad registry mode.
     - Apply optional DPI scaling (`100%`, `125%`, `150%`, `175%`, `200%`) via Windows `DisplayConfigSetDeviceInfo` relative DPI index when supported, reporting clean fallback if unsupported by the driver.
     - **15-second confirmation timer + Guaranteed Auto-Restore:** Start a 15-second server-side rollback timer unless `ConfirmMode` arrives; unconditionally restore original resolution & DPI when the last authenticated client disconnects or host exits!
   - **Host Policy & IPC (`main.rs`, `ipc.rs`, `ui.rs`, `update_ui.rs`):**
     - Add `allow_display_resize: bool` (default `false`) to `HostAgentConfig`, CLI `--allow-display-resize` / `--no-display-resize`, `PermissionKind::DisplayResize`, `HostSnapshot`, and `service_lacks_m9_ipc` version check.
     - Add a **Display Resize** toggle and a **Headless / Virtual Display** status row (with a clean in-card quick-setup popover explaining how to install Windows Virtual Display Driver for monitorless PCs) inside Host Card Settings.
3. **Client UI (`crates/versyxdesk-app/src/sidebar/controls_tab.rs`, `viewport.rs`, `state.rs`):**
   - Add a **Display & Resolution** section in Controls (for Versyx Native hosts advertising `display_resize_supported`):
     - **Match Window Size** 1-click action (snaps to closest supported host mode matching viewport client bounds),
     - Resolution & DPI preset selectors,
     - **Restore Original** button (shown whenever resized),
     - Headless/VDD status badge when connected to a virtual display.
   - Render a clean 15-second **Keep new resolution / Revert (14s)** floating confirmation banner inside the viewport immediately after applying a new mode.

### Verification & Review Gate
- Unit tests: mode deduplication/sorting/clamping, VDD adapter classifier heuristics, original-mode baseline preservation across chained resizes, 15s rollback & disconnect auto-restore state machine, wire roundtrip + bounds checks, and legacy host rejection.
- `cargo check`, `cargo clippy -- -D warnings`, `cargo test --workspace`.
- **Gate:** Invoke `review-versyxdesk-pr` on Phase 2 diff → resolve all blockers, warnings, suggestions, and nits.

---

## Phase 3 — Privacy Curtain Mode & Attended "Knock to Connect"

**Target crates:** `versyxdesk-core`, `versyxdesk-host`, `versyxdesk-app`

### Architecture & Changes
1. **Part A — Privacy Curtain Mode (`crates/versyxdesk-host/src/curtain.rs` — new module):**
   - **Overlay Thread (Active Session Desktop):**
     - Creates one borderless topmost blackout window per attached monitor (`WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE`) displaying a calm Versyx notice (*"Privacy Curtain Active · Remote Session in Progress · Press Ctrl+Alt+Del to exit"*).
     - Calls `SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE)` and **fails closed** (destroying all windows and returning `Err`) if Windows does not confirm `WDA_EXCLUDEFROMCAPTURE` — guaranteeing DXGI Desktop Duplication always sees the real desktop underneath and never streams a black screen!
     - Re-syncs window geometry if display monitors/resolution change while the curtain is active.
   - **Optional Local Physical Input Suppression (`lock_local_input: bool`):**
     - Installs lightweight `WH_KEYBOARD_LL` and `WH_MOUSE_LL` hooks on the curtain's Win32 message-pump thread that swallow **only physical non-injected input** (`(flags & LLKHF_INJECTED) == 0` / `(flags & LLMHF_INJECTED) == 0`), allowing remote `SendInput` through unhindered while preventing accidental local clicks/keystrokes on a blanked screen.
     - **Unconditional Safety Escapes:** `Ctrl+Alt+Del` (Windows kernel SAS, uninterceptable) immediately switches to the Secure Desktop, where the host's desktop-switch monitor tears down the curtain cleanly; plus a local emergency chord (`Ctrl+Alt+Esc`) also tears down the curtain and unlocks local input immediately, notifying the client via `0x43 PrivacyCurtainStatus`.
   - **Fail-Safe Teardown:** RAII guard tears down curtain windows and unhooks input on client disable, client disconnect / drop, Secure Desktop switch, Host Card toggle-off / Disconnect All, or host shutdown.
   - **Policy, IPC & UI:**
     - Opt-in `allow_privacy_curtain: bool` (default `false`) in `HostAgentConfig`, CLI `--allow-privacy-curtain` / `--no-privacy-curtain`, `PermissionKind::PrivacyCurtain`, and Host Card Settings.
     - Wire packets `0x33 PrivacyCurtainRequest` / `0x43 PrivacyCurtainStatus` (strictly excluded from MCP).
     - Client Controls tab Privacy Curtain toggle + *"Also lock local keyboard & mouse"* checkbox + subtle TopBar active indicator.

2. **Part B — Attended "Knock to Connect" (`versyxdesk-host/src/main.rs`, `ipc.rs`, `ui.rs`, `audit.rs`, `direct_native.rs`, `versyxdesk-app`):**
   - **Policy & IPC:**
     - Opt-in `require_approval_to_connect: bool` (default `false`) in `HostAgentConfig`, CLI `--require-approval` / `--no-require-approval`, `PermissionKind::RequireApproval`, and Host Card toggle.
     - Add `PendingKnockDto { knock_id, client_name, peer, remaining_secs }` to `HostSnapshot` and `IpcRequest::RespondKnock { knock_id, approve: bool }` to `ipc.rs` so both standalone and `SYSTEM` service Host Cards can approve/deny live!
   - **Post-HMAC Handshake Flow:**
     - Client proves token possession via TLS 1.3 + constant-time HMAC-SHA256 first (invalid tokens still hit rate limiter — zero unauthenticated popup spam!).
     - When `require_approval_to_connect` is enabled:
       - Host queues a bounded `PendingKnock` (max 3 globally, max 1 per peer IP, 30s timeout), notifies Host Card UI (popping/flashing the Host Card if minimized to tray with an amber **Incoming Connection** card showing sanitized `client_name`, peer IP, countdown, **Approve** & **Deny**), and sends `0x41 AuthPending { timeout_secs: 30 }` (zero host metadata leaked!).
       - Client displays a clean *"Waiting for approval on remote host (28s)…"* HUD in the viewport with a **Cancel** button.
       - On **Approve**: host sends `0x03 AuthResult { ok: true, ... }` and starts streaming.
       - On **Deny** or **30s Timeout**: host sends `0x03 AuthResult { ok: false, ... }`, marks error non-retriable so auto-reconnect does not re-knock, and logs a `Denied` / `TimedOut` entry in the Host Card **Activity** audit log.
       - **Zero MCP Bypass:** `desktop_connect_host` obeys the exact same handshake.

### Verification & Review Gate
- Unit & integration tests: Privacy Curtain state machine & RAII teardown, local vs. injected hook filter logic (`LLKHF_INJECTED` / `LLMHF_INJECTED` + escape chord), fail-closed affinity check, live Windows `WDA_EXCLUDEFROMCAPTURE` smoke test; Knock-to-Connect post-HMAC queue caps, per-IP dedup, Approve / Deny / Timeout / Client-Cancel end-to-end TLS tests, audit log recording, and non-retriable auto-reconnect verification.
- `cargo check`, `cargo clippy -- -D warnings`, `cargo test --workspace`.
- **Gate:** Invoke `review-versyxdesk-pr` on Phase 3 diff → resolve all blockers, warnings, suggestions, and nits.

---

## Phase 4 — Adaptive Hardware Video Codec (H.264 + Optional HW HEVC) & Lossless Text Fallback

**Target crates:** `versyxdesk-core`, `versyxdesk-host`, `versyxdesk-app`

### Architecture & Changes
1. **Windows Media Foundation Feature & Shared Codec Module (`crates/versyxdesk-core/Cargo.toml`, `crates/versyxdesk-host/Cargo.toml`, `crates/versyxdesk-core/src/desktop/video_codec.rs`):**
   - Enable `Win32_Media_MediaFoundation` in `windows = "0.61"` (no third-party DLLs or FFmpeg linking).
   - Implement fast BT.709 `BGRA8888 ↔ NV12` color conversion (padded to macroblock alignment, zero per-frame heap allocations via reusable scratch buffers).
   - **Lazy MFT Probing (`probe_video_codec_capabilities()`):**
     - **H.264:** Enumerate `MFVideoFormat_H264` hardware MFT (`MFT_ENUM_FLAG_HARDWARE`) first, falling back cleanly to Windows' built-in sync/async software MFT.
     - **Optional HEVC:** Enumerate `MFVideoFormat_HEVC` **hardware-only** encoder MFT on host (`MFT_ENUM_FLAG_HARDWARE`) and decoder MFT on client. Never falls back to sluggish software HEVC encode.
     - Cached per-process on first Video-mode session activation (`0%` idle CPU).
   - **Client Decoder (`MfVideoDecoder` in `versyxdesk-core/src/desktop/video_codec.rs`):**
     - Decodes incoming H.264 / HEVC Annex-B access units (`0x44 VideoFrame`) via Media Foundation decoder MFT (`MFVideoFormat_H264` / `MFVideoFormat_HEVC` → `NV12` → `RGBA8888` BT.709) straight into the session `Framebuffer` (preserving GPUI `DesktopFrameView` `window.drop_image` VRAM hygiene, DVR two-tier capture, visual diffing, and MCP screenshots with zero parallel rendering paths!).
     - Handles resolution changes cleanly (re-initializes decoder on dimension change) and triggers `0x24 RequestKeyframe` + automatic fallback to `Tiles` if decoding errors persist.
2. **Host Hardware Encoder & Lossless Text Refinement (`crates/versyxdesk-host/src/video_encode.rs` — new module):**
   - **Encoder (`MfVideoEncoder`):** Low-latency MFT configuration (`CODECAPI_AVLowLatencyMode = true`, zero B-frames, dynamic `CODECAPI_AVEncCommonMeanBitRate`, on-demand `CODECAPI_AVEncVideoForceKeyFrame` for initial frame / resize / client `0x24 RequestKeyframe`).
   - **Adaptive Bitrate (ABR) Controller:** Evaluates RTT EWMA (`Ping`/`Pong`) and outbound video queue drops every 500 ms, smoothly scaling target bitrate between `1.5 Mbps` and user ceiling (`3 / 10 / 25 Mbps`, default `Auto` up to `15 Mbps`) without recreating the encoder.
   - **Lossless Text Fallback (`LosslessRefinementTracker`):**
     - While pixels are changing (scrolling, video, window drag), streams low-latency H.264 / HEVC via `0x44 VideoFrame`.
     - After ~180 ms of zero dirty-rect activity (when `lossless_text_refinement` is enabled — on by default), sends a crisp lossless **LZ4 RGBA** refresh via standard `0x10 FrameUpdate` so small IDE fonts and syntax highlighting snap to 100% pixel-perfect RGB444 with zero chroma subsampling blur!
   - **Fallback Chain:** `HEVC (HW) → H.264 (HW) → H.264 (OS SW) → LZ4/JPEG Tiles` — any runtime encoder failure automatically emits `0x45 VideoCodecStatus` and degrades cleanly without disconnecting the session.
3. **Wire Protocol & Negotiation (`native_proto.rs`, `direct_native.rs`):**
   - Handshake capabilities on `ClientAuthPayload` (`video_h264_capable`, `video_hevc_capable`) and `AuthResultPayload` (`video_h264_supported`, `video_hevc_supported`, `video_encoder_name`).
   - `0x34 VideoCodecConfig` (`mode: Auto | Tiles | H264 | Hevc`, `max_bitrate_kbps`, `lossless_text_refinement`).
   - `0x44 VideoFrame` binary framing (`MAX_VIDEO_FRAME_BYTES = 4 MiB`) + `0x45 VideoCodecStatus`.
4. **Client UI (`controls_tab.rs`, `topbar.rs`, `state.rs`):**
   - Controls tab **"Video Codec"** card: Mode selector (`Auto`, `Tiles (Lossless)`, `H.264`, `HEVC (HW)` — HEVC selectable only when both host and client confirm hardware capability), Bitrate ceiling (`Auto` / `3 Mbps` / `10 Mbps` / `25 Mbps`), and **Lossless Text Polish** toggle.
   - Compact active-codec badge in TopBar telemetry strip (`HEVC HW`, `H.264 HW`, `H.264`, or `LZ4`) alongside live RTT/FPS/bandwidth.

### Verification & Review Gate
- Unit & integration tests: BT.709 `BGRA ↔ NV12 ↔ RGBA` roundtrip accuracy, ABR controller step-down/step-up response curves, Lossless Refinement debounce state machine, `0x34`/`0x44`/`0x45` wire roundtrip & bounds enforcement, capability negotiation matrix (`HEVC → H.264 → Tiles` fallback), and a live Windows Media Foundation H.264 encode→decode loopback test verifying pixel fidelity.
- `cargo check`, `cargo clippy -- -D warnings`, `cargo test --workspace`.
- **Gate:** Invoke `review-versyxdesk-pr` on Phase 4 diff → resolve all blockers, warnings, suggestions, and nits.

---

## Phase 5 — Docs Sync, Full-Diff Security Audit & Live Verification

- Update `AGENTS.md`, `README.md`, `docs/ARCHITECTURE.md`, `docs/NATIVE-PROTOCOL.md`, `docs/AGENT-API.md`, `docs/UI-GUIDE.md`, and `docs/ROADMAP.md` (marking Milestone 9 shipped in `v0.1.17` when cutting release).
- Run full-diff `review-versyxdesk-pr` + `security-audit-versyxdesk` across all 3 trust boundaries (verifying zero pre-auth leaks in `AuthPending`, fail-closed `WDA_EXCLUDEFROMCAPTURE` & `Ctrl+Alt+Del` escape, non-registry `ChangeDisplaySettingsExW` + disconnect auto-restore, Media Foundation Annex-B caps, and zero MCP exposure of Display Resize / Privacy Curtain / Knock bypass).
- Run isolated live smoke test (`versyxdesk` + loopback `versyxdesk-host` in temp data dir) verifying H.264/HEVC streaming + lossless polish, dynamic display controls, Privacy Curtain, Knock-to-Connect banner, and RDP audio wiring.
- Confirm `cargo check --locked --workspace`, `cargo clippy --locked --workspace --all-targets -- -D warnings`, and `cargo test --locked --workspace` all pass cleanly.
