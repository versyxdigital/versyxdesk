# VersyxDesk Product & Engineering Roadmap

This document tracks prioritized features, protocol upgrades, AI/MCP enhancements, and platform improvements for **VersyxDesk** (current release: **v0.3.0**).

> **For contributors & AI coding agents:** Consult this roadmap before planning or scoping new feature work, work through prioritized milestones in order unless redirected, and keep item statuses, checkboxes, and release versions up to date as items move from planning to shipped releases.

## Status Legend

- `[ ]` **Planned** — Accepted into the prioritized roadmap; not yet started.
- `[~]` **In Progress** — Actively being designed, implemented, or verified on `develop`.
- `[x]` **Shipped** — Merged to `main` and released (annotate with `vX.Y.Z`).
- `[ ]` **Backlog** — Deferred behind prioritized feature milestones (see Backlog sections at the end of this document).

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

## 9. Advanced Display, Privacy & Media Codec *(Shipped in v0.1.17 · Refined in v0.1.18–v0.1.21)*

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

## 10. Security Vault & Scoped Access *(Shipped in v0.1.22)*

- `[x]` **Windows DPAPI Encryption at Rest & Optional Windows Hello Unlock** *(v0.1.22)*
  - **Target crates:** `versyxdesk-core`, `versyxdesk-host`, `versyxdesk-app`
  - **Scope:** Transparent Windows DPAPI (`CryptProtectData` / `CryptUnprotectData`, strictly account-scoped — interactive user DPAPI for client/standalone host and `NT AUTHORITY\SYSTEM` DPAPI + `SYSTEM`/`Administrators` Protected DACL in Windows Service mode with automatic token re-sealing on migration, never `CRYPTPROTECT_LOCAL_MACHINE`) encrypting all saved secrets inside `config.json` and `host.json` at rest, paired with opt-in **Windows Hello** (`UserConsentVerifier`) or **Master Passphrase** (`Argon2id` + `XChaCha20-Poly1305`) startup lock, auto-lock idle timeout, optional disconnect-on-lock, and fail-closed `423 Locked` API/MCP/WS gating.
- `[x]` **Multi-Token Scoped Access & Expiring Guest Links** *(v0.1.22)*
  - **Target crates:** `versyxdesk-core`, `versyxdesk-host`, `versyxdesk-app`
  - **Scope:** Extended `versyxdesk-host` beyond a single shared `VXD-...` token to support up to 16 named, individually revocable DPAPI-sealed scoped tokens (`Owner`, `View-Only`, `AI Agent`, `Guest`, `Custom`) with per-token capability enforcement (`input`, `clipboard`, `files`, `audio`, `ui_automation`), optional expiry & single/multi-use caps, constant-time multi-token HMAC auth, targeted single-token/single-client disconnection (`TokenRevoked` / `TokenExpired`), 3-tab `Overview | Access | Activity` Host Card UI (`408 × 712`), and client TopBar scope badge with automatic Watch-mode / affordance gating.
- `[x]` **Encrypted Config Backup / Migration (`.vxdbackup`) & SSH Jump-Host Tunnels** *(v0.1.22)*
  - **Target crates:** `versyxdesk-core`, `versyxdesk-app`
  - **Scope:** Passphrase-encrypted `.vxdbackup` archive export, dry-run preview, and `Merge`/`Replace` restore (`Argon2id` + `XChaCha20-Poly1305` with strict AAD header binding, 16 MiB cap, NTFS reparse/junction guards, automatic re-sealing into the active Vault, and strict human-only MCP exclusion), plus pure-Rust in-process SSH jump-host / bastion tunneling (`russh` over `ring`, zero local TCP listening ports via in-memory `DuplexStream`, fail-closed SHA-256 host key pinning with 1-click **Probe & Pin** and `~/.ssh/known_hosts` verification across Versyx Native, Direct RDP, and Direct VNC).

---

## 11. Semantic AI, Record-to-Playbook & Multi-Host Orchestration *(Shipped in v0.1.23)*

- `[x]` **Record-to-Playbook ("Show, Don't Prompt" Workflow Recorder)** *(v0.1.23)*
  - **Target crates:** `versyxdesk-core`, `versyxdesk-app`
  - **Scope:** Record manual clicks, typing, and hotkeys on a live session directly into reusable deterministic `ActionSequence` Playbooks — automatically snapping clicks to semantic Windows UI Automation controls when available (with coordinate fallback) and allowing operators to mark fields as `{{param}}` or `secret: true`.
- `[x]` **Semantic UI-Targeted Actions (`desktop_click_element` & `desktop_type_element`)** *(v0.1.23)*
  - **Target crates:** `versyxdesk-core`, `versyxdesk-host`, `versyxdesk-app`
  - **Scope:** Add atomic semantic action tools for both the built-in AI Co-Pilot and external MCP clients that resolve target controls by UIA `nodeId` or `{ role, name }` right before clicking or typing — cutting vision-token usage, round-trips, and layout-shift misclicks while continuing to enforce Protected Zones and Ghost Action Previews.
- `[x]` **Concurrent Per-Session Agent Runs & Fleet Playbook Dispatch** *(v0.1.23)*
  - **Target crates:** `versyxdesk-core`, `versyxdesk-app`
  - **Scope:** Upgrade `AgentRunner` from a single global active run to independent per-session runs across all open remote sessions, paired with a batch **"Run Playbook Across Selected Hosts"** dispatcher and unified Co-Pilot approval queue.
- `[x]` **Additional Native AI Providers (Google Gemini, OpenAI-Compatible Endpoints & Antigravity CLI `agy` Harness)** *(v0.1.23)*
  - **Target crates:** `versyxdesk-core`, `versyxdesk-app`
  - **Scope:** Add first-class **Google Gemini** multimodal vision support (`x-goog-api-key` header + `functionDeclarations`), a generic **OpenAI-Compatible** provider profile (OpenRouter, LM Studio, vLLM, Azure OpenAI, LiteLLM, Custom), and a ToS-compliant MCP-only **Antigravity CLI (`agy`)** Local Harness preset alongside Anthropic, OpenAI/Codex, Ollama, and CLI harnesses.
- `[x]` **Visual Region Watchers & Smart Alerts ("Watch This Region")** *(v0.1.23)*
  - **Target crates:** `versyxdesk-core`, `versyxdesk-app`
  - **Scope:** Reuse `desktop_wait_for_change` and local offline Windows OCR to watch a screen region on any live session (e.g., builds, renders, installers, dashboards) and fire a local Windows toast notification — or trigger a Playbook — when visuals settle or OCR text matches a configured pattern.

