# VersyxDesk Architecture Guide

This document describes the internal design of **VersyxDesk** across its three Cargo workspace crates, its threading and frame-delivery pipeline, local data storage, and testing strategy.

---

## 1. High-Level System Architecture

VersyxDesk embeds its core engine directly inside the native desktop app (`versyxdesk.exe`), while also exposing a local-only Axum HTTP/WebSocket/MCP server so external coding agents and tools can operate active sessions safely.

```mermaid
flowchart LR
    subgraph Remote["Remote Windows Host PC"]
        DXGI["DXGI Desktop Duplication<br/>+ WASAPI Loopback Audio"]
        Host["versyxdesk-host.exe<br/>(TLS 1.3 :4685 · Tray Card)"]
        WinInput["Win32 SendInput · Clipboard<br/>Desktop\\VersyxDesk Transfers"]
        DXGI --> Host
        Host --> WinInput
    end

    subgraph Core["versyxdesk-core (Zero GUI Deps)"]
        Transports["Transports<br/>Versyx Native · RDP · VNC · Sandbox"]
        Session["DesktopSession<br/>Framebuffer · Guardrails · DVR · Files"]
        Agent["AgentRunner<br/>Anthropic · OpenAI · Ollama · CLI Harness"]
        Axum["Embedded Axum Server<br/>/api/* · /ws/* · /mcp (127.0.0.1:4680)"]
        Transports <--> Session
        Agent <--> Session
        Axum <--> Session
        Axum <--> Agent
    end

    subgraph UI["versyxdesk-app.exe (Native GPUI)"]
        FrameView["DesktopFrameView<br/>(60 FPS isolated paint_image)"]
        AudioOut["ClientAudioPlayer<br/>(Opus/PCM decode + cpal playback)"]
        Chrome["TopBar · Sidebar · Launcher<br/>Markdown · Mermaid · ColorPicker"]
        Session -- "watch::Receiver (Arc<RgbaFrame>)" --> FrameView
        Session -- "mpsc::Receiver (SessionAudioPacket)" --> AudioOut
        Session -- "broadcast::Sender (Events)" --> Chrome
    end

    ExtAgent["External MCP Clients<br/>(Claude Code, Codex, Antigravity)"] <--> Axum
    Host <-->|"TLS 1.3 + HMAC-SHA256"| Transports
```

---

## 2. Crate Responsibilities

### `crates/versyxdesk-core`
Pure-Rust engine with **zero GUI dependencies**. Compiles both as a library (embedded in-process by `versyxdesk-app`) and as a standalone headless server binary (`versyxdesk-server.exe`).

