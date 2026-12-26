<p align="center">
  <img src="docs/assets/logo.png" alt="VersyxDesk Logo" width="96" height="96" />
</p>

<h1 align="center">VersyxDesk</h1>

<p align="center">
  <strong>Fast, private Windows remote desktop — with an optional AI Co-Pilot built right in.</strong>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/Platform-Windows%2010%20%2F%2011-111111?style=flat-square&logo=windows" alt="Windows 10/11" />
  <img src="https://img.shields.io/badge/Encryption-TLS%201.3%20Mutual%20Auth-16a34a?style=flat-square" alt="TLS 1.3 Mutual Auth" />
  <img src="https://img.shields.io/badge/Setup-Zero%20Dependencies-111111?style=flat-square" alt="Zero Dependencies" />
  <img src="https://img.shields.io/badge/By-Versyx%20Digital-111111?style=flat-square" alt="Versyx Digital" />
  <br />
  <a href="https://github.com/versyxdigital/versyxdesk/actions/workflows/ci.yml"><img src="https://github.com/versyxdigital/versyxdesk/actions/workflows/ci.yml/badge.svg" alt="CI" /></a>
  <a href="https://github.com/versyxdigital/versyxdesk/actions/workflows/github-code-scanning/codeql"><img src="https://github.com/versyxdigital/versyxdesk/actions/workflows/github-code-scanning/codeql/badge.svg" alt="CodeQL" /></a>
</p>

<br />

<p align="center">
  <img src="docs/assets/workbench-live.png" alt="VersyxDesk live remote desktop workbench" width="100%" />
</p>

---

## What is VersyxDesk?

**VersyxDesk** lets you view and control your Windows PCs over your local network or Tailscale with **two lightweight standalone `.exe` files** — no VNC server to configure, no Windows Pro RDP license required, no browser tabs, and no third-party relay servers sitting between your machines.

When you want a hand, switch on the **AI sidebar** to work alongside your preferred AI model or local coding agent — with approval gates, protected screen zones, and one-key `Esc` takeover keeping you in full control.

---

## Key Features

