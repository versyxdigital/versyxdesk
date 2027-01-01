<p align="center">
  <img src="docs/assets/logo.png" alt="VersyxDesk Logo" width="96" height="96" />
</p>

<h1 align="center">VersyxDesk</h1>

<p align="center">
  <strong>Fast, private Windows remote desktop — with an optional AI co-pilot built right in.</strong>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/Platform-Windows%2010%20%2F%2011-111111?style=flat-square&logo=windows" alt="Windows 10/11" />
  <img src="https://img.shields.io/badge/Mobile-iOS%2017%2B%20%7C%20Android%208%2B-111111?style=flat-square" alt="iOS 17+ and Android 8+" />
  <img src="https://img.shields.io/badge/Encryption-TLS%201.3%20Direct-16a34a?style=flat-square" alt="TLS 1.3 Direct" />
  <img src="https://img.shields.io/badge/Setup-Zero%20Dependencies-111111?style=flat-square" alt="Zero Dependencies" />
  <img src="https://img.shields.io/badge/By-Versyx%20Digital-111111?style=flat-square" alt="Versyx Digital" />
  <br />
  <a href="https://github.com/versyxdigital/versyxdesk/actions/workflows/ci.yml"><img src="https://github.com/versyxdigital/versyxdesk/actions/workflows/ci.yml/badge.svg" alt="CI" /></a>
  <a href="https://github.com/versyxdigital/versyxdesk/actions/workflows/mobile-ci.yml"><img src="https://github.com/versyxdigital/versyxdesk/actions/workflows/mobile-ci.yml/badge.svg" alt="Mobile CI" /></a>
  <a href="https://github.com/versyxdigital/versyxdesk/actions/workflows/github-code-scanning/codeql"><img src="https://github.com/versyxdigital/versyxdesk/actions/workflows/github-code-scanning/codeql/badge.svg" alt="CodeQL" /></a>
</p>

<br />

<p align="center">
  <img src="docs/assets/workbench-live.png" alt="VersyxDesk live remote desktop workbench with the threaded AI co-pilot sidebar" width="100%" />
</p>

> [!IMPORTANT]
> **VersyxDesk speaks 12 languages out of the box.** Switch live across the Windows desktop app, Host Card, system tray, Privacy Curtain, and native iOS and Android apps — or follow your device display language automatically with no restart.
>
> 🇬🇧 English · 🇫🇷 Français · 🇮🇹 Italiano · 🇩🇪 Deutsch · 🇵🇱 Polski · 🇪🇸 Español · 🇧🇷 Português (Brasil) · 🇷🇺 Русский · 🇺🇦 Українська · 🇯🇵 日本語 · 🇨🇳 简体中文 · 🇰🇷 한국어

---

## What is VersyxDesk?

**VersyxDesk** lets you view and control your Windows PCs over your local network or Tailscale with **two lightweight `.exe` files**. You do not need a VNC server, a Windows Pro license, a browser tab, or a cloud relay sitting between your machines.

When you want help with a task, open the optional **Agent sidebar** to work alongside your preferred AI model or local coding CLI. Approval gates, protected screen zones, and one-key `Esc` takeover keep you in complete control.

---

## What You Can Do

### Fast, Direct Remote Desktop
- **Connect in seconds:** Drop `VersyxDesk-Host.exe` onto any Windows 10 or 11 Home or Pro PC and pair with a `versyxdesk://` link, automatic LAN discovery, or Tailscale.
- **Smooth 60 FPS streaming:** Your graphics card handles video encoding for low CPU load, with natural HDR-to-SDR color, crisp text, synced cursors, and stereo system audio.
- **Stay connected on weak networks:** Sessions stream over fast QUIC (with automatic TCP fallback) and reconnect cleanly after Wi-Fi blips or remote reboots.
- **Work across every monitor:** Switch displays, view screens side by side, pop any monitor into its own window, or match the remote PC's resolution to your window.
- **Use existing RDP and VNC PCs too:** Connect directly to Windows Remote Desktop (including audio, image clipboard, shared folders, and multi-monitor) or VNC from the same launcher.

