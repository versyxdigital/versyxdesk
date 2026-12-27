# Milestone 7 Implementation Plan — AI Co-Pilot Visual Trust, Workflows & Multi-Host MCP

**Target release:** `v0.1.15` (develop on branch `develop`; keep `Cargo.toml` at `0.1.14` until `/release-versyxdesk`)
**Roadmap section:** `docs/ROADMAP.md` §7 — *AI Co-Pilot Visual Trust, Workflows & Multi-Host MCP*
**Target crates:** `versyxdesk-core`, `versyxdesk-app`
**Mandatory quality gate:** Every phase concludes with `cargo check`, `cargo test`, `cargo clippy -- -D warnings`, and an independent read-only `review-versyxdesk-pr` subagent pass. **All** blockers, warnings, suggestions, and nits are resolved before moving to the next phase.

---

## Architecture Overview

```mermaid
flowchart LR
    subgraph "Phase 1 · Ghost Action Preview"
        A1["AgentRunner\n(AwaitingApproval)"] --> V1["Viewport Ghost Overlay\n(Click · Drag · Scroll · Keys/Text)"]
        M1["McpActivityRecord\n(+ sanitized preview action)"] --> V1
    end

    subgraph "Phase 2 · Playbooks & MCP Prompts"
        P1["AppConfig.playbooks\n+ Built-in Recipes"] --> P2["Template Engine\n({{param}} single-pass)"]
        P2 --> P3["REST /api/playbooks\n+ Agent Tab Library"]
        P2 --> P4["MCP prompts/list\n& prompts/get"]
    end

    subgraph "Phase 3 · Multi-Host MCP & Resources"
        O1["3 New Orchestration Tools\nlist_hosts · list_sessions · connect_host"] --> SM["SessionManager\n(Multi-Session)"]
        R1["MCP resources/list\ntemplates/list · read (+ subscribe)"] --> SM
        R1 --> CS["ConfigStore\n(HostPublicConfig only)"]
    end
```

---

## Phase 1 — Ghost Action Preview Before Approval (Co-Pilot & MCP Gate)

### Goal
Replace the transient 2.4 s pointer-only preview with a persistent, authoritative **Ghost Action Preview** rendered directly onto the live remote desktop viewport whenever either a Co-Pilot agent step (`AgentRunStatus::AwaitingApproval`) or an external MCP tool call (`McpActivityStatus::AwaitingApproval`, including individual steps of `desktop_action_sequence`) is awaiting human approval.

### Concrete Changes

1. **Core preview payload (`crates/versyxdesk-core/src/types.rs`, `crates/versyxdesk-core/src/desktop/session_manager.rs`):**
   - Add `#[serde(default, skip_serializing_if = "Option::is_none")] pub action: Option<DesktopAction>` to `McpActivityRecord`.
   - Add a pure helper `sanitize_action_for_preview(action: &DesktopAction) -> DesktopAction` that preserves exact coordinates, drag endpoints, scroll deltas, buttons, keys, and hotkeys while capping `TypeText.text` and `ClipboardSet.text` at 240 Unicode chars (`… (+N chars)`) so large pastes never bloat WebSocket frames or UI state.
   - Populate `activity.action` in `DesktopSession::track_mcp_call` and inside `DesktopSession::execute_action_sequence` when prompting for per-step MCP approval.
   - Emit `broadcast_cursor` with `from_x`/`from_y` for `DesktopAction::Drag` in `AgentRunner` and `request_mcp_human_approval` so external WebSocket listeners also receive drag coordinates.