- **Zero-Config Native Streaming (`Versyx Native`)** — Drop `VersyxDesk-Host.exe` onto any Windows 10/11 Home or Pro PC and connect in seconds using **1-click `versyxdesk://` pairing links** (with pre-auth TLS certificate pinning) or automatic **LAN (mDNS) & Tailscale discovery**. Includes an **optional QUIC (UDP + TLS 1.3) multiplexed transport** (same port `4685`, default-on with instant automatic TCP fallback) separating interactive input, unreliable Opus audio datagrams, video frames, remote shell I/O, and bulk file transfers to eliminate TCP head-of-line blocking on lossy Wi-Fi, cellular hotspots, and WAN Tailscale routes, alongside live `QUIC`/`TCP`/`SSH` transport badges and `QUIC LOST`/`CWND` telemetry. Smooth 60 FPS desktop capture with **GPU HDR-to-SDR tone mapping** (`IDXGIOutput5::DuplicateOutput1` for Windows 11 HDR/ACM displays with White-Normalized ACES Filmic & Extended Reinhard curves), a **zero-copy D3D11 hardware video engine** (`IMFDXGIDeviceManager` + `ID3D11VideoProcessor` `BGRA → NV12` in VRAM feeding `HEVC HW → H.264 HW → H.264 SW` + ABR + ~750 ms **lossless LZ4 RGB444 text polish** with automatic hybrid tile fallback across both primary and subscribed secondary monitors), **native remote cursor shape sync** (OS I-beam/resize/pointer + custom RGBA cursors), low-latency **remote system audio** (48 kHz stereo Opus via WASAPI loopback with 1-click TopBar mute/volume controls and a live host-side permission toggle), **simultaneous multi-monitor streaming** (Side-by-Side view or dedicated Pop-Out GPUI monitor windows multiplexed over a single TLS 1.3 connection), **opt-in dynamic display resolution/DPI matching & headless Virtual Display Driver (VDD) support** (with 15 s Keep/Revert safety & automatic restore on disconnect), **opt-in Privacy Curtain blackout mode** (with optional local physical keyboard/mouse lock and `Ctrl+Alt+Esc`/`Ctrl+Alt+Del` escape) plus **Attended "Knock to Connect" approval**, **bidirectional text & screenshot/image clipboard sync** (`Win+Shift+S` snips paste seamlessly across PCs with a toggleable Auto-Sync switch), **live stream telemetry** (RTT latency, FPS, bitrate, active codec badge, and optional host CPU/RAM popover), **automatic reconnection** across network blips and remote Windows reboots, **native Windows UI Automation + local offline OCR** (semantic button/input coordinates for AI agents with password redaction and a live **UI inspection** host toggle), **opt-in 1-click remote Host self-updates** right from the Controls sidebar, **opt-in Integrated Remote Shell** (interactive Windows ConPTY PowerShell & CMD terminal drawer toggled with `Ctrl+\`` over the existing Native v2 TLS 1.3 tunnel — no OpenSSH required, Owner-only & Job-Object isolated), **resumable recursive folder transfers up to `2 GiB` & opt-in Remote File Browser** (drag-and-drop folders or files with automatic chunked resume across network drops, SHA-256 prefix & full-file verification, Quick Places/Drives browsing, New Folder, Rename, two-click Delete, and Open Shell Here), **Wake-on-LAN (WoL) & opt-in confirmed Remote Power Actions** (`Lock` / `Sleep` / `Restart`, human-only), a built-in **Host Card Session Activity audit log**, and optional one-click **Windows Service mode** for full UAC admin prompt, elevated window, `Ctrl+Alt+Del`, and Lock Screen control.
- **"Feels Local" Daily Remote UX, Precision Input & Mission Control Scale** — Instant **Mission Control Search, Tag Groups & Lightweight Reachability** (filter targets by name, address, or `#tag`, group by primary tag, and see optional Online / Sleeping / Offline status dots paired with amber 1-click **Wake PC** WoL buttons), a **Global `Ctrl+K` Command Palette** (fuzzy-jump across open sessions, saved PCs, live controls, Custom Key Deck chords, and Playbooks), compact **Session Tab Bar** (`Ctrl+Tab` / `Ctrl+Shift+Tab`, `Ctrl+1..9`) and live **Mission Control session thumbnails**, **"Grab All Keys" fullscreen mode** (forwarding `Alt+Tab`, `Win+D`, `Win+1..9`, `Alt+F4`, and `Ctrl+Shift+Esc` directly to the remote PC with a configurable `Ctrl+Alt+G` escape chord) paired with an auto-hiding top-center floating pill, **Relative Mouse Lock Mode** (raw `WM_INPUT` deltas + `ClipCursor` + configurable sensitivity for Blender, CAD suites, and 3D viewports), **Windows Ink Stylus & Precision Trackpad Gestures** (pressure, tilt, barrel & eraser forwarding via `InjectSyntheticPointerInput`, fractional smooth 2-finger scrolling, and `Ctrl+Wheel` / 2-finger `Touch` pinch-to-zoom), plus an interactive **Help, Shortcuts, MCP Quick-Setup & Sanitized Diagnostics** drawer (`?` menu) with 1-click copyable MCP client configs and zero-secret issue reports.
- **Direct RDP Parity (`RDPSND` Audio, `CLIPRDR` Image Clipboard, `RDPDR` Shared Drive & Multi-Monitor) & VNC Included** — Already using Windows Remote Desktop or a VNC server on locked-down machines where `VersyxDesk-Host.exe` cannot be installed? Connect directly from the same launcher without extra bridges or middleware — with native **Direct RDP remote audio playback (`RDPSND`)**, **bidirectional PNG/DIB screenshot & image clipboard sync (`CLIPRDR`)**, **opt-in sandboxed Shared Drive redirection (`\\tsclient\VersyxDesk` via `RDPDR`, with Read-Only mode, live activity feed, and strict MCP isolation)**, and **Multi-Monitor RDP** (`Single`, `Match Local`, `Dual 1080p`, `Dual 1440p` with live `MS-RDPEDISP` switching, Display Switcher, Side-by-Side view, and Pop-Out Monitor Windows).
- **Human + AI Co-Pilot Visual Trust, Workflow Recording & Fleet Orchestration** — Switch instantly between **Human**, **Co-Pilot** (see live **Ghost Action Previews** — exact click reticles, semantic control bounding boxes, drag vector arrows, and typing/hotkey preview cards — right on the remote desktop before approving), **Auto**, and **Watch** modes. Run **concurrent per-session AI agents** across every open Windows PC simultaneously with a **Unified Cross-Session Approvals Queue**, batch-dispatch **Multi-Host Fleet Playbooks** across selected hosts with per-host progress & cancel controls, record manual clicks, typing, and hotkeys directly into reusable **Playbooks** with automatic UI Automation snapping, `{{param}}` parameterization, and automatic password masking (plus automatic MCP Prompt export), and press **`Esc`** at any time to stop an AI run immediately.
- **Bring Your Own AI & Multi-Host MCP** — Works with **Anthropic Claude**, **OpenAI / ChatGPT**, **Google Gemini**, **OpenAI-Compatible** endpoints (**OpenRouter**, **LM Studio**, **vLLM**, **Azure OpenAI**, **LiteLLM**), **Local Ollama**, your installed CLI agents (**Claude Code**, **OpenAI Codex**, **Antigravity CLI (`agy`)**, **OpenCode**, etc.), or any external **MCP** orchestrator (**25 tools** including cold-start `desktop_list_hosts` / `desktop_list_sessions` / `desktop_connect_host`, read-only `desktop_inspect_ui`, live-resolved semantic `desktop_click_element` / `desktop_type_element`, and cooperative `desktop_list_windows` / `desktop_focus_window` / `desktop_coop_board`, plus **MCP Prompts** and **MCP Resources** with live Streamable HTTP SSE subscriptions).
- **Precision Viewport Tools, Attended Support, Live Video Recording & Exportable DVR** — Pixel-exact **FIT / FILL / 1:1** display modes, a live customizable **Coordinate Grid & Color Picker**, **Attended Support Tools** (opt-in click-through fading **On-Screen Laser Pointer & Freehand Drawing Annotations** on the remote monitor plus an ephemeral **Host Card ↔ Client Support Chat** channel), **Zero-Re-Encode Session Video Recording** (1-click **Rec** muxes live H.264/HEVC + Opus streams directly into local **MP4** or **MKV** files at near-zero CPU overhead), **Interactive Viewport Region, Protected Zone & Region Watcher Drawing** (drag directly on the live desktop to save named AI crop regions in sky-blue, amber diagonal-hatched no-click safety zones, or dashed **Visual Region Watchers** that monitor builds, installers, renders, or dashboards for visual change, settle, or offline Windows OCR text matches and fire native Windows Action Center notifications or auto-trigger non-secret Playbooks), **Customizable Windows Key Deck** (add, edit, reorder, and persist custom shortcut buttons globally or per host alongside built-ins like `Win`, `Win+R`, `Ctrl+Alt+Del`, and Task Manager), **Instant Paste**, and **Session DVR** visual replay with one-click manual snapshots and export to **Animated WebP**, **Animated GIF**, optional **MP4** (when `ffmpeg` is on `PATH`), and **Markdown Audit** logs (with click/drag highlights, caption HUD, and optional typed-text redaction).
- **Security Vault, Multi-Token Scoped Access, Encrypted Backups & SSH Bastion Tunnels** — Transparent **Windows DPAPI encryption at rest** protects every saved host password, access token, SSH secret, and AI API/OAuth key inside `config.json` and `host.json`, paired with optional **Windows Hello** or **Master Passphrase** (`Argon2id` + `XChaCha20-Poly1305`) startup lock (`423 Locked` fail-closed API/MCP gate). Issue up to 16 named, individually revocable **Scoped Access Tokens & Expiring Guest Links** (`View-Only`, `Guest`, `AI Agent`, `Custom`) directly from the Host Card **Access** tab with per-client Kick and live TTL countdowns. Migrate cleanly between PCs using passphrase-encrypted **`.vxdbackup`** archives (with dry-run preview and `Merge`/`Replace` restore), and reach firewalled Windows PCs through **pure-Rust in-process SSH Jump-Host / Bastion tunnels** (`direct-tcpip` with zero local listening ports and fail-closed SHA-256 host key **Probe & Pin** across Versyx Native, RDP, and VNC).
- **Built-In Windows 11 Sandbox** — Click **Launch Sandbox** on the home screen to try every feature and test AI workflows offline with zero setup.