### Built for Daily Remote Work
- **Find any PC fast:** Search and group saved machines by `#tag` on Mission Control, check online status, wake sleeping PCs over the network, or jump anywhere with `Ctrl+K`.
- **Input that feels local:** Grab system shortcuts (`Alt+Tab`, `Win` keys) in full screen, lock the mouse for 3D and CAD viewports, and forward Windows Ink pens or smooth trackpad gestures.
- **Share files, folders, and shells:** Drag and drop files or folders up to 2 GB with automatic resume, browse remote folders when enabled, or open an optional PowerShell drawer with `Ctrl+\``.
- **Record and replay:** Save live video directly to MP4 or MKV, scrub recent activity in the DVR tab, and export animated WebP, GIF, or Markdown logs.
- **Help someone live or test offline:** Guide a remote user with an optional laser pointer, screen drawing, and support chat — or launch the built-in Windows 11 Sandbox to test every feature offline.
- **Switch languages on the fly:** Pick any of 12 languages from the top bar, Mission Control, Host Card, or `Ctrl+K` — with bilingual search and full Windows IME support.

### Mobile Clients (iOS, iPadOS & Android)
- **Pair by scanning a QR code:** Point your phone or tablet at the Host Card QR code to connect directly over TLS 1.3 (QUIC or TCP), with optional Tailscale and SSH jump-host support.
- **Smooth mobile streaming:** Hardware video decoding, low-latency Opus audio, and cellular-friendly bitrate adaptation keep sessions responsive on phones and tablets.
- **Touch, mouse, keyboard, and gaming controls:** Switch between a precision trackpad, direct 10-finger Windows touch, a floating mouse pod, a 3-mode keyboard bar, or a customizable on-screen gaming keymap. Plug in Bluetooth or USB keyboards, mice (with pointer lock), game controllers with rumble, or Apple Pencil / S-Pen.
- **Full desktop admin tools on the go:** Switch monitors, match display resolution with a 15-second keep/revert guard, sync clipboard text and screenshots, transfer files up to 2 GB (including OS Share Sheet uploads), browse remote folders, open a remote PowerShell drawer, toggle Privacy Curtain, or run confirmed remote power actions.
- **AI Co-Pilot Companion & Biometric Vault:** Pair your phone from the desktop Security Vault modal to watch live agent runs, inspect visual action previews, and tap **Approve**, **Deny**, or **Stop All** remotely. Saved credentials stay locked behind Face ID, Touch ID, or Android Biometrics with zero Google Play Services or cloud relays.

See [mobile/ios/README.md](mobile/ios/README.md), [mobile/android/README.md](mobile/android/README.md), and [docs/MOBILE-RELEASE.md](docs/MOBILE-RELEASE.md) for mobile build and distribution details.

### Optional AI Co-Pilot & Conversation Threads
- **One thread per task, per PC:** Keep each task in its own thread with automatic titles, message replies, branching, and saved scroll positions.
- **Four focused views:** Switch between **Chat**, **Activity** (live tool calls and timings), **Board** (co-agent coordination), and **Playbooks** without moving your place in the conversation.
- **Clear human control:** Switch between **Human**, **Co-Pilot**, **Auto**, and **Watch** modes at any time. Preview clicks and typing on screen before approving, draw Protected Zones AI cannot click, and press `Esc` to stop right away.
- **Record and automate:** Turn manual clicks and typing into reusable Playbooks, run workflows across several PCs at once, or add screen watchers that alert you when a build or installer finishes.
- **Bring your own AI:** Connect Anthropic Claude, OpenAI / ChatGPT, Google Gemini, OpenAI-compatible services, offline Ollama models, local coding CLIs (Claude Code, Codex, Antigravity, OpenCode), or any external MCP client.

---

## Screenshots

### Mission Control
Manage your saved Windows PCs across Versyx Native, RDP, and VNC — or open the built-in Windows 11 Sandbox in one click.

<p align="center">
  <img src="docs/assets/mission-control.png" alt="VersyxDesk Mission Control launcher" width="100%" />
</p>

### Live Coordinate Grid & Color Picker
Toggle the native-resolution coordinate grid and pick a color that stays readable over light or dark apps.

<p align="center">
  <img src="docs/assets/grid-color-picker.png" alt="VersyxDesk coordinate grid and color picker" width="100%" />
</p>

### Controls, Key Deck & Guardrails
Send Windows shortcuts in one click, paste multi-line text, drop files straight onto the remote PC, and adjust AI guardrails.

<p align="center">
  <img src="docs/assets/controls-guardrails.png" alt="VersyxDesk Controls sidebar with Windows Key Deck and file transfer" width="100%" />
</p>

---

