# Milestone #5 Plan (`v0.1.11` Target): Interactive Viewport Drawing & Exportable Session DVR Replays

This plan covers Milestone #5 from `docs/ROADMAP.md`, split into four self-contained phases on `develop`. Every phase ends with an independent read-only `review-versyxdesk-pr` subagent audit — and **all blockers, warnings, suggestions, and nits are resolved and re-verified before moving to the next phase**.

> [!NOTE]
> `[workspace.package].version` in `Cargo.toml` stays `0.1.10` and `docs/ROADMAP.md` marks Milestone #5 `[~]` *(In Progress)* until you invoke `/release-versyxdesk`.

---

## Architecture & Design Decisions

### 1. Interactive Viewport Drawing & Toggleable Overlays (`versyxdesk-app`)
- **Toggleable translucent overlays** (`UiPreferences.show_overlays`, default `false`, auto-enabled when entering Draw/Edit mode):
  - **Saved Regions** render with a translucent sky-blue fill & `1px` border (`2px` when hovered in Controls or being edited) and a clamped corner pill label (`Region · W×H`).
  - **Protected No-Click Zones** render with a translucent amber/rose fill, warning border, and clamped corner pill label (`⚠ Protected · W×H`).
  - Painted inside `frame_box` using exact runtime `canvas` bounds (`actual_sx`, `actual_sy`), guaranteeing **100% pixel-accurate alignment across `Fit`, `Fill`, and `1:1` modes**.
- **Topbar `Zones` control:** Compact button next to `Grid` in the active-session topbar showing a dot/count badge when overlays are active or defined, toggling overlays on/off or opening a quick popover to start drawing a Saved Region or Protected Zone immediately.
- **Drag-to-draw & Edit/Redraw state machine (`ViewportDrawState`):**
  - Launchable from Controls (**Draw on Screen** button on Saved Regions and Protected Zones, plus an **Edit / Redraw** icon on every saved row) or from the Topbar `Zones` control.
  - **Zero accidental remote input:** While draw mode is active, all viewport mouse down/move/up/wheel events are intercepted locally (never forwarded to the remote PC) and held modifiers/buttons are released on entry.
  - **Any-direction drag + edge clamping:** Dragging in any quadrant normalizes `(x, y, width, height)` cleanly, clamps to `[0, remote_w) × [0, remote_h)` (including `on_mouse_up_out` so taskbar/corner zones are easy to draw), and rejects tiny `< 8×8 px` stray clicks.
  - **Floating canvas confirmation bar:** Releasing the drag keeps the live rectangle visible, syncs `X/Y/W/H` into the Controls inputs, and shows a compact floating bar over the viewport with a Name input (pre-filled when editing, auto-suggested when creating), live dimensions, **Save**, **Redraw**, and **Cancel** (`Esc` exits cleanly at any point).

### 2. Pure-Rust Exportable Session DVR Replays (`versyxdesk-core` + `versyxdesk-app`)
- **Richer DVR frame capture (`TimelineFrame`):**
  - Backwards-compatible optional fields (`#[serde(default, skip_serializing_if = "Option::is_none")]`): `desktop_width`, `desktop_height`, and `highlight: Option<TimelineActionHighlight>` (`kind`, `x`, `y`, `from_x`, `from_y`), recorded automatically on `Click`, `DoubleClick`, `RightClick`, `Drag`, and `Scroll`.
  - Upgrade DVR snapshot thumbnail capture from `440px` Q68 → **`640px` Q76** (~3.5–4.5 MB max for a full 120-frame ring) so both the DVR Zoom Lightbox and exported replays stay crisp and readable.
  - Add a **`+ Snap`** button in the DVR tab header so human operators can capture manual checkpoints anytime.