---

## 12. Multi-Agent Cooperative Desktop Collaboration *(Shipped in v0.1.24 – v0.1.25)*

- `[x]` **Multi-Agent Per-Session Runtime, Configurable Cap (`1..=8`), Lead Delegation & Cooperative Input Lease** *(v0.1.24)*
  - **Target crates:** `versyxdesk-core`
  - **Scope:** Upgrade `AgentRunner` from one active run per `session_id` to multiple concurrent collaborative runs on the same `DesktopSession` (keyed by `run_id`, configurable `agent.maxAgentsPerSession` `1..=8`, default `4`, global cap `24`) with a fair FIFO per-session **Cooperative Input Lease** that serializes only brief atomic input/clipboard bursts while all agents run LLM inference in parallel, built-in depth-1 lead-agent `spawn_agents` delegation (Co-Pilot approval gated in `Confirm` mode, inherits autonomy without escalation), automatic modifier hygiene between leases, Unicode typing to avoid clipboard races, and immediate human input / `Esc` preemption.
- `[x]` **Fresh-Frame Turn Barrier & Optimistic Frame-Epoch Verification (Screenshot Freshness)** *(v0.1.24)*
  - **Target crates:** `versyxdesk-core`
  - **Scope:** Track a monotonic per-session `input_epoch` and `frame_seq` across every completed leased action, enforce a bounded post-action frame-settle barrier before handing the lease to the next queued agent so peers always observe completed mutations, verify freshness before executing any leased action (`input_epoch` plus off-thread `visual_diff` inside the target window/region) to cleanly defer and re-ground stale built-in turns with a fresh screenshot + UIA snapshot, and return `inputEpoch` / `frameSeq` on MCP `desktop_screenshot` with optional `expectedInputEpoch` stale-frame guards on MCP mutations.
- `[x]` **Window-Scoped & Region-Scoped Workspaces, Shared Coordination Board & Cooperative MCP Tools** *(v0.1.24)*
  - **Target crates:** `versyxdesk-core`, `versyxdesk-host`, `versyxdesk-app`
  - **Scope:** Allow each agent on a shared desktop to bind to an optional **Saved Region / spatial workspace** or a **target Win32 window** (`0x35`/`0x46` Versyx Native v2 Window Control + Sandbox support, atomically focused inside each input lease before acting), paired with a bounded ephemeral per-session **Shared Coordination Board** (claimed controls/regions, peer notes, redacted peer action log, and `post_note` tool) and 3 cooperative MCP tools (`desktop_list_windows`, `desktop_focus_window`, `desktop_coop_board` — 25 MCP tools total, with Local Harness multi-subagent prompt hints while keeping built-in paid agent spawning strictly excluded from MCP).
- `[x]` **Multi-Agent Viewport Overlays, Max-Agent Slider & Team Roster UX** *(v0.1.24)*
  - **Target crates:** `versyxdesk-app`, `versyxdesk-core`
  - **Scope:** Render distinct 8-color live agent cursor reticles, workspace boundary overlays, and active-lease pills on the remote viewport; add a configurable `1..=8` max-agents-per-session slider/stepper, a multi-agent **Team Roster & Shared Board** view inside the Agent sidebar (spawn co-agents with role/region/window presets, switch live transcripts, stop individual agents or **Stop All**, steer via operator notes, and review per-agent Ghost Action Previews in the Unified Approvals Queue); and extend REST/WebSocket events with multi-run and input-lease telemetry.
- `[x]` **Local CLI Harness Multi-Agent Delegation (`desktop_spawn_agents`) & Ephemeral Per-Run MCP Grants** *(v0.1.25)*
  - **Target crates:** `versyxdesk-core`
  - **Scope:** Enable MCP-mode **Local CLI Harnesses** (`codex`, `claude`, `agy`, `opencode`, `custom`) to spawn real concurrent depth-1 VersyxDesk Co-Agents (`Agent 2..8`) in the Active Agents roster via a dynamically exposed `desktop_spawn_agents` tool authenticated by an ephemeral per-run 256-bit loopback grant (`X-VersyxDesk-Agent-Grant` on `/mcp/agent` or `/mcp/agent/{grant_token}`), keeping external `/mcp` clients strictly at 25 tools while enforcing session/host/resource/prompt pinning, `Confirm` Co-Pilot approvals on spawning and all mutating MCP tools (inherited by children without escalation), parent workspace/window scope containment, owner-bound SSE stream teardown, secret-goal redaction, and secret scrubbing across CLI output.

---

## 13. HDR Capture, Zero-Copy GPU Video & Precision Input *(Shipped in v0.1.26)*

- `[x]` **HDR-to-SDR Tone Mapping in DXGI Capture** *(v0.1.26)*
  - **Target crates:** `versyxdesk-host`, `versyxdesk-core`
  - **Scope:** Upgrade DXGI capture to `IDXGIOutput5::DuplicateOutput1` supporting `DXGI_FORMAT_R16G16B16A16_FLOAT` scRGB surfaces with fast ACES/Reinhard HDR-to-SDR tone mapping so Windows 11 HDR monitors stream naturally without clipped highlights or forcing users to disable HDR on the host.
- `[x]` **Zero-Copy D3D11 Video Pipeline & Multi-Monitor Hardware Video Codec** *(v0.1.26)*
  - **Target crates:** `versyxdesk-host`, `versyxdesk-core`, `versyxdesk-app`
  - **Scope:** Pass DXGI frames directly into hardware Windows Media Foundation MFTs via `IMFDXGIDeviceManager` + D3D11 Video Processor (`BGRA → NV12` on GPU) to eliminate CPU staging readbacks at 4K60/120Hz, and extend hardware H.264/HEVC video streaming to subscribed secondary simultaneous monitors.
- `[x]` **Relative Mouse Lock Mode (3D / CAD / Creative Apps)** *(v0.1.26)*
  - **Target crates:** `versyxdesk-core`, `versyxdesk-host`, `versyxdesk-app`
  - **Scope:** Add a toggleable raw relative-mouse lock (`WM_INPUT` raw deltas → Win32 `SendInput` relative `MOUSEEVENTF_MOVE`) paired with `Grab All Keys` and the `Ctrl+Alt+G` escape chord so camera orbiting and viewport navigation work seamlessly in Blender, CAD suites, game engines, and 3D apps.