---

## Screenshots

### Mission Control
Manage saved Windows PCs across Versyx Native, RDP, and VNC — or launch the built-in Windows 11 Sandbox in one click.

<p align="center">
  <img src="docs/assets/mission-control.png" alt="VersyxDesk Mission Control launcher" width="100%" />
</p>

### Live Coordinate Grid & Color Picker
Toggle the native-resolution coordinate grid on or off and dial in any color live against light or dark windows.

<p align="center">
  <img src="docs/assets/grid-color-picker.png" alt="VersyxDesk coordinate grid and HSV color picker" width="100%" />
</p>

### Controls, Key Deck & Guardrails
Send Windows shortcuts in one click, paste multi-line text directly, drop files straight onto the remote PC, and configure safety guardrails.

<p align="center">
  <img src="docs/assets/controls-guardrails.png" alt="VersyxDesk Controls sidebar with Windows Key Deck and file transfer" width="100%" />
</p>

---

## Security & Privacy

VersyxDesk connects **directly peer-to-peer** between your machines — your screen, system audio, keystrokes, clipboard, and files never pass through a cloud relay.

| Layer | How VersyxDesk Protects You |
| :--- | :--- |
| **Strict TLS 1.3 Encryption (QUIC & TCP)** | Every Versyx Native session is encrypted end-to-end with strict TLS 1.3 over either QUIC (UDP) or TCP (legacy TLS 1.2 and plaintext fallbacks are rejected). |
| **Zero-Config MITM Protection** | Both the client and host cryptographically bind their shared Access Token (`VXD-…`) directly to the live TLS certificate and per-session random nonces. No manual certificate copying or fingerprint pasting is needed — yet an active man-in-the-middle proxy cannot intercept or impersonate your PC. |
| **Brute-Force Lockout & Attended Knock** | Repeated invalid Access Token attempts automatically lock out the offending IP, host details (machine name, monitors, resolutions) are never disclosed until authentication succeeds, and optional **Knock to Connect** requires an explicit Approve click on the Host Card before any session opens. |
| **Opt-In Physical Privacy Curtain** | Optionally blank the host's physical monitors (`WDA_EXCLUDEFROMCAPTURE`, verified fail-closed) and suppress local physical mouse/keyboard input during sensitive remote sessions while preserving `Ctrl+Alt+Del` and local `Ctrl+Alt+Esc` instant escape. |
| **Owner-Only Encrypted Local Storage** | All saved Access Tokens, RDP/VNC/SSH passwords, and AI provider keys are encrypted at rest using **Windows DPAPI** (plus optional **Windows Hello** or **Argon2id + XChaCha20-Poly1305 Master Passphrase** lock with fail-closed `423 Locked` API/MCP gating) inside owner-only NTFS-restricted directories in `%LOCALAPPDATA%` (or `SYSTEM + Administrators` in service mode). |
| **Multi-Token Scoped Access & SSH Bastions** | Share **View-Only**, **AI Agent**, or time-limited **Expiring Guest Links** managed from the Host Card **Access** tab without sharing your Owner token, and tunnel through corporate SSH jump hosts in-process with zero local listening ports and fail-closed SHA-256 host key pinning. |
| **Opt-In Owner-Only Remote Shell & File Browser** | Integrated ConPTY Remote Shell and Remote File Browser are **off by default**, strictly limited to the primary **Owner** token (never exposed to guests, AI agents, or MCP), run strictly under the active interactive Windows user token in `SYSTEM` service mode (never spawning `SYSTEM` shells), terminate cleanly via Job Objects on close/disconnect/revoke, and enforce strict NTFS symlink/junction guards. |
| **AI Guardrails & Local-Only API** | Dangerous shortcuts like `Win+L` are blocked for AI agents by default, you can define **Protected Zones** AI cannot click or drag across, and the local MCP/HTTP control server only accepts verified localhost requests (blocking DNS rebinding and cross-site browser attacks). |