2. **Viewport Ghost Overlay (`crates/versyxdesk-app/src/viewport.rs`):**
   - Derive the authoritative pending preview action from the active session's `awaiting_agent` step (`run.pending_approval_step_id` → `step.action`) first, falling back to `pending_mcp.action` (matching the existing bottom-banner priority order).
   - Suppress the transient `wb.agent_cursor` reticle while a Ghost Action Preview is active so reticles never double-render.
   - Paint the Ghost Action Preview directly in `frame_box`'s exact `(tf.scale_x, tf.scale_y)` coordinate space (and on the active monitor tile inside `render_side_by_side_stage` when Side-by-Side multi-monitor mode is active) using `gpui::canvas` + `PathBuilder` + clamped monochrome/amber badges:
     - **Click / DoubleClick / RightClick / MoveMouse:** Concentric amber target reticle + crosshair lines centered at `(x, y)` with badge (`CLICK`, `2× CLICK`, `R-CLICK`, `MOVE`) and clamped `(x, y)` coordinate readout.
     - **Drag:** Origin anchor circle `(from_x, from_y)`, dashed amber vector path, triangular arrowhead at `(to_x, to_y)`, and clamped `DRAG (x1,y1) → (x2,y2)` pill.
     - **Scroll:** Amber ring at `(x, y)` with directional indicator (`↑` / `↓` / `←` / `→`) and `SCROLL` delta pill.
     - **TypeText / Paste / PressKey / Hotkey / ClipboardSet:** Crisp non-occluding floating preview card docked near top-center of the viewport canvas showing the action badge (`TYPE`, `PASTE`, `KEY`, `HOTKEY`, `CLIPBOARD`), keycap pills (`Ctrl` + `S`) or monospace text preview, and an amber `⏎ SUBMIT` warning chip whenever `submit == Some(true)` or embedded Enter newlines are present.
     - **Protected Zone Intersection Hint:** If a pending spatial action or drag endpoint falls inside a configured `ProtectedZone`, highlight the ghost badge in rose (`⊘ Protected Zone`).
   - Keep zero VRAM / repaint impact on `DesktopFrameView` (Ghost Overlay renders in `viewport.rs` chrome layer only when `AwaitingApproval`, vanishing immediately on Approve/Deny/Reject/Stop).

3. **Tests & Verification (Phase 1):**
   - Unit tests for `sanitize_action_for_preview` (truncation, UTF-8 multi-byte safety, coordinate preservation) and Ghost Preview geometry/clamping/protected-zone hit helper functions.
   - Integration test verifying `McpActivityRecord.action` is populated during `ConfirmAll` / `ConfirmSubmit` gating for single actions and `desktop_action_sequence`.
   - Run `cargo check`, `cargo test`, `cargo clippy -- -D warnings`, and invoke an independent read-only `review-versyxdesk-pr` subagent; fix every finding before Phase 2.

---

## Phase 2 — Playbooks, Reusable Agent Workflows & Prompt Library

### Goal
Allow users to create, save, organize (global or per-host), parameterize (`{{var}}`), and 1-click launch reusable **AI Prompt** and **Deterministic Action Sequence** playbooks from the Agent sidebar, REST API, and MCP `prompts/list` / `prompts/get`.

### Concrete Changes

1. **Types & Playbook Engine (`crates/versyxdesk-core/src/types.rs`, new `crates/versyxdesk-core/src/playbooks.rs`):**
   - Define `Playbook`, `PlaybookKind` (`Prompt { prompt, autonomy_mode, max_steps }` | `ActionSequence { steps: Vec<ActionSequenceStepInput>, pause_before_submit, settle_ms }`), `PlaybookParam { name, label, description, default_value, required, secret }`, and `UpsertPlaybookInput`.
   - Add `#[serde(default)] pub playbooks: Vec<Playbook>` to `AppConfig` and `SanitizedConfig` (100% backward-compatible with existing `config.json`).
   - Ship 4 built-in starter playbooks (`builtin: true`, dynamically merged at read time so they stay fresh without mutating user `config.json` unless copied/edited), upgrading the 4 hardcoded `QUICK_RECIPES` in `agent_tab.rs`.
   - Implement strict single-pass `{{param}}` template interpolation (no recursive re-expansion; safe across both prompt strings and JSON string values inside `ActionSequenceStepInput` args/arguments/extra), validation (`is_valid_playbook_id`, param name `[a-zA-Z0-9_-]{1,48}`, max 128 playbooks, max 8 sequence steps, max 16 KB prompt), and secret-param hygiene (never persist `default_value` for `secret: true` params; mask secret values in run summaries/logs).

