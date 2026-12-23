# VersyxDesk Product & Engineering Roadmap

This document tracks prioritized features, protocol upgrades, AI/MCP enhancements, and platform improvements for **VersyxDesk** (current release: **v0.1.21**).

> **For contributors & AI coding agents:** Consult this roadmap before planning or scoping new feature work, work through prioritized milestones in order unless redirected, and keep item statuses, checkboxes, and release versions up to date as items move from planning to shipped releases.

## Status Legend

- `[ ]` **Planned** — Accepted into the roadmap; not yet started.
- `[~]` **In Progress** — Actively being designed, implemented, or verified on `develop`.
- `[x]` **Shipped** — Merged to `main` and released (annotate with `vX.Y.Z`).

---

## 1. Remote Audio Streaming *(Shipped in v0.1.7)*

- `[x]` **Remote System Audio Streaming (WASAPI Loopback + Opus)** *(v0.1.7)*
  - **Target crates:** `versyxdesk-core`, `versyxdesk-host`, `versyxdesk-app`
  - **Scope:** End-to-end low-latency system audio capture on Windows hosts (`versyxdesk-host` standalone & `SYSTEM` Session-1 worker) via WASAPI loopback with silence suppression (DTX), pure-Rust Opus encoding over Versyx Native v2 TLS 1.3 (`audio` priority channel behind control messages and ahead of video frames), live Host Card `allow_audio` permission toggle + Named Pipe IPC support, client-side audio playback (`versyxdesk-app`) with topbar mute/volume controls, active-session audio focus (detached/background sessions stay silent), and enabling the existing `enable_audio` host setting for Versyx Native.

---

## 2. Rich Clipboard, Live Telemetry & Auto-Reconnect *(Shipped in v0.1.8)*

- `[x]` **Rich Clipboard Sync (Images & Screenshots)** *(v0.1.8)*
  - **Target crates:** `versyxdesk-host`, `versyxdesk-core`, `versyxdesk-app`
  - **Scope:** Extend clipboard sync beyond UTF-8 text to transfer PNG/DIB images (with size bounds, echo suppression, and Secure Desktop suppression) so `Win+Shift+S` snips paste seamlessly across machines.
- `[x]` **Live Telemetry Strip (RTT, FPS, Bandwidth, Optional Host CPU/RAM)** *(v0.1.8)*
  - **Target crates:** `versyxdesk-core`, `versyxdesk-host`, `versyxdesk-app`
  - **Scope:** Surface live round-trip latency (from existing `Ping`/`Pong` packets), render FPS, stream bitrate (`KB/s`), and optional host CPU/RAM telemetry in the topbar metadata strip.
- `[x]` **Auto-Reconnect Across Reboots & Network Blips** *(v0.1.8)*
  - **Target crates:** `versyxdesk-core`, `versyxdesk-app`
  - **Scope:** Add exponential-backoff auto-reconnect (with cancel button and clear status HUD) so sessions recover automatically from Wi-Fi drops, Tailscale roaming, or remote Windows reboots straight back onto the Lock Screen.

---

## 3. Windows UI Automation *(Shipped in v0.1.9)*

- `[x]` **Native Windows UI Automation + Local OCR (`desktop_inspect_ui`)** *(v0.1.9)*
  - **Target crates:** `versyxdesk-host`, `versyxdesk-core`, `versyxdesk-app`
  - **Scope:** Add an opt-in Versyx Native query backed by Win32 `IUIAutomation` (and optional Windows OCR fallback) so built-in agents and external MCP clients can inspect the active window's semantic element tree (names, roles, states, bounding rects) without spending vision tokens on dense UIs.

---

## 4. 1-Click Remote Host Self-Update & Zero-Typing Discovery *(Shipped in v0.1.10)*

- `[x]` **1-Click Remote Host Self-Update** *(v0.1.10)*
  - **Target crates:** `versyxdesk-host`, `versyxdesk-core`, `versyxdesk-app`
  - **Scope:** Build on the existing `hostVersion` notice in Controls and verified rollback-safe `--update-service` pipeline to let authenticated clients trigger a verified host self-update remotely (opt-in via host permission/policy) and automatically reconnect after restart.