- `[x]` **Pen / Stylus Pressure & High-Precision Trackpad Gestures** *(v0.1.26)*
  - **Target crates:** `versyxdesk-core`, `versyxdesk-host`, `versyxdesk-app`
  - **Scope:** Forward Windows stylus pressure and tilt (`InjectSyntheticPointerInput`) alongside smooth high-precision trackpad scrolling and pinch-to-zoom gestures for Surface, Wacom, and precision touchpad workflows.

---

## 14. Mission Control Scale, Command Palette & Live Recording *(Shipped in v0.1.27)*

- `[x]` **Mission Control Organization (Search, Tag Groups, Reachability) & `Ctrl+K` Command Palette** *(v0.1.27)*
  - **Target crates:** `versyxdesk-core`, `versyxdesk-app`
  - **Scope:** Surface `HostConfig.tags` as filterable groups and instant search in Mission Control with optional lightweight online/sleeping reachability dots (paired with 1-click Wake-on-LAN), plus a global `Ctrl+K` Command Palette to jump between hosts, switch session tabs, launch Playbooks, or toggle Curtain/Grid/Grab/Key Deck actions.
- `[x]` **Zero-Re-Encode Session Video Recording (MP4 / MKV)** *(v0.1.27)*
  - **Target crates:** `versyxdesk-core`, `versyxdesk-app`
  - **Scope:** Add a 1-click **Record Session** toggle that directly muxes incoming H.264/HEVC Annex-B frames and Opus audio into local MP4/MKV files at near-zero CPU overhead, complementing the 120-frame action DVR with smooth full-session 60 FPS video capture.
- `[x]` **Attended Support Tools (On-Screen Laser Pointer, Annotations & Host ↔ Client Chat)** *(v0.1.27)*
  - **Target crates:** `versyxdesk-core`, `versyxdesk-host`, `versyxdesk-app`
  - **Scope:** Build on Attended Knock-to-Connect with click-through fading on-screen laser pointer and drawing annotations (highlight items on the remote monitor without clicking) plus a compact Host Card ↔ Client text chat channel.
- `[x]` **Customizable Windows Key Deck** *(v0.1.27)*
  - **Target crates:** `versyxdesk-core`, `versyxdesk-app`
  - **Scope:** Allow operators to add, edit, reorder, and persist custom shortcut buttons (`Win+V`, `Ctrl+Shift+P`, app chords) globally or per host inside the Controls sidebar Key Deck.

---

## 15. Integrated Remote Shell & Advanced File Management *(Shipped in v0.1.28)*

- `[x]` **Opt-In Integrated Remote Shell (ConPTY over Native v2 TLS 1.3)** *(v0.1.28)*
  - **Target crates:** `versyxdesk-core`, `versyxdesk-host`, `versyxdesk-app`
  - **Scope:** Multiplexed an opt-in (`allow_remote_shell`, default `false`, strictly primary Owner-only & human-only, zero MCP exposure) interactive Windows ConPTY PowerShell/CMD terminal drawer (`0x3B`/`0x3C`/`0x49`/`0x4A`, pure-Rust VT100/ANSI/CSI/OSC/UTF-8 emulator with 2,000-line scrollback, `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` process-tree isolation, `WTSQueryUserToken` + `CreateEnvironmentBlock` + `CreateProcessAsUserW` interactive-user launch in `SYSTEM` service mode, `Ctrl+\`` focus-isolated drawer, `Tab`/`AltGr` key routing, dynamic resize, and live Host Card kill-all toggle) directly over Versyx Native v2 TLS 1.3.
- `[x]` **Recursive Folder Transfers, Resumable Chunked Sync & Opt-In Remote File Browser** *(v0.1.28)*
  - **Target crates:** `versyxdesk-core`, `versyxdesk-host`, `versyxdesk-app`
  - **Scope:** Extended chunked Native v2 file transfers (`<= 2 GiB`) with recursive folder drag-and-drop/upload/pull batches (including empty subdirectories, symlink/junction skipping, and batch cancellation), automatic resumable sync across network drops (256 KiB chunk-aligned `.vxd-resume-*.part` retention + prefix & full-file SHA-256 verification + auto-resume on reconnect up to 5 attempts & manual Resume/Cancel controls), and an opt-in (`allow_file_browser`, default `false`, Owner-only & human-only) Remote File Browser (`0x3D`/`0x4B`: Quick Places & Drives, breadcrumbs, filter, Upload Files/Folder Here, Pull File/Folder, New Folder, Rename, two-click Delete, Open Shell Here) enforcing strict reparse-point/junction safety and `SYSTEM` active-user impersonation.

---

## 16. Low-Latency QUIC Transport & Direct RDP Parity *(Shipped in v0.1.29)*

- `[x]` **Optional QUIC (UDP + TLS 1.3) Transport** *(v0.1.29)*
  - **Target crates:** `versyxdesk-core`, `versyxdesk-host`, `versyxdesk-app`
  - **Scope:** Pure-Rust QUIC transport (`quinn` over `ring`, ALPN `versyxdesk-v2`, same UDP/TCP port `4685`, default-on with instant automatic TCP fallback and `--allow-quic`/`--no-quic` + live Host Card Settings toggle) preserving Versyx Native v2's exact TLS 1.3 certificate-bound mutual HMAC-SHA256 authentication, pre-auth zero metadata disclosure, pre-auth stream/size limits, and Attended Knock-to-Connect, while multiplexing independent streams (`Control/Auth`, `Input`, `Video/Media`, `Remote Shell`, `Bulk File Transfers`) plus unreliable Opus audio datagrams (with reliable fallback) to eliminate TCP head-of-line blocking on lossy Wi-Fi, cellular hotspots, and WAN Tailscale routes. Includes per-host `Auto (QUIC + TCP)` / `QUIC Only` / `TCP Only` selection, live `QUIC`/`TCP`/`SSH` badges in Client & Host Card, and cumulative QUIC packet-loss & congestion-window (`CWND`) telemetry.
- `[x]` **Direct RDP Parity (`CLIPRDR` Image Clipboard, `RDPDR` Files & Multi-Monitor RDP)** *(v0.1.29)*
  - **Target crates:** `versyxdesk-core`, `versyxdesk-app`
  - **Scope:** Extended `direct_rdp` (`ironrdp` + `ironrdp-rdpdr`) with bidirectional rich image clipboard sync (`CF_DIB`, `CF_DIBV5`, and `"PNG"` over `CLIPRDR` with strict `[MS-RDPECLIP]` FIFO response ordering and echo suppression), opt-in sandboxed local folder redirection (`\\tsclient\VersyxDesk` via `RDPDR` with optional Read-Only mode, live-HANDLE TOCTOU/reparse/junction confinement, `2 GiB` file cap, strict MCP isolation, and live Controls sidebar activity feed), and multi-monitor RDP viewing (`Single` / `Match Local` / `Dual 1080p` / `Dual 1440p` with live `MS-RDPEDISP` layout switching, Display Switcher, Side-by-Side view, and Pop-Out Monitor Windows) for locked-down Windows machines where `VersyxDesk-Host.exe` cannot be installed.