2. **Persistence (`crates/versyxdesk-core/src/store/config.rs`):**
   - Add `list_playbooks(host_id: Option<&str>)`, `get_playbook(id)`, `upsert_playbook(input)`, and `delete_playbook(id)` backed by `save_locked` (`atomic_write_bytes` + `restrict_path_to_owner`).
   - When a saved host is deleted via `delete_host`, detach or prune host-scoped playbooks cleanly (no dangling `host_id` references).

3. **REST API (`crates/versyxdesk-core/src/server/playbooks.rs`, `server/mod.rs`):**
   - `GET /api/playbooks?hostId=...` — list built-in + saved playbooks (filtered to global + matching `hostId` when supplied).
   - `POST /api/playbooks` — create user playbook.
   - `GET /api/playbooks/{id}`, `PUT /api/playbooks/{id}`, `DELETE /api/playbooks/{id}` — read/update/delete user playbooks (reject mutating built-in IDs with `400 Bad Request`).
   - `POST /api/playbooks/{id}/run` — interpolate parameters and either launch an `AgentRunner` run (`Prompt`) or execute `DesktopSession::execute_action_sequence` (`ActionSequence`).

4. **MCP Prompts (`crates/versyxdesk-core/src/mcp/mod.rs`):**
   - Advertise `"prompts": { "listChanged": false }` in `initialize` capabilities.
   - Implement `prompts/list` returning all global + saved playbooks with `name`, `description`, and `arguments` metadata.
   - Implement `prompts/get` validating `name` & required `arguments`, rendering the interpolated prompt text (or structured step plan + `desktop_action_sequence` payload for `ActionSequence` playbooks) in standard MCP `messages: [{ role: "user", content: { type: "text", text } }]` format.

5. **GPUI Agent Tab Playbooks UI (`crates/versyxdesk-app/src/sidebar/agent_tab.rs`, `crates/versyxdesk-app/src/state.rs`):**
   - Replace the empty-state-only `QUICK_RECIPES` block with a compact, always-accessible **Playbooks** section in the Agent tab (expanded in empty state, collapsible header pill when runs exist) with:
     - Scope toggle (`This Host` / `All`) + `+ New` button.
     - Inline **Playbook Editor** (Title, Description, Scope: Global vs Active Host, Kind: AI Prompt vs Action Sequence JSON, `{{param}}` auto-extraction & parameter rows, Save / Delete / Cancel) strictly following `AGENTS.md` GPUI input invariants (`theme::styled_textarea`, `<Input as gpui::Styled>::h(...)`, no `.border_color()` on `Input`, `Display::Flex` wrappers).
     - **1-Click Run & Parameter Runner:** Zero-param playbooks execute immediately; parameterized playbooks expand an inline parameter fill form (with masked password-style inputs for `secret: true`) before running.
     - **"Save as Playbook"** action button on the composer / completed runs to capture any working prompt in one click.

6. **Tests & Verification (Phase 2):**
   - Unit tests for single-pass `{{param}}` substitution (including injection/recursive-placeholder safety), missing required param rejection, secret param masking, ConfigStore atomic persistence, and host-deletion cleanup.
   - Integration tests for `/api/playbooks` CRUD + run and MCP `prompts/list` + `prompts/get` (valid, missing required arg, unknown prompt).
   - Run `cargo check`, `cargo test`, `cargo clippy -- -D warnings`, and invoke an independent read-only `review-versyxdesk-pr` subagent; fix every finding before Phase 3.

---

## Phase 3 — Multi-Host MCP Orchestration & MCP Resources

### Goal
Enable external MCP orchestrators (Claude Code, Codex, Cursor, Antigravity, custom agents) to discover saved hosts, inspect active sessions, connect to multiple Windows PCs from a cold start, and read (and optionally subscribe to) structured MCP resources for session metadata, action logs, clipboards, and live snapshots.

### Concrete Changes