- `[x]` **Zero-Typing Host Discovery & Pairing (LAN mDNS, Tailscale & Pairing URIs)** *(v0.1.10)*
  - **Target crates:** `versyxdesk-host`, `versyxdesk-core`, `versyxdesk-app`
  - **Scope:** Surface nearby private-LAN hosts via optional mDNS and local Tailscale peers (`tailscale status --json`) inside the Add Windows PC modal, plus a one-click copyable `versyxdesk://` pairing string from the Host Card.

---

## 5. Interactive Viewport Drawing & DVR Replay Export *(Shipped in v0.1.11 · Enhanced in v0.1.12–v0.1.13)*

- `[x]` **Interactive Viewport Drawing for Saved Regions & Protected Zones** *(v0.1.11)*
  - **Target crates:** `versyxdesk-app`
  - **Scope:** Allow drag-selecting rectangles directly over the remote desktop canvas to create/edit Saved Regions and Protected Zones (with toggleable translucent viewport overlays) instead of typing raw pixel coordinates.
- `[x]` **Exportable Session DVR Replays** *(v0.1.11 · Enhanced in v0.1.12–v0.1.13)*
  - **Target crates:** `versyxdesk-core`, `versyxdesk-app`
  - **Scope:** Two-tier 120-frame capture (`480px` Q74 RAM thumbnails + owner-restricted `1920px` Q84 ephemeral disk cache) with streaming Animated WebP, GIF, optional H.264 MP4 (with Windows Registry/WinGet/Scoop `ffmpeg` auto-detection), and redacted GFM Markdown audit exports, `640w`/`1280w`/`1920w` presets, desktop region cropping, proportional click/drag highlights, and adaptive `24px`/`38px` HUD captions.

---

## 6. "Feels Local" Daily Remote UX *(Shipped in v0.1.14)*

- `[x]` **Native Remote Cursor Shape Sync** *(v0.1.14)*
  - **Target crates:** `versyxdesk-host`, `versyxdesk-core`, `versyxdesk-app`
  - **Scope:** Capture DXGI pointer shape updates (`GetFramePointerShape`) on the host and apply matching cursors (I-beam, resize handles, pointer, custom shapes) in the client GPUI viewport to remove double-cursor lag.
- `[x]` **"Grab All Keys" Fullscreen Mode & Auto-Hiding Floating Pill** *(v0.1.14)*
  - **Target crates:** `versyxdesk-app`
  - **Scope:** Add a keyboard-grab mode (with configurable escape chord) to forward OS-intercepted shortcuts (`Alt+Tab`, `Win+D`, `Win+1..9`) to the remote PC while fullscreen, paired with a minimal auto-hiding top-center toolbar pill.
- `[x]` **Multi-Session Tabs & Multi-Monitor Simultaneous View** *(v0.1.14)*
  - **Target crates:** `versyxdesk-host`, `versyxdesk-core`, `versyxdesk-app`
  - **Scope:** Add compact session tabs (and live thumbnail previews in Mission Control) for switching active hosts quickly, plus single-TLS multiplexed side-by-side multi-monitor viewing and dedicated pop-out GPUI windows for secondary monitors.

---

## 7. AI Co-Pilot Visual Trust, Workflows & Multi-Host MCP *(Shipped in v0.1.15)*

- `[x]` **Ghost Action Preview Before Approval (Co-Pilot & MCP Gate)** *(v0.1.15)*
  - **Target crates:** `versyxdesk-app`, `versyxdesk-core`
  - **Scope:** Render the exact pending click reticle, drag vector arrow, or text preview directly onto the live remote viewport while an agent step or MCP call is `AwaitingApproval`, making approval a half-second visual glance.
- `[x]` **Playbooks, Reusable Agent Workflows & Prompt Library** *(v0.1.15)*
  - **Target crates:** `versyxdesk-core`, `versyxdesk-app`
  - **Scope:** Save parameterized multi-step AI prompts or deterministic action sequences per host or globally, launchable in one click from the Agent tab and exposed as MCP prompts.
