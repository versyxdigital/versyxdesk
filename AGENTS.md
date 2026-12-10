# AGENTS.md — VersyxDesk Engineering & Agent Guide

This guide covers development of **VersyxDesk**, the native pure-Rust remote desktop & AI workbench by **Versyx Digital** (`https://versyx.digital/branding.html`), built as a 3-crate Cargo workspace (`crates/versyxdesk-core` + `crates/versyxdesk-host` + `crates/versyxdesk-app`).

---

## 1. Architecture Overview

- `crates/versyxdesk-core`: Pure-Rust engine with zero GUI dependencies + headless `versyxdesk-server` binary.
  - `desktop::native_proto` & `desktop::direct_native`: Encrypted TLS 1.3 + HMAC-SHA256 native VersyxDesk transport (default port `4685`) with GPU `MoveRect`s, hybrid LZ4/JPEG dirty-tile streaming, live multi-monitor switching, smooth mouse wheels, real-time clipboard sync, and direct file push.
  - `desktop::direct_vnc`: Native pure-Rust RFB 3.3/3.7/3.8 client (VNCAuth DES, Tight Security 16, Tight/ZRLE/Zlib/CopyRect/Hextile/RRE/Raw, ExtendedDesktopSize, clipboard).
  - `desktop::direct_rdp`: Native pure-Rust RDP client (IronRDP + Windows SChannel TLS + CredSSP/NLA + DisplayControl + Cliprdr + Unicode/scancode input + PDU coalescing).
  - `desktop::sandbox`: Interactive built-in Windows 11 Simulator (`SandboxDesktopSession`).
  - `desktop::protocol`, `keysyms`, `framebuffer`, `visual_diff`, `guardrails`: Length-prefixed wire instruction codec (`InstructionParser`), X11 keysyms, zero-copy RGBA framebuffers (`DesktopFramebuffer`), caret-filtered visual diffing, order-/alias-independent guardrails.
  - `store::config`: Atomic persistent JSON config (`VERSYXDESK_DATA_DIR`, `.versyxdesk`, `%LOCALAPPDATA%\VersyxDesk`), secret masking, saved regions & guardrails.
  - `desktop::session_manager`: Persistent sessions (`DesktopSession`), headless capture, clipboard paste + restore, 1–8 step `execute_action_sequence`, MCP Co-Pilot gate, 120-frame JPEG DVR timeline, 25 MB file staging.
  - `agent`: Providers (`anthropic`, `openai-sub` PKCE/Device/Codex/API key, `ollama`, `local-harness`) and Autonomous/Co-Pilot/Ask loop + MCP Native fast path.
  - `mcp` & `server`: Embedded `axum` REST API (`/api/*`), WebSockets (`/ws/stream`, `/ws/events`), and Streamable HTTP JSON-RPC 2.0 `/mcp` (`versyxdesk`, 16 desktop tools, `x-versyxdesk-session`).
- `crates/versyxdesk-host`: Standalone zero-config Windows streaming agent (`versyxdesk-host.exe`, default port `4685`) using DXGI Desktop Duplication (+ automatic GDI fallback), Win32 `SendInput` (virtual-desktop multi-monitor mouse/wheel + layout-independent Unicode & scancode keyboard), `GetClipboardSequenceNumber` clipboard sync, and direct incoming file delivery (`Desktop\VersyxDesk Transfers`). Works on Windows Home & Pro with zero VNC/RDP server setup.
- `crates/versyxdesk-app`: Native Windows desktop workbench (`versyxdesk.exe`) built with **GPUI** + **gpui-component**, official **Versyx Digital** monochrome branding (Geist + Geist Mono bundled fonts, exact `versyx-mark.svg` geometry), custom GFM Markdown renderer (`markdown.rs`), embedding `versyxdesk-core` in-process and running the `axum` HTTP/WS/MCP server on a background `tokio` runtime.

---

## 2. Commands (Run from Repo Root)

```powershell
cargo check --workspace
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo build --release
cargo run -p versyxdesk-core --bin versyxdesk-server
cargo run -p versyxdesk-host --bin versyxdesk-host
cargo run -p versyxdesk-app --bin versyxdesk
```

---

## 3. Critical Engineering Invariants

