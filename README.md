# VersyxDesk

Native pure-Rust remote desktop & AI workbench by **Versyx Digital** (`https://versyx.digital/branding.html`), built as a 2-crate Cargo workspace (`versyxdesk-core` + `versyxdesk-app`).

## Architecture

- **`crates/versyxdesk-core`**: Zero-GUI-dependency Rust remote desktop & AI automation engine (`axum`, `tokio`, `image`, `reqwest`, `ironrdp`):
  - **Direct RDP**: Native pure-Rust RDP client (`desktop::direct_rdp`) built on IronRDP + Windows SChannel TLS + CredSSP/NLA + DisplayControl + Cliprdr clipboard sync + Unicode/scancode input + PDU coalescing.
  - **Direct VNC**: Native pure-Rust RFB 3.3/3.7/3.8 client (`desktop::direct_vnc`) with VNCAuth DES, Tight Security 16, Tight/ZRLE/Zlib/CopyRect/Hextile/RRE/Raw, ExtendedDesktopSize, and clipboard sync.
  - **Windows 11 Sandbox**: Built-in interactive Windows 11 Simulator (`SandboxDesktopSession`) for offline demos, testing, and AI agent development.
  - **Display & Vision Primitives**: Pure-Rust RGBA framebuffer compositor (`DesktopFramebuffer`), length-prefixed frame instruction codec (`InstructionParser`), Windows X11 keysyms (`shift_enter` / `enter`, Shift-aware typing), caret-filtered visual diff & change watcher (`wait_for_visual_change`).
  - **Safety & Telemetry**: Order/alias-independent host guardrails (default `win+l` + protected click/drag zones), 120-frame JPEG DVR timeline, 25 MB file transfer staging with path-traversal protection, named regions, and 1–8 step action sequences.
  - **AI Providers**: `Anthropic`, `OpenAI Sub` (PKCE / Device Code / `~/.codex/auth.json` / API Key), `Local Ollama` (`/api/show` capability probing), and `Local Harness` (Windows `.exe`/`.cmd`/`.bat` CLI runner with MCP Native mode & configurable timeout).
  - **Embedded Server**: Streamable HTTP JSON-RPC 2.0 `/mcp` server (`versyxdesk`, 16 desktop tools, `x-versyxdesk-session` header), full REST `/api/*` API, and `/ws/stream` + `/ws/events` WebSockets.
  - **Headless Binary**: Optional standalone `versyxdesk-server` binary (default `127.0.0.1:4680`).

- **`crates/versyxdesk-app`**: Native Windows desktop workbench (`versyxdesk.exe`) built with **GPUI** (`=0.2.2`) + **gpui-component** (`=0.5.1`), embedding `versyxdesk-core` in-process and running the embedded HTTP/WS/MCP server on a background `tokio` runtime:
  - Integrated native Windows 11 dark titlebar (icon-only Versyx mark, Aero Snap / Snap Layouts, native caption controls) with official Versyx Digital monochrome palette and bundled Geist / Geist Mono typography.
  - Isolated 60 FPS `DesktopFrameView` RGBA→BGRA `RenderImage` compositor with explicit `window.drop_image(...)` GPU texture cleanup.
  - Pixel-exact `FIT` / `FILL` / `1:1` coordinate mapping, coordinate grid overlay, live AI cursor reticle & HUD toast, floating Co-Pilot / MCP approval banner, and native OS file drag-and-drop onto the viewport.
  - Mission Control host/session launcher, native clipboard sync (`arboard`), file picker (`rfd`), custom GFM Markdown renderer with collapsible traces & one-click response copy, visual DVR scrubber, Controls/Regions/Guardrails deck, and Providers configuration.

## Quick Start

```powershell
# Run full workspace unit & integration tests
cargo test --workspace

# Run Clippy linter across all targets
cargo clippy --workspace --all-targets -- -D warnings

# Build release binaries
cargo build --release

# Launch native GPUI desktop workbench (binds embedded HTTP/MCP to 127.0.0.1:4680 by default)
cargo run --release -p versyxdesk-app --bin versyxdesk

# Or launch headless server only
cargo run --release -p versyxdesk-core --bin versyxdesk-server -- --port 4680
```
