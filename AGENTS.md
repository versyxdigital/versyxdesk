# AGENTS.md — VersyxDesk Engineering & AI Agent Guide

This document is the primary engineering contract for AI coding agents (Claude Code, Codex, Antigravity, OpenCode, Cursor, etc.) and human contributors working on **VersyxDesk** — the native Rust Windows remote desktop & AI co-pilot workbench by **Versyx Digital**.

> **Using an AI agent to *operate* a remote Windows PC through a running VersyxDesk instance?** Read [docs/AGENT-API.md](docs/AGENT-API.md).
> **Deep dives:** [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) · [docs/NATIVE-PROTOCOL.md](docs/NATIVE-PROTOCOL.md) · [docs/UI-GUIDE.md](docs/UI-GUIDE.md) · [docs/ROADMAP.md](docs/ROADMAP.md) · [CONTRIBUTING.md](CONTRIBUTING.md)

---

## 1. Repository & Workspace Map

VersyxDesk is a 4-crate Cargo workspace (Rust 2024 edition; Windows 10/11 MSVC desktop binaries plus cross-platform mobile core & UniFFI SDK):

```text
.
├── Cargo.toml                         # Workspace manifest (version, shared deps)
├── AGENTS.md                          # This guide (canonical agent engineering spec)
├── CLAUDE.md                          # Claude Code entrypoint importing AGENTS.md
├── CONTRIBUTING.md                    # Human + agent-assisted contributor guide
├── README.md                          # End-user overview & quick setup
├── .agents/
│   ├── plugins/project-skills/        # Shared workflow skills plugin (Git submodule on dist)
│   ├── project-skills/                # Repo-specific overlays (config, review, plan, release)
│   └── skills/                        # Companion & standalone skills (QA smoke, host debug, security, screenshots)
├── .github/workflows/
│   ├── ci.yml                         # PR & develop checks: cross-platform core + workspace Clippy (-D warnings), license audit, workspace tests
│   ├── mobile-ci.yml                  # Mobile CI matrix: Rust loopback soak (Windows), SwiftPM/XCFramework/Simulator XCTest (macOS), cargo-ndk/Gradle/16 KB/API 34 Emulator (Linux)
│   ├── release.yml                    # Main push: Windows x64 EXEs + optional signed Android APKs, unified SHA256SUMS.txt, atomic GitHub Release
│   ├── mobile-release.yml             # Store distribution: signed iOS IPA -> TestFlight (macOS) & signed Android Play .aab -> Play Console (Linux)
│   └── ios-screenshots.yml            # Zero-Mac 12-locale iOS Simulator screenshot capture, Versyx monochrome framing & optional App Store Connect API upload
├── scripts/
│   ├── audit-licenses.ps1             # Cross-platform Rust (Windows/iOS/Android), Swift & Gradle SPDX license audit + THIRD_PARTY_LICENSES{_MOBILE}.txt sync
│   ├── generate-mobile-bindings.{ps1,sh} # Deterministic UniFFI Swift & Kotlin bindings generator (--swift-only / --kotlin-only; outputs gitignored)
│   ├── build-ios-xcframework.sh       # Deterministic static-lib-only VersyxDeskMobileCore.xcframework builder (aarch64-apple-ios + sim; --device-only / --sim-only)
│   ├── capture-ios-screenshots.py     # Captures sanitized 24-bit RGB iOS Simulator PNGs across all 12 locales via #if DEBUG showcase mode
│   ├── frame-appstore-screenshots.py  # Composites Versyx monochrome App Store marketing cards (12 locales) & preview.html gallery
│   ├── upload-appstore-screenshots.py # Direct App Store Connect REST API v1 screenshot uploader (ES256 JWT, pre-flight PNG validation, ordering)
│   ├── verify-android-16kb-alignment.sh # Verifies Android 16 KB ELF PT_LOAD alignment, required .so libs, and APK ZIP_STORED offset alignment
│   └── run-android-instrumented.sh    # Single-command Android API 34 Emulator instrumentation runner for android-emulator-runner@v2
├── mobile/
│   ├── ios/                           # Native iOS 17+ client (SwiftPM `VersyxDeskLogic` + XcodeGen SwiftUI/Metal/VideoToolbox/AVAudioEngine, Keymap/Peripherals, Power-User Parity, `VersyxShareExtension`, AI Companion, ExportOptions, PrivacyInfo, 12 locales)
│   └── android/                       # Native Android client (Gradle 8.11.1/NDK 27/Jetpack Compose/MediaCodec SurfaceView/Oboe C++ JNI, Keymap/Peripherals, Power-User Parity, `ACTION_SEND`, AI Companion, Play Data Safety CSV, 12 locales)
├── docs/
│   ├── ARCHITECTURE.md                # 4-crate architecture, feature split, threading, storage, testing
│   ├── AGENT-API.md                   # MCP server (25 tools, Prompts & Resources/SSE), REST API, Companion Bridge, AI providers
│   ├── NATIVE-PROTOCOL.md             # Versyx Native v2 TLS 1.3 + DXGI protocol, QR pairing & host agent
│   ├── UI-GUIDE.md                    # Versyx monochrome design system, GPUI/Taffy cookbook & mobile UX
│   ├── MOBILE-RELEASE.md              # iOS TestFlight/App Store, Google Play .aab, signed GitHub APKs, secrets & CI guide
│   ├── ROADMAP.md                     # Tracked feature & release roadmap (keep updated)
│   ├── history/plans/                 # Archived finalized (accepted) implementation plans & README index
│   └── assets/                        # Sanitized documentation screenshots & app logo
├── THIRD_PARTY_LICENSES.txt           # Desktop Windows EXEs third-party licenses & crate inventory (verified by audit-licenses.ps1)
├── THIRD_PARTY_LICENSES_MOBILE.txt    # Standalone iOS/Android + versyxdesk-mobile-core third-party licenses (verified by audit-licenses.ps1)
└── crates/
    ├── versyxdesk-core/               # Pure-Rust engine (zero GUI deps; default `desktop-engine` + cross-platform `--no-default-features`) + headless server
    │   ├── src/
    │   │   ├── bin/versyxdesk-server.rs # Headless REST/WS/MCP + opt-in Companion Bridge binary
    │   │   ├── companion/             # Cross-platform Mobile AI Co-Pilot Companion client & wire DTOs (mod, proto, client; VXDC-AUTH-V1/VXDC-SERVER-V1)
    │   │   ├── desktop/               # audio (Opus/PCM), clipboard_image (PNG/DIB/DIBv5/SHA-256), coop (FIFO lease,
    │   │   │  # freshness barrier & Shared Board), discovery (mDNS/Tailscale/versyxdesk://pair & companion URIs), hdr (scRGB FP16/PQ10 ACES & Reinhard),
    │   │   │  # native_proto (incl. 0x3E/0x3F/0x4C & cellular ABR), power (WoL), qr (pure-Rust qrcodegen matrix & spans), quic_transport (quinn/ring UDP + TLS 1.3),
    │   │   │  # rdp_drive (RDPDR \\tsclient\VersyxDesk), reachability, reconnect (backoff & error classifier), ssh_tunnel (russh/ring + in-memory PEM),
    │   │   │  # terminal_emu (VT100/ANSI/UTF-8 ConPTY), ui_tree (UIA/redaction), ocr (WinRT), video_codec (Win MF H.264/HEVC + BT.709 NV12),
    │   │   │  # direct_native, direct_rdp (ironrdp + RDPSND/CLIPRDR/RDPDR/multi-monitor), direct_vnc, sandbox, framebuffer, canvas,
    │   │   │  # dvr_cache (two-tier 1920px), dvr_export (WebP/GIF/MP4/MD), session_recorder (MP4/MKV muxer), keysyms, protocol, visual_diff, watchers, guardrails, session_manager
    │   │   ├── agent/                 # runner, threads (per-host threads, replies & branching), tools, providers/{anthropic,openai_sub,gemini,openai_compat,ollama,harness}
    │   │   ├── diagnostics.rs         # Zero-secret Markdown diagnostics builder, MCP setup snippets, local probe
    │   │   ├── i18n/                  # Pure-Rust 12-locale engine (mod.rs, keys.rs [3,181 keys, incl. 425 mobile.*], names.rs, catalog.rs) + 12 embedded locales/*.json (EN + 8 European + 3 CJK)
    │   │   ├── fleet.rs               # Multi-host Fleet Playbook dispatcher (Prompt & ActionSequence fan-out, human-only)
    │   │   ├── playbooks.rs           # Reusable Prompt & ActionSequence workflows (up to 24 steps), {{param}} interpolation, built-ins
    │   │   ├── recorder.rs            # Pure-Rust Record-to-Playbook workflow recorder, UIA snap & password masking compiler
    │   │   ├── semver.rs              # Pure-Rust SemVer 2.0.0 comparator & release binary size bound (shared across desktop & mobile)
    │   │   ├── mcp/                   # mod.rs (25 MCP tools, Prompts, Resources) + sse.rs (Streamable HTTP SSE registry)
    │   │   ├── server/                # Axum HTTP/WS/SSE router (/api/*, /api/threads/*, /api/backup/*, /api/vault/*, /mcp) + security_guard_middleware + companion/ (opt-in TLS 1.3 Mobile Bridge)
    │   │   ├── store/                 # config.rs (atomic JSON, masking, ACLs), vault.rs (DPAPI, Hello, Argon2id+XChaCha20), backup.rs (.vxdbackup)
    │   │   ├── types.rs               # Shared domain types
    │   │   └── updater.rs             # GitHub Releases updater, SHA-256 verification, scriptless swap
    │   └── tests/engine_tests.rs      # Unit & integration test suite
    ├── versyxdesk-mobile-core/        # Cross-platform UniFFI Swift & Kotlin FFI bridge (`versyxdesk-core` with `default-features = false`)
    │   ├── src/                       # lib, error (`detail`), types, session, keymap, audio, terminal, companion, video (Annex-B→AVCC/CSD), viewport, utils, bin/uniffi-bindgen
    │   └── tests/                     # mobile_core_tests.rs (SDK loopback, Companion, keymap, chunked transfers, 12-locale) & soak_tests.rs (QUIC failover, decode step-down, 600-frame zero-leak soak)
    ├── versyxdesk-host/               # Zero-config Windows streaming agent (versyxdesk-host.exe)
    │   └── src/                       # main, annotations (layered laser/draw overlay), assets, audio (WASAPI loopback), audit (session audit ring),
    │      # capture (DXGI+GDI zero-copy GPU video), curtain (WDA_EXCLUDEFROMCAPTURE + LL input filter), d3d11_video (IMFDXGIDeviceManager + BGRA→NV12),
    │      # discovery (IOCP mDNS), display (mode/DPI + VDD detect), file_browser (opt-in Owner-only impersonated browser & WalkFolder),
    │      # gamepad (opt-in Owner-only Xbox 360 via ViGEmBus IOCTLs), hdr_gpu (D3D11 HDR→SDR + SDR white level), input (SendInput + PT_PEN/PT_TOUCH),
    │      # shell (opt-in Owner-only ConPTY + Job Object), ui_automation (COM MTA), video_encode (Win MF H.264/HW-HEVC zero-copy + multi-monitor + cellular ABR),
    │      # clipboard (text+PNG), telemetry (CPU/RAM), desktop_switch, service, ipc, tray, ui (incl. monochrome QR modal), update_ui
    └── versyxdesk-app/                # Native Windows desktop client (versyxdesk.exe)
        └── src/                       # main, assets, audio (cpal), clipboard (auto-sync), command_palette (Ctrl+K), file_browser (opt-in Remote File Browser),
           # keyboard_grab (WH_KEYBOARD_LL), language_picker (monochrome 12-locale dropdown), relative_mouse (WM_INPUT + ClipCursor), pen_input (WM_POINTER PT_PEN), monitor_window (pop-out GPUI windows),
           # notifications (Win32 STA toasts), shell_drawer (focus-isolated ConPTY drawer), state, theme, topbar, viewport, launcher, host_modal, vault_modal (Vault Lock, Backup & Mobile Companion),
           # help_drawer, update_modal, color_picker, markdown, mermaid, sidebar/{agent/{mod,chat_view,activity_view,board_view,playbooks_view},dvr_tab,controls_tab,providers_tab}
```