## Security & Privacy

VersyxDesk connects directly between your machines. Your screen, audio, keystrokes, clipboard, and files never pass through a cloud relay.

| Layer | How VersyxDesk Protects You |
| :--- | :--- |
| **Direct TLS 1.3 Encryption** | Every Versyx Native session uses strict TLS 1.3 over QUIC or TCP. Older TLS versions and unencrypted connections are rejected. |
| **Verified Pairing & Lockout** | Both sides prove they share the Access Token (`VXD-…`) against the live session certificate, so nobody on the network can spoof your PC. Repeated bad guesses lock out the caller's IP automatically. |
| **Knock to Connect & Privacy Curtain** | Optionally require an **Approve** click on the Host Card before anyone connects, or blank the host's physical screens during sensitive work (`Ctrl+Alt+Esc` or `Ctrl+Alt+Del` always exits locally). |
| **Encrypted Local Vault** | Saved passwords, access tokens, and AI keys stay encrypted on your PC using built-in Windows encryption, with optional Windows Hello or Master Passphrase unlock at startup and encrypted `.vxdbackup` migration files. |
| **Scoped Guest Links & SSH Jump Hosts** | Create named View-Only, AI, or expiring guest links from the Host Card without sharing your owner token. You can also reach firewalled PCs through an SSH jump host with pinned host keys and no open local ports. |
| **Opt-In Sensitive Tools** | Remote Shell, Remote File Browser, remote updates, and remote power controls stay off by default. They work only for the primary owner and are never exposed to guests or AI agents. |
| **AI Guardrails & Local-Only API** | Shortcuts like `Win+L` are blocked for AI by default, Protected Zones stop clicks over sensitive areas, and the local MCP server accepts requests only from your own PC. |

---

## Quick Setup (Under 2 Minutes)

### Option 1: Versyx Native *(Recommended — works on Windows Home & Pro)*