- **Pure-Rust export engine (`crates/versyxdesk-core/src/desktop/dvr_export.rs`):**
  - **Zero C dependencies, zero external `ffmpeg.exe` required**, using crates already in `Cargo.lock`:
    - **Animated WebP (`.webp`, recommended default):** Full 24-bit color via pure-Rust `image-webp` VP8L frame encoding wrapped in a strict RIFF `VP8X` + `ANIM` + `ANMF` container (infinite loop, exact ms delays, even-byte RIFF padding).
    - **Animated GIF (`.gif`):** Universal compatibility via pure-Rust `gif` (`0.14`, already locked in `Cargo.lock`) with fast NeuQuant palette quantization and exact centisecond delays.
    - **Markdown Audit Summary (`.md`):** Clean GFM report (standalone or paired sidecar alongside `.webp`/`.gif`) with session summary table, embedded replay link, frame-by-frame timeline table, and recorded action log — **omitting raw host IPs/secrets by default**, plus an opt-in **Redact typed text** toggle for sensitive QA reports.
  - **Composited visual annotations (`RgbaCanvas`):**
    - Normalizes mixed-resolution frames onto a bounded export canvas (default `640px`, hard cap `960px`).
    - Optional **Click & Drag Highlights** mapped from `(desktop_width, desktop_height)` to export space (emerald ring for left/double clicks, amber ring for right-click/scroll, drag vector line + target reticle for drags).
    - Optional **Bottom HUD Caption Strip** (`24px` obsidian bar with crisp `5×7` bitmap font: `#03/12 · [AGENT] Click (640, 360) · HH:MM:SS`).
- **Local REST endpoint (`POST /api/sessions/{id}/timeline/export`):**
  - Accepts JSON `DvrExportRequest` (`format`, `frameDelayMs`, `includeHighlights`, `includeHud`, `redactTextInputs`, `maxWidth`), enforces a single-flight concurrency guard (`429` if busy) and bounded decode limits, runs encoding on `spawn_blocking`, and returns binary `image/webp`, `image/gif`, or `text/markdown; charset=utf-8` with safe `Content-Disposition` headers.
  - Protected by existing `security_guard_middleware`; **not** exposed as an MCP tool.

---

## Phased Execution Plan

```mermaid
flowchart LR
  P1["Phase 1: Core DVR Export Engine & REST API"] --> R1["Review Gate 1"]
  R1 --> P2["Phase 2: Interactive Viewport Drawing & Overlays"]
  P2 --> R2["Review Gate 2"]
  R2 --> P3["Phase 3: DVR Export UI & Manual Snapshots"]
  P3 --> R3["Review Gate 3"]
  R3 --> P4["Phase 4: Docs, Security Audit & Live QA"]
```

### Phase 1 — Core DVR Highlights, Export Engine & REST API (`versyxdesk-core`)
- **Files:**
  - `Cargo.toml` / `crates/versyxdesk-core/Cargo.toml` (add workspace dep `gif = "0.14"` + `image-webp = "0.2"` — both already present in `Cargo.lock`!)
  - `crates/versyxdesk-core/src/types.rs` (`TimelineActionHighlight`, optional `TimelineFrame` metadata, `UiPreferences.show_overlays`, `DvrExportFormat`, `DvrExportOptions`)
  - `crates/versyxdesk-core/src/store/config.rs` (`set_show_overlays`)
  - `crates/versyxdesk-core/src/desktop/session_manager.rs` (populate `desktop_width`/`desktop_height`/`highlight` on timeline capture; bump thumbnail max width to `640px` Q76; expose `timeline_export_snapshot`)
  - `crates/versyxdesk-core/src/desktop/dvr_export.rs` *(new)* — Animated WebP (`VP8X`/`ANIM`/`ANMF`), Animated GIF, `RgbaCanvas` click/drag/HUD renderer, sanitized Markdown audit generator, atomic write helper
  - `crates/versyxdesk-core/src/desktop/mod.rs`
  - `crates/versyxdesk-core/src/server/sessions.rs` (`POST /api/sessions/{id}/timeline/export` with single-flight semaphore + validation)
  - `crates/versyxdesk-core/tests/engine_tests.rs` (WebP container validity & roundtrip decode, GIF header/frame count, click/drag pixel rendering, Markdown sanitization/redaction, REST `200`/`400`/`404`/`403` tests)
- **Verification & Review Gate #1:** `cargo check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` + independent `review-versyxdesk-pr` subagent → fix all findings before Phase 2.

