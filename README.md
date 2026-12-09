# AgentGuac Rust

Native pure-Rust rewrite of **AgentGuac** built as a 2-crate Cargo workspace (`agentguac-core` + `agentguac-app`).

## Architecture

- **`crates/agentguac-core`**: Zero-GUI-dependency Rust desktop automation & Apache Guacamole bridge engine (`axum`, `tokio`, `image`, `reqwest`):
  - Streaming Apache Guacamole wire protocol (`GuacParser`, code-point length encoding, image/clipboard streams) & Windows X11 keysyms (`shift_enter` / `enter`, Shift-aware typing).
  - Pure-Rust RGBA framebuffer compositor (`GuacFramebuffer`), visual diff & caret-filtered change watcher (`wait_for_visual_change`), built-in interactive Windows 11 Simulator (`SandboxGuacdSession`), and async TCP `guacd` bridge (RDP & VNC + `AgentGuac` virtual drive).
  - Order/alias-independent host guardrails (default `win+l` + protected click/drag zones), 120-frame JPEG DVR timeline, 25 MB file transfer staging with path-traversal protection, and 1–8 step action sequences.
  - AI providers (`Anthropic`, `OpenAI Sub` PKCE/Device Code/`~/.codex/auth.json`/API Key, `Local Ollama` `/api/show` capability probing, `Local Harness` Windows `.exe`/`.cmd`/`.bat` CLI runner with MCP Native mode & configurable timeout).
  - Embedded Streamable HTTP JSON-RPC 2.0 `/mcp` server (16 desktop tools), full REST `/api/*` API, and `/ws/guac` + `/ws/events` WebSockets.
  - Optional standalone headless binary: `agentguac-server` (default `127.0.0.1:4680`).

- **`crates/agentguac-app`**: Native Windows desktop workbench built with **GPUI** (`=0.2.2`) + **gpui-component** (`=0.5.1`), embedding `agentguac-core` and running the embedded HTTP/WS/MCP server on a background `tokio` runtime:
  - Direct in-process RGBA→BGRA `RenderImage` framebuffer rendering with explicit previous-frame `window.drop_image(...)` GPU texture release.
  - Pixel-exact `FIT` / `FILL` / `1:1` coordinate mapping, cyan 100px coordinate grid overlay, live AI cursor reticle & HUD toast, floating Co-Pilot / MCP approval banner, and native OS file drag-and-drop onto the viewport.
  - Mission Control host/session launcher, native clipboard sync (`arboard`), file picker (`rfd`), GFM Markdown agent logs, visual DVR scrubber, Controls/Regions/Guardrails deck, and Providers configuration.

## Quick Start

```powershell
# Run full workspace unit & integration tests
cargo test --workspace

# Run Clippy linter across all targets
cargo clippy --workspace --all-targets

# Build release binaries
cargo build --release

# Launch native GPUI desktop workbench (binds embedded HTTP/MCP to 127.0.0.1:4680 by default)
cargo run --release -p agentguac-app

# Or launch headless server only
cargo run --release -p agentguac-core --bin agentguac-server -- --port 4680
```