---

## 2. Roadmap & Review Workflow

This repository integrates [`project-skills`](.agents/plugins/project-skills) with repo-specific workflow overlays under `.agents/project-skills/`:

- Track prioritized milestones in [docs/ROADMAP.md](docs/ROADMAP.md) using numbered `## <n>.` sections and `[ ]` / `[~]` / `[x]` checkboxes (scaffold or audit with `/init-roadmap`).
- Plan and execute milestones with `/plan @docs/ROADMAP.md <n>` (phased plan with approval gate, per-phase read-only review/fix/re-review loops, and final verification). Always copy finalized (accepted) plans into [docs/history/plans/](docs/history/plans/README.md) (see §4 rule #14).
- Run standalone read-only reviews with `/review-changes` (automatically applies `.agents/project-skills/review.md` and triggers companion audit skills).
- Polish or audit human-facing docs, `README.md`, and release notes with `/content-formatting`.
- Draft release notes, version checklists, and `docs/ROADMAP.md` release updates with `/prepare-release` (automatically applies `.agents/project-skills/release.md`).
- Audit or update per-workflow project overlays under `.agents/project-skills/` with `/configure-project-skills`.

> **Submodule note:** Clone with `git clone --recurse-submodules https://github.com/versyxdigital/versyxdesk.git` (or run `git submodule update --init --recursive` on an existing clone) to populate `.agents/plugins/project-skills/`.

---

## 3. Standard Commands (Run from Repo Root)

```powershell
# Typecheck entire workspace & cross-platform mobile-core feature split
cargo check --locked -p versyxdesk-core --no-default-features
cargo check --locked --workspace

# Run full unit, integration & mobile loopback soak suites
cargo test --locked --workspace
cargo test --locked -p versyxdesk-mobile-core --test soak_tests

# Run strict linter (matches CI — must pass with 0 warnings)
cargo clippy --locked -p versyxdesk-core --no-default-features -- -D warnings
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo clippy --locked -p versyxdesk-mobile-core --features cli --all-targets -- -D warnings

# Verify cross-platform Rust/Swift/Gradle license compliance & THIRD_PARTY_LICENSES{_MOBILE}.txt sync (matches CI)
pwsh -File scripts/audit-licenses.ps1 -Check   # Use -Update after dependency changes

# Build optimized release binaries (target\release\versyxdesk*.exe)
cargo build --locked --release --workspace

# Reclaim disk space / ensure clean target before fresh builds
cargo clean --profile dev   # Clear debug, clippy, and test artifacts (target\debug\)
cargo clean --release       # Clear old release artifacts (target\release\)
cargo clean                 # Wipe entire target\ before a fresh build

# Run individual binaries in dev mode
cargo run -p versyxdesk-core --bin versyxdesk-server
cargo run -p versyxdesk-host --bin versyxdesk-host -- --bind 127.0.0.1 --port 14685
cargo run -p versyxdesk-app  --bin versyxdesk
```

### Isolated Local Testing (Do Not Pollute User Config)

When running live smoke tests or taking automated screenshots, always isolate state and ports via environment variables:

```powershell
$env:VERSYXDESK_DATA_DIR = "$env:TEMP\versyxdesk-dev-data"
$env:VERSYXDESK_PORT     = "4690"
cargo run -p versyxdesk-app --bin versyxdesk
```

For `versyxdesk-host`, always pass `--bind 127.0.0.1 --port <free-port> --data-dir <temp-dir>` during local tests so you never conflict with a running host on port `4685`.

---

## 4. Critical Engineering Invariants (Do Not Break)

These invariants were established from real bugs discovered during live Windows testing. Breaking any of them causes subtle regressions.

### GPUI & Layout (`crates/versyxdesk-app` & `crates/versyxdesk-host`)

1. **Flex wrappers (`Display::Flex`, never `Display::Block`) around `h_resizable` and scroll containers:**
   Always chain `.flex().flex_col().overflow_hidden()` on `flex_1().min_h(px(0.))` wrappers around `h_resizable` or `overflow_y_scrollbar()`. Otherwise Taffy's `Block` layout triggers a false-positive `PerformLayout` cache hit in `Fill` mode and vertically collapses the sidebar.
2. **Direct `window.paint_image(...)` for remote desktop & DVR frames:**
   Never use `gpui::Img` for stretched `Fill` or fixed-height `Contain` previews — `gpui::Img::request_layout` forces `aspect_ratio`, causing vertical overflow and mouse Y-coordinate drift.
3. **Zero-leak `RenderImage` GPU textures & `DesktopFrameView` isolation:**
   - Convert RGBA → BGRA off the UI thread (`spawn_blocking` / background executor).
   - **Always** call `window.drop_image(prev)` whenever replacing or dropping an `Arc<RenderImage>` so multi-hour 60 FPS sessions keep VRAM flat.
   - Keep 60 FPS desktop frame swaps isolated inside the dedicated `DesktopFrameView` entity so TopBar, Sidebar, and Markdown/Mermaid views do zero repaint work per video frame.
4. **`gpui-component` `InputState` & CSS Grid pitfalls:**
   - For multi-line boxes inside fixed heights, use `.multi_line(true).soft_wrap(true)` (never `.auto_grow()`) wrapped with `theme::styled_textarea` (double `overflow_hidden()` + inner `.appearance(false).h_full().py(px(0.))`), because `InputState::render` only clips horizontally.
   - For single-line inputs, use `<Input as gpui::Styled>::h(...)` (inherent `Input::h` is multi-line only) and never chain `.border_color(...)` on `Input` (it runs in `refine_style` and overwrites `focused_border(cx)`).
   - `InputState::set_value(...)` emits `InputEvent::Change` asynchronously on the next observer flush — guard bi-directional synced inputs with fixed-point last-synced value checks, never a transient synchronous `bool` flag.
   - Never put `.overflow_hidden()` on auto-height CSS Grid cards (`grid_cols(...)`), and always pair `.truncate()` with `.w_full()` inside `flex_col()`.
5. **Windows 11 custom integrated title bar (`TitlebarOptions { appears_transparent: true }`):**
   Place `WindowControlArea::Drag` **only** on empty flexible spacer siblings — never wrapping interactive buttons — and `WindowControlArea::Min / Max / Close` on flush-right caption buttons so toolbar clicks hit `HTCLIENT` while empty chrome keeps native OS drag, Aero Snap, and Snap Layouts.
6. **No GPUI `RefCell` re-entrancy & safe shell launching inside `versyxdesk-host` UI:**
   - Never invoke Win32 modal loops, tray menu callbacks, or `ShellExecuteW`/`ShellExecuteExW` synchronously inside a GPUI `cx.update(...)` / `Window` borrow. Dispatch OS tray / shell actions via channels or background threads so GPUI's internal `RefCell` is never borrowed re-entrantly.
   - Always invoke `ShellExecuteExW` on a dedicated COM STA thread (`CoInitializeEx(COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE)`) with `SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI`, check file associations via `AssocQueryStringW` (`ASSOCF_INIT_IGNOREUNKNOWN`) with `notepad.exe` / `explorer.exe` fallbacks, and serve/clear `SYSTEM`-mode logs over local IPC (`IpcRequest::ReadLog` / `IpcRequest::ClearLog`) rather than loosening `%ProgramData%\VersyxDesk-Host` ACLs.
   - Keep root views (`main.rs`, `vault_modal.rs`, `monitor_window.rs`, `versyxdesk-host/src/ui.rs`) styled with `.font(ui_font_for_locale(locale))` (locale-ordered DirectWrite `FontFallbacks`), key `ChromeMeasureCache` by `(scale_key, locale)`, synchronize `gpui_component::set_locale(...)` on startup and live switches, guard global keystroke interceptors (`Esc`, `F6`, picker/palette/popover navigation, `Ctrl+Enter`) and `InputEvent::PressEnter` handlers with `is_composing()` for Windows/CJK IME safety (keeping `Esc` out of bubble-phase `.on_key_down`), use CJK-aware `display_width_units` in `mermaid.rs`, externalize all new human-facing strings into `i18n/keys.rs` + all 12 active `locales/*.json` catalogs (`en`, `fr`, `it`, `de`, `pl`, `es`, `pt-BR`, `ru`, `uk`, `ja`, `zh-CN`, `ko`, aligned with `docs/LOCALIZATION-GLOSSARY.md`) using `t` / `t_fmt` / CLDR `t_plural` (refreshing open `InputState` placeholders via `window.defer` on language switch and preserving `+35%` pseudo-locale layout headroom), and keep all machine-facing contracts (25 MCP tools, Native v2 wire enums/notices, REST/config JSON keys, persisted `audit-history.json` / `builtin-*` IDs, Diagnostics keys, `tracing` logs) strictly canonical English.

### Core Engine, Streaming & OS Hygiene (`crates/versyxdesk-core` & `crates/versyxdesk-host`)

7. **`watch::Sender::send_replace()` for frame delivery:**
   Always call `send_replace()` (never `send()`) on frame watch channels so the latest frame is retained even when zero UI/browser receivers are attached (headless MCP capture).
8. **Windows process hygiene (`CREATE_NO_WINDOW`) & URL launching:**
   Always set `creation_flags(0x0800_0000)` on spawned child processes (CLI harnesses, `taskkill`, PowerShell) so console windows never flash on screen. Use `cx.open_url(url)` instead of `cmd.exe /c start` so `&` in OAuth query strings is never truncated.
9. **Versyx Native v2 security invariants (`native_proto.rs` & `versyxdesk-host`):**
   - Strictly enforce TLS 1.3 (never allow TLS 1.2 or plaintext downgrade).
   - Never disclose host name, monitor list, resolutions, or MAC address in `ServerHello` or `0x41 AuthPending` prior to successful HMAC-SHA256 client authentication + Knock approval (`AuthResultPayload` carries post-auth metadata only when `ok == true`).
   - Enforce `MAX_PREAUTH_PACKET_BYTES` (8 KB) before auth, constant-time HMAC verification (`subtle::ConstantTimeEq`), per-IP rate limiting / lockout, post-HMAC Knock-to-Connect gating (denying pending knocks immediately on token rotation), and filename/junction/reparse-tag sanitization + SHA-256 integrity on all file transfers (max 25 MiB legacy single-shot, max 2 GiB chunked v2, zero path traversal or `SYSTEM` junction escape).
   - Keep destructive/host-physical/filesystem/shell/gamepad capabilities strictly opt-in (default `false` in `host.json`), primary `Owner`-scoped, and strictly human-only (never exposed via MCP or autonomous AI): Remote Updates (`allow_remote_update`), Remote Power (`allow_power_actions`), Dynamic Display Resize (`allow_display_resize`, non-registry `ChangeDisplaySettingsExW` with `CDS_TEST` validation + 15s revert + disconnect auto-restore), Privacy Curtain (`allow_privacy_curtain`, fail-closed `WDA_EXCLUDEFROMCAPTURE` verified via `GetWindowDisplayAffinity` + unconditional `Ctrl+Alt+Del` & local `Ctrl+Alt+Esc` escape), Attended Knock to Connect (`require_approval_to_connect`), Integrated Remote Shell (`allow_remote_shell`, ConPTY + `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` + fail-closed interactive user token in `SYSTEM` mode, zero command/output logging), Remote File Browser (`allow_file_browser`, fail-closed `ActiveUserImpersonationGuard` + reparse/junction safety), and Virtual Xbox 360 Gamepad (`allow_gamepad`, `0x3E GamepadEvent` / `0x4C GamepadStatus`, optional runtime ViGEmBus IOCTL detection with zero hard driver dependency, 3-state `Vacant`/`Plugging`/`Active` slot ownership + live `SeqCst` atomic fencing, and neutral-report + unplug on disconnect/disable). Keep native multi-touch (`0x3F TouchEvent`, `1..=10` contacts via lazy `PT_TOUCH` with Secure Desktop mouse fallback) strictly human-only (`TokenRole::AiAgent` blocked, zero MCP exposure) and keep cellular ABR bounds (`0x34`/`0x45`, `300 kbps` floor) backward-compatible with desktop defaults.
10. **Windows Media Foundation COM drop-order, non-blocking async MFT & WinRT `FactoryCache` MTA invariants (`video_codec.rs`, `video_encode.rs`, `ocr.rs`, `vault.rs`):**
    - In any struct owning COM/Media Foundation interfaces (`IMFTransform`, `ICodecAPI`, `IMFMediaEventGenerator`) alongside `MfRuntimeGuard` (`MFShutdown()` + `CoUninitialize()`), `_mf: MfRuntimeGuard` **MUST ALWAYS be the last declared field** so Rust drops COM interfaces *before* shutting down MF/COM (otherwise teardown triggers `STATUS_ACCESS_VIOLATION`).
    - Never wrap `windows-rs` WinRT calls (`OcrEngine`, `SoftwareBitmap`, `DataWriter`, `UserConsentVerifier`) in scoped `CoInitializeEx(MTA)` + `CoUninitialize()` or `RoInitialize` + `RoUninitialize()`. `windows-core`'s `FactoryCache` leaks agile activation factories into process-global statics; uninitializing the last MTA thread tears down the apartment and turns cached factories into dangling pointers (`0xc0000005 STATUS_ACCESS_VIOLATION`). Always pin the process-wide MTA once via `ensure_winrt_mta()` (`CoIncrementMTAUsage()`).
    - Never call blocking `IMFMediaEventGenerator::GetEvent(0)` on async GPU MFTs; always track `METransformNeedInput` tokens (`pending_need_input`), drain `METransformHaveOutput` immediately while waiting with a bounded non-blocking timeout (`80 ms` decoder / `200 ms` host encoder), skip `MFT_MESSAGE_NOTIFY_END_OF_STREAM` on faulted/timed-out encoder teardown, and never discard `METransformNeedInput` during output draining so NVIDIA/QSV/AMF async MFTs run hardware-accelerated without `MF_E_NOTACCEPTING` and stalled GPU drivers retry once then fall back cleanly (`HEVC HW → H.264 HW → H.264 SW → LZ4/JPEG Tiles`).
    - In `DxgiCapturer`, `owner_lease: DxgiOwnerLease` **MUST ALWAYS be the last declared field** so `IDXGIOutputDuplication` and all D3D11 COM objects release *before* waiting `SharedDxgiCapturer` followers wake to promote.
    - Keep `VideoDecodeWorker` on a dedicated lazy OS thread (zero threads in Tile mode or idle) and never drop encoded H.264/HEVC P-frames silently on full channels.
11. **Local HTTP/MCP server & Mobile Companion Bridge security (`server/mod.rs`, `server/companion/`):**
    - Preserve `127.0.0.1:4680`'s `security_guard_middleware` untouched (loopback `Host` header DNS-rebinding guard, cross-origin `Origin` guard on mutating routes and WebSockets, optional constant-time `VERSYXDESK_API_TOKEN` bearer auth, and fail-closed `423 Locked` Vault gate on all `/api/*` except `/api/health`, `/mcp`, and `/ws/*`). Keep Vault lock/configure, `.vxdbackup` export/import, Companion Bridge pairing/revocation, and SSH bastion/probe endpoints strictly human-only (never exposed on MCP).
    - Keep the opt-in **Mobile AI Co-Pilot Companion Bridge** (`server/companion/`) disabled by default (`enabled: false`, `127.0.0.1:4686`, zero sockets/tasks when off), strictly TLS 1.3 (`ring`, no 0-RTT/tickets, DPAPI-sealed `companion-key.sealed`), enforcing mandatory pre-auth SHA-256 cert pinning, zero pre-auth metadata in `/companion/v1/auth/challenge`, channel-bound mutual HMAC (`VXDC-AUTH-V1`/`VXDC-SERVER-V1`), non-short-circuiting constant-time device scan, single-use peer-IP challenges, `Origin` `403`, per-IP `429` lockout, synchronous `COMPANION_BRIDGE.on_vault_locked()` teardown on `ConfigStore::lock_vault()` (`423 Locked` + WS `4423`), least-privilege `/companion/v1/*` routing (`404` on `/mcp*`, `/api/*`, Fleet, Playbook CRUD), RAII secret-Playbook param zeroization, and exclusion of `companionBridge` device tokens from `/mcp` and `.vxdbackup`.
12. **Cross-Platform Core, Secrets, Vault, SSH Tunnels, ACLs & Config Hygiene:**
    - Never commit `.versyxdesk/`, API keys, OAuth tokens, access tokens, VNC/RDP/SSH passwords, or real private IPs/hostnames.
    - Keep `versyxdesk-core` cleanly compilable under `--no-default-features` (gating desktop server/MCP/agent/DVR/updater modules behind `default = ["desktop-engine"]`, target-gating non-Windows `ironrdp-tls` on `rustls-ring` and `reqwest` on `rustls-no-provider`, and keeping Windows DPAPI/WinRT/Media Foundation strictly under `#[cfg(windows)]`) so `versyxdesk-mobile-core` cross-compiles to iOS/Android with zero OpenSSL/CMake.
    - **UniFFI Mobile FFI & Store Packaging Hygiene (`versyxdesk-mobile-core`, `mobile/ios/`, `mobile/android/`):** Never name a `#[derive(uniffi::Error)]` variant field `message` — UniFFI `0.29.5` Kotlin bindings emit both `val message` and `override val message` on `kotlin.Exception` subclasses (a hard `kotlinc` redeclaration error); always use `detail: String`. Never name a `#[derive(uniffi::Enum)]` variant `Companion` — UniFFI `0.29.5` Kotlin bindings emit `data class Companion` colliding with the generated `companion object` inside Kotlin `sealed class`es (for example, use `MobileVersyxUri::CompanionBridge`). Keep generated UniFFI bindings (`mobile/ios/Generated/`, `mobile/android/app/src/main/java/uniffi/`) and prebuilt mobile libraries (`mobile/ios/Frameworks/*.xcframework/`, `mobile/android/app/src/main/jniLibs/`) gitignored and regenerated deterministically via `scripts/generate-mobile-bindings.{ps1,sh}`. Keep Android native builds 16 KB ELF page-size aligned (`-C link-arg=-Wl,-z,max-page-size=16384`, NDK `27.2.12479018`, JNA `>= 5.17.0`, verified by `scripts/verify-android-16kb-alignment.sh`) and free of Google Play Services / ML Kit. Keep iOS signing strictly per-target (`VERSYX_APP_PROVISIONING_PROFILE` / `VERSYX_SHARE_EXT_PROVISIONING_PROFILE` via `.xcconfig` — never a global `PROVISIONING_PROFILE_SPECIFIER` override) and zero hardcoded Team IDs, Apple IDs, or certificates in tracked files.
    - Keep transparent Windows DPAPI (`vxd-dpapi-v1:`) / Passphrase (`vxd-pass-v1:` Argon2id + XChaCha20-Poly1305) at-rest encryption active for all saved secrets in `config.json` and `host.json` (including `companionBridge.devices[].token`), always mask secrets in `ConfigStore::get_sanitized_config()` and host public views, and keep `russh` strictly on `ring` (zero `aws-lc-rs`/OpenSSL/CMake, zero local listening TCP ports, fail-closed host key verification, `MAX_SSH_PRIVATE_KEY_BYTES = 1 MiB` + `Zeroizing` on in-memory `private_key_pem`).
    - Keep `restrict_path_to_owner(...)` on host and client data directories and use atomic temp-file + rename writes for configs.
    - Use RFC-5737 documentation IPs (`192.0.2.x`, `198.51.100.x`, `203.0.113.x`) and placeholder tokens (`VXD-DEMO-...`, `VXDC-DEMO-...`) in tests, docs, and screenshots.

### Build, Release, Plan History & Disk Space Hygiene

13. **Standing Rule — Disk space, debug/release cleanup & clean `target\` for fresh builds:**
    - Always be mindful of local disk space: Rust/GPUI `target\` trees (`target\debug\`, `target\release\`, incremental caches, PDBs, and test binaries) grow quickly to tens of gigabytes.
    - **Ensure `target\` is clean for fresh builds:** Run `cargo clean` before fresh release builds or clean verification passes so stale artifacts from previous versions or debug profiles never accumulate or linger across builds.
    - **Clear up debug builds and old releases:** Once verification or dev iteration finishes, remove leftover debug builds (`cargo clean --profile dev`), prune superseded/old release artifacts and `target\release\` caches after binaries are copied/published, and remove temporary QA/screenshot directories (`$env:TEMP\versyxdesk-*`).
    - Never leave accumulated `target\debug\` + `target\release\` trees or old release builds sitting on disk unnecessarily at the end of a task or release cycle.
14. **Standing Rule — Archive finalized (accepted) implementation plans in `docs/history/plans/`:**
    - Whenever an implementation plan (roadmap milestone or standalone feature/fix) is finalized and accepted by the user, immediately copy it into `docs/history/plans/` before or alongside starting Phase 1 implementation (and update the archived file if the accepted plan is later amended).
    - Name files `milestone-<NN>-<short-slug>.md` (two-digit zero-padded milestone number from `docs/ROADMAP.md`) or `feature-<short-slug>.md` for standalone plans, and list each new plan in [docs/history/plans/README.md](docs/history/plans/README.md).
    - Sanitize archived plans before committing: convert any `file:///` or workspace-absolute paths to repo-relative links, and strip machine-local paths, private IPs, and secrets.

---

## 5. Verification Checklist Before Opening or Merging a PR

- [ ] `cargo check --locked -p versyxdesk-core --no-default-features` and `cargo check --locked --workspace` pass cleanly.
- [ ] `cargo test --locked --workspace` (including `versyxdesk-mobile-core --test soak_tests`) passes all unit, integration, and loopback soak tests.
- [ ] `cargo clippy --locked -p versyxdesk-core --no-default-features -- -D warnings`, `cargo clippy --locked --workspace --all-targets -- -D warnings`, and `cargo clippy --locked -p versyxdesk-mobile-core --features cli --all-targets -- -D warnings` pass with **0 warnings**.
- [ ] `pwsh -File scripts/audit-licenses.ps1 -Check` passes across desktop Rust, multi-target mobile Rust, Swift, and Gradle graphs (run `-Update` whenever dependencies or bundled assets change so `THIRD_PARTY_LICENSES.txt` and `THIRD_PARTY_LICENSES_MOBILE.txt` stay in sync).
- [ ] If touching GPUI UI, scaling, keyboard focus, Markdown/Mermaid rendering, or host card: launch `versyxdesk` / `versyxdesk-host` in an isolated temp data dir and visually verify against the built-in Windows 11 Sandbox (check `Fit`/`Fill`/`1:1`, zero console/RefCell errors, and responsive layout).
- [ ] If touching `mcp/mod.rs` or `server/`: verify `/api/health` and `POST /mcp` (`initialize`, `tools/list`, `tools/call`).
- [ ] **Roadmap & plan archive:** Update `docs/ROADMAP.md` checkboxes (`[ ]` → `[~]` → `[x]` with target/shipped version), copy the finalized (accepted) plan to `docs/history/plans/` (sanitized, relative links), and update `docs/history/plans/README.md`.
- [ ] **Branching & release flow:** Develop features/fixes on `develop`, bump `[workspace.package].version` in `Cargo.toml` when preparing a release, and merge `develop` → `main` via PR (triggers `.github/workflows/release.yml`). Use `/prepare-release` with `.agents/project-skills/release.md` for the full release runbook.
- [ ] **Clean borderless screenshots:** When capturing GPUI documentation screenshots (`docs/assets/`), use client-area bounds (`GetClientRect` + `PrintWindow(PW_CLIENTONLY | PW_RENDERFULLCONTENT)`) or `DwmGetWindowAttribute(DWMWA_EXTENDED_FRAME_BOUNDS)` — never raw `GetWindowRect`, which captures Windows 11's invisible `8px` L/R/B DWM shadow border as black padding. See `.agents/skills/capture-docs-screenshots/SKILL.md`.
- [ ] **Disk space & clean `target\` hygiene:** Clear finished debug builds (`cargo clean --profile dev`), remove old/superseded release artifacts and temp QA dirs (`$env:TEMP\versyxdesk-*`), and ensure `target\` is clean (`cargo clean`) before fresh release builds (and cleaned up once release binaries are staged/published).
- [ ] For **docs-only** commits merged directly to `main`, include `[skip ci]` in the merge/head commit message if you want to avoid triggering a release build in `.github/workflows/release.yml`.