---

## 17. Conversational Agent Threads & 4-View Agent Workbench *(Shipped in v0.1.31)*

- `[x]` **Per-Host Conversation Threads, Multi-Turn Context, Replies, Branching & 4-View Agent Panel (`Chat | Activity | Board | Playbooks`)** *(v0.1.31)*
  - **Target crates:** `versyxdesk-core`, `versyxdesk-app`
  - **Scope:** Redesigned the Agent sidebar around **one conversation thread per task, per remote host** persisted atomically in `<data_dir>/agent-threads.json` (owner-only ACLs, Vault-gated `/api/threads*`, strictly excluded from `/mcp` and secret-parameter playbooks), with auto-generated editable titles, chronological message order (`oldest → newest`), quoted message **Reply** + scroll jump, **Branch** from any message with parent provenance, bounded multi-turn conversation context across all 6 AI providers and Local CLI Harnesses, per-run MCP tool attribution (`McpActivityRecord.run_id`), borderless assistant responses with clickable `✓ N steps/tools · Xs ›` summaries opening **Activity** filtered to that execution, independent scrolling views (**Chat**, **Activity**, **Board**, **Playbooks**) with cross-view pinned Approvals & Emergency Stop, sticky-bottom scroll with floating **`↓ New messages`** pill, per-thread drafts & scroll restoration, and anchored composer shortcuts (`Ctrl+Enter`, `Ctrl+Shift+N`, `/` Playbooks, `@` Co-Agent steering, `Esc`).

---

## 18. Two-Row Responsive Title Bar & Session Tabs Redesign *(Shipped in v0.1.34)*

- `[x]` **v1.0 Two-Row 76 px Workbench Chrome, Measured Layout Resolver & Session Overflow** *(v0.1.34)*
  - **Target crates:** `versyxdesk-app`, `versyxdesk-core`
  - **Scope:** Redesigned the Windows desktop client chrome into a fixed `76 logical px` two-row layout (`36 px` Title Bar + `40 px` Session Row with tabs underneath and right-anchored panels) supporting logical widths down to `480 px` across `100%–200%` DPI scaling, powered by a modular `topbar/` subsystem (`layout.rs` DirectWrite text-measured solver with `12 px` hysteresis, smart prefix…suffix & duplicate host disambiguation, furthest/LRU tab overflow into a searchable `"N more ▾"` picker, `+` Connection Picker, right-click Tab Context Menu, active-work close confirmation with right→left→Home neighbor focus), unified `topbar/commands.rs` registry with `Ctrl+K` Command Palette parity, live Connection Diagnostics & Recording lifecycle controls, live input-lease `Take over · Esc` with priority local `Esc` preemption, per-session isolated view states, Windows High Contrast & keyboard chrome navigation (`F6`/`Tab`/`Arrows`/`Shift+F10`), and a compact non-hover Full-Screen control strip.

---

## 19. Agent Chat & File Transfer Bug Fixes *(Shipped in v0.1.35)*

- `[x]` **Horizontal Scrollbar for Wide Markdown Tables in Agent Chat** *(v0.1.35)*
  - **Target crates:** `versyxdesk-app`
  - **Scope:** Fix GFM Markdown tables in Agent Chat responses (and compact trace drawers) so tables wider than the sidebar render a visible, interactive horizontal scrollbar instead of silently clipping overflowing columns on the right, while preserving vertical scrolling, mouse text selection, and dark theme styling.
- `[x]` **Dismissible & Auto-Clearing Completed File Transfers** *(v0.1.35)*
  - **Target crates:** `versyxdesk-core`, `versyxdesk-app`
  - **Scope:** Allow completed, cancelled, and failed file transfer cards in the Controls sidebar (`File Transfer (Direct to PC)`) to be dismissed individually (and/or cleared together) and automatically clear completed uploads after a brief confirmation window so finished transfers do not remain stuck in the list until a new session begins, while keeping active/paused controls (`Cancel`, `Resume`) and completed download `Open Folder` access intact.

---

## 20. Title Bar Help Guides Link *(Shipped in v0.1.36)*

- `[x]` **Online Help Guides Link in Title Bar Question-Circle (`?`) Menu** *(v0.1.36)*
  - **Target crates:** `versyxdesk-app`
  - **Scope:** Add a **Help Guides** item with a trailing external-link icon (`IconName::ExternalLink`) to the title bar Question-circle (`?`) Help dropdown — along with its `< 900 px` More-menu overflow, keyboard navigation, `Ctrl+K` Command Palette registry parity, and Help Drawer **About → Resources & Updates** link — that opens `https://versyx.digital/versyxdesk/#guides` safely via `cx.open_url(...)`.

---

## 21. Localization Foundation, Language Picker & Multi-Script Typography *(Shipped in v0.2.0)*

- `[x]` **Core i18n Engine, 12-Locale Registry, CLDR Pluralization & Endonym/Exonym Formatter** *(v0.2.0)*
  - **Target crates:** `versyxdesk-core`
  - **Scope:** Introduce a pure-Rust `versyxdesk_core::i18n` engine supporting **English (`en`)** plus all 11 target locales (**French `fr`**, **Italian `it`**, **German `de`**, **Polish `pl`**, **Spanish `es`**, **Portuguese (Brazil) `pt-BR`**, **Russian `ru`**, **Ukrainian `uk`**, **Japanese `ja`**, **Chinese (Standard / Simplified) `zh-CN`**, and **Korean `ko`**) alongside an optional `System Default` OS-locale resolver (`GetUserPreferredUILanguages` → `GetUserDefaultLocaleName` on Windows with clean fallback to `en`). Provide typed/validated message lookup with English fallback, named `{placeholder}` interpolation (preserving non-English SOV word order with zero string-fragment concatenation), CLDR-compliant plural rules (`one`/`other` for `en`/`de`/`it`/`es`, `0–1` singular for `fr`/`pt-BR`, 4-form Slavic `one`/`few`/`many`/`other` for `pl`/`ru`/`uk`, and `other` for `ja`/`zh-CN`/`ko`), locale-aware date/time/number formatting helpers, a full `12 × 12` language-name matrix formatting dropdown entries as `<Native Name> (<Name in Enabled Language>)` (e.g., `Deutsch (German)` when English is active, omitting redundant brackets on the currently enabled language and avoiding double-nested brackets on regional variants), and automated unit-test gates verifying 100% key/placeholder parity and Apache-2.0 license compliance (`scripts/audit-licenses.ps1 -Check`).