1. **GPUI Flex Wrappers (`Display::Flex`, NEVER `Display::Block`) around `h_resizable` & scroll containers:** Always put `.flex().flex_col().overflow_hidden()` on `flex_1().min_h(px(0.))` containers wrapping `h_resizable` or `overflow_y_scrollbar()` — otherwise Taffy 0.9.0's `Block` layout triggers a false-positive `PerformLayout` cache hit in `FILL` mode that vertically squishes the sidebar.
2. **Direct `window.paint_image(...)` for remote desktop & DVR frames:** Do not use `gpui::Img` for stretched `FILL` or fixed-height `Contain` previews because `gpui::Img::request_layout` forces `aspect_ratio`, causing vertical overflow and mouse Y drift.
3. **GPUI `RenderImage` GPU texture cleanup, off-thread swizzle & `DesktopFrameView` isolation:** Swizzle RGBA->BGRA off the UI thread (`spawn_blocking` / `background_executor`), ALWAYS call `window.drop_image(prev)` whenever replacing or dropping `Arc<RenderImage>`, and keep 60 FPS video updates isolated inside the dedicated `DesktopFrameView` entity so TopBar, Sidebar, and Markdown views do zero work per frame.
4. **`gpui-component 0.5.1` `Input` & Taffy Grid invariants:**
   - Use `.multi_line(true).soft_wrap(true)` (never `.auto_grow()` inside a fixed-height box) wrapped via `theme::styled_textarea` (double `overflow_hidden()` with inner `.appearance(false).h_full().py(px(0.))`) because `InputState::render` only clips horizontally (`overflow_x_hidden()`).
   - For single-line inputs, use `<Input as gpui::Styled>::h(...)` (inherent `Input::h` is multi-line only) and never chain `.border_color(...)` on `Input` (it runs in `refine_style` and clobbers `focused_border(cx)`).
   - `InputState::set_value(...)` emits `InputEvent::Change` asynchronously on the next observer flush — always guard bi-directional synced inputs with fixed-point last-synced value checks (never a transient synchronous `bool` flag).
   - Never put `.overflow_hidden()` on auto-height CSS Grid cards (`grid_cols(...)`), and always pair `.truncate()` with `.w_full()` inside `flex_col()`.
5. **Windows 11 Custom Integrated Title Bar (`TitlebarOptions { appears_transparent: true }`):** Place `WindowControlArea::Drag` exclusively on empty flexible spacer siblings (never wrapping interactive toolbar buttons) and `WindowControlArea::Min / Max / Close` on flush-right caption buttons so clicking toolbar buttons hits `HTCLIENT` while empty chrome supports native OS drag, Aero Snap, and Windows 11 Snap Layouts.
6. **Windows Process Hygiene (`CREATE_NO_WINDOW`) & URL Opening:** Always set `creation_flags(0x0800_0000)` on child processes, and use `cx.open_url(url)` instead of `cmd.exe /c start` so `&` in OAuth query strings is never truncated.
7. **`watch::Sender::send_replace()`:** Always use `send_replace()` (never `send()`) on frame watch channels so frames are retained when zero receivers are attached.
8. **Dev/Test Port Hygiene:** Never bind to or modify external production services/ports (`4580`, `C:\Services`, `C:\Caddy`). Use `127.0.0.1:4680` for local dev/smoke testing.
9. **Secrets & Config Hygiene:** Never log or commit `.versyxdesk/`, API keys, OAuth tokens, VNC/RDP passwords, or private hostnames/IPs.

---

## 4. Antigravity Development Activity Logging (Agent Dashboard)

All Antigravity sessions and delegated subagents working on **VersyxDesk** must append development activity events as work happens for the local Agent Dashboard (`http://127.0.0.1:4317`).

- **Log folder:** `<repo>\agent-activity` (git-ignored via `agent-activity/` in `.gitignore`; override with `AGENT_ACTIVITY_DIR` only for isolated tests).
- **Format:** BOM-free UTF-8 JSON Lines (`.jsonl`), one complete JSON object per line, written via `node scripts/log-activity.mjs`.
- **Attribution:** Fixed `project: "VersyxDesk"`, `source: "antigravity"`.
- **Safety:** Always set `--text-kind summary` (or `verbatim` for exact safe quotes). Never log secrets, tokens, passwords, or base64 screenshots.