- `[x]` **Multi-Host MCP Orchestration & MCP Resources** *(v0.1.15)*
  - **Target crates:** `versyxdesk-core`
  - **Scope:** Add `desktop_list_sessions`, `desktop_list_hosts`, and `desktop_connect_host` MCP tools plus MCP resource subscriptions for session metadata, action logs, and live snapshots so external orchestrators can coordinate across multiple Windows PCs.

---

## 8. Power-User Transfers, Power Control & Polish *(Shipped in v0.1.16)*

- `[x]` **Bidirectional & Chunked File Transfers (>25 MiB)** *(v0.1.16)*
  - **Target crates:** `versyxdesk-host`, `versyxdesk-core`, `versyxdesk-app`
  - **Scope:** Chunked file streaming up to `2 GiB` (`256 KiB` chunks, O(1) RAM, SHA-256 integrity verification, lowest-priority bulk wire tier) with progress bars and cancellation, plus host-to-client Remote Transfers browser & 1-click collision-safe pull into `Downloads\VersyxDesk` while preserving strict path/junction sanitization, OneDrive Cloud Files compatibility, `SYSTEM` user impersonation, and live `allow_files` enforcement.
- `[x]` **Wake-on-LAN (WoL) & Remote Power Actions** *(v0.1.16)*
  - **Target crates:** `versyxdesk-core`, `versyxdesk-host`, `versyxdesk-app`
  - **Scope:** Store an optional normalized MAC address and broadcast IP per saved host (with 1-click "Fill from live host" post-auth MAC hint) to broadcast 102-byte Wake-on-LAN Magic Packets directly from Mission Control or `POST /api/hosts/{id}/wake`, alongside opt-in (`allow_power_actions`, default `false`) two-step confirmed `Lock` / `Sleep` / `Restart` remote power actions strictly excluded from MCP/AI.
- `[x]` **Help, About, Shortcuts & MCP Quick-Setup Drawer** *(v0.1.16)*
  - **Target crates:** `versyxdesk-core`, `versyxdesk-app`
  - **Scope:** Replaced the reserved `About VersyxDesk` placeholder in the Help menu with an interactive 4-tab slide-over drawer (**About**, **Shortcuts**, **MCP Setup**, **Diagnostics**) featuring live engine/port/auth status, one-click copyable MCP client configs (Claude Code, Codex, Cursor, Antigravity) with safe bearer-token placeholders & Verify Engine probe, and a zero-secret sanitized Markdown diagnostics bundle exporter with default-ON hostname/IP masking.
- `[x]` **Host Card Connection History & Session Audit Log** *(v0.1.16)*
  - **Target crates:** `versyxdesk-host`
  - **Scope:** Persistent bounded session audit ring (`audit-history.json`, latest 50 entries with owner/SYSTEM+Admins ACLs, atomic writes, crash-recovery orphan cleanup, and brute-force flood coalescing) surfaced inside a dedicated **Activity** tab in the compact `408 × 712` Host Card (showing live & recent client connections, peer IP, elapsed duration, received/sent file tags, executed power actions, rejected auth attempts, sanitized plain-text Copy Summary, and two-click Clear History across standalone & `SYSTEM` service IPC modes).

---

## 9. Advanced Display, Privacy & Media Codec *(Shipped in v0.1.17)*

- `[x]` **Dynamic Display Resolution Matching & Headless Virtual Display Support** *(v0.1.17)*
  - **Target crates:** `versyxdesk-host`, `versyxdesk-core`, `versyxdesk-app`
  - **Scope:** Support matching host resolution and DPI to the client viewport on demand (with `CDS_TEST` dry-run validation, 15-second Keep/Revert confirmation, and automatic restore on disconnect), plus clean detection and Host Card quick-setup guidance for already-installed Windows Virtual Display Drivers (VDD/IDD) on monitorless hosts.
- `[x]` **Privacy Curtain Mode & Attended "Knock to Connect"** *(v0.1.17)*
  - **Target crates:** `versyxdesk-host`, `versyxdesk-core`, `versyxdesk-app`
  - **Scope:** Add an opt-in Privacy Curtain toggle (`WDA_EXCLUDEFROMCAPTURE` blackout overlay with optional local physical mouse/keyboard suppression and unconditional `Ctrl+Alt+Del` / escape teardown), plus an opt-in post-HMAC Host Card "Require Approval to Connect" prompt for attended support (strictly excluded from MCP bypass).