- `[x]` **Locale Persistence, Backup, Host IPC & `gpui-component` Synchronization** *(v0.2.0)*
  - **Target crates:** `versyxdesk-core`, `versyxdesk-app`, `versyxdesk-host`
  - **Scope:** Persist `UiPreferences.language` in `config.json` (exposed via `/api/config` and preserved in `.vxdbackup` archives while remaining human-only and excluded from MCP mutation) and persist `language` in `host.json` with Named Pipe IPC (`IpcRequest::SetLanguage` + `HostSnapshot.language`) for `SYSTEM` service mode. Synchronize `gpui_component::set_locale(...)` live on every locale change so built-in widget chrome (text input context menus, dialogs) updates seamlessly, while keeping machine-facing contracts strictly canonical English (MCP tool names/schemas/responses, Native v2 wire enums, REST/WS/config JSON keys, Diagnostics technical bundle keys, and internal `tracing` logs).
- `[x]` **Language Picker Dropdown UI, Multi-Script Font Fallbacks & Pseudo-Locale Layout Harness** *(v0.2.0)*
  - **Target crates:** `versyxdesk-app`, `versyxdesk-host`, `versyxdesk-core`
  - **Scope:** Build VersyxDesk's monochrome **Language Picker Dropdown** displaying `<Native Name> (<Localized Name>)` entries in both the **Client** (accessible from the Title Bar Help/Preferences menu, Mission Control Home header, and `Ctrl+K` Command Palette) and the **Host Card** (`⚙` Settings popover), hot-reloading all UI text instantaneously without restart across the main workbench, pop-out monitor windows, Host Card, and Win32 tray menu. Configure locale-ordered Windows DirectWrite `FontFallbacks` over bundled `Geist` / `Geist Mono` (which natively cover Latin extended, Polish, and Russian/Ukrainian Cyrillic) so Japanese (`Yu Gothic UI` / `Meiryo`), Standard Chinese (`Microsoft YaHei UI`), and Korean (`Malgun Gothic`) resolve accurate regional glyphs without Han-unification drift or binary font bloat. Invalidate `topbar/layout.rs` DirectWrite width caches on locale change, verify `12 px` hysteresis and `>= 48 px` `WindowControlArea::Drag` preservation under a dev-only `+35%` expanded pseudo-locale (`qps-ploc`), and expose only locales with 100% verified catalog coverage in production builds so no release ever shows half-translated screens.

---

## 22. Full UI String Externalization (Client Workbench, Host Card & Core) *(Shipped in v0.2.0)*

- `[x]` **Client Chrome, Mission Control, Command Palette, Modals & Help Drawer Externalization** *(v0.2.0)*
  - **Target crates:** `versyxdesk-core`, `versyxdesk-app`
  - **Scope:** Externalize every user-facing string into the canonical `en` catalog across `topbar/*` (Title Bar, Session Row, Popovers, `commands.rs` labels and disabled reasons, Fullscreen strip), `launcher.rs` (Mission Control cards, tag filters, reachability states, Sandbox card, Wake-on-LAN actions), `command_palette.rs` (searchable by both active localized label and canonical English keywords), `host_modal.rs` (including SSH Jump Host & discovery pairing), `vault_modal.rs` (Vault Lock screen, Windows Hello/Passphrase setup, `.vxdbackup` wizard), `update_modal.rs`, and `help_drawer.rs` (`About`, `Shortcuts`, `MCP Setup`, `Diagnostics` chrome, `Licenses`). Harden fixed-width controls, tabs, and popovers against `+35%` pseudo-locale expansion down to `480 × 420` without clipping or breaking `Display::Flex` scrolling invariants.
- `[x]` **Client Viewport, Pop-Out Windows, Sidebars, Drawers & Notifications Externalization** *(v0.2.0)*
  - **Target crates:** `versyxdesk-core`, `versyxdesk-app`
  - **Scope:** Externalize all remaining client UI surfaces into typed translation keys: `viewport.rs` and `monitor_window.rs` (connection HUDs, Auto-Reconnect, Knock-to-Connect overlay, 15-second Display Keep/Revert banner, Ghost Action Previews, Privacy Curtain pill, Annotations toolbar, Support Chat drawer), `sidebar/mod.rs` and all 4 Agent views (`Chat`, `Activity`, `Board`, `Playbooks`), `sidebar/controls_tab.rs` (Display, Curtain, Video Codec, Key Deck, File Transfers, Remote Power confirmation, Region Watchers, RDP Drive), `sidebar/dvr_tab.rs`, `sidebar/providers_tab.rs`, `file_browser.rs`, `shell_drawer.rs` chrome, `color_picker.rs`, `markdown.rs`/`mermaid.rs` controls, `notifications.rs` Win32 Action Center toasts (preserving surrogate-safe UTF-16 truncation), and `state.rs` user-facing toasts and error banners — while preserving user-authored content, hostnames, terminal PTY streams, and LLM responses verbatim.