### Phase 2 — Interactive Viewport Drawing & Overlays (`versyxdesk-app`)
- **Files:**
  - `crates/versyxdesk-app/src/state.rs` (`ViewportDrawTarget`, `ViewportDrawState`, `show_overlays`, `hovered_overlay`, `normalize_drag_rect`, enter/update/commit/cancel draw mode, edit existing region/zone, global `Esc` cancellation, session-switch reset)
  - `crates/versyxdesk-app/src/viewport.rs` (translucent Saved Regions + Protected Zones overlay rendering, live rubber-band drag box + corner handles + dimensions pill, mouse/wheel interception in draw mode, floating Draw Mode HUD & Save/Redraw/Cancel confirmation bar)
  - `crates/versyxdesk-app/src/topbar.rs` (compact **`Zones`** overlay toggle + quick-draw popover next to `Grid`)
  - `crates/versyxdesk-app/src/sidebar/controls_tab.rs` (**Draw on Screen** buttons, **Show Overlays** toggle, **Edit / Redraw** action on each Saved Region & Protected Zone row, hover-to-highlight binding)
  - Unit tests in `viewport.rs` / `state.rs` for `normalize_drag_rect` (all 4 drag quadrants, out-of-bounds clamping, minimum size rejection, scale coordinate round-trips across `Fit`/`Fill`/`1:1`)
- **Verification & Review Gate #2:** `cargo check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` + independent `review-versyxdesk-pr` subagent → fix all findings before Phase 3.

### Phase 3 — DVR Replay Export UI & Manual Snapshots (`versyxdesk-app`)
- **Files:**
  - `crates/versyxdesk-app/src/state.rs` (`dvr_export_popover_open`, `dvr_export_format`, `dvr_export_delay_ms`, `dvr_export_highlights`, `dvr_export_hud`, `dvr_export_redact_text`, `dvr_export_include_markdown`, `dvr_exporting` busy guard, `capture_manual_dvr_snapshot`, `export_dvr_replay` using GPUI `prompt_for_new_path` + `background_executor` + atomic write + optional `.md` sidecar)
  - `crates/versyxdesk-app/src/sidebar/dvr_tab.rs` (**`+ Snap`** button, **`Export`** button & compact inline export drawer/card with format pills, frame pace selector, highlight/HUD/redaction checkboxes, progress indicator, and click-coordinate badge display on DVR frames)
  - Unit tests for export filename sanitization, paired Markdown sidecar naming, and DVR export state transitions
- **Verification & Review Gate #3:** `cargo check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` + independent `review-versyxdesk-pr` subagent → fix all findings before Phase 4.

### Phase 4 — Docs, Full-Diff Security & PR Audit, and Isolated Live Windows QA
- **Docs:** Update `docs/ROADMAP.md` (`[~]` for Milestone #5), `docs/ARCHITECTURE.md`, `docs/AGENT-API.md` (document `POST /api/sessions/{id}/timeline/export`), `README.md`, and `AGENTS.md`.
- **Audits:** Independent full-diff `review-versyxdesk-pr` + 3-boundary `security-audit-versyxdesk` audit → fix every finding.
- **Live Isolated QA (`VERSYXDESK_DATA_DIR=$env:TEMP\...`, `VERSYXDESK_PORT=4693`):**
  - Launch `versyxdesk.exe`, connect to the built-in Windows 11 Sandbox, test `Fit`/`Fill`/`1:1` overlay alignment, interactive drag-drawing & editing of Saved Regions and Protected Zones, `Esc` cancellation, and verifying zero leaked remote clicks during draw.
  - Capture DVR frames + actions, export real `.webp`, `.gif`, and `.md` audit files via both UI and `POST /api/sessions/{id}/timeline/export`, verify binary headers/frame decoding/markdown sanitization, and inspect borderless visual QA captures.
- **Commit:** Clean commit on `develop` (leaving version bump to `/release-versyxdesk`).

---

## Quick Decision Check
1. **Export Formats:** Pure-Rust **Animated WebP** (default, full 24-bit crisp UI), **Animated GIF** (universal fallback), and **Markdown Audit Summary** (standalone or automatic paired `.md` sidecar) — zero external dependencies and zero `ffmpeg.exe` needed. Does that cover everything you want for DVR replay export, or would you also like optional local `ffmpeg` MP4 export if installed on `PATH`?
2. **Overlay Colors:** Sky-blue translucent fill for **Saved Regions** and amber/rose translucent fill for **Protected No-Click Zones** (distinct from the emerald AI cursor reticle). Good with that palette?