- `[x]` **Adaptive Hardware Video Codec Mode (H.264 / Optional HW HEVC) + Lossless Text Fallback** *(v0.1.17)*
  - **Target crates:** `versyxdesk-host`, `versyxdesk-core`, `versyxdesk-app`
  - **Scope:** Add a Windows Media Foundation video stream mode supporting H.264 (NVENC / QuickSync / AMF + built-in software fallback) and lazily probed hardware HEVC with adaptive bitrate for 4K60 over WAN/Tailscale, automatically refining static code & text with lossless LZ4 tiles.
- `[x]` **Direct RDP Audio Playback (`RDPSND`)** *(v0.1.17)*
  - **Target crates:** `versyxdesk-core`, `versyxdesk-app`
  - **Scope:** Wire `ironrdp-rdpsnd` playback into the shared client audio engine so `HostConfig.enable_audio` and TopBar mute/volume controls work across both Versyx Native and Direct RDP sessions.

---

## 10. Windows Installer, Code Signing & Distribution *(Planned)*

- `[ ]` **Unified Windows Installer (`VersyxDesk-Setup.exe`) & OS Integration**
  - **Target crates:** `versyxdesk-core`, `versyxdesk-app`, `versyxdesk-host`, `.github/workflows/`
  - **Scope:** Ship an Inno Setup installer (`VersyxDesk-Setup.exe`) alongside the standalone portable EXEs that installs selected components (**Client**, **Host**, optional **Headless Server**) into a unified `C:\Program Files\VersyxDesk\` directory, includes an optional *"Install Host as Windows SYSTEM Service"* setup toggle (`--install-service`), creates Start Menu/Desktop shortcuts, registers the `versyxdesk://` pairing URI protocol handler (wired into `versyxdesk-app` to open pairing directly), supports silent `/VERYSILENT` enterprise deployment, and provides clean Windows *Installed apps* / Add-Remove Programs uninstallation (stopping/removing `VersyxDeskHost`, firewall rules, shortcuts, and URI registration with an option to preserve config data).
- `[ ]` **Installer-Aware Self-Updates (`Program Files`) & Host Version Sync**
  - **Target crates:** `versyxdesk-core`, `versyxdesk-app`, `versyxdesk-host`
  - **Scope:** Extend `updater.rs` and the Client update modal so `VersyxDesk.exe` installations inside `C:\Program Files\VersyxDesk\` download and SHA-256-verify `VersyxDesk-Setup.exe` from GitHub Releases and perform a single-UAC `/SILENT /CLOSEAPPLICATIONS /RESTARTAPPLICATIONS` in-place upgrade (preserving selected components and keeping Add/Remove Programs `DisplayVersion` in sync), while standalone portable EXEs retain zero-UAC in-place binary swaps and Host `SYSTEM` service / 1-click remote updates keep using `--update-service` (syncing the uninstall registry `DisplayVersion` when installed via Setup).
- `[ ]` **Authenticode Code Signing & WinGet Package Publishing**
  - **Target crates:** `.github/workflows/`
  - **Scope:** Sign `VersyxDesk.exe`, `VersyxDesk-Host.exe`, `VersyxDesk-Server.exe`, and `VersyxDesk-Setup.exe` in `.github/workflows/release.yml` with Authenticode + RFC 3161 timestamping (building SmartScreen reputation and displaying the verified Versyx Digital publisher on UAC prompts), and automate WinGet manifest updates for `winget install` distribution.

---

## 11. Cross-Platform Reach *(Planned)*

- `[ ]` **macOS & Linux Desktop Client (`versyxdesk`)**
  - **Target crates:** `versyxdesk-core`, `versyxdesk-app`, `.github/workflows/`
  - **Scope:** Extend `versyxdesk` client builds and CI/release packaging to macOS and Linux (leveraging pure-Rust `versyxdesk-core`, cross-platform GPUI, and `cpal` audio playback) so Mac and Linux machines can control Windows `VersyxDesk-Host` PCs natively.