- `[x]` **Host Agent Card, Win32 Tray, Privacy Curtain Overlay & Core Copy Externalization** *(v0.2.0)*
  - **Target crates:** `versyxdesk-core`, `versyxdesk-host`
  - **Scope:** Externalize all user-facing strings across `versyxdesk-host`: the `408 × 712` Host Card (`Overview | Access | Activity`, Scoped Token creator, Knock-to-Connect approval banners, VDD quick-setup guidance, Support Chat, Settings & Help popovers), `update_ui.rs` dialogs and service mismatch notices, `tray.rs` Win32 system tray right-click menu and tooltip (dynamically refreshed in UTF-16 on locale change), and `curtain.rs` physical-monitor Privacy Curtain GDI notice (using Unicode `DrawTextW` / `DEFAULT_CHARSET` so `Ctrl+Alt+Esc` and `Ctrl+Alt+Del` escape instructions are immediately readable in the local owner's language). Localize built-in Playbook display titles/descriptions (`playbooks.rs`), updater progress stages (`updater.rs`), and human-facing DVR Markdown/HUD export captions (`dvr_export.rs`) without changing persisted IDs or wire formats, and verify full `+35%` pseudo-locale smoke QA across both Client and Host.

---

## 23. European Locales — Western, Central & Slavic (`fr`, `it`, `de`, `pl`, `es`, `pt-BR`, `ru`, `uk`) *(Shipped in v0.2.0)*

- `[x]` **Western European & Brazilian Portuguese Translations (`fr`, `it`, `de`, `es`, `pt-BR`)** *(v0.2.0)*
  - **Target crates:** `versyxdesk-core`, `versyxdesk-app`, `versyxdesk-host`
  - **Scope:** Author complete, native-quality, domain-consistent translations across the full Client, Host, Tray, Curtain, Toast, Playbook, and DVR export catalog for **French (`fr`)**, **Italian (`it`)**, **German (`de`)**, **Spanish (`es`)**, and **Portuguese (Brazil) (`pt-BR`)**. Establish a consistent remote-desktop & AI-workbench terminology glossary (*Host*, *Session*, *Playbook*, *Privacy Curtain*, *Knock to Connect*, *Security Vault*, *Scoped Token*, *Take over*, *Protected Zone*, *Saved Region*), apply locale-appropriate punctuation and spacing (including French non-breaking spaces before `:`, `?`, `!`, and guillemets `« »`), and activate all 5 locales in the Client and Host Language Picker dropdowns.
- `[x]` **Central & Eastern European / Slavic Translations (`pl`, `ru`, `uk`)** *(v0.2.0)*
  - **Target crates:** `versyxdesk-core`, `versyxdesk-app`, `versyxdesk-host`
  - **Scope:** Author complete, native-quality translations for **Polish (`pl`)**, **Russian (`ru`)**, and **Ukrainian (`uk`)** across every catalog key with full 4-form Slavic CLDR pluralization (`one` / `few` / `many` / `other` across sessions, files, seconds, minutes, steps, tokens, and hosts) and natural grammatical case agreement in dynamic phrases. Verify crisp rendering of Polish diacritics (`ą ć ę ł ń ó ś ź ż`) and Russian/Ukrainian Cyrillic (`ё`, `і`, `ї`, `є`, `ґ`) across GPUI (`Geist` / `Geist Mono`), Win32 tray menus, Action Center toasts, and Privacy Curtain GDI overlays, and activate all 3 locales in the Language Picker dropdowns.
- `[x]` **Verbose-Locale Layout QA, Bilingual Search & Catalog Parity Tests** *(v0.2.0)*
  - **Target crates:** `versyxdesk-core`, `versyxdesk-app`, `versyxdesk-host`
  - **Scope:** Perform isolated visual and automated layout QA across `480 px`–`4K` (`100%–200%` DPI) Client windows and the fixed `408 × 712` Host Card under verbose European locales (especially German, French, Polish, Russian, and Ukrainian) to confirm zero clipped controls, intact `topbar/layout.rs` measured tier transitions, and preserved `WindowControlArea::Drag` headroom. Verify bilingual `Ctrl+K` Command Palette matching, live hot-switching across open pop-out monitor windows and `SYSTEM`-service IPC, and 100% automated key/placeholder/plural-form unit test parity for all 8 European locales.

---

## 24. East Asian (CJK) Locales & Complete 12-Language Polish (`ja`, `zh-CN`, `ko`) *(Shipped in v0.2.0)*

- `[x]` **East Asian (CJK) Translations — Japanese, Standard Chinese & Korean (`ja`, `zh-CN`, `ko`)** *(v0.2.0)*
  - **Target crates:** `versyxdesk-core`, `versyxdesk-app`, `versyxdesk-host`
  - **Scope:** Author complete, native-quality, domain-accurate translations across the entire Client, Host, Tray, Curtain, Toast, Playbook, and DVR export catalog for **Japanese (`ja` — `日本語`)**, **Chinese (Standard / Simplified `zh-CN` — `简体中文`)**, and **Korean (`ko` — `한국어`)**, using idiomatic native computing terminology, consistent register/politeness, clean full-width/half-width spacing, and SOV-safe named placeholder ordering (`{host}`, `{count}`, `{shortcut}`) with zero English word-order concatenation.
- `[x]` **CJK DirectWrite Typography, Character Wrapping & Windows IME Composition Hardening** *(v0.2.0)*
  - **Target crates:** `versyxdesk-app`, `versyxdesk-host`
  - **Scope:** Verify crisp regional Han/Kana/Hangul rendering via locale-ordered DirectWrite font fallbacks (`Yu Gothic UI` / `Meiryo`, `Microsoft YaHei UI`, `Malgun Gothic`) across GPUI chrome, `topbar/layout.rs` DirectWrite text measurement, Markdown tables, Mermaid diagrams, Win32 tray menus, Action Center toasts, and Privacy Curtain GDI overlays with zero tofu (`□`) glyphs or baseline jitter. Verify clean CJK wrapping without horizontal overflow in narrow (`480 px`) client layouts and the `408 × 712` Host Card, and smoke-test Windows Japanese/Chinese/Korean IME composition across Mission Control search, Host modal, Agent Chat composer, `Ctrl+K` Command Palette, and Remote File Browser filter.
- `[x]` **Complete `12 × 12` Language Picker Matrix, Regression Gates & Documentation Sync** *(v0.2.0)*
  - **Target crates:** `versyxdesk-core`, `versyxdesk-app`, `versyxdesk-host`
  - **Scope:** Activate `日本語`, `简体中文`, and `한국어` in both Client and Host Language Picker dropdowns, completing the full `12 × 12` `<Native Name> (<Name in Enabled Language>)` display matrix (e.g., `Deutsch (German)` in English, `Deutsch (ドイツ語)` in Japanese, `Deutsch (德语)` in Standard Chinese, `Deutsch (독일어)` in Korean). Enforce full 12-locale automated tests (key parity, placeholder parity, plural coverage, untranslated-leak guard, and picker display invariants), and update `README.md`, `docs/UI-GUIDE.md`, and `docs/ARCHITECTURE.md` with supported languages and localization engineering invariants.

---

## 25. Mobile Core Engine, Cross-Platform Rust FFI & Host QR Pairing *(Shipped in v0.3.0)*

- `[x]` **Cross-Platform Core Extraction & UniFFI Mobile SDK (`versyxdesk-mobile-core`)** *(v0.3.0)*
  - **Target crates:** `versyxdesk-core`, `versyxdesk-mobile-core`
  - **Scope:** Make client-facing `versyxdesk-core` modules cleanly cross-compilable to `aarch64-apple-ios`, `aarch64-apple-ios-sim`, `aarch64-linux-android`, and `x86_64-linux-android` (feature-gating mobile `ironrdp-tls` and `reqwest` onto pure-Rust `rustls` over `ring` for zero OpenSSL/CMake cross-compilation, while keeping Windows DPAPI, WinRT, and Media Foundation strictly under `#[cfg(windows)]`). Introduce `crates/versyxdesk-mobile-core` powered by **UniFFI** to generate typed Swift and Kotlin bindings covering Versyx Native v2 (TLS 1.3 + QUIC UDP with automatic TCP fallback, mutual HMAC-SHA256, pinned cert verification, Knock-to-Connect, auto-reconnect), Direct RDP and Direct VNC sessions, SSH jump-host tunnels (`russh`), raw Annex-B H.264/HEVC frame callbacks (for native hardware decoders) alongside hybrid LZ4/JPEG RGBA dirty-tile compositing, Opus/PCM audio streaming, Wake-on-LAN, LAN mDNS discovery, and the shared 12-locale `i18n` catalog.
- `[x]` **Host Card QR Code Pairing (`versyxdesk://pair`) & Mobile Protocol Extensions** *(v0.3.0)*
  - **Target crates:** `versyxdesk-core`, `versyxdesk-host`
  - **Scope:** Add a 1-click monochrome **Show QR Code** popover alongside *Copy pairing link* on `versyxdesk-host`'s Overview and Access (scoped token / expiring guest link) tabs using a pure-Rust Apache-2.0-compatible QR encoder (with LAN/Tailscale IP selector, active scope/expiry badge, and token-exposure warning) encoding `versyxdesk://pair?...` with pinned TLS SHA-256 fingerprint for zero-typing camera onboarding. Extend Versyx Native v2 with capability-negotiated, strictly human-only mobile input opcodes: native multi-touch (`0x3F TouchEvent` via `CreateSyntheticPointerDevice(PT_TOUCH)` with Secure Desktop mouse fallback), opt-in virtual gamepad (`0x3E GamepadEvent` / `0x4C GamepadStatus`, gated on host `allow_gamepad` [default `false`] and optional ViGEmBus driver detection with zero hard driver dependency), and cellular-friendly adaptive bitrate bounds.
- `[x]` **Opt-In Mobile AI Co-Pilot Companion Bridge (Authenticated TLS 1.3)** *(v0.3.0)*
  - **Target crates:** `versyxdesk-core`, `versyxdesk-app`
  - **Scope:** Preserve `127.0.0.1:4680`'s strict loopback-only `security_guard_middleware` guarantee while adding an opt-in, disabled-by-default **Mobile Companion Bridge** on `versyxdesk-app` / `versyxdesk-server` secured by TLS 1.3 + channel-bound mutual HMAC-SHA256 pairing (`versyxdesk://companion?...` QR code + individually revocable mobile device tokens, fail-closed to `423 Locked` whenever the desktop Security Vault locks) or via SSH jump-host tunnel, exposing scoped real-time endpoints for mobile thread chat, multi-agent run telemetry, Ghost Action Preview snapshots, and human Approve/Deny/Take-Over/Stop controls.

---

## 26. Native iOS & Android Client Foundation, Hardware Media & Ergonomic Input *(Shipped in v0.3.0)*

- `[x]` **Native iOS (SwiftUI + Metal) & Android (Jetpack Compose + SurfaceView) App Shells & Biometric Vault** *(v0.3.0)*
  - **Target layers:** `mobile/ios`, `mobile/android`, `versyxdesk-mobile-core`
  - **Scope:** Build the native monochrome iOS (`SwiftUI`) and Android (`Jetpack Compose`) client apps under `mobile/` following VersyxDesk's dark design system (`#060606` stage, `Geist` / `Geist Mono` typography, restrained functional accents). Implement Mission Control (search, tag groups, reachability dots, 1-click Wake-on-LAN, Add/Edit Target for Versyx Native v2, Direct RDP, Direct VNC, and SSH Jump Host), camera **QR Code Scanner** + `versyxdesk://pair` deep-link handler, native LAN discovery (Bonjour / Android NSD) and Tailscale IP presets, and hardware-backed secret storage (iOS Keychain + Face ID / Touch ID; Android Keystore + `BiometricPrompt`, with encrypted `.vxdbackup` import/export parity).
- `[x]` **Zero-Copy Hardware Video Decoding, Low-Latency Audio & Adaptive Viewport** *(v0.3.0)*
  - **Target layers:** `mobile/ios`, `mobile/android`, `versyxdesk-mobile-core`
  - **Scope:** Pipe incoming 60/120 FPS H.264 & hardware HEVC Annex-B frames from `versyxdesk-mobile-core` directly into **VideoToolbox** (`VTDecompressionSession` → zero-copy `CVPixelBuffer` → Metal) on iOS and **`MediaCodec`** (direct hardware `Surface` decode) on Android, compositing seamlessly with lossless LZ4 RGB444 text-refinement tiles, remote cursor shapes (`0x1C`), and Direct RDP/VNC framebuffers. Pair with low-latency 48 kHz Opus/PCM playback (`AVAudioEngine` / Oboe) with audio-session interruption hygiene, portrait and landscape rotation, pinch-to-zoom/pan, `Fit`/`Fill`/`1:1` scaling, compact session controls (native top-right cluster + half-sheet on iOS, floating edge-docked handle on Android), live `QUIC`/`TCP`/`SSH` + RTT/FPS/bitrate HUD, and exponential-backoff auto-reconnect across Wi-Fi ↔ mobile data handoffs.
- `[x]` **Touch Modes, Floating Virtual Mouse Overlay & 3-Mode Mobile Keyboard Bar** *(v0.3.0)*
  - **Target layers:** `mobile/ios`, `mobile/android`, `versyxdesk-mobile-core`
  - **Scope:** Deliver responsive desktop control on phones and tablets via switchable **Trackpad** (relative cursor with tap, two-finger right-click, drag-lock, and two-finger scroll), **Direct Touch** (absolute pointer + native Windows `PT_TOUCH` multi-touch), and a toggleable **Floating Virtual Mouse Overlay** (repositionable translucent Left-click, Right-click, and Middle-click/drag buttons paired with a right-edge vertical scroll strip). Pair with a unified **3-Mode Keyboard Bar** seamlessly switching between **`Input`** (native iOS/Android soft keyboard with full European/CJK IME and predictive text routed via Unicode key events), **`Shortcuts`** (one-tap PC combos such as `Ctrl+C`/`V`/`Z`, `Alt+Tab`, `Win+D`, `Ctrl+Alt+Del`, plus synced Custom Key Deck chords), and **`PC Keyboard`** (full tactile PC key layout with sticky `Ctrl`/`Alt`/`Shift`/`Win`, `Esc`, `Tab`, `F1–F12`, and arrows) with automatic cursor-safe viewport panning above the keyboard.

---

## 27. Gaming Keymap Editor, Physical Peripherals, Power-User Parity & Mobile AI Co-Pilot *(Shipped in v0.3.0)*

- `[x]` **Customizable Virtual Gaming Keymap Overlay & Physical Peripherals (Controllers, KBM & Stylus)** *(v0.3.0)*
  - **Target layers:** `mobile/ios`, `mobile/android`, `versyxdesk-core`, `versyxdesk-host`
  - **Scope:** Build an interactive **Virtual Keymap Editor & Overlay** for PC gaming and 3D/creative workflows: place, drag, resize, set opacity, and bind translucent virtual controls — WASD / analog thumbstick, D-pads, circular/pill PC key buttons (`Tab`, `Ctrl`, `Alt`, `Shift`, `Space`, `F1–F12`, custom labels + chords), radial menus, and touch-look camera regions (`0x36 RelativeMouseEvent`) — persisted as switchable, importable/exportable per-game and per-host profiles. Add native peripheral support: Bluetooth/USB keyboard & mouse with pointer capture / relative mouse lock (`UIKit` pointer lock / Android `PointerCapture`), MFi/Xbox/DualSense controllers (`GCController` / Android `InputDevice` routed to `0x3E GamepadEvent` or keymap bindings), and Apple Pencil / S-Pen pressure & tilt (`0x37 PenEvent`).
- `[x]` **Full Versyx Native v2 Power-User Parity on Mobile** *(v0.3.0)*
  - **Target layers:** `mobile/ios`, `mobile/android`, `versyxdesk-mobile-core`
  - **Scope:** Bring VersyxDesk's full remote-administration toolset to mobile in touch-friendly sheets and drawers: fast **Multi-Monitor Switcher** and dynamic **Match Mobile Resolution/DPI** (with 15s Keep/Revert banner), bidirectional text and photo/screenshot clipboard sync, chunked **File Transfers** (iOS Files / Android SAF picker + OS Share Sheet upload and resumable pulls up to `2 GiB`) plus opt-in **Remote File Browser**, opt-in **Integrated Remote Shell** (ConPTY `0x3B`–`0x4A` mobile terminal drawer with `Esc`/`Tab`/`Ctrl` accessory bar), Attended **Knock-to-Connect** countdown HUD, **Privacy Curtain** toggle, **Laser Pointer / Screen Annotations** and **Host ↔ Client Support Chat**, two-step confirmed **Remote Power** (`Lock`/`Sleep`/`Restart`), and scoped-token badge / Watch-mode enforcement.
- `[x]` **Mobile AI Co-Pilot Companion & Full 12-Language Localization** *(v0.3.0)*
  - **Target layers:** `mobile/ios`, `mobile/android`, `versyxdesk-core`, `versyxdesk-mobile-core`
  - **Scope:** Add a dedicated **AI Co-Pilot Companion** view for paired desktop or headless `versyxdesk-server` instances: browse per-host conversation threads, send prompts or launch saved Playbooks, monitor concurrent multi-agent runs and viewport snapshots with **Ghost Action Previews**, and trigger **Approve / Deny / Take Over / Stop All** from mobile (with local notifications for pending approvals and Region Watcher alerts). Wire the shared `versyxdesk-core::i18n` catalog (all **12 locales** — `en`, `fr`, `it`, `de`, `pl`, `es`, `pt-BR`, `ru`, `uk`, `ja`, `zh-CN`, `ko` — plus mobile-specific keys with 100% parity tests and `<Native Name> (<Localized Name>)` picker) across SwiftUI and Jetpack Compose.

---

## 28. Mobile Store Packaging, Signing, CI Pipelines & Distribution *(Shipped in v0.3.0)*

- `[x]` **Automated Mobile CI, Cross-Compilation & Hardware-Accelerated QA Suite** *(v0.3.0)*
  - **Target layers:** `.github/workflows/`, `mobile/ios`, `mobile/android`, `versyxdesk-mobile-core`
  - **Scope:** Add GitHub Actions CI workflows covering `versyxdesk-mobile-core` (`cargo clippy`/`cargo test`, iOS `XCFramework` builds on `xcode-27`, and Android `jniLibs` via `cargo-ndk` on `ubuntu-latest`), SwiftUI unit/UI tests on iOS Simulator, Jetpack Compose/Gradle unit and instrumented tests on Android Emulator, extended Apache-2.0 dependency license auditing (`scripts/audit-licenses.ps1`) across Rust/Swift/Gradle graphs, and an automated mobile-core-to-`versyxdesk-host` loopback soak suite verifying TLS 1.3 + QUIC failover, hardware decode recovery, and zero texture/memory leaks.
- `[x]` **App Store / TestFlight, Google Play & Signed GitHub APK Distribution** *(v0.3.0)*
  - **Target layers:** `mobile/ios`, `mobile/android`, `.github/workflows/`
  - **Scope:** Configure deterministic signing and release packaging across all three distribution channels: Apple App Store & TestFlight (signed `XCArchive`, `PrivacyInfo.xcprivacy`, camera/local-network/Bluetooth usage strings, automated TestFlight upload), Google Play Store (signed `.aab` App Bundle with Play App Signing and Data Safety metadata), and direct-install **signed universal/ABI-split GitHub Releases APKs** published with `SHA256SUMS.txt` alongside desktop releases — paired with synchronized documentation across `README.md`, `AGENTS.md`, `docs/ARCHITECTURE.md`, `docs/NATIVE-PROTOCOL.md`, and `.agents/project-skills/plan.md`.

---

## 29. Windows Installer, Code Signing & Distribution *(Next Up)*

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

## 30. Cross-Platform Reach *(Backlog)*

- `[ ]` **macOS & Linux Desktop Client (`versyxdesk`)**
  - **Target crates:** `versyxdesk-core`, `versyxdesk-app`, `.github/workflows/`
  - **Scope:** Extend `versyxdesk` client builds and CI/release packaging to macOS and Linux (leveraging pure-Rust `versyxdesk-core`, cross-platform GPUI, and `cpal` audio playback) so Mac and Linux machines can control Windows `VersyxDesk-Host` PCs natively.