| Module | Responsibility |
| :--- | :--- |
| `desktop::audio` | Pure-Rust 48 kHz stereo Opus encoder/decoder (`rusty-opus`, 20 ms frames, PLC), shared `SessionAudioPacket` (`Opus` for Versyx Native + `PcmStereo48k` for Direct RDP `RDPSND`), PCM format conversion (`f32`/`i16`/`i24`/`i32`), multi-channel stereo downmix, linear resampling, and silence detection. |
| `desktop::clipboard_image` | Pure-Rust bounded PNG encode/decode (`16 MiB` PNG / `64 MiB` RGBA / `80 MiB` decoder allocation cap, magic + `IHDR` validation) and canonical RGBA SHA-256 hashing for echo-free rich image clipboard sync. |
| `desktop::native_proto` | Versyx Native v2 wire framing, TLS 1.3 config & cert generation, channel-bound mutual HMAC-SHA256 auth, post-HMAC Attended Knock (`0x41`), hybrid LZ4/JPEG dirty-tile codec, adaptive Media Foundation H.264/HEVC video framing (`0x34`/`0x44`/`0x45`), optional Opus audio (`0x15`/`0x16`/`0x27`), rich clipboard image (`0x17`/`0x28`), host telemetry (`0x18`), disconnect notices (`0x19`), on-demand UI Automation trees (`0x29`/`0x1A`), opt-in remote host self-updates (`0x2A`/`0x1B`), remote cursor shape updates (`0x1C`), simultaneous multi-monitor multiplexing (`0x2B SubscribeMonitors` / `0x2C MonitorMouseEvent`), bidirectional chunked file transfers up to `2 GiB` (`0x1D`–`0x1F`, `0x2D`–`0x30`), opt-in confirmed remote power actions (`0x31`/`0x40`), opt-in dynamic display resolution/DPI & VDD status (`0x32`/`0x42`), opt-in Privacy Curtain (`0x33`/`0x43`), and filename/reparse-point sanitization. |
| `desktop::video_codec` | Pure Windows Media Foundation (`Win32_Media_MediaFoundation`, zero external DLLs) client video pipeline: exact studio-range BT.709 `bgra_to_nv12_bt709` / `nv12_to_rgba_bt709` converters (odd-dimension safe + macroblock-aligned cropping), lazy `OnceLock` MFT probers (`probe_client_video_capabilities` / `probe_host_video_capabilities` with HW-only HEVC), deterministic codec plan negotiation, and `MfVideoDecoder` supporting Sync & Async MFTs (`pending_need_input` token accounting + bounded 80 ms polling, `MF_E_TRANSFORM_STREAM_CHANGE`, `IMF2DBuffer::Lock2D`, strict last-field `_mf: MfRuntimeGuard` COM drop order). |
| `desktop::power` | Wake-on-LAN (WoL) strict MAC address parser/normalizer, 102-byte Magic Packet builder, aligned `GetAdaptersAddresses` primary physical LAN MAC & multi-NIC directed broadcast discovery (`UDP 9 & 7`), plus loopback/directed broadcast validation. |
| `desktop::discovery` | Zero-typing discovery & pairing: `versyxdesk://` pairing URI parser/formatter with pre-auth constant-time TLS SHA-256 cert pinning (`subtle::ConstantTimeEq`), pure-Rust RFC 6762/6763 mDNS codec (`_versyxdesk._tcp.local.`), and on-demand LAN + Tailscale (`tailscale status --json` with `CREATE_NO_WINDOW`) peer discovery. |
| `desktop::ui_tree` & `desktop::ocr` | Bounded semantic UI tree types (`UiTreeRequestPayload`/`UiTreeResponsePayload`, unconditional password/PIN redaction, Unicode/bidi/tag sanitization, sparsity detection, compact AI prompt formatter) and local offline WinRT `Windows.Media.Ocr.OcrEngine` OCR executed off-thread on `Arc<RgbaFrame>` with automatic downscaling and desktop coordinate mapping. |
| `desktop::direct_native` | Async client connecting to `versyxdesk-host` over TLS 1.3 (`4685`), pre-auth constant-time `pinned_cert_sha256` verification, post-HMAC Knock-to-Connect approval countdown (`0x41`), applying `MoveRect`s + dirty tiles and dedicated lazy-thread `VideoDecodeWorker` H.264/HEVC frames (`0x44`, auto-keyframe on error #1 & auto-degrade to Tiles after 5 consecutive errors) to primary and per-monitor secondary `DesktopFramebuffer`s, single-use `Ping`/`Pong` RTT + 1 Hz FPS/bitrate telemetry, negotiated Opus audio forwarding, rich clipboard images, cursor shape updates (`0x1C`), simultaneous multi-monitor subscriptions & per-monitor pointer routing (`0x2B`/`0x2C`), dynamic display mode/DPI control (`0x32`/`0x42`), Privacy Curtain control (`0x33`/`0x43`), bounded on-demand UI Automation requests (`0x29`/`0x1A`), opt-in remote host self-update requests (`0x2A`/`0x1B`), and input/file delivery. |
| `desktop::direct_rdp` | Pure-Rust Direct RDP client built on `ironrdp` + `ironrdp-rdpsnd` + Windows SChannel TLS + CredSSP/NLA + `DisplayControl` resize + `Cliprdr` clipboard + bounded `RDPSND` PCM audio decoding/resampling into `SessionAudioPacket::PcmStereo48k` + Unicode/scancode input coalescing. |
| `desktop::direct_vnc` | Pure-Rust Direct VNC (RFB 3.3/3.7/3.8) client supporting VNCAuth DES, Tight Security 16, Tight/ZRLE/Zlib/CopyRect/Hextile/RRE/Raw, ExtendedDesktopSize, and clipboard sync. |
| `desktop::sandbox` | Self-contained interactive Windows 11 simulator (`SandboxDesktopSession`) with Desktop, Taskbar, Notepad, PowerShell, Calculator, File Explorer, Settings, Run dialog, and a deterministic `inspect_ui_tree()` widget tree. |
| `desktop::framebuffer` & `desktop::canvas` | Server-side RGBA framebuffer compositor (`DesktopFramebuffer`), PNG/JPEG/region encoding, optional coordinate grid overlay, and direct `Arc<RgbaFrame>` snapshots. |
| `desktop::keysyms` | Windows X11 keysym tables, Shift-aware text typing (`newline_mode: shift_enter \| enter`), and hotkey chord parsing. |
| `desktop::visual_diff` | Clamped region extraction and caret-filtered RGBA pixel diffing powering `wait_for_change` (`change` and `change_then_settle`). |
| `desktop::guardrails` | Order- and alias-independent blocked hotkeys (default `["win+l"]` on every host) and protected click/drag zones enforced strictly for non-human sources (`Agent`, `Mcp`). |
| `desktop::dvr_cache` | Owner-restricted ephemeral two-tier DVR disk cache (`<data_dir>/cache/dvr/pid-<pid>/<session_id>/<frame_id>.jpg`) storing up to `1920×1920` Q84 JPEGs via RAII `Arc<CachedFrameFile>` handles (keeping in-flight export snapshots readable across eviction/clear/dispose), non-blocking off-thread unlinks, symlink/reparse-point defense, and startup dead-PID cleanup. |
| `desktop::dvr_export` | Pure-Rust O(1)-frame streaming DVR replay exporter up to `1920×1920` (`1280w` HD default, `CatmullRom` resampling): Animated **WebP** (`image-webp`, Q85 default), Animated **GIF** (`gif`), optional H.264 **MP4** (`yuv420p` + `faststart` via local `ffmpeg` resolved across process `PATH`, live Windows Registry User/Machine `Path`, and owner-protected WinGet/Scoop dirs with `CREATE_NO_WINDOW`, UNC/symlink defense, and 90 s timeout), and sanitized GFM **Markdown** audit logs (standalone or paired `-audit.md` sidecar) with proportional click/drag highlights (Liang-Barsky clipped), adaptive `24 px`/`38 px` HUD caption bar, optional desktop `region`/`regionName` cropping, optional typed-text redaction, and atomic temp-file writes. |
| `desktop::session_manager` | Global `SESSION_MANAGER` owning persistent sessions that survive UI detach/reattach, exponential-backoff auto-reconnect (`1s→15s`, up to 22 attempts with non-recoverable auth/MITM/host-kick halting), per-monitor frame watch channels with automatic `0x2B` resubscription on reconnect and zero-lock single-monitor fast path, remote cursor shape watch channel, bidirectional text + PNG clipboard state, live stream telemetry (`TelemetryUpdate`), clipboard paste + restore, 1–8 step `execute_action_sequence`, MCP Co-Pilot gate, 120-frame two-tier DVR timeline (`480px` Q74 RAM thumbnails + `1920px` Q84 disk cache) with action coordinate highlights, and 25 MB file staging. |
| `agent::runner` & `agent::tools` | Autonomous / Co-Pilot (`confirm`) / Ask loop, masked `display_goal` support for secret-parameter Playbook runs, Ghost Action Preview metadata (`ActionPreviewMeta`), tool schemas across Anthropic/OpenAI/Ollama, and MCP Native fast path for local CLI harnesses. |
| `agent::providers::*` | `anthropic.rs` (Messages API + `/v1/models`), `openai_sub.rs` (OAuth PKCE + Device Code + `~/.codex/auth.json` import + Codex SSE + API key), `ollama.rs` (`/api/tags` + `/api/show` capability probing + `/api/chat`), `harness.rs` (local CLI discovery, Windows `.exe`/`.cmd`/`.bat` resolution, stdin prompt piping, configurable/unlimited timeout, process-tree cleanup). |
| `playbooks` | Reusable Playbooks & Prompt Library (`Prompt` and deterministic `ActionSequence` workflows, 5 built-in starter playbooks, single-pass `{{param}}` interpolation with odd/nested brace resync, secret-parameter stripping/redaction, and MCP Prompt rendering). |
| `mcp::mod` & `mcp::sse` | Streamable HTTP JSON-RPC 2.0 MCP server (`/mcp`) implementing **20 desktop & multi-host orchestration tools** (including cold-start `desktop_list_hosts`, `desktop_list_sessions`, `desktop_connect_host`, and read-only `desktop_inspect_ui`), **MCP Prompts** (`prompts/list`, `prompts/get`), and **MCP Resources** (`resources/list`, `resources/templates/list`, `resources/read`, plus bounded `McpSseRegistry` Streamable HTTP SSE `resources/subscribe` / `resources/unsubscribe` with `Mcp-Session-Id` and 500 ms trailing-edge screenshot throttling). |
| `server::*` | Embedded Axum HTTP/WS server (`/api/*`, `/api/playbooks/*`, `/ws/stream`, `/ws/events`, `/mcp` JSON/SSE/DELETE) guarded by `security_guard_middleware` (DNS rebinding, cross-origin POST/WS/SSE protection, optional constant-time bearer auth). |
| `diagnostics` | Zero-secret Markdown diagnostics bundle builder (`build_diagnostics_bundle`) with default-ON deterministic hostname/IP masking (`host-1`, `host-2`), `url::Url`-sanitized URLs, dynamic MCP client config snippet generators (Claude Code, Codex, Cursor, Antigravity with safe bearer-token placeholders), live local `/api/health` + `/mcp` probe, and atomic reparse-safe `.md` export. |
| `store::config` | Atomic persistent JSON config store, secret masking for API responses, per-host saved regions & guardrails, host-scoped & global Playbooks (`MAX_PLAYBOOKS = 128`, cascade cleanup on host delete), monotonic `hosts_revision` watch channel, Ollama URL normalization, and owner-only NTFS ACL locking. |
| `updater` | Pure-Rust GitHub Releases update engine: SemVer 2.0.0 comparator, strict HTTPS/GitHub redirect allowlist, streaming download with mandatory `SHA256SUMS.txt` + PE `MZ` verification, install eligibility checks, and scriptless Windows rename-swap + startup handoff. |

### `crates/versyxdesk-host`
Standalone Windows streaming host (`versyxdesk-host.exe`) designed for zero-configuration installation on Windows 10/11 Home and Pro:

- **`main.rs`**: Async Tokio TCP/TLS 1.3 listener (`0.0.0.0:4685` default), connection semaphores (`16` pre-auth, `4` authenticated), per-IP brute-force lockout (`5` failures in `5m` → `60s` ban), post-HMAC `PendingKnockManager` (max 3 globally, max 1/IP, 30s timeout, instant denial on token rotation), `30s` dead-peer read idle timeout, 5-tier biased TLS writer (`preemptive DisconnectNotice > control > audio > clipboard image > video > lowest-priority bulk file chunks`), bidirectional chunked file streaming up to `2 GiB` (`0x1D`–`0x1F`, `0x2D`–`0x30`, max `2` concurrent transfers with RAII `.vxd-part-*.tmp` cleanup & SHA-256 verification), opt-in single-flight remote power actions (`0x31`/`0x40`), opt-in dynamic display mode/DPI dispatch (`0x32`/`0x42`), opt-in Privacy Curtain dispatch (`0x33`/`0x43`), adaptive Media Foundation video stream supervision (`0x34`/`0x44`/`0x45`) with unified DXGI/GDI error recovery, dynamic secondary DXGI/GDI monitor capture supervision (`0x2B SubscribeMonitors` up to 4 simultaneous displays with 0% idle overhead in single-monitor mode and exclusive DXGI handoff on `0x23 SelectMonitor`), rotating token generation, opt-in 1-click remote host self-update runner (`0x2A`/`0x1B` pinned strictly to official GitHub HTTPS + SHA-256 verification + single-flight RAII guard), CLI flags for all opt-in policies, and `SharedHostState` live Host Card permission atomics (`allow_input`, `allow_clipboard`, `allow_files`, `allow_audio`, `allow_ui_automation`, `allow_remote_update`, `allow_discovery`, `allow_power_actions`, `allow_display_resize`, `allow_privacy_curtain`, `require_approval_to_connect`, `pause_screen`).
- **`display.rs`**: Dynamic Windows display resolution & DPI manager (`EnumDisplaySettingsExW`, `CDS_TEST` dry-run validation, non-registry `ChangeDisplaySettingsExW`, `DisplayConfigSetDeviceInfo` per-monitor DPI scaling for `100`/`125`/`150`/`175`/`200%`, 15-second rollback timer, automatic restore on disconnect) plus read-only Virtual Display Driver (VDD / Indirect Display Driver) detection for headless PCs (MikeTheTech VDD, Parsec VDD, IddSampleDriver, generic UMDF IDD).
- **`curtain.rs`**: Zero-driver Privacy Curtain blackout overlay spanning the virtual desktop using `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)` verified fail-closed via `GetWindowDisplayAffinity`, with optional local physical mouse/keyboard suppression (`WH_KEYBOARD_LL` / `WH_MOUSE_LL` passing through `LLKHF_INJECTED` / `LLMHF_INJECTED` remote input, preserving `Ctrl+Alt+Del` and local `Ctrl+Alt+Esc` escape), `InputDesktopTracker` attachment in `SYSTEM` worker mode, Secure Desktop watchdog, and RAII teardown.
- **`video_encode.rs`**: Windows Media Foundation hardware/software video encoder (`MfVideoEncoder` supporting low-latency `ICodecAPI`, zero B-frames, BT.709 VUI attributes, Sync & Async MFTs with `pending_need_input` token accounting, bounded 80 ms polling, non-dropping multi-unit drain, and strict last-field `_mf: MfRuntimeGuard` COM drop order), `AbrController` (500 ms EWMA + queue backpressure `1.5–50 Mbps`), `LosslessRefinementTracker` (180 ms motion-idle debounce), and `HostVideoSession` (`HEVC HW → H.264 HW → H.264 SW → Tiles` runtime fallback).
- **`audit.rs`**: Bounded persistent session connection history & audit ring (`<data_dir>/audit-history.json`, latest 50 entries, owner or `SYSTEM + Administrators` ACLs, atomic serialized persistence, orphan `Active` recovery on startup, `AuthRejected` flood coalescing & cap without ever logging tokens, and sanitized plain-text summary formatting).
- **`discovery.rs`**: Zero-idle-CPU Tokio IOCP LAN mDNS responder (`_versyxdesk._tcp.local.` on `224.0.0.251:5353`, disabled on loopback/IPv6-only binds, parks on `Notify` when disabled, rate-limits multicast & LAN-only unicast replies, refreshes DHCP IP changes passively on inbound queries, and emits RFC 6762 `TTL = 0` goodbyes on disable/shutdown without ever exposing access tokens or monitor lists).
- **`ui_automation.rs`**: Dedicated `versyxdesk-host-uia` COM MTA OS thread (0% idle CPU, blocked on `mpsc::Receiver::recv()`) with `InputDesktopTracker` desktop following (`Default <-> Winlogon`), bounded BFS `IUIAutomation` traversal (`1,500 ms` budget, `512 KiB` binary-searched wire fitter, 1 in-flight query per client), basename-only process names, unconditional password/PIN `ValuePattern` non-invocation, and `Winlogon` `edit`/`document`/`custom`/`combobox` value suppression.
- **`capture.rs`**: Hardware-accelerated DXGI Desktop Duplication (`IDXGIOutputDuplication`) reading GPU `MoveRect`s, dirty rectangles, zero-copy `capture_for_video` full-frame slices, `encode_last_frame_lossless_lz4` 256 px lossless text polish strips (including cached first-frame GDI bootstrap), and pointer shape updates (`GetFramePointerShape` with Win32 `GetCursorInfo` + `HCURSOR` hash fallback for `0x1C CursorShapeUpdate`) with automatic GDI fallback on desktop switch or adapter reset. Sleeps completely (`0.0%` CPU) when zero authenticated clients are connected.
- **`audio.rs`**: Dedicated `versyxdesk-host-audio` OS thread capturing Windows system output via WASAPI loopback (`AUDCLNT_STREAMFLAGS_LOOPBACK`) in both standalone and `SYSTEM` Session-1 worker modes, encoding 48 kHz stereo Opus (20 ms frames, 128 kbps) with DTX silence suppression, automatic default render device hot-switching, and zero-wakeup idle sleep when no clients are listening or `allow_audio` is off.
- **`telemetry.rs`**: Dedicated `versyxdesk-host-telemetry` OS thread sampling host-wide CPU (`GetSystemTimes`) and physical RAM (`GlobalMemoryStatusEx`) every 2 seconds while >= 1 telemetry-capable client is connected, and parking on a `Condvar` (`wait_while`) at strictly 0 wakeups/sec when idle or disabled (`--no-telemetry` / `allowTelemetry: false`).
- **`input.rs`**: Dedicated `versyxdesk-host-input` OS thread with per-monitor DPI awareness, `InputDesktopTracker` desktop following, `sas.dll!SendSAS` support for `Ctrl+Alt+Del`, and Win32 `SendInput` injection (virtual-desktop coordinate normalization across multi-monitor topologies, smooth wheel scrolling, layout-independent Unicode + scancode keystrokes).
- **`desktop_switch.rs`, `service.rs` & `ipc.rs`**: Optional `NT AUTHORITY\SYSTEM` Windows Service (`--install-service` / `--service` / `--session-worker`) enabling UAC prompts, elevated Administrator windows, and Windows Lock/Login screen control, `JOB_OBJECT_LIMIT_BREAKAWAY_OK` + monitored `spawn_detached_service_updater` for remote `SYSTEM` service self-updates, Private-profile Windows Firewall rules for TCP `:4685` + UDP `:5353` mDNS, read-only fail-closed `is_input_desktop_secure()` Secure Desktop checks, plus a local-only Named Pipe (`\\.\pipe\VersyxDeskHostControl`) connecting the interactive GPUI Host Card to the background `SYSTEM` worker.
- **`clipboard.rs`**: Event-efficient bidirectional text + PNG/DIB screenshot watcher using Win32 `GetClipboardSequenceNumber` and `arboard` with `ClipboardOccupied` retry-on-busy, canonical RGBA SHA-256 echo suppression, off-mutex PNG encode/decode, and fail-closed Secure Desktop + idle/blocked suppression.
- **`assets.rs`, `ui.rs`, `update_ui.rs` & `tray.rs`**: Compact (`408 × 712`) flat GPUI Host Card window with segmented **`Overview | Activity`** views, bundled Lucide SVG icons, and Windows system tray icon operating seamlessly in either standalone user mode or `SYSTEM` Service Controller mode (six live permission toggle rows including `System audio` and `UI inspection`, amber Incoming Connection **Approve / Deny** Knock cards with auto-restore & taskbar flash, live **Privacy Curtain active** banner with 1-click **Disable**, Headless Virtual Display / VDD detection row & quick-setup guide, **Copy pairing link** button exporting `versyxdesk://pair?...`, token reveal/copy/rotate, TLS SHA-256 display, inline `Install service →` / `Start service →` action, `Transfers folder` & `Host log` launchers, scrollable **Activity** session audit log with Copy Summary & two-click Clear History, anchored footer Settings & Help popovers housing auto-check updates, **Allow remote updates** [default Off], **LAN discovery (mDNS)** [default On], **Remote power actions** [default Off], **Dynamic display resize** [default Off], **Privacy Curtain mode** [default Off], **Require approval to connect** [default Off], `Install`/`Uninstall SYSTEM service`, `Close Host Card`/`Quit VersyxDesk Host`, and verified self-updates).

### `crates/versyxdesk-app`
Native Windows desktop workbench (`versyxdesk.exe`) built with **GPUI** + **gpui-component**:

- Embeds `versyxdesk-core` in-process and starts the Axum HTTP/WS/MCP server on a background `tokio` runtime (`127.0.0.1:4680` by default).
- Renders remote desktop frames directly from the shared `watch::Receiver<Arc<RgbaFrame>>` inside an isolated `DesktopFrameView` entity (zero HTTP/WebSocket hop for the native GUI!), alongside an isolated `RemoteCursorView` entity syncing standard OS cursors (`Arrow`, `IBeam`, `PointingHand`, `Crosshair`, `ResizeWe`, `ResizeNs`, `NotAllowed`) and custom RGBA pointer bitmaps over Versyx Native `0x1C`.
- Provides "Grab All Keys" mode (`keyboard_grab.rs`: lock-free Win32 `WH_KEYBOARD_LL` thread forwarding OS-intercepted shortcuts like `Alt+Tab`, `Win+D`, `Win+1..9`, `Alt+F4`, and `Ctrl+Shift+Esc` strictly when an armed VersyxDesk viewport has focus, with a configurable escape chord defaulting to `Ctrl+Alt+G`, AltGr safety, and graceful key-up draining) paired with a sleek auto-hiding top-center Fullscreen floating pill (`viewport.rs`).
- Supports rapid multi-PC and multi-monitor workflows: a compact `30 px` Session Tab Bar (`topbar.rs`, `Ctrl+Tab` / `Ctrl+Shift+Tab`, live status dots, audio & multi-monitor badges), live `320 × 180` GPU session thumbnail previews in Mission Control (`launcher.rs`, refreshed every `2 s` with `window.drop_image` cleanup), layout-ordered **Side-by-Side** multi-monitor viewing (`viewport.rs`), and dedicated **Pop-Out GPUI Monitor Windows** (`monitor_window.rs`) sharing the single TLS 1.3 connection (`0x2B`/`0x2C`) and multi-window `WH_KEYBOARD_LL` slot table.
- Streams active Versyx Native (48 kHz Opus) and Direct RDP (`RDPSND` PCM) session audio through `audio.rs` (`ClientAudioPlayer`: dedicated decode/resample thread + `cpal` output supervisor with bounded `AudioJitterRing`, perceptual volume curve, Opus PLC on sequence gaps, automatic output-device recovery, and zero open OS audio handles when muted, disconnected, or switched to another session), controlled from the TopBar speaker split-button & volume popover (`topbar.rs`) and per-host settings (`host_modal.rs`).
- Runs bidirectional text + PNG screenshot auto-sync off the UI thread via `clipboard.rs` (`ClientClipboardWatcher`: dedicated `versyxdesk-app-clipboard` OS thread parked at 0 wakeups/sec when idle or paused, lock-free Win32 `OpenClipboard` + PNG encode/decode, `from_remote` + SHA-256 self-echo suppression, and persistent Auto-Sync toggle in the Clipboard popover).
- Surfaces live RTT, FPS, stream bitrate, active video codec badge (`HEVC HW` / `H.264 HW` / `H.264` / `LZ4`), active `"Curtain"` pill, and optional host CPU/RAM + encoder details in the responsive TopBar readout & detail popover (`topbar.rs`), amber Knock-to-Connect approval countdown overlay & automatic exponential-backoff reconnect HUD (`viewport.rs`), floating 15-second Display Mode Keep/Revert confirmation banner (`viewport.rs`), Controls sidebar cards for **Display & Resolution** (match viewport, discrete presets, DPI scale `100–200%`, VDD status), **Privacy Curtain** (blank remote monitor + optional lock local input), **Video Codec** (per-session `Auto`/`Tiles`/`H.264`/`HEVC HW`, bitrate ceiling, lossless LZ4 text polish), 1-click remote host self-update progress/retry, bidirectional chunked file transfers (`> 25 MiB` up to `2 GiB`), and opt-in two-step confirmed Remote Power (`Lock` / `Sleep` / `Restart`) (`sidebar/controls_tab.rs`), zero-typing `versyxdesk://` Quick Pair + on-demand LAN/Tailscale discovery + Wake-on-LAN MAC/broadcast configuration inside the Add/Edit Windows Target modal (`host_modal.rs`) with 1-click **Wake** buttons on Mission Control (`launcher.rs`), and an interactive 4-tab **Help, Shortcuts, MCP Quick-Setup & Sanitized Diagnostics** slide-over drawer (`help_drawer.rs`).
- Renders translucent **Saved Region** (sky-blue) and **Protected No-Click Zone** (amber diagonal-hatched) viewport overlays with an interactive drag-to-draw / redraw **Draw Mode** HUD (`viewport.rs`, TopBar **Zones** popover, Controls sidebar hover highlights), live **Ghost Action Preview** overlays (pending click reticles, drag vector arrows, scroll indicators, and non-spatial typing/hotkey preview cards) whenever Co-Pilot or MCP actions await approval (`viewport.rs`), a collapsible **Playbooks & Prompt Library** with inline `{{param}}` editor/runner inside the Agent tab (`sidebar/agent_tab.rs`), plus one-click manual DVR snapshots (`+ Snap`) and off-thread **DVR Replay Export** (Animated WebP, Animated GIF, optional MP4 via local `ffmpeg`, and Markdown audit sidecar) inside the DVR sidebar (`sidebar/dvr_tab.rs`).
- Ships bundled `Geist` + `Geist Mono` fonts and Versyx Digital monochrome theme tokens (`theme.rs`).
- Includes a custom GFM Markdown renderer (`markdown.rs`) with independently horizontally scrollable tables and code blocks, plus a pure-Rust native GPUI Mermaid diagram renderer (`mermaid.rs`) supporting flowcharts, sequence diagrams, state diagrams, pie charts, and class/ER diagrams.

---

## 3. Threading & Frame Pipeline

Keeping 60 FPS desktop streaming crisp while keeping UI interaction at 0% stutter depends on strict thread separation:

1. **Background `tokio` runtime:** Runs network transports (`direct_native`, `direct_rdp`, `direct_vnc`), the Axum HTTP/WS/MCP server, AI provider calls, and session timers.
2. **Framebuffer publication (`watch::Sender::send_replace`):** When a transport applies dirty tiles to `DesktopFramebuffer`, it snapshots an immutable `Arc<RgbaFrame>` and publishes it via `send_replace()`. Calling `send_replace()` guarantees headless consumers (like MCP `desktop_screenshot`) always read the latest frame even when the GUI window is detached or minimized.
3. **Off-thread pixel swizzle:** `DesktopFrameView` receives the `Arc<RgbaFrame>`, converts RGBA → BGRA off the GPUI foreground thread (`background_executor` / `spawn_blocking`), and wraps the buffer in `Arc<gpui::RenderImage>`.
4. **Isolated paint & explicit GPU cleanup:** Only `DesktopFrameView` triggers `cx.notify()` on frame arrival. Before swapping in the next `Arc<RenderImage>`, it calls `window.drop_image(prev)` so Direct3D textures are released immediately and VRAM stays flat across multi-hour sessions.
5. **Isolated low-latency audio & video decode paths:** On Versyx Native sessions with audio enabled, `versyxdesk-host` captures WASAPI loopback audio on a dedicated OS thread, Opus-encodes 20 ms stereo frames, and prioritizes `AudioFrame` (`0x15`) ahead of video packets on the TLS writer; on Direct RDP sessions, `direct_rdp` decodes `RDPSND` packets to bounded 48 kHz stereo PCM (`SessionAudioPacket::PcmStereo48k`). Both feed `ClientAudioPlayer`'s off-UI decode + `cpal` playback threads — completely decoupled from GPUI rendering and leaving `versyxdesk-core` / headless `versyxdesk-server.exe` free of OS audio hardware dependencies. Likewise, when Media Foundation H.264/HEVC video mode is active, `direct_native` decodes Annex-B frames on a dedicated lazy OS thread (`VideoDecodeWorker`, zero threads spawned in Tile mode or idle) before publishing `Arc<RgbaFrame>` via `send_replace()`.

---

## 4. Configuration, Storage & Environment Variables

### Data Directories

| Binary | Dev Mode (inside Cargo workspace) | Installed / Standalone Release |
| :--- | :--- | :--- |
| `versyxdesk` / `versyxdesk-server` | `<repo>\.versyxdesk\` | `%LOCALAPPDATA%\VersyxDesk\` |
| `versyxdesk-host` | `<repo>\.versyxdesk-host\` | `%LOCALAPPDATA%\VersyxDesk-Host\` |

Both client and host directories are locked down on creation with owner-only NTFS ACLs (`restrict_path_to_owner`, or `SYSTEM + Administrators` in service mode), and JSON files (`config.json`, `host.json`, `audit-history.json`) are written atomically via temp file + rename.

### Environment Variables

| Variable | Applies To | Default | Purpose |
| :--- | :--- | :--- | :--- |
| `VERSYXDESK_HOST` / `HOST` | `app`, `server` | `127.0.0.1` | Bind address for embedded HTTP/WS/MCP server |
| `VERSYXDESK_PORT` / `PORT` | `app`, `server` | `4680` | Bind port for embedded HTTP/WS/MCP server |
| `VERSYXDESK_DATA_DIR` | `app`, `server`, `host` | *(see table)* | Override data/config/transfers directory |
| `VERSYXDESK_HOST_DATA_DIR` | `host` | *(see table)* | Host-specific data directory override (takes precedence over `VERSYXDESK_DATA_DIR`) |
| `VERSYXDESK_HOST_TOKEN` | `host` | *(auto-generated)* | Override host access token via environment |
| `VERSYXDESK_API_TOKEN` | `app`, `server` | *(unset)* | Require `Authorization: Bearer <token>` on `/api/*`, `/mcp`, `/ws/*` (recommended if binding non-loopback) |
| `VERSYXDESK_ALLOWED_HOSTS` | `app`, `server` | *(unset)* | Comma-separated extra allowed `Host` / `Origin` hostnames beyond loopback |
| `VERSYXDESK_WEB_DIST` | `server` | *(unset)* | Optional directory containing static web assets to serve |
| `VERSYXDESK_UPDATE_URL` | `app`, `core` | Official GitHub Releases API | Override the release metadata endpoint (strictly restricted to HTTPS GitHub hosts or loopback `http://127.0.0.1` / `http://localhost` for isolated local testing) |
| `VERSYXDESK_DISABLE_STARTUP_UPDATE_CHECK` | `app`, `core` | *(unset)* | Set to `1` / `true` / `yes` / `on` to disable the silent background update check on launch |
| `ANTHROPIC_API_KEY` / `ANTHROPIC_BASE_URL` | `core` | `""` / official API | Initial Anthropic provider seed on fresh config |
| `OPENAI_API_KEY` / `OPENAI_BASE_URL` | `core` | `""` / official API | Initial OpenAI provider seed on fresh config |
| `OLLAMA_HOST` | `core` | `http://127.0.0.1:11434` | Initial Ollama endpoint (normalized automatically) |
| `CODEX_HOME` | `core` | `~/.codex` | Override directory searched when importing ChatGPT/Codex OAuth credentials |

---

## 5. Testing Strategy

- **Unit & integration tests (`cargo test --locked --workspace`):** Located across crate modules and `crates/versyxdesk-core/tests/engine_tests.rs`. Covers wire instruction parsing, X11 keysyms, framebuffer `SRC`/copy/grid compositing, visual diffing & caret filtering, guardrails, clipboard paste + restore, named regions, bounded action sequences, MCP Co-Pilot approval gates, DVR timeline ring buffer, file transfer traversal protection, native protocol TLS/HMAC/tile round-trips, and live HTTP + MCP JSON-RPC 2.0 integration tests against the Windows 11 Sandbox.
- **Static analysis (`cargo clippy --locked --workspace --all-targets -- -D warnings`):** Enforced strictly on every PR in `.github/workflows/ci.yml`.
- **Visual & live smoke testing:** Launch `versyxdesk` with an isolated `VERSYXDESK_DATA_DIR` and `VERSYXDESK_PORT`, start the built-in Windows 11 Sandbox, and verify UI rendering, scaling (`Fit` / `Fill` / `1:1`), keyboard focus, Mermaid/Markdown rendering, and MCP calls end-to-end.
