# AGENTS.md — AgentGuac Rust Engineering & Agent Guide

This guide covers development of **AgentGuac Rust** (`agentguac-rust`), a pure-Rust rewrite of AgentGuac built as a 2-crate Cargo workspace (`crates/agentguac-core` + `crates/agentguac-app`).

---

## 1. Architecture Overview

- `crates/agentguac-core`: Pure-Rust engine with zero GUI dependencies + optional headless `agentguac-server` binary.
  - `guac::protocol`: Streaming `GuacParser` & `encode_instruction` (Unicode code-point lengths), `encode_image_stream`, `encode_clipboard_stream`.
  - `guac::keysyms`: Windows X11 keysyms, Shift-aware text typing (`newline_mode: shift_enter | enter`), hotkeys, Windows shortcut presets.
  - `guac::framebuffer`: Server-side RGBA `GuacFramebuffer` (`size`, `img`/`blob`/`end`, `rect`/`cfill` SRC scoped to rect, safe overlapping `copy`, `dispose`, `sync`, PNG/region/grid/thumbnail encoding, `Arc<RgbaFrame>` zero-hop access).
  - `guac::sandbox`: Interactive built-in Windows 11 Simulator (`SandboxGuacdSession`).
  - `guac::bridge`: Async TCP `GuacdTcpConnection` (`select`/`args`/`size`/`audio`/`video`/`image`/`timezone`/`connect`/`ready`, RDP drive, headless sync ACK, 5s `nop`, `probe_guacd`).
  - `guac::visual_diff`: Region clamping, caret-filtered RGBA diffing, `wait_for_visual_change` (`change` / `change_then_settle`).
  - `guac::guardrails`: Order- and alias-independent blocked hotkeys (default `["win+l"]`) & protected click/drag zones enforced for non-human sources.
  - `store::config`: Persistent JSON config (`AGENTGUAC_DATA_DIR` or `<repo>/.agentguac/config.json`), secret masking, per-host `saved_regions` & `guardrails`, Ollama host normalization.
  - `guac::session_manager`: Persistent sessions, headless capture, paste + clipboard restore, 1–8 step `execute_action_sequence`, MCP Co-Pilot approval gate, 120-frame JPEG DVR timeline, 25 MB file staging with traversal protection.
  - `agent`: Providers (`anthropic`, `openai-sub` PKCE/Device/Codex/API key, `ollama`, `local-harness`) and Autonomous/Co-Pilot/Ask loop + MCP Native fast path.
  - `mcp` & `server`: Embedded `axum` REST API (`/api/*`), WebSockets (`/ws/guac`, `/ws/events`), and Streamable HTTP JSON-RPC 2.0 `/mcp` (16 desktop tools).
- `crates/agentguac-app`: Native Windows desktop workbench built with **GPUI** + **gpui-component**, embedding `agentguac-core` in-process and running the `axum` HTTP/WS/MCP server on a background `tokio` runtime.

---

## 2. Commands (Run from Repo Root)

```powershell
cargo check --workspace
cargo test --workspace
cargo clippy --workspace --all-targets
cargo build --release
cargo run -p agentguac-core --bin agentguac-server
cargo run -p agentguac-app
```

---

## 3. Critical Engineering Invariants

1. **Guacamole wire lengths count Unicode code points (`s.chars().count()`), not UTF-8 byte lengths.**
2. **GPUI `RenderImage` GPU texture cleanup:** Explicitly drop replaced `RenderImage` textures via `window.drop_image(...)` whenever swapping frames so VRAM never leaks during multi-hour sessions.
3. **Never tie `GuacSession` / server lifecycle to viewport scale mode or sidebar resize.**
4. **Scoped `mask = 12` (SRC) & safe overlapping `copy`:** `rect`+`cfill` with SRC channel only affects pixels inside the specified rect; overlapping `copy` within the same layer reads from a cloned source slice or respects scanline direction.
5. **Never bind to or modify production deployment ports/paths** (`4580`, `C:\Services\agentguac`, `C:\Shared\agentguac`, `C:\Caddy`). Use `127.0.0.1:4680` for local dev/smoke testing.
6. **Secrets & Config Hygiene:** Never log or commit `.agentguac/`, API keys, OAuth tokens, VNC/RDP passwords, or private hostnames/IPs.

---

## 4. Antigravity Development Activity Logging (Agent Dashboard)

All Antigravity sessions and delegated subagents working on **AgentGuac Rust** must append development activity events as work happens for the local Agent Dashboard (`http://127.0.0.1:4317`).

- **Log folder:** `C:\Users\chris\workspace\agentguac-rust\agent-activity` (git-ignored via `agent-activity/` in `.gitignore`; override with `AGENT_ACTIVITY_DIR` only for isolated tests).
- **Format:** BOM-free UTF-8 JSON Lines (`.jsonl`), one complete JSON object per line, written via `node scripts/log-activity.mjs`.
- **Attribution:** Fixed `project: "AgentGuac Rust"`, `source: "antigravity"`.
- **Safety:** Always set `--text-kind summary` (or `verbatim` for exact safe quotes). Never log secrets, tokens, passwords, or base64 screenshots.

```powershell
node scripts/log-activity.mjs `
  --type task_status_changed --task-id AGR-101 --from antigravity-main `
  --session-id "<conversation-id>" --status in_progress `
  --text "Started milestone work." --text-kind summary
```