---

## Quick Setup (Under 2 Minutes)

### Option 1: Versyx Native *(Recommended — works on Windows Home & Pro)*

No VNC server or Windows Pro license needed.

1. **On the PC you want to control (Host PC):**
   - Put **`VersyxDesk-Host.exe`** in a permanent folder (for example `%LOCALAPPDATA%\Programs\VersyxDesk\`) and double-click it.
   - When Windows Firewall prompts on first launch, check **Private networks** *(leave Public networks unchecked)* and click **Allow access**.
     > **Tip:** Make sure your home Wi-Fi/Ethernet is set to **Private** in Windows *Settings → Network & internet*.
   - Click **Copy pairing link** in the Host Card (or note the **IP address**, **Port (`4685`)**, and **Access Token (`VXD-…`)**).

2. **On the PC you're connecting from (Client PC):**
   - Put **`VersyxDesk.exe`** anywhere permanent and double-click it.
   - Click **Add Windows PC**, choose **Versyx Native**, click **Paste Link** (or pick your PC from **Nearby Hosts (LAN & Tailscale)** and paste the Access Token), then click **Save & Connect**.

> **Connecting from away from home?**
> Install [Tailscale](https://tailscale.com) on both PCs rather than port-forwarding port `4685` on your router. You can bind the host exclusively to your Tailscale IP once with:
> ```powershell
> VersyxDesk-Host.exe --bind <your-tailscale-ip>
> ```
> That setting is saved automatically in `%LOCALAPPDATA%\VersyxDesk-Host\host.json` for future launches.

### Option 2: Connect to Existing RDP or VNC

1. Launch **`VersyxDesk.exe`**.
2. Click **Add Windows PC**, pick **Direct RDP** (port `3389`) or **Direct VNC** (port `5900`), enter your PC's IP and credentials, and click **Connect**.

### Option 3: Try Offline in 1 Click

Launch **`VersyxDesk.exe`** and click **Launch Sandbox** on the home screen to explore the full interface, coordinate grid, key deck, clipboard, DVR replay, and AI sidebar with no remote PC required.

---

## Using AI Agents & MCP

- **Built-in AI Sidebar:** Open the **Providers** tab to connect **Anthropic Claude**, **OpenAI / ChatGPT**, **Google Gemini**, **OpenAI-Compatible** endpoints (**OpenRouter**, **LM Studio**, **vLLM**, **Azure OpenAI**, **LiteLLM**), **Local Ollama**, or any installed local CLI agent (**Claude Code**, **Codex**, **Antigravity CLI (`agy`)**, **OpenCode**, etc.).
- **Co-Pilot Safety:** Use the **MCP Gate** switch (`Auto` / `Submits` / `All`) in the Agent tab to review and approve clicks, commands, or form submissions before they execute.
- **External MCP Clients:** While `VersyxDesk.exe` is running, external MCP-compatible tools on the same PC can connect to the built-in Streamable HTTP MCP endpoint at `http://127.0.0.1:4680/mcp`.

---

## Good to Know

- **Where files are stored:**
  - Client config & staged transfers live in `%LOCALAPPDATA%\VersyxDesk\`.
  - Host config, TLS certificate/key, rolling log, and recent session audit history (`audit-history.json`) live in `%LOCALAPPDATA%\VersyxDesk-Host\` (or `C:\ProgramData\VersyxDesk-Host\` when installed as a Windows Service, locked to `SYSTEM` and Administrators).
  - Incoming files dragged onto a Versyx Native session are saved to `Desktop\VersyxDesk Transfers` on the host PC; files pulled back via **Remote Transfers** are verified with SHA-256 and saved collision-safely to `%USERPROFILE%\Downloads\VersyxDesk\`.
- **UAC Admin Prompts & Lock Screen (Optional Windows Service Mode):** By default, double-clicking `VersyxDesk-Host.exe` runs in standard portable user mode (no admin rights required, so UAC prompts and the Windows Lock Screen appear paused). To view and control UAC admin dialogs, elevated Administrator apps, `Ctrl+Alt+Del`, and the Windows Lock/Login screen, click **Install service →** next to **Privilege** (or open the **Settings (`⚙`)** menu → **Install SYSTEM service…**) inside the VersyxDesk Host card—or run `VersyxDesk-Host.exe --install-service` in an Administrator PowerShell. Your existing Access Token and TLS certificate migrate automatically so connected clients keep working with zero changes.
- **Built-In Self-Updates (Client, Host & Opt-In 1-Click Remote):** Both `VersyxDesk.exe` and `VersyxDesk-Host.exe` check GitHub Releases and verify `SHA256SUMS.txt` before applying in-place updates. In Windows Service mode, the Host Card updates the `SYSTEM` service via UAC with automatic rollback if startup fails—or you can update headlessly with `VersyxDesk-Host.exe --update-service` in an Administrator PowerShell. When **Allow remote updates** is enabled in the Host Card **Settings (`⚙`)** menu (opt-in, off by default), the desktop app's **Controls** sidebar also offers a 1-click **Update Host** button with live progress and automatic reconnection after restart.

---

<details>
<summary><strong>Building from Source (Developers)</strong></summary>

Requires [Rust](https://rustup.rs) (MSVC toolchain on Windows 10/11).

```powershell
# Run full test suite
cargo test --workspace

# Run strict linter across all targets
cargo clippy --workspace --all-targets -- -D warnings

# Build optimized release binaries
cargo build --release --workspace
```

Release executables are written to `target\release\`:
- `versyxdesk.exe` — Native Windows desktop client (GPUI) with embedded local HTTP/MCP server (`127.0.0.1:4680`)
- `versyxdesk-host.exe` — Lightweight Windows DXGI streaming host (`0.0.0.0:4685`)
- `versyxdesk-server.exe` — Optional headless REST/MCP server binary

#### Developer & AI Agent Documentation

- [CONTRIBUTING.md](CONTRIBUTING.md) — Contributor setup, isolated local testing, and CI/release workflow
- [AGENTS.md](AGENTS.md) & [CLAUDE.md](CLAUDE.md) — Canonical engineering invariants and instructions for AI coding agents
- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) — 3-crate workspace architecture, threading, storage, and environment variables
- [docs/AGENT-API.md](docs/AGENT-API.md) — Streamable HTTP MCP server (25 tools, Prompts & Resources/SSE), REST API, WebSockets, and AI providers
- [docs/NATIVE-PROTOCOL.md](docs/NATIVE-PROTOCOL.md) — Versyx Native v2 TLS 1.3 + HMAC protocol, hybrid tile codec, and host agent
- [docs/UI-GUIDE.md](docs/UI-GUIDE.md) — Versyx Digital monochrome design system and GPUI/Taffy layout cookbook

</details>

---

<p align="center">
  Built by <strong>Versyx Digital</strong> · Licensed under the Apache-2.0 License
</p>