1. **3 New Multi-Host MCP Tools (`crates/versyxdesk-core/src/mcp/mod.rs` — 17 → 20 tools):**
   Executed **before** `resolve_session` in `execute_mcp_tool` so cold-start orchestrators work with zero open sessions:
   - `desktop_list_hosts`: Returns sanitized `HostPublicConfig` list (`CONFIG_STORE.list_public_hosts()`, strictly zero secrets/passwords/tokens), active session IDs bound to each host, and whether Sandbox mode is enabled.
   - `desktop_list_sessions`: Returns all live sessions from `SESSION_MANAGER.list_sessions()` with `id`, `hostId`, `hostName`, `protocol`, `status`, dimensions, monitor list, `controlMode`, `mcpApprovalMode`, and `isActive`.
   - `desktop_connect_host`: Connects to a **saved** host by `hostId` (or unique `hostName` match against `CONFIG_STORE` — never accepts arbitrary hostnames, IPs, ports, or credentials to eliminate SSRF). Supports `reuseExisting` (default `true`), `activate` (default `true`), and `waitMs` (default `5000`, clamped `0..=15000`) so the tool returns a ready `sessionId` + dimensions once the first frame arrives (or clean status on timeout), while enforcing `MAX_CONCURRENT_SESSIONS` and the confirmed connection policy.