1. **On the PC that you want to control (Host PC):**
   - Place **`VersyxDesk-Host.exe`** in a permanent folder (such as `%LOCALAPPDATA%\Programs\VersyxDesk\`) and double-click it.
   - When Windows Firewall prompts on first launch, check **Private networks**, leave Public networks unchecked, and click **Allow access**.
     > **Tip:** Make sure your home Wi-Fi or Ethernet is set to **Private** in Windows *Settings → Network & internet*.
   - Click **Copy pairing link** in the Host Card (or copy the **IP address**, **Port `4685`**, and **Access Token**).

2. **On the PC that you are connecting from (Client PC):**
   - Place **`VersyxDesk.exe`** in a permanent folder and double-click it.
   - Click **Add Windows PC**, choose **Versyx Native**, click **Paste Link** (or pick the PC from **Nearby Hosts**), and click **Save & Connect**.

> **Connecting away from home?**
> Install [Tailscale](https://tailscale.com) on both PCs instead of opening port `4685` on your router. You can limit the host to your Tailscale IP once with:
> ```powershell
> VersyxDesk-Host.exe --bind <your-tailscale-ip>
> ```
> VersyxDesk saves that address automatically in `%LOCALAPPDATA%\VersyxDesk-Host\host.json`.

### Option 2: Connect to Existing RDP or VNC

1. Launch **`VersyxDesk.exe`** and click **Add Windows PC**.
2. Choose **Direct RDP** (port `3389`) or **Direct VNC** (port `5900`), enter the PC's address and sign-in details, and click **Connect**.

### Option 3: Try Offline in One Click

Launch **`VersyxDesk.exe`** and click **Launch Sandbox** on Mission Control. You can test the workbench, coordinate grid, Key Deck, DVR replay, and AI threads with no remote PC needed.

### Option 4: Connect from iPhone, iPad, or Android

1. Install VersyxDesk for **iOS 17+ / iPadOS** (via TestFlight / App Store) or **Android 8.0+** (via Google Play or the signed `VersyxDesk-Android-arm64-v8a.apk` / `VersyxDesk-Android-universal.apk` on GitHub Releases).
2. On your Windows PC, open the Host Card and click **Show QR Code**, then scan it from the mobile app to connect directly over TLS 1.3.
3. *(Optional)* To monitor and approve desktop AI Co-Pilot runs from mobile, enable **Mobile Companion** inside the desktop **Security Vault** modal and scan the Companion QR code.

---

## Using AI Agents & MCP

- **Connect a provider:** Open the **Providers** tab to sign in or add a key for Anthropic Claude, OpenAI / ChatGPT, Google Gemini, an OpenAI-compatible server, local Ollama, or an installed coding CLI.
- **Navigate threads from the keyboard:** Press `Ctrl+Enter` to send (`Enter` adds a new line), `Ctrl+Shift+N` to start a new thread, `/` to search Playbooks, `@` to address a co-agent, and `Esc` to stop an active run.
- **Control approvals:** Use the **MCP Gate** menu (`Auto`, `Submits`, or `All`) in the Agent header to decide which actions pause for your approval. Approvals and stop buttons stay visible in every Agent view.
- **Connect external MCP tools:** While `VersyxDesk.exe` is running, external MCP clients on the same PC can connect to `http://127.0.0.1:4680/mcp`.

---

## Good to Know

- **Where files live:**
  - Client settings, conversation threads, and staged files live in `%LOCALAPPDATA%\VersyxDesk\`.
  - Host settings, logs, and recent session history live in `%LOCALAPPDATA%\VersyxDesk-Host\` (or `C:\ProgramData\VersyxDesk-Host\` in Windows Service mode).
  - Files dropped onto a remote PC go to `Desktop\VersyxDesk Transfers`. Files that you pull back are saved to `%USERPROFILE%\Downloads\VersyxDesk\`.
- **UAC prompts and the Lock Screen (optional Windows Service):** By default, `VersyxDesk-Host.exe` runs in portable user mode with no admin rights required, so UAC prompts and the Lock Screen appear paused. To control admin dialogs, elevated apps, `Ctrl+Alt+Del`, and the Lock Screen, click **Install service →** in the Host Card (or run `VersyxDesk-Host.exe --install-service` in an Administrator PowerShell). Your Access Token and pairing links keep working with no changes.
- **Built-in self-updates:** Both `VersyxDesk.exe` and `VersyxDesk-Host.exe` check GitHub Releases and verify `SHA256SUMS.txt` before updating in place. If you turn on **Allow remote updates** in the Host Card settings, you can also update a remote host in one click from the Controls tab.

---

<details>
<summary><strong>Building from Source (Developers)</strong></summary>

Requires [Rust](https://rustup.rs) with the Windows MSVC toolchain on Windows 10 or 11.

```powershell
# Run the full test suite
cargo test --locked --workspace

# Run the strict linter across all targets
cargo clippy --locked --workspace --all-targets -- -D warnings

# Build optimized release binaries
cargo build --locked --release --workspace
```

Release executables are written to `target\release\`:
- `versyxdesk.exe` — Native Windows desktop client with embedded local HTTP and MCP server (`127.0.0.1:4680`)
- `versyxdesk-host.exe` — Lightweight Windows streaming host (`0.0.0.0:4685`)
- `versyxdesk-server.exe` — Optional headless REST and MCP server binary

#### Developer & AI Agent Documentation

- [CONTRIBUTING.md](CONTRIBUTING.md) — Contributor setup, isolated local testing, and release workflow
- [AGENTS.md](AGENTS.md) & [CLAUDE.md](CLAUDE.md) — Engineering invariants and AI coding agent guide
- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) — Workspace architecture, threading, storage, and environment variables
- [docs/AGENT-API.md](docs/AGENT-API.md) — Local MCP server (25 tools, Prompts, Resources/SSE), REST API, WebSockets, and providers
- [docs/NATIVE-PROTOCOL.md](docs/NATIVE-PROTOCOL.md) — Versyx Native v2 TLS 1.3 protocol, video streaming, and host agent
- [docs/UI-GUIDE.md](docs/UI-GUIDE.md) — Versyx Digital monochrome design system, GPUI cookbook, and mobile UX guide
- [docs/MOBILE-RELEASE.md](docs/MOBILE-RELEASE.md) — iOS TestFlight/App Store, Google Play `.aab`, signed GitHub APKs, and mobile CI guide
- [mobile/ios/README.md](mobile/ios/README.md) & [mobile/android/README.md](mobile/android/README.md) — Native iOS and Android developer build guides

</details>

---

<p align="center">
  Built by <strong>Versyx Digital</strong> · Licensed under the <a href="LICENSE">Apache-2.0 License</a> · <a href="NOTICE">Notice</a> · <a href="THIRD_PARTY_LICENSES.txt">Third-Party Licenses</a>
</p>
