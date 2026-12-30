# VersyxDesk Implementation Plans Archive

This directory preserves the **finalized (accepted)** implementation plans followed across VersyxDesk roadmap milestones and standalone engineering features.

## Standing Rule & Naming Convention

Whenever an implementation plan is finalized and accepted by the user:

1. **Copy it here immediately** (before or alongside starting Phase 1 implementation), and update the archived copy if the accepted plan is amended during execution.
2. **Filename format:**
   - Roadmap milestones (`docs/ROADMAP.md`): `milestone-<NN>-<short-slug>.md` (two-digit zero-padded milestone number, e.g. `milestone-19-agent-chat-and-file-transfer-fixes.md`).
   - Standalone features or fixes: `feature-<short-slug>.md`.
3. **Register it** in the table below.
4. **Sanitize before committing:** Convert `file:///` or workspace-absolute paths into repo-relative Markdown links (`../../../...`), and ensure zero machine-local paths, real private IPs/hostnames, or secrets appear in the archived plan.

---

## Roadmap Milestone Plans

| Milestone | Release | Plan |
| :--- | :--- | :--- |
| **1** | `v0.1.7` | [milestone-01-remote-audio-streaming.md](milestone-01-remote-audio-streaming.md) — Remote System Audio Streaming (WASAPI Loopback + Opus) |
| **2** | `v0.1.8` | [milestone-02-rich-clipboard-telemetry-auto-reconnect.md](milestone-02-rich-clipboard-telemetry-auto-reconnect.md) — Rich Clipboard, Live Telemetry & Auto-Reconnect |
| **3** | `v0.1.9` | [milestone-03-windows-ui-automation-and-ocr.md](milestone-03-windows-ui-automation-and-ocr.md) — Windows UI Automation & Local OCR (`desktop_inspect_ui`) |
| **4** | `v0.1.10` | [milestone-04-remote-host-self-update-and-discovery.md](milestone-04-remote-host-self-update-and-discovery.md) — 1-Click Remote Host Self-Update & Zero-Typing Discovery |
| **5** | `v0.1.11` | [milestone-05-viewport-drawing-and-dvr-replays.md](milestone-05-viewport-drawing-and-dvr-replays.md) — Interactive Viewport Drawing & Exportable Session DVR Replays |
| **6** | `v0.1.14` | [milestone-06-feels-local-daily-remote-ux.md](milestone-06-feels-local-daily-remote-ux.md) — "Feels Local" Daily Remote UX |
| **7** | `v0.1.15` | [milestone-07-ai-copilot-visual-trust-playbooks-mcp.md](milestone-07-ai-copilot-visual-trust-playbooks-mcp.md) — AI Co-Pilot Visual Trust, Workflows & Multi-Host MCP |
| **8** | `v0.1.16` | [milestone-08-chunked-transfers-wol-power-audit.md](milestone-08-chunked-transfers-wol-power-audit.md) — Power-User Transfers, Power Control & Polish |
| **9** | `v0.1.17` | [milestone-09-display-privacy-curtain-media-codec.md](milestone-09-display-privacy-curtain-media-codec.md) — Advanced Display, Privacy & Media Codec |
| **10** | `v0.1.22` | [milestone-10-security-vault-scoped-access.md](milestone-10-security-vault-scoped-access.md) — Security Vault & Scoped Access |
| **11** | `v0.1.23` | [milestone-11-semantic-ai-record-to-playbook-orchestration.md](milestone-11-semantic-ai-record-to-playbook-orchestration.md) — Semantic AI, Record-to-Playbook & Multi-Host Orchestration |
| **12** | `v0.1.24–v0.1.25` | [milestone-12-multi-agent-cooperative-collaboration.md](milestone-12-multi-agent-cooperative-collaboration.md) — Multi-Agent Cooperative Desktop Collaboration |
| **13** | `v0.1.26` | [milestone-13-hdr-zero-copy-gpu-video-precision-input.md](milestone-13-hdr-zero-copy-gpu-video-precision-input.md) — HDR Capture, Zero-Copy GPU Video & Precision Input |
| **14** | `v0.1.27` | [milestone-14-mission-control-command-palette-recording.md](milestone-14-mission-control-command-palette-recording.md) — Mission Control Scale, Command Palette & Live Recording |
| **15** | `v0.1.28` | [milestone-15-integrated-remote-shell-file-management.md](milestone-15-integrated-remote-shell-file-management.md) — Integrated Remote Shell & Advanced File Management |
| **16** | `v0.1.29` | [milestone-16-quic-transport-direct-rdp-parity.md](milestone-16-quic-transport-direct-rdp-parity.md) — Low-Latency QUIC Transport & Direct RDP Parity |
| **17** | `v0.1.31` | [milestone-17-conversational-agent-threads-workbench.md](milestone-17-conversational-agent-threads-workbench.md) — Conversational Agent Threads & 4-View Agent Workbench |
| **18** | `v0.1.34` | [milestone-18-title-bar-session-tabs-redesign.md](milestone-18-title-bar-session-tabs-redesign.md) — Two-Row Responsive Title Bar & Session Tabs Redesign |
| **19** | `v0.1.35` | [milestone-19-agent-chat-and-file-transfer-fixes.md](milestone-19-agent-chat-and-file-transfer-fixes.md) — Agent Chat & File Transfer Bug Fixes |
| **20** | `v0.1.36` | [milestone-20-titlebar-help-guides-link.md](milestone-20-titlebar-help-guides-link.md) — Title Bar Help Guides Link |
| **21** | `v0.2.0` | [milestone-21-localization-foundation-and-language-picker.md](milestone-21-localization-foundation-and-language-picker.md) — Localization Foundation, Language Picker & Multi-Script Typography |
| **22** | `v0.2.0` | [milestone-22-full-ui-string-externalization.md](milestone-22-full-ui-string-externalization.md) — Full UI String Externalization (Client Workbench, Host Card & Core) |
| **23** | `v0.2.0` | [milestone-23-european-locales.md](milestone-23-european-locales.md) — European Locales: Western, Central & Slavic (`fr`, `it`, `de`, `pl`, `es`, `pt-BR`, `ru`, `uk`) |
| **24** | `v0.2.0` | [milestone-24-east-asian-cjk-and-12-language-polish.md](milestone-24-east-asian-cjk-and-12-language-polish.md) — East Asian (CJK) Locales & Complete 12-Language Polish (`ja`, `zh-CN`, `ko`) |
| **25** | `v0.2.1` | [milestone-25-mobile-core-uniffi-qr-companion.md](milestone-25-mobile-core-uniffi-qr-companion.md) — Mobile Core Engine, Cross-Platform Rust FFI, Host QR Pairing & Companion Bridge |
| **26** | `v0.2.2` | [milestone-26-native-ios-android-foundation.md](milestone-26-native-ios-android-foundation.md) — Native iOS & Android Client Foundation, Hardware Media & Ergonomic Input |
| **27** | `v0.2.3` | [milestone-27-mobile-gaming-peripherals-parity-copilot.md](milestone-27-mobile-gaming-peripherals-parity-copilot.md) — Gaming Keymap Editor, Physical Peripherals, Power-User Parity & Mobile AI Co-Pilot |
| **28** | `In Progress` | [milestone-28-mobile-ci-signing-distribution.md](milestone-28-mobile-ci-signing-distribution.md) — Mobile Store Packaging, Signing, CI Pipelines & Distribution |

---

## Standalone Feature & Fix Plans

| Plan | Description |
| :--- | :--- |
| [feature-client-update-system-and-help-menu.md](feature-client-update-system-and-help-menu.md) | VersyxDesk Client Update System & Titlebar Help Menu |
| [feature-host-self-update-and-system-service.md](feature-host-self-update-and-system-service.md) | VersyxDesk-Host Self-Update & SYSTEM Service Update Plan |
| [feature-fix-agy-cli-local-harness.md](feature-fix-agy-cli-local-harness.md) | Fix Antigravity CLI (`agy`) Local Harness Integration |