2. **MCP Resources (`crates/versyxdesk-core/src/mcp/mod.rs`, `crates/versyxdesk-core/src/server/mod.rs`):**
   - Advertise `"resources"` capability in `initialize`.
   - Implement `resources/list`:
     - `versyxdesk://hosts` (`application/json`) — sanitized saved hosts
     - `versyxdesk://sessions` (`application/json`) — active sessions list
     - Per active session `{sessionId}`:
       - `versyxdesk://sessions/{sessionId}/info` (`application/json`) — metadata, monitors, saved regions, guardrails
       - `versyxdesk://sessions/{sessionId}/actions` (`application/json`) — recent recorded desktop actions & MCP activity log
       - `versyxdesk://sessions/{sessionId}/screenshot` (`image/png`, base64 `blob`) — live PNG snapshot via `watch::Sender` (headless-compatible)
       - `versyxdesk://sessions/{sessionId}/clipboard` (`text/plain`) — current remote clipboard text
   - Implement `resources/templates/list` advertising RFC 6570 URI templates (`versyxdesk://sessions/{sessionId}/{info,actions,screenshot,clipboard}`) so clients discover session URIs before any session is open.
   - Implement `resources/read` with strict URI scheme/route validation (returns JSON-RPC `-32002` when a session/resource does not exist; never touches the local filesystem).
   - **Resource Subscriptions (pending Question #2 below):**
     - If **Streamable HTTP SSE** is chosen: add bounded `McpSseRegistry` (`MAX_SSE_SESSIONS = 16`), content-negotiate `GET /mcp` (`Accept: text/event-stream` → SSE stream with `Mcp-Session-Id`; plain `GET /mcp` → existing JSON info payload), wire `DELETE /mcp` to close the SSE session, and implement `resources/subscribe` + `resources/unsubscribe` pushing throttled `notifications/resources/updated` events when subscribed sessions emit updates (preserving `security_guard_middleware` on `GET /mcp` and `DELETE /mcp`).
     - If **Stateless Resources** is chosen: set `"resources": { "subscribe": false, "listChanged": false }` and keep `/mcp` purely stateless.
   - Update `mcp_info_handler` (`GET /mcp` JSON) to report `tools` (20), `prompts`, and `resources` capabilities.
   - Ensure `workbench` UI (`state.rs`) picks up sessions spawned externally via `desktop_connect_host` cleanly (visible in the Session Tab bar and Mission Control on the next snapshot tick!).

3. **Tests & Verification (Phase 3):**
   - Integration tests covering:
     - Cold-start MCP flow: `desktop_list_hosts` (asserting zero leaked passwords/tokens) → `desktop_connect_host` (Sandbox host + `reuseExisting` idempotency + unknown host rejection) → `desktop_list_sessions` → targeting explicit `sessionId` across 2 concurrent sessions.
     - `resources/list`, `resources/templates/list`, `resources/read` for all 6 URI patterns + invalid scheme / unknown session `-32002` error handling.
     - (If SSE enabled) `GET /mcp` SSE stream + `resources/subscribe` → `notifications/resources/updated` delivery + `DELETE /mcp` cleanup + session cap enforcement.
   - Run `cargo check`, `cargo test`, `cargo clippy -- -D warnings`, and invoke an independent read-only `review-versyxdesk-pr` subagent; fix every finding before Phase 4.

---

## Phase 4 — Documentation, Full-Diff Security & PR Audit, and Isolated Live QA

### Goal
Sync all repository documentation, verify security across all 3 trust boundaries, and perform a clean isolated Windows live verification.

### Concrete Changes
1. **Docs updates:**
   - [docs/AGENT-API.md](../../../docs/AGENT-API.md): Document all 20 MCP tools, MCP Prompts (`prompts/list`, `prompts/get`), MCP Resources (`resources/*`), Playbooks REST API (`/api/playbooks`), and Ghost Action Preview behavior.
   - [docs/ARCHITECTURE.md](../../../docs/ARCHITECTURE.md) & [AGENTS.md](../../../AGENTS.md): Update tool count (17 → 20), `playbooks.rs`, and MCP resource/prompt capabilities.
   - [docs/UI-GUIDE.md](../../../docs/UI-GUIDE.md): Document Ghost Action Preview overlay geometry & Playbooks sidebar component conventions.
   - [docs/ROADMAP.md](../../../docs/ROADMAP.md): Mark Milestone 7 items `[x]` *(v0.1.15)* once verified.
2. **Independent Full-Diff Audit (`main...HEAD`):**
   - Invoke an independent read-only subagent running **both** `review-versyxdesk-pr` and `security-audit-versyxdesk` across `main...HEAD`. Fix **all** blockers, warnings, suggestions, and nits, then re-verify clean.
3. **Isolated Live Windows Smoke Test (`smoke-test-versyxdesk`):**
   - Launch `versyxdesk` with isolated `$env:VERSYXDESK_DATA_DIR` and `$env:VERSYXDESK_PORT = "4690"`.
   - Verify Ghost Action Preview in Windows Sandbox for Co-Pilot (`Confirm`) and MCP (`ConfirmAll`) across click, drag, and text/hotkey actions (in `Fit`, `Fill`, and `1:1`).
   - Verify Playbook creation, `{{param}}` fill form, 1-click launch, and MCP `prompts/list` + `prompts/get`.
   - Verify cold-start multi-host MCP orchestration (`desktop_list_hosts`, `desktop_connect_host`, `desktop_list_sessions`, `resources/read`) and confirm zero `RefCell` panics or console errors.

---

## Open Design Questions (Before Implementation)

Please confirm your preferences on these 3 design choices before Phase 1 starts:

1. **`desktop_connect_host` policy:** Should `desktop_connect_host` connect directly to any already-saved host (reusing an existing session by default, never accepting arbitrary unsaved host/IP/credentials, capped by `MAX_CONCURRENT_SESSIONS`), or should it also require a per-host/global opt-in toggle?
2. **MCP Resource Subscriptions transport:** Should we implement full Streamable HTTP SSE (`GET /mcp` with `Accept: text/event-stream` + `Mcp-Session-Id` + `resources/subscribe` pushing `notifications/resources/updated`), or keep `/mcp` stateless with `resources/list`, `resources/templates/list`, and `resources/read` (`subscribe: false`)?
3. **Action Sequence Playbooks from the Agent tab:** When a user clicks **Run** on a deterministic Action Sequence playbook directly in the Agent tab, should it execute with `ActionSource::Human` (honoring host `guardrails` / `pause_before_submit`, no double confirmation popup since the user explicitly clicked Run) or route through the Co-Pilot `Confirm` gate step-by-step?
