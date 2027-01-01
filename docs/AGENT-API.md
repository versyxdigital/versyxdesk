# VersyxDesk Agent & MCP API Guide

This guide is for **AI agents** and **developers building agent integrations** that operate remote Windows desktops through a running **VersyxDesk** instance (`versyxdesk.exe` or headless `versyxdesk-server.exe`).

By default, VersyxDesk serves its local control plane at **`http://127.0.0.1:4680`** (strictly loopback-only):
- **Streamable HTTP MCP server:** `http://127.0.0.1:4680/mcp` (JSON-RPC 2.0 over `POST`, discovery JSON / SSE resource notifications over `GET` with `Accept: text/event-stream`, session teardown over `DELETE`; server name `versyxdesk`, **25 tools**, **MCP Prompts** backed by Playbooks, and **MCP Resources** with live SSE subscriptions)
- **REST API:** `http://127.0.0.1:4680/api/*`
- **WebSockets:** `ws://127.0.0.1:4680/ws/events` (telemetry, DVR, agent & MCP gate events) and `/ws/stream`
- **Opt-In Mobile AI Co-Pilot Companion Bridge:** Disabled by default (`enabled: false`, separate TLS 1.3 listener defaulting to `127.0.0.1:4686` — see [§6](#6-opt-in-mobile-ai-co-pilot-companion-bridge-authenticated-tls-13)); never weakens `127.0.0.1:4680`'s loopback `security_guard_middleware`.

---

## 1. Connecting an External MCP Client

Start `versyxdesk.exe` (or `versyxdesk-server.exe`) and connect to a host or launch the built-in Windows 11 Sandbox (`sandbox-win11`).

### Generic Streamable HTTP MCP Config (`mcp_config.json` / Antigravity / Cursor / VS Code)

```json
{
  "mcpServers": {
    "versyxdesk": {
      "url": "http://127.0.0.1:4680/mcp"
    }
  }
}
```

### Claude Code / OpenAI Codex CLI

```powershell
# Claude Code
claude mcp add --transport http versyxdesk http://127.0.0.1:4680/mcp

# OpenAI Codex CLI (non-interactive)
codex exec -c mcp_servers.versyxdesk.url="http://127.0.0.1:4680/mcp" \
           -c mcp_servers.versyxdesk.default_tools_approval_mode="approve" -
```

### Targeting a Specific Session

When multiple sessions are open, pass either:
- The HTTP header `x-versyxdesk-session: <session-id>`, or
- The `"sessionId": "<session-id>"` argument on any MCP tool call.

If omitted, VersyxDesk targets the most recently active session automatically.

### Security Guardrails on the Control Plane

`security_guard_middleware` (`crates/versyxdesk-core/src/server/mod.rs`) protects all `/api/*`, `/mcp`, and `/ws/*` routes:
- **DNS rebinding protection:** Only `localhost`, `127.0.0.1`, `[::1]`, or hosts listed in `VERSYXDESK_ALLOWED_HOSTS` are accepted in the `Host` header.
- **Cross-site protection:** Mutating HTTP requests (`POST`/`PUT`/`DELETE`/`PATCH`), WebSocket upgrades, and `GET /mcp` SSE streams (`Accept: text/event-stream`) reject non-loopback `Origin` headers.
- **Optional bearer auth:** If `VERSYXDESK_API_TOKEN` is set in the environment, every request (except `/api/health`) must supply `Authorization: Bearer <token>` (verified in constant time).
- **Fail-closed Security Vault lock gate (`423 Locked`):** When the user enables Windows Hello or Master Passphrase lock and the Security Vault is locked, every `/api/*` route (except `/api/health`), `/mcp`, and `/ws/*` immediately returns `423 Locked` with `{ "vaultLocked": true }` while decrypted secrets stay wiped from RAM.

---

## 2. Recommended Agent Workflow (Best Practices)

Follow this loop for fast, reliable, low-token remote desktop operation:

1. **Cold-start multi-host orchestration:** With zero open sessions, call `desktop_list_hosts` to discover sanitized saved Windows hosts (and existing session bindings), `desktop_connect_host` (`hostId` or unique `hostName`) to connect or reuse a live session, and `desktop_list_sessions` to coordinate explicit `sessionId` targets across multiple PCs.
2. **Orient first:** Call `desktop_info` (or read `versyxdesk://sessions/{sessionId}/info`) to check session dimensions, control mode (`human`/`copilot`/`autonomous`/`watch`), MCP approval mode, UI Automation availability (`uiAutomationSupported` / `uiAutomationAllowed`), and saved named regions.
3. **Inspect & act semantically first (`desktop_inspect_ui`, `desktop_click_element`, `desktop_type_element`):** Call `desktop_inspect_ui` to retrieve the live Windows UI Automation tree (buttons, inputs, labels, menus, focus/checked/expanded states, `nodeId`, and exact click centers `cx, cy`) — with automatic local offline Windows OCR fallback (`Windows.Media.Ocr`) for RDP, VNC, legacy hosts, and DirectX/WebGL/canvas apps. Then target controls directly via `desktop_click_element` or `desktop_type_element` (resolving live right before input so layout shifts don't misclick). Password field values and typed password inputs are unconditionally redacted.
4. **Capture with grid when needed:** Call `desktop_screenshot` with `withGrid: true` (default) to visually verify layout or inspect non-UIA graphics at native desktop pixel coordinates (`gridStep: 100`). Never guess click coordinates blindly.
5. **Zoom in 1:1 on dense UI:** Pass `region: { x, y, width, height }` (or a saved `regionName`) without `maxWidth` to inspect crisp native-resolution text, tables, or small buttons. Save recurring UI areas with `desktop_regions` (`action: "save"`).
6. **Prefer `desktop_paste` over typing for multi-line text:** `desktop_paste` writes directly via clipboard + `Ctrl+V` (with optional `restoreClipboard: true`) and preserves Unicode cleanly. When using `desktop_type`, note that `newlineMode` defaults to `"shift_enter"` so chat apps don't submit prematurely.
7. **Batch deterministic UI steps:** Use `desktop_action_sequence` (1–8 steps in a single round-trip) with `pauseBeforeSubmit: true` (default) to click, paste, and get a checkpoint screenshot before submitting a form or command.
8. **Wait on visuals, not arbitrary sleeps:** Use `desktop_wait_for_change` (`mode: "change"` or `"change_then_settle"`, `ignoreCaret: true` by default) to detect when an app finishes loading or stops streaming output.
9. **Respect human control & guardrails:** If a tool returns a guardrail block (e.g., `win+l` or a protected click zone) or an MCP Co-Pilot denial, stop and report clearly rather than retrying around it.

---

## 3. Complete MCP Tool Reference (25 Tools)

Defined in `crates/versyxdesk-core/src/mcp/mod.rs` (with Streamable HTTP SSE & Resource Subscriptions in `crates/versyxdesk-core/src/mcp/sse.rs`). All coordinates are in **native remote desktop pixels** (`(0, 0)` = top-left).

### Multi-Host Orchestration Tools (Work From Cold Start — Zero Open Sessions Required)

| Tool | Required Args | Optional Args & Notes |
| :--- | :--- | :--- |
| `desktop_list_hosts` | *(none)* | `protocol` (`"native"` \| `"rdp"` \| `"vnc"` \| `"sandbox"`). Returns sanitized `HostPublicConfig` list (zero passwords, access tokens, or credentials), `activeSessionIds` / `connectedSessionCount` per host, `sandboxEnabled`, `activeSessionId`, and `maxConcurrentSessions`. |
| `desktop_list_sessions` | *(none)* | `hostId`. Lists all live remote desktop sessions across connected hosts with `isActive`, connection state, dimensions, monitors, `controlMode`, `mcpApprovalMode`, and `activeSessionId`. |
| `desktop_connect_host` | `hostId` or `hostName` | `reuseExisting` (default `true`), `activate` (default `true`), `waitMs` (`0..=15000`, default `5000`), `width` (`640..=4096`), `height` (`480..=2160`). **Strict SSRF boundary (`additionalProperties: false`):** connects only to already-saved hosts in `ConfigStore` (never accepts arbitrary hostnames, IPs, ports, or credentials), respects `ui.show_sandbox`, obeys host Attended "Knock to Connect" approval (`require_approval_to_connect`, zero bypass), enforces `MAX_CONCURRENT_SESSIONS` (16), defers activation until liveness is verified, and cleans up failed initial sessions automatically. |

### Session Control & Inspection Tools (Target Active Session or Explicit `sessionId`)

| Tool | Required Args | Optional Args & Notes |
| :--- | :--- | :--- |
| `desktop_info` | *(none)* | `sessionId`. Returns active session metadata (including post-auth `hostVersion`, audio stream status, `clipboardImageSupported`/`clipboardImage`, live `telemetry`, `uiAutomationSupported`/`uiAutomationAllowed`, `videoCodecSupported`/`videoCodec`, `displayResizeSupported`/`displayResizeAllowed`/`headlessDisplay`, `privacyCurtainSupported`/`privacyCurtainAllowed`/`privacyCurtainActive`, `approvalPending`, `reconnect` status, and cooperative `inputEpoch` / `frameSeq`), dimensions, control mode, MCP approval mode, saved regions, and recent recorded actions. |
| `desktop_screenshot` | *(none)* | `sessionId`, `withGrid` (default `true`), `gridStep` (`50..400`, default `100`), `maxWidth`, `region` (`{x,y,width,height}`), `regionName`. Waits up to `1500 ms` for any active cooperative `input_lease` to settle before capture and returns PNG image content + metadata including `inputEpoch` and `frameSeq` (derived atomically from the exact encoded frame). |
| `desktop_inspect_ui` | *(none)* | **Read-only** (bypasses Co-Pilot approval gates). `sessionId`, `scope` (`"foreground"` default \| `"desktop"` \| `"point"`), `maxDepth` (`1..12`, default `6`), `maxNodes` (`1..600`, default `250`), `includeOffscreen` (default `false`), `pointX`, `pointY`, `region`, `regionName`, `ocrFallback` (`"auto"` default \| `"always"` \| `"off"`), `ocrIncludeWords` (default `false`), `filterText`, `roles` (`string[]`). Waits for any active cooperative `input_lease` to settle before inspecting and returns semantic UI nodes with exact click centers `(cx, cy)`, `inputEpoch`, and `frameSeq` + optional local offline Windows OCR lines; password values are unconditionally redacted. |
| `desktop_click_element` | At least one of `nodeId`, `role`, `name`, `automationId`, or (`fallbackX`+`fallbackY`) | Semantic UI click resolved live against Windows UI Automation (with optional local Windows OCR and explicit coordinate fallback) right before clicking. Optional: `sessionId`, `matchMode` (`"contains"` default \| `"exact"` \| `"starts_with"`), `index`, `scope` (`"foreground"` \| `"desktop"`), `region`, `regionName`, `ocrFallback` (`"auto"` \| `"always"` \| `"off"`), `button` (`"left"` \| `"right"` \| `"middle"`), `doubleClick` (bool), `fallbackX`, `fallbackY`, plus cooperative options (`expectedInputEpoch`, `agentLabel`, `workspaceRegion`). Enforces Protected Zones and `workspaceRegion` (including after Co-Pilot approval re-verification), renders Ghost Action Preview bounding boxes, and returns updated `inputEpoch` & `frameSeq`. |
| `desktop_type_element` | `text` + semantic selector (same as `desktop_click_element`) | Semantic UI focus-and-type resolved live right before clicking and typing into an input control. Optional: `sessionId`, `clearFirst` (bool — `Ctrl+A` + `Backspace` before typing), `submit` (bool), `newlineMode` (`"shift_enter"` \| `"enter"`), `method` (`"keys"` \| `"paste"`), `restoreClipboard` (bool), plus all selector fields and cooperative options (`expectedInputEpoch`, `agentLabel`, `workspaceRegion`). Unconditionally redacts password/PIN fields across HUD, preview, MCP feed, and DVR, and returns updated `inputEpoch` & `frameSeq`. |
| `desktop_wait_for_change` | *(none)* | `sessionId`, `mode` (`"change"` \| `"change_then_settle"`), `region`, `regionName`, `timeoutMs`, `settleMs`, `pollIntervalMs`, `pixelDeltaThreshold`, `minChangedPixels`, `minChangePercent`, `ignoreCaret` (default `true`), `withGrid`, `screenshotScope` (`"region"` \| `"full"`), `maxWidth`. Returns paired `inputEpoch` and `frameSeq` matching the checkpoint snapshot. |
| `desktop_action_sequence` | `steps` (1–8 items) | `sessionId`, `pauseBeforeSubmit` (default `true`), `settleMs`, `checkpointWithGrid`, `checkpointRegion`, `checkpointRegionName`, `checkpointMaxWidth`, plus cooperative options (`expectedInputEpoch`, `agentLabel`, `workspaceRegion`). Stops immediately on error, stale epoch, `workspaceRegion` violation, or guardrail block and returns a final checkpoint PNG with paired `inputEpoch` and `frameSeq`. |
| `desktop_regions` | `action` (`list` \| `save` \| `delete`) | `sessionId`, `name`, `description`, `x`, `y`, `width`, `height`. Persisted per host in `config.json`. |
| `desktop_files` | `action` (`list` \| `write` \| `read`) | `sessionId`, `filename`, `content`, `encoding` (`"utf8"` \| `"base64"`). Max `25 MiB`; path traversal blocked. On Versyx Native sessions, `write` pushes directly to `Desktop\VersyxDesk Transfers` on the host. |
| `desktop_click` | `x`, `y` | `sessionId`, `button` (`"left"` \| `"right"` \| `"middle"`), plus cooperative options (`expectedInputEpoch`, `agentLabel`, `workspaceRegion`). Subject to protected-zone guardrails; returns updated `inputEpoch` & `frameSeq`. |
| `desktop_double_click` | `x`, `y` | `sessionId`, plus cooperative options (`expectedInputEpoch`, `agentLabel`, `workspaceRegion`). Returns updated `inputEpoch` & `frameSeq`. |
| `desktop_right_click` | `x`, `y` | `sessionId`, plus cooperative options (`expectedInputEpoch`, `agentLabel`, `workspaceRegion`). Returns updated `inputEpoch` & `frameSeq`. |
| `desktop_drag` | `fromX`, `fromY`, `toX`, `toY` | `sessionId`, plus cooperative options (`expectedInputEpoch`, `agentLabel`, `workspaceRegion`). Guardrails block drags starting in, ending in, or crossing protected zones; returns updated `inputEpoch` & `frameSeq`. |
| `desktop_scroll` | `x`, `y`, `deltaY` | `sessionId`, plus cooperative options (`expectedInputEpoch`, `agentLabel`, `workspaceRegion`). Negative `deltaY` scrolls up; positive scrolls down; returns updated `inputEpoch` & `frameSeq`. |
| `desktop_type` | `text` | `sessionId`, `submit` (bool), `newlineMode` (`"shift_enter"` default \| `"enter"`), `method` (`"keys"` \| `"paste"`), `restoreClipboard` (bool), plus cooperative options (`expectedInputEpoch`, `agentLabel`, `workspaceRegion`). Returns updated `inputEpoch` & `frameSeq`. |
| `desktop_paste` | `text` | `sessionId`, `submit` (bool), `restoreClipboard` (bool), plus cooperative options (`expectedInputEpoch`, `agentLabel`, `workspaceRegion`). Instant Unicode paste via clipboard + `Ctrl+V`; returns updated `inputEpoch` & `frameSeq`. |
| `desktop_press_key` | `key` | `sessionId`, plus cooperative options (`expectedInputEpoch`, `agentLabel`, `workspaceRegion`). Single key name (`Enter`, `Escape`, `Tab`, `Backspace`, `Delete`, `Win`, `F5`, `Up`, `Down`, `Left`, `Right`, etc.); returns updated `inputEpoch` & `frameSeq`. |
| `desktop_hotkey` | `keys` (`string[]`) | `sessionId`, plus cooperative options (`expectedInputEpoch`, `agentLabel`, `workspaceRegion`). E.g. `["win", "r"]`, `["ctrl", "c"]`, `["alt", "f4"]`. Enforces host blocked-hotkey guardrails (`win+l` blocked by default); returns updated `inputEpoch` & `frameSeq`. |
| `desktop_clipboard` | *(none)* | `sessionId`, `text`, plus cooperative options (`expectedInputEpoch`, `agentLabel`, `workspaceRegion`) when setting `text`. Omit `text` to read the synced remote clipboard; pass `text` to write it (returns updated `inputEpoch` & `frameSeq`). |
| `desktop_list_windows` | *(none)* | **Read-only** (bypasses Co-Pilot approval gates). `sessionId`. Lists visible, uncloaked top-level application windows (`hwnd`, `title`, `processName`, bounding `rect`, `focused`, `minimized`) on Windows Sandbox or Versyx Native `v0.1.24+` hosts (zero `Winlogon` exposure), along with `windowControlSupported`, `inputEpoch`, and `frameSeq`. |
| `desktop_focus_window` | `hwnd` (positive integer) | **Mutating** (subject to MCP Co-Pilot approval, FIFO `input_lease`, and host/token `allow_input`). `sessionId`, `expectedInputEpoch`, `agentLabel`. Restores and brings the specified top-level window to the foreground, bumps `inputEpoch`, settles visuals, and returns updated `window`, `inputEpoch`, and `frameSeq`. |
| `desktop_coop_board` | *(none)* | `sessionId`, `action` (`"read"` default \| `"post"` \| `"claim"` \| `"done"`), `agentLabel`, `target` (required for `claim`/`done`, max 80 chars), `text` (required for `post`, max 240 chars), `region` (`{x,y,width,height}`). Reads or updates this session's ephemeral Shared Coordination Board (notes, non-stealable target claims, redacted recent peer actions, plus live `activeAgents` roster snapshot) without acquiring `input_lease`. |

> **Per-Run Local CLI Harness Team Delegation (`desktop_spawn_agents`):** When VersyxDesk launches a lead **Local CLI Harness** (`codex`, `claude`, `agy`, `opencode`, `custom`) in MCP Native mode on a session with `maxAgentsPerSession > 1`, it mints an ephemeral per-run 256-bit loopback grant authenticated via `X-VersyxDesk-Agent-Grant` on `/mcp/agent` (`Codex` via `env_http_headers`, `Claude`/`Antigravity` via owner-ACL config headers — keeping tokens out of process `argv`) or `/mcp/agent/{grant_token}` for URL-only presets (`Opencode`/`Custom`). This dynamically exposes `desktop_spawn_agents` to that live depth-0 lead harness run only while pinning all tools and `versyxdesk://` resources strictly to the owning session (omitting `desktop_list_hosts` and `desktop_connect_host`). Calling `desktop_spawn_agents({ agents: [{ label?, goal, workspaceRegion?, workspaceRegionName?, targetWindow?, targetWindowHwnd?, maxSteps? }] })` launches real concurrent depth-1 VersyxDesk Co-Agents (`Agent 2..8`) in the Active Agents roster while enforcing `maxAgentsPerSession`, `Confirm` Co-Pilot approvals on both spawning and every mutating MCP tool (inherited by children without escalation), server-side `workspaceRegion`/`targetWindow` enforcement, anti-spoofing identity binding, secret-parameter redaction & Ask-mode fail-closed guards, and immediate grant revocation on run finish/stop/Vault lock. External MCP clients connected to `/mcp` (25 tools) and depth-1 child co-agents never see or gain access to `desktop_spawn_agents`.

#### Multi-Agent Screenshot Freshness & Cooperative Options (All 14 Mutating MCP Tools)

When multiple external MCP subagents or built-in agents collaborate on the same live desktop, all mutating MCP tools (`desktop_click`, `desktop_double_click`, `desktop_right_click`, `desktop_drag`, `desktop_scroll`, `desktop_type`, `desktop_paste`, `desktop_press_key`, `desktop_hotkey`, `desktop_clipboard` set, `desktop_click_element`, `desktop_type_element`, `desktop_action_sequence`, and `desktop_focus_window`) share the session's fair FIFO `input_lease` and accept cooperative freshness/identity fields:

- **`expectedInputEpoch` (non-negative integer):** Optimistic concurrency guard matched against the `inputEpoch` returned by `desktop_screenshot`, `desktop_inspect_ui`, `desktop_wait_for_change`, `desktop_action_sequence`, or the previous mutating tool. Verified atomically inside the session's FIFO `input_lease` (including after Co-Pilot approval waits). If a human click/key or peer agent mutated the desktop since that epoch, the call **fails closed without injecting any input or synthetic key-ups**, records an error in the Live MCP Activity feed, and returns `isError: true` with structured JSON:
  ```json
  {
    "ok": false,
    "staleFrame": true,
    "expectedInputEpoch": 12,
    "currentInputEpoch": 14,
    "currentFrameSeq": 87,
    "error": "Desktop state changed since expectedInputEpoch (12 -> 14). Call desktop_screenshot or desktop_inspect_ui to observe the latest frame before retrying."
  }
  ```
- **`agentLabel` (string, up to 40 chars):** Optional sanitized subagent display name (assigned a deterministic 8-color reticle palette color) rendered on live viewport reticles, Ghost Action Preview approval cards, and the Live MCP Activity feed.
- **`workspaceRegion` (`{ x, y, width, height }`):** Optional bounding box in native desktop pixels. Spatial targets (clicks, drags, scrolls, and resolved UIA/OCR elements — re-verified after Co-Pilot approval) outside `workspaceRegion` fail closed with an error before any wire input is sent.

> **Strictly Human-Only Operations (Intentionally Excluded from MCP):**
> Built-in paid agent spawning (`POST /api/agent/run`), Conversation Thread management (`/api/threads*`), Security Vault lock/configuration, `.vxdbackup` encrypted config export/import, Mobile Companion Bridge pairing/revocation/configuration, SSH jump-host probing (`POST /api/hosts/ssh/probe`) and ad-hoc bastion configuration, Host Reachability Probes (`POST /api/hosts/reachability`), Remote Host Self-Updates, Wake-on-LAN, Remote Power Actions (`Lock` / `Sleep` / `Restart`), DVR Replay Export, Zero-Re-Encode Session Video Recording (`/api/sessions/{id}/recording*`), Attended Support (On-Screen Laser/Annotations & Host ↔ Client Chat `/api/sessions/{id}/chat`), Dynamic Display Resolution/DPI Resize, Privacy Curtain Mode, Native Multi-Touch (`0x3F`) & Opt-In Virtual Gamepad (`0x3E`/`0x4C`), Customizable Windows Key Deck management (`/api/key-deck`, `/api/hosts/{id}/key-deck`), Fleet Playbook Dispatch, Visual Region Watchers, and Knock-to-Connect approval are **never exposed as MCP tools** so autonomous AI agents cannot trigger paid model fan-out, exfiltrate credentials/backups, pair mobile devices, probe networks, resize monitors, blank physical screens, lock/reboot machines, trigger binary upgrades, or bypass attended host approval.

### MCP Prompts (`prompts/list`, `prompts/get`)

Every global, host-scoped, and built-in **Playbook** saved in VersyxDesk is automatically exposed via MCP `2024-11-05` Prompts (advertised under `capabilities.prompts` in `initialize` and counted under `"prompts"` in `GET /mcp`):
- **`prompts/list`**: Returns `{ "prompts": [{ "name", "description", "arguments": [{ "name", "description", "required" }] }] }`. Host-scoped playbooks carry `[Host: <name> (<id>)]` in their description; `secret: true` parameters are marked `(secret)` and never store persisted default values.
- **`prompts/get`**: Accepts `{ "name": "<playbook-id>", "arguments": { "<param>": "<value>" } }`. Performs strict single-pass `{{param}}` interpolation (never re-scanning substituted values) and returns `{ "description", "messages": [{ "role": "user", "content": { "type": "text", "text" } }] }`. For `ActionSequence` playbooks, the returned message includes the ready-to-execute `desktop_action_sequence` JSON payload (automatically split into ordered `<= 8`-step batches when a recorded playbook contains 9–24 steps). Unknown prompts, invalid argument types, or missing required arguments return JSON-RPC `-32602`.

### MCP Resources & Streamable HTTP SSE Subscriptions

VersyxDesk advertises `"resources": { "subscribe": true, "listChanged": false }` in `initialize` and supports strict closed-scheme `versyxdesk://` URIs (never accessing the local filesystem; foreign schemes, traversal tokens, or unknown session IDs return JSON-RPC `-32002`):

| Resource URI / Template | MIME Type | Contents |
| :--- | :--- | :--- |
| `versyxdesk://hosts` | `application/json` | Sanitized saved hosts list (zero secrets), `activeSessionIds`, `sandboxEnabled`, and `activeSessionId` |
| `versyxdesk://sessions` | `application/json` | Live remote desktop sessions across all hosts with `isActive` flags |
| `versyxdesk://sessions/{sessionId}/info` | `application/json` | Session metadata, `isActive`, sanitized `host`, `savedRegions`, and `guardrails` |
| `versyxdesk://sessions/{sessionId}/actions` | `application/json` | Bounded tail of recent `recordedActions` (up to 100) and `mcpActivities` (up to 50) |
| `versyxdesk://sessions/{sessionId}/screenshot` | `image/png` | Headless-compatible live PNG snapshot returned as base64 `blob` (max 1280 px wide) |
| `versyxdesk://sessions/{sessionId}/clipboard` | `text/plain` | Current synced plain-text remote clipboard (redacted secret playbook writes are suppressed) |

- **Discovery:** `resources/list` returns both static global URIs plus all 4 per-session URIs for every currently open session; `resources/templates/list` exposes the 4 RFC 6570 `resourceTemplates` even before any session is connected.
- **Streamable HTTP SSE Lifecycle (`GET /mcp` + `Mcp-Session-Id` + `DELETE /mcp`):**
  1. `POST /mcp` with `"method": "initialize"` allocates a random 128-bit `Mcp-Session-Id` response header (exposed via CORS `Access-Control-Expose-Headers: mcp-session-id`).
  2. `GET /mcp` with `Accept: text/event-stream` and `Mcp-Session-Id: <id>` (or `?mcpSessionId=<id>`) upgrades to an SSE stream (`event: message`, 15 s keep-alive, capped at `16` concurrent live SSE streams with `429 Too Many Requests` above cap). Plain `GET /mcp` without `Accept: text/event-stream` continues returning the JSON server info summary.
  3. `POST /mcp` with `resources/subscribe` / `resources/unsubscribe` (supplying `Mcp-Session-Id` and a valid `versyxdesk://` URI; capped at `64` subscriptions per MCP session) pushes JSON-RPC `notifications/resources/updated` events over the SSE stream. High-frequency `screenshot` updates are coalesced with a trailing-edge 500 ms throttle, and session watchers auto-prune without holding strong session references when a session ends.
  4. `DELETE /mcp` with `Mcp-Session-Id` aborts all watchers, closes the SSE stream, and returns `204 No Content`.

---

## 4. Human Safety, Co-Pilot Approval Gates & Ghost Action Preview

Every non-human action (`ActionSource::Agent` or `ActionSource::Mcp`) passes through three layers plus live visual trust:

1. **Session Control Mode (`ControlMode`):**
   - `human` — Human-first control; autonomous agent runs stop on `Esc`.
   - `copilot` — Agent pauses for user approval before executing sensitive steps.
   - `autonomous` — Agent runs continuously up to `maxSteps` until completion or `Esc`.
   - `watch` — Read-only watch mode.
2. **MCP Approval Gate (`McpApprovalMode`):**
   - `auto` — External MCP calls execute immediately (still subject to guardrails).
   - `confirm_submit` — External MCP calls that submit forms/commands (`Enter`, `submit: true`, destructive chords) pause and appear in the UI's Live MCP Stream with **Approve / Deny** buttons.
   - `confirm_all` — Every mutating external MCP tool call waits for explicit user approval.
3. **Ghost Action Preview (Visual Approval Overlay):**
   - Whenever a Co-Pilot step or external MCP tool call enters `AwaitingApproval`, `versyxdesk-core` populates sanitized `action` + `actionMeta` preview metadata (clamped to live desktop bounds, with directional drag vectors, bidi/control sanitization, and guardrail violation hints) and broadcasts an `AgentCursor` preview cue.
   - `versyxdesk-app` renders the exact pending click reticle, double/right-click ring, scroll direction arrows, or drag vector arrow directly on the live remote viewport (including Side-by-Side primary tiles) — and renders a sleek non-spatial preview card for text, paste, hotkey, key press, and clipboard actions right above the bottom-right **Approve / Deny** banner.
4. **Host Guardrails (`crates/versyxdesk-core/src/desktop/guardrails.rs`):**
   - **Blocked hotkeys:** Order- and alias-independent matching (`win+l`, `l+super`, `meta+l` all match `win+l`). `win+l` is blocked by default on every host (including legacy/hydrated configs).
   - **Protected click zones:** Named rectangular `{ x, y, width, height }` regions where non-human clicks and drags are rejected. Human clicks are never blocked.

---

## 5. REST & WebSocket Reference

### Core & Agent Endpoints

| Method | Path | Description |
| :--- | :--- | :--- |
| `GET` | `/api/health` | Engine health, version, active session count, vault lock status (`vaultLocked`), concurrent active agent run summaries (`activeAgentRuns`), pending approval count (`pendingApprovals`), and primary active agent run summary (remains reachable while vault is locked; discloses zero secrets/hosts) |
| `GET` | `/api/config` | Sanitized client configuration snapshot (UI preferences including `ui.language`, masked provider state, global Key Deck, update prefs; omits saved hosts and raw secrets; Vault-gated `423 Locked`, human-only, excluded from MCP) |
| `PUT` | `/api/config/ui` | Update client UI preferences such as `{ "language": "system" \| "en" \| ... }` (strict BCP-47 validation, `16 KiB` body cap, `security_guard_middleware` + `423 Locked` Vault gate, human-only, strictly **excluded from MCP**; live-reloads open GUI workbench windows) |
| `GET` | `/api/vault/status` | Sanitized `VaultPublicStatus` (lock mode, DPAPI availability, auto-lock timeout, unseal warnings; zero key material; `423 Locked` when locked) |
| `POST` | `/api/backup/export` | Export a passphrase-encrypted `.vxdbackup` JSON archive (`Argon2id` + `XChaCha20-Poly1305` with strict AAD header binding; human-only, excluded from MCP) |
| `POST` | `/api/backup/preview` | Dry-run decrypt and inspect a `.vxdbackup` archive (counts, overlapping host IDs, host names) without mutating `ConfigStore` (24 MiB HTTP cap / 16 MiB archive cap; human-only, excluded from MCP) |
| `POST` | `/api/backup/import` | Apply a `.vxdbackup` archive in `merge` or `replace` mode (always preserving `sandbox-win11`, re-sealing every secret into the active Vault; human-only, excluded from MCP) |
| `GET` / `POST` | `/api/agent/run` | Get per-session `activeRun` (`?sessionId=...`), all concurrent `activeRuns`, and `history` (60-run ring), or start a collaborative agent run (`{ sessionId, goal, provider, autonomyMode, maxSteps, gridOverlay, threadId?, replyToMessageId?, targetAgentLabel?, agentLabel?, agentColor?, workspaceRegion?, workspaceRegionName?, targetWindow? }`) |
| `GET` / `POST` | `/api/threads` | List persisted per-host conversation threads (`?hostId=...`, `?includeArchived=true`, newest first) or create a new thread (`{ hostId, title? }`). Persisted in `<data_dir>/agent-threads.json` with owner-only ACLs; excludes secret-parameter playbook prompts; Vault-gated (`423 Locked`) and strictly **excluded from MCP**. |
| `GET` / `PATCH` / `DELETE` | `/api/threads/{id}` | Fetch a full chronological conversation thread (`messages[]`, `executionSummary`, quoted replies, branch metadata), rename/archive (`{ title?, archived? }`), or delete a thread (human-only, Vault-gated `423 Locked`, excluded from MCP). |
| `POST` | `/api/threads/{id}/branch` | Branch a new independent conversation thread from a specific message (`{ messageId, title? }`), copying prefix messages up to `messageId` and recording `parentThreadId` / `parentMessageId` provenance (human-only, Vault-gated `423 Locked`, excluded from MCP). |
| `GET` | `/api/agent/runs` | List active concurrent agent runs across all sessions or filtered by `?sessionId=...` |
| `POST` | `/api/agent/stop` | Cancel a specific session/run (`{ sessionId?, runId?, all? }`, or active run when omitted) without interrupting other concurrent sessions |
| `POST` | `/api/agent/approve` | Approve or deny a pending Co-Pilot agent step |
| `GET` | `/api/approvals` | List the unified cross-session pending approvals queue (`agent_step` Co-Pilot + `mcp_call` MCP gate items across all open sessions) |
| `POST` | `/api/approvals/resolve` | Approve or deny any unified pending approval item (`{ kind: "agent_step" \| "mcp_call", sessionId?, itemId, approved }`, max `4 KiB` body) |
| `GET` / `POST` / `DELETE` | `/mcp` | MCP discovery JSON (`GET`), Streamable HTTP SSE resource notifications (`GET` with `Accept: text/event-stream` + `Mcp-Session-Id`), JSON-RPC 2.0 (`POST` — 25 tools, Prompts & Resources), and SSE session teardown (`DELETE`) |
| `GET` (WS) | `/ws/events` | Real-time JSON event stream (`session_update`, `telemetry_update`, `host_update_status`, `clipboard_update` / `clipboard_image_update` with `fromRemote`, AI cursor reticle, `agent_lease_update`, `coop_board_update`, DVR frames, MCP gate requests, agent step updates, `region_watcher_update`, `region_watcher_triggered`) |
| `GET` (WS) | `/ws/stream` | Binary/protocol session stream endpoint |

### Hosts, Regions & Guardrails

| Method | Path | Description |
| :--- | :--- | :--- |
| `GET` / `POST` | `/api/hosts` | List sanitized hosts / create a new host (`native`, `rdp`, `vnc`, `sandbox`, optional `pinnedCertSha256` 64-hex TLS pin, optional `macAddress` & `wolBroadcast` for Wake-on-LAN, optional `tags` array — sanitized to max 8 tags × 24 chars, case-insensitive deduplicated) |
| `POST` | `/api/hosts/reachability` | Run a bounded async TCP reachability probe (`optional { hostIds }`, max 64 saved hosts, 900 ms per-host timeout, max 8 concurrent sockets, max 2 concurrent scans / `429`, 4 KiB body cap). Classifies Sandbox as `online`, SSH-tunneled hosts via `jumpHost:jumpPort`, and timeouts on WoL-configured hosts as `sleeping`. Strictly **human-only** (Vault-gated `423 Locked`, excluded from MCP). |
| `GET` | `/api/hosts/discover` | On-demand nearby LAN mDNS (`_versyxdesk._tcp.local.`) and Tailscale peer discovery (`?timeoutMs=300..4000`, capped at 2 concurrent scans) |
| `POST` | `/api/hosts/parse-pairing-uri` | Parse and validate a `versyxdesk://` pairing URI (`{ uri }`) into structured host, port, name, token, and normalized 64-hex `fingerprint` |
| `POST` | `/api/hosts/ssh/probe` | Probe an SSH jump host's presented host key algorithm and canonical `SHA256:<base64>` fingerprint (`{ jumpHost, jumpPort? }`, max `4 KiB` body, 5s timeout, disconnecting before auth; human-only, excluded from MCP) |
| `GET` / `PUT` / `DELETE` | `/api/hosts/{id}` | Inspect, update (`pinnedCertSha256`, `macAddress`, `wolBroadcast`, `sshTunnel`: `""` clears an existing secret/value; omitting preserves it unless `hostname`/`jumpHost` changes), or delete a saved host |
| `POST` | `/api/hosts/{id}/test` | Probe reachability of a host over direct TCP or its configured SSH jump-host `direct-tcpip` tunnel |
| `POST` | `/api/hosts/{id}/wake` | Broadcast a standard 102-byte Wake-on-LAN Magic Packet (`UDP 9 & 7`, optional `{ broadcastIp }` override, rate-limited to 1 per 2s per host / 10 per minute globally) for a non-Sandbox host with a configured `macAddress`. Intentionally **excluded from MCP**. |
| `GET` / `PUT` | `/api/hosts/{id}/regions` | List or upsert named screen regions |
| `DELETE` | `/api/hosts/{id}/regions/{name}` | Remove a named region |
| `GET` / `PUT` | `/api/hosts/{id}/guardrails` | Read or update blocked hotkeys and protected click zones |
| `GET` / `PUT` | `/api/key-deck` | Read, update (`{ entries }`, max 32), or reset (`{ reset: true }`) global Windows Key Deck shortcuts (human-only, Vault-gated `423 Locked`, excluded from MCP) |
| `GET` / `PUT` | `/api/hosts/{id}/key-deck` | Read or update (`{ entries }`, max 32) per-host custom Windows Key Deck shortcuts (human-only, Vault-gated `423 Locked`, excluded from MCP) |

### Sessions, DVR & Files

| Method | Path | Description |
| :--- | :--- | :--- |
| `GET` / `POST` | `/api/sessions` | List active sessions (including `hostVersion`, `audio*`, `clipboardImage*`, live `telemetry`, `uiAutomation*`, `remoteUpdateSupported`/`remoteUpdateAllowed`/`hostInstallMode`/`remoteUpdate`, and `reconnect` fields) / open a persistent session (`{ hostId, width?, height? }`) |
| `GET` / `DELETE` | `/api/sessions/{id}` | Inspect or terminate a session |
| `POST` | `/api/sessions/{id}/update-host` | Trigger an opt-in 1-click verified remote host self-update on a connected Versyx Native `v0.1.10+` session (optional `{ targetVersion }`, max `4 KiB` body; returns `202 Accepted` / `400` / `403` / `404` / `409`). Intentionally **excluded from MCP** so autonomous AI agents cannot trigger remote binary upgrades or reboots. |
| `POST` | `/api/sessions/{id}/power` | Execute an opt-in confirmed remote power action (`{ action: "lock" \| "sleep" \| "restart", confirm: true }`, max `1 KiB` body) on a connected Versyx Native `v0.1.16+` session when the host has `allow_power_actions` enabled (`400` if `confirm != true` or legacy host, `403` if disabled on host, `404` unknown session, `409` disconnected or another power action is already in progress). Strictly human-initiated and intentionally **excluded from MCP** so autonomous AI agents can never lock, suspend, or reboot a workstation. |
| `GET` | `/api/sessions/{id}/screenshot` | Capture PNG screenshot (query params: `withGrid`, `gridStep`, `maxWidth`, `regionName`, `x/y/width/height`) |
| `GET` / `POST` | `/api/sessions/{id}/ui-tree` | Inspect semantic Windows UI Automation tree + optional local offline Windows OCR (`scope`, `maxDepth`, `maxNodes`, `includeOffscreen`, `pointX`/`pointY`, `region`/`regionName`, `ocrFallback`, `ocrIncludeWords`, `filterText`, `roles`) |
| `POST` | `/api/sessions/{id}/wait-for-change` | Wait for visual change / settle |
| `POST` | `/api/sessions/{id}/action` | Execute a single `DesktopAction` |
| `POST` | `/api/sessions/{id}/action-sequence` | Execute a bounded 1–8 step sequence |
| `POST` | `/api/sessions/{id}/control-mode` | Switch `human` / `copilot` / `autonomous` / `watch` |
| `POST` | `/api/sessions/{id}/mcp-approval-mode` | Switch `auto` / `confirm_submit` / `confirm_all` |
| `GET` | `/api/sessions/{id}/mcp-activities` | List recent and pending MCP gate requests |
| `POST` | `/api/sessions/{id}/mcp-activities/{activityId}/approve` | Approve or deny a pending MCP call |
| `POST` | `/api/sessions/{id}/clipboard` | Push clipboard text to the remote desktop |
| `POST` | `/api/sessions/{id}/resize` | Resize session framebuffer / RDP DisplayControl |
| `POST` | `/api/sessions/{id}/monitor` | Switch active monitor index (Versyx Native) |
| `POST` | `/api/sessions/{id}/monitor-preset` | Apply display resolution / monitor preset |
| `GET` / `DELETE` | `/api/sessions/{id}/actions` | Inspect or clear recorded action history |
| `GET` / `DELETE` | `/api/sessions/{id}/timeline` | List or clear the 120-frame two-tier DVR timeline (`480px` Q74 thumbnails kept in RAM + up to `1920px` Q84 high-res JPEGs spilled to an owner-restricted ephemeral session cache for crisp exports & zoom preview). `GET` returns `{ frames, ffmpegAvailable }` where each `TimelineFrame` optionally includes `desktopWidth`, `desktopHeight`, and `highlight` (`{ kind, x, y, fromX?, fromY? }`) for click/drag/scroll actions. |
| `POST` | `/api/sessions/{id}/timeline/snapshot` | Capture an explicit DVR checkpoint frame |
| `POST` | `/api/sessions/{id}/timeline/export` | Export the session DVR timeline as an Animated **WebP** (`webp`, default), Animated **GIF** (`gif`), optional H.264 **MP4** (`mp4`, requires local `ffmpeg` on `PATH`), or **Markdown** audit summary (`markdown`). Accepts an optional JSON body (max `4 KiB`): `{ format?, frameDelayMs? (default 850), includeHighlights? (default true), includeHud? (default true), redactTextInputs? (default false), maxWidth? (default 1280, range 160..=1920), region? ({ x, y, width, height }; takes precedence over regionName if both are set), regionName? }`. Returns binary/Markdown bytes with `Content-Disposition`, `X-Content-Type-Options: nosniff`, `Cache-Control: no-store`, `x-dvr-frame-count`, and `x-dvr-dimensions` headers (or `400`/`413`/`415`/`422` on empty timeline or invalid/oversized request, `404` unknown session, `429` concurrent export in flight, `503` when `mp4` requested without `ffmpeg`). Intentionally **excluded from MCP** so autonomous AI agents cannot trigger heavy media encoding or bulk-exfiltrate recorded session timelines. |
| `GET` / `POST` | `/api/sessions/{id}/recording` · `/start` · `/stop` | Inspect, start (`{ format?: "mp4" \| "mkv", includeAudio?: bool }`), or stop zero-re-encode H.264/HEVC + Opus session video recording into `%USERPROFILE%\Videos\VersyxDesk` on connected Versyx Native `v0.1.17+` sessions (human-only, Vault-gated `423 Locked`, strictly excluded from MCP). |
| `GET` / `POST` | `/api/sessions/{id}/chat` | Read or send ephemeral Host ↔ Client attended support chat messages (`{ text, clientMsgId? }`, max `4 KiB` body, RAM-only, rate-limited on host; human-only, Vault-gated `423 Locked`, strictly excluded from MCP and `TokenRole::AiAgent`). |
| `GET` | `/api/sessions/{id}/files` | List locally staged/transferred files |
| `POST` | `/api/sessions/{id}/files/upload` | Single-shot HTTP multipart upload (max `25 MiB` file, `36 MiB` request body limit; for `> 25 MiB` up to `2 GiB`, use GPUI drag-and-drop / `+ Upload` which streams directly from disk over Native v2 chunked transfers) |
| `GET` | `/api/sessions/{id}/files/remote` | List regular non-symlink files inside the connected Native `v0.1.16+` host's `VersyxDesk Transfers` folder (max 256 entries, gated on host `allow_files`) |
| `POST` | `/api/sessions/{id}/files/pull` | Start an authenticated SHA-256-verified Host → Client chunked download (`{ filename }`, max `2 GiB`) saved collision-safely into `%USERPROFILE%\Downloads\VersyxDesk\` (never accepts arbitrary local destination paths; returns `202 Accepted` with initial `FileTransferProgressInfo`) |
| `GET` / `DELETE` | `/api/sessions/{id}/transfers` | List active and recent chunked bidirectional file transfers (`{ downloadsDir, transfers }`). Live updates stream over `/ws/events?sessionId={id}` as `file_transfer_progress` and `file_transfers_cleared` (`{ transferIds }`); completed uploads auto-clear after `5 s`. `DELETE` dismisses all `completed`, `cancelled`, and `failed` transfers (`{ ok, cleared }`) while keeping active and paused transfers intact (human-only, Vault-gated `423 Locked`, excluded from MCP) |
| `DELETE` | `/api/sessions/{id}/transfers/{transferId}` | Dismiss a single terminal (`completed`, `cancelled`, or `failed`) file transfer (`409 Conflict` if still active or paused, `404 Not Found` if missing; human-only, Vault-gated `423 Locked`, excluded from MCP) |
| `POST` | `/api/sessions/{id}/transfers/{transferId}/cancel` | Cancel an active or paused chunked upload or download and immediately clean up temporary `.vxd-part-*.tmp` / `.vxd-resume-*.part` files |
| `GET` | `/api/sessions/{id}/files/{filename}` | Download a locally staged file |
| `GET` | `/api/sessions/{id}/windows` | List visible top-level remote windows (`hwnd`, `title`, `processName`, `rect`, `focused`, `minimized`) on Sandbox or Versyx Native `v0.1.24+` sessions (human-only, Vault-gated `423 Locked`). |
| `GET` | `/api/sessions/{id}/coop` | Inspect the session's live cooperative state (`inputEpoch`, `revision`, FIFO `lease` holder/waiters, and ephemeral `board` notes/claims/recent peer actions; Vault-gated `423 Locked`). |
| `POST` / `DELETE` | `/api/sessions/{id}/coop/notes` | Post a human operator steering note (`{ text, author? }`, max `4 KiB` body) to the Shared Coordination Board, or wipe all ephemeral notes, claims, and peer action logs (`DELETE`; auto-wiped on session disposal and Vault lock). |
| `GET` | `/api/watchers` | List all active Visual Region Watchers and recent triggered Smart Alerts across open sessions. Strictly **human-only** (intentionally excluded from MCP). |
| `GET` / `POST` | `/api/sessions/{id}/watchers` | List or create a Visual Region Watcher (`{ name, region? \| regionName?, trigger: visual_settle \| visual_change \| ocr_match, pollIntervalMs?, cooldownMs?, repeating?, notifyToast?, triggerPlaybookId?, playbookParams? }`, max `8 KiB` body, cap `8`/session & `24` total; OCR matching uses linear-time `contains` / `exact` / `wildcard` `*`/`?`/`\|`; rejects Playbooks with `secret: true` params). Strictly **human-only** (excluded from MCP). |
| `DELETE` | `/api/sessions/{id}/watchers/{watcherId}` | Delete and stop a Region Watcher (strictly human-only). |
| `POST` | `/api/sessions/{id}/watchers/{watcherId}/toggle` | Pause, resume, toggle, or re-arm a Region Watcher (`{ action?: "toggle" \| "pause" \| "resume" \| "rearm" }`, max `4 KiB` body; strictly human-only). |

### Playbooks & Reusable Workflows

| Method | Path | Description |
| :--- | :--- | :--- |
| `GET` / `POST` | `/api/playbooks` | List built-in + saved playbooks (`?hostId=...` filters to global + matching host) / create a user playbook (max `96 KiB` body, `128` saved playbooks, `16 KiB` prompt or `64 KiB` / `24`-step action sequence; `secret: true` defaults are stripped; returns `409` on duplicate explicit `id`) |
| `GET` / `PUT` / `DELETE` | `/api/playbooks/{id}` | Inspect, update, or delete a user playbook (`400` on read-only `builtin-*` IDs, `404` if missing) |
| `POST` | `/api/playbooks/{id}/run` | Execute a playbook with optional JSON body `{ sessionId?, params?, autonomyMode?, maxSteps?, allowCrossHost? }` (empty body accepted for zero-param playbooks). `Prompt` playbooks launch `AGENT_RUNNER` with secret parameters masked as `••••` in `AgentRunState.goal` and `/api/health`; `ActionSequence` playbooks serialize per session, enforce host guardrails, and redact secret `TypeText`/`ClipboardSet` telemetry in HUD, `RecordedAction`, step results, and DVR frames. Returns `409` on cross-host mismatch unless `allowCrossHost: true`. |
| `POST` | `/api/playbooks/{id}/fleet-run` | Concurrently dispatch a saved or built-in Playbook (`Prompt` or `ActionSequence`) across up to `16` saved hosts (`{ hostIds, params?, autonomyMode?, maxSteps?, connectTimeoutMs?, allowCrossHost? }`), reusing live sessions or auto-connecting without stealing active focus, and never storing plaintext `secret: true` parameter values. Strictly **human-only** (intentionally excluded from MCP). |
| `GET` | `/api/playbooks/fleet` & `/api/playbooks/fleet/{dispatchId}` | List recent or inspect a single multi-host Fleet Playbook dispatch and per-host target progress (`FleetDispatchRun`, strictly human-only). |
| `POST` | `/api/playbooks/fleet/{dispatchId}/cancel` | Cancel an active Fleet Playbook dispatch and stop its in-flight per-host agent runs (strictly human-only). |

### AI Providers

| Method | Path | Description |
| :--- | :--- | :--- |
| `GET` | `/api/providers` | Get sanitized provider & agent defaults config |
| `PUT` | `/api/providers/agent-defaults` | Update active provider, default autonomy mode, max steps, `maxAgentsPerSession` (`1..=8`, default `4`), grid toggle, and `uiAutomationForAgent` toggle |
| `PUT` / `POST` | `/api/providers/{provider}` & `.../test` | Configure or test `anthropic`, `openai-sub`, `gemini`, `openai-compat`, `local-harness`, or `ollama` |
| `GET` | `/api/providers/anthropic/models` | List live Anthropic models |
| `GET` | `/api/providers/openai-sub/models` | List available OpenAI / ChatGPT subscription models |
| `GET` | `/api/providers/gemini/models` | List live Google Gemini `generateContent` models (header `x-goog-api-key`, never query param) |
| `GET` | `/api/providers/openai-compat/models` | List models from an OpenAI-Compatible endpoint (OpenRouter, LM Studio, vLLM, Azure OpenAI, LiteLLM, Custom) + preset metadata |
| `GET` / `POST` | `/api/providers/openai-sub/oauth/*` | PKCE OAuth (`start`, `status`, `cancel`, `disconnect`), `import-codex`, Device Code (`device/start`, `device/poll`) |
| `GET` | `/api/providers/local-harness/scan` | Scan `PATH` for installed CLI harnesses (`claude`, `codex`, `agy` [MCP-only], `opencode`, `gemini`, `copilot`, `aider`, `goose`) |
| `GET` | `/api/providers/local-harness/antigravity/models` | List live models available in the signed-in Antigravity CLI (`agy models`, MCP-only ToS-compliant harness) |
| `GET` / `POST` | `/api/providers/ollama/models` & `.../pull` | Probe local Ollama models (vision/tools/thinking capabilities) or pull a model |

---

## 6. Opt-In Mobile AI Co-Pilot Companion Bridge (Authenticated TLS 1.3)

VersyxDesk ships an **opt-in, disabled-by-default** Mobile AI Co-Pilot Companion Bridge (`crates/versyxdesk-core/src/server/companion/` + cross-platform client `crates/versyxdesk-core/src/companion/`) that lets paired iOS and Android devices monitor multi-agent runs, chat in per-host threads, inspect Ghost Action Previews, and approve/deny/take over/stop runs — **without ever weakening `127.0.0.1:4680`'s strict loopback `security_guard_middleware`**.

### Security & Transport Architecture

- **Disabled by default (`0` sockets/tasks when off):** Defaults to `enabled: false`, `bind: "127.0.0.1"`, `port: 4686` (`COMPANION_DEFAULT_PORT`). Supports binding to loopback (`127.0.0.1`, accessed from mobile over an in-process SSH jump-host `direct-tcpip` tunnel), LAN/Tailscale (`0.0.0.0`), or a specific Tailscale/LAN IPv4 address.
- **Strict TLS 1.3 + mandatory pre-auth pinning:** Serves HTTP/1.1 + WebSocket/SSE exclusively over TLS 1.3 (`rustls` over `ring`, ALPN `http/1.1`, `max_early_data_size = 0`, `send_tls13_tickets = 0`) using a persistent self-signed ECDSA P-256 identity (`companion-cert.der` + DPAPI-sealed `companion-key.sealed` via `CLIENT_COMPANION_KEY_DPAPI_ENTROPY`, held in `Zeroizing<Vec<u8>>`). Mobile clients verify `SHA-256(peer_cert_der) == pinned_fp` in constant time **before** sending any auth request.
- **Channel-bound mutual HMAC-SHA256 (`VXDC-AUTH-V1` / `VXDC-SERVER-V1`):**
  1. `POST /companion/v1/auth/challenge` returns `{ protocolVersion: 1, challengeId, serverNonce }` with **strictly zero desktop metadata** (single-use `challengeId` bound to `(peer_ip, cert_sha256)`, `30 s` TTL, capped at `4` per IP / `64` globally).
  2. `POST /companion/v1/auth/verify` verifies `HMAC-SHA256(device_token, "VXDC-AUTH-V1" || cert_sha256 || server_nonce || client_nonce)` across all active paired devices (`MAX_COMPANION_DEVICES = 16`) via non-short-circuiting `subtle::ConstantTimeEq`, returning a mutual `serverHmac` (`"VXDC-SERVER-V1"`) and an ephemeral bearer `sessionToken` (`12 h` hard TTL, `30 m` idle TTL, max `4` sessions/device, `16` globally).
- **Anti-abuse & perimeter hardening:** Rejects any request carrying a browser `Origin` header (`403 Forbidden`), enforces per-IP brute-force lockout (`5` failures including malformed verify JSON in `5 m` → `60 s` `429` + `Retry-After`), separates pre-auth TLS handshakes (`MAX_COMPANION_PREAUTH_CONNS = 16`, `10 s` handshake timeout) from authenticated connections (`MAX_COMPANION_CONNS = 32`), caps client responses during streaming via `http_body_util::Limited` (`8 MiB`), and restricts automatic keep-alive reconnect-and-retry to safe methods (`GET`/`HEAD`/`OPTIONS`) on pre-header stale-socket errors only.
- **At-rest sealing, `.vxdbackup` exclusion & fail-closed `423 Locked` Vault gate:** Paired device tokens (`VXDC-...`) are sealed in `config.json` via Windows DPAPI or the active Master Passphrase, masked in `ConfigStore::get_sanitized_config()`, wiped in `strip_secrets_for_locked_ram()`, and **excluded from `/mcp` and `.vxdbackup` exports**. Locking the Security Vault synchronously invokes `COMPANION_BRIDGE.on_vault_locked()` inside `ConfigStore::lock_vault()`, immediately terminating all active WS (`4423`) / SSE streams and returning `423 Locked` on every Companion route.

### Pairing URI (`versyxdesk://companion`)

Generated on-demand from desktop **Security & Vault → Mobile Companion** (crisp `220 × 220` monochrome QR canvas) or headless `versyxdesk-server --companion-pair <LABEL>` (UTF-8 terminal QR):

```text
versyxdesk://companion?host=192.0.2.10&port=4686&fp=<64-hex-sha256>&token=VXDC-DEMO-...&name=STUDIO-PC&device=Phone&v=1[&tunnel=ssh]
```

### Scoped `/companion/v1/*` Route Table

| Method | Path | Purpose & Guards |
| :--- | :--- | :--- |
| `POST` | `/companion/v1/auth/challenge` | Pre-auth single-use nonce challenge (`512 B` body cap; strictly zero desktop metadata) |
| `POST` | `/companion/v1/auth/verify` | Channel-bound mutual HMAC-SHA256 verification (`2 KiB` cap; returns `serverHmac` + ephemeral bearer `sessionToken`) |
| `POST` | `/companion/v1/auth/logout` | Invalidate the caller's active ephemeral session (`256 B` cap) |
| `GET` | `/companion/v1/summary` | Least-privilege desktop summary: sanitized hosts (zero IPs/credentials/SSH bastions), active sessions, active runs (step screenshots stripped), enriched pending approvals with Ghost Action Preview metadata, watchers, and recent alerts |
| `GET` | `/companion/v1/sessions/{id}` | Scoped session summary, active runs, cooperative lease/board snapshot, and recent MCP activity |
| `GET` | `/companion/v1/sessions/{id}/snapshot` | Rate-limited (`<= 4 req/s` per device) viewport JPEG/PNG snapshot (`?maxWidth=960&format=jpeg`) with `desktopWidth`, `desktopHeight`, `frameSeq`, and `inputEpoch` headers |
| `GET` | `/companion/v1/sessions/{id}/coop` | Current cooperative lease, `inputEpoch`, and Shared Coordination Board snapshot |
| `POST` | `/companion/v1/sessions/{id}/coop/notes` | Post a human operator steering note to the session's Shared Coordination Board (`4 KiB` cap) |
| `POST` | `/companion/v1/sessions/{id}/take-over` | Human-only emergency Take Over: stops active runs on the session, switches `controlMode` to `human`, and bumps `inputEpoch` (`1 KiB` cap) |
| `GET` / `POST` | `/companion/v1/threads` | List per-host conversation threads or create a new thread (`16 KiB` cap) |
| `GET` / `PATCH` / `DELETE` | `/companion/v1/threads/{id}` | Read full chronological thread, rename/archive, or delete (`4 KiB` cap) |
| `POST` | `/companion/v1/threads/{id}/branch` | Branch a thread from an existing message (`4 KiB` cap) |
| `POST` | `/companion/v1/threads/{id}/send` | Send a prompt message into a thread and start/steer an agent run (`64 KiB` cap) |
| `GET` | `/companion/v1/playbooks` | List saved and built-in playbooks (read-only; `secret: true` defaults never present) |
| `POST` | `/companion/v1/playbooks/{id}/run` | Run a saved or built-in Playbook (`64 KiB` cap); secret-parameter runs zeroize `params` via RAII guard, mask `display_goal`, set `skip_thread = true` & `redact_text_telemetry = true`, and disable `spawn_agents` |
| `GET` | `/companion/v1/runs` · `/runs/{runId}` | List active runs or inspect a specific run (step screenshots stripped) |
| `POST` | `/companion/v1/runs/stop` | Stop a specific run, session, or all active runs (`{ sessionId?, runId?, all? }`, `4 KiB` cap) |
| `GET` | `/companion/v1/approvals` | List unified cross-session pending Co-Pilot + MCP approvals with bounds-clamped Ghost Action Preview metadata and relative `snapshotPath` |
| `POST` | `/companion/v1/approvals/resolve` | Approve or deny a pending Co-Pilot step or MCP tool call (`{ kind, sessionId?, itemId, approved }`, `4 KiB` cap) |
| `GET` (WS / SSE) | `/companion/v1/events/ws` · `/companion/v1/events` | Multiplexed real-time event streams (max `16` concurrent streams, bounded `256`-event queue shedding high-frequency `telemetry_update` first while preserving approvals/alerts/disconnects). Emits `companion_hello`, `session_list_changed`, `session_update`, `thread_updated`, `thread_deleted`, `agent_run_update`, `agent_step_update`, `agent_lease_update`, `coop_board_update`, `approval_queue_update`, `region_watcher_update`, `region_watcher_triggered`, `telemetry_update`, and `bridge_disconnect`. WebSocket close codes: `4423` (`vault_locked`), `4401` (`device_revoked`), `4408` (`session_expired`), `1001` (`bridge_disabled` / `cert_rotated`). |

### Explicitly Excluded Routes (`404 Not Found` on Companion Bridge)

The Companion listener mounts **only** `/companion/v1/*`. Requests to `/mcp*`, `/api/vault/*`, `/api/backup/*`, `/api/hosts*`, `/api/providers*`, `/api/config*`, `/api/playbooks/{id}/fleet-run`, Playbook CRUD (`POST`/`PUT`/`DELETE /api/playbooks*`), raw desktop input (`/api/sessions/{id}/action*`), file transfers, remote power, and Companion Bridge pairing/revocation management all fail closed with `404 Not Found`.

### Headless Server (`versyxdesk-server`) Companion CLI & Env Flags

| CLI Flag | Environment Variable | Purpose |
| :--- | :--- | :--- |
| `--companion-bridge` / `--no-companion-bridge` | `VERSYXDESK_COMPANION_BRIDGE` (`1`/`true`/`0`/`false`) | Enable or disable the opt-in TLS 1.3 Companion Bridge for this run |
| `--companion-bind <IP>` | `VERSYXDESK_COMPANION_BIND` | Override Companion Bridge bind IP (default: config or `127.0.0.1`) |
| `--companion-port <PORT>` | `VERSYXDESK_COMPANION_PORT` | Override Companion Bridge TLS 1.3 port (default: config or `4686`; must be `1024..=65535` and differ from `--port`) |
| `--companion-pair <LABEL>` | *(CLI one-shot)* | Mint a revocable `VXDC-...` mobile device token, print `versyxdesk://companion?...` URI + UTF-8 terminal QR, and exit |
| `--companion-list-devices` | *(CLI one-shot)* | Print sanitized paired mobile companion devices and exit |
| `--companion-revoke <ID>` | *(CLI one-shot)* | Revoke a paired mobile device by ID and exit |

---

## 7. Quick Smoke Test with `curl` / PowerShell

With `versyxdesk.exe` or `versyxdesk-server.exe` running on `127.0.0.1:4680`:

```powershell
# 1. Verify health
Invoke-RestMethod http://127.0.0.1:4680/api/health

# 2. Start a built-in Windows 11 Sandbox session
$sess = Invoke-RestMethod -Method Post -Uri http://127.0.0.1:4680/api/sessions `
  -ContentType "application/json" -Body '{"hostId":"sandbox-win11"}'
$sid = $sess.session.id

# 3. Call MCP tools/list
Invoke-RestMethod -Method Post -Uri http://127.0.0.1:4680/mcp `
  -ContentType "application/json" `
  -Body '{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}'

# 4. Call desktop_info via MCP
Invoke-RestMethod -Method Post -Uri http://127.0.0.1:4680/mcp `
  -ContentType "application/json" `
  -Headers @{ "x-versyxdesk-session" = $sid } `
  -Body '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"desktop_info","arguments":{}}}'
```
