# Milestone #3 (`v0.1.9`) Implementation Plan — Windows UI Automation & Local OCR (`desktop_inspect_ui`)

## Goal
Ship Roadmap Section 3 (**Native Windows UI Automation + Local OCR**) across `versyxdesk-core`, `versyxdesk-host`, and `versyxdesk-app` so external MCP clients and the built-in AI Co-Pilot can inspect active-window semantic UI trees (names, roles, automation IDs, states, bounding rects, and click centers) without spending vision tokens on dense UIs — with local offline Windows OCR fallback for canvas/game/RDP/VNC/legacy targets.

## Confirmed Design Decisions
1. **Host Permission Control:** Live Host Card toggle row (**"UI inspection"**) + Named Pipe IPC (`PermissionKind::UiAutomation`), **enabled by default** (`allowUiAutomation: true`), with `--no-ui-automation` CLI flag and `host.json` opt-out. Zero idle CPU (queries run strictly on-demand).
2. **Built-in AI Co-Pilot Integration:** Both a first-class read-only `inspect_ui` tool AND an optional compact active-window semantic UI summary attached to built-in AI turns (persisted toggle `AgentDefaultsConfig.ui_automation_for_agent`, default `true`, surfaced beside `Grid On` in the Agent tab).
3. **Password & Secure Desktop Hygiene:**
   - **Always redact password values** (`IsPassword == true`, plus password/PIN control/class/id heuristics -> `value: None`, `isPassword: true`, enforced on both host and client).
   - **SYSTEM Service Secure Desktop (`Winlogon`):** Allow inspecting non-password UAC / Lock Screen buttons and titles in `SYSTEM` service mode via a dedicated `versyxdesk-host-uia` thread (`InputDesktopTracker`), while **suppressing `value` on ALL `Edit`/`Document` controls on `Winlogon`** as defense-in-depth. Standalone (non-`SYSTEM`) hosts return a clean descriptive message when Windows is on the Secure Desktop.

---

## Phase 1 — Core Protocol, Local OCR, Sandbox UI Tree, MCP/REST & Agent Integration (`versyxdesk-core`)

1. **Shared UI Tree & Sanitization (`crates/versyxdesk-core/src/desktop/ui_tree.rs`):**
   - Types: `UiInspectScope` (`Foreground | Desktop | Point`), `OcrFallbackMode` (`Auto | Always | Off`), `UiRect` (`x, y, width, height, cx, cy`), `UiElementNode`, `OcrWord`, `OcrLine`, `UiInspectOptions`, `UiInspectResult`.
   - Strict wire sanitization (`sanitize_ui_response`): control/bidi char stripping, field length caps (`name <= 256`, `value <= 512`, `automationId/className <= 128`), node cap (`<= 600`), mandatory password value redaction (`is_password => value = None`).
   - Client-side post-filtering (`region`, `filterText`, `roles`) and compact token-efficient AI prompt formatter (`format_ui_tree_for_agent`).
2. **Local Offline Windows OCR (`crates/versyxdesk-core/src/desktop/ocr.rs`):**
   - Enable `Foundation`, `Foundation_Collections`, `Globalization`, `Graphics_Imaging`, `Media_Ocr`, `Storage_Streams` in `crates/versyxdesk-core/Cargo.toml` (`[target.'cfg(windows)'.dependencies]`).
   - Run WinRT `Windows.Media.Ocr.OcrEngine::TryCreateFromUserProfileLanguages()` directly on a cropped `Arc<RgbaFrame>` inside `tokio::task::spawn_blocking` (zero extra wire bandwidth, zero host CPU!).
   - Translate OCR line/word rects back to full desktop pixel coordinates with precomputed `(cx, cy)`. Clean non-Windows fallback stub.
3. **Versyx Native v2 Wire Protocol (`native_proto.rs`, `direct_native.rs`):**
   - New tags: `0x29 UiTreeRequest` (`MAX_NATIVE_UI_REQUEST_BYTES = 4 KiB`), `0x1A UiTreeResponse` (`MAX_NATIVE_UI_RESPONSE_BYTES = 512 KiB`).
   - Backward-compatible capability flags on `ClientAuthPayload` (`ui_automation_capable`) and `AuthResultPayload` (`ui_automation_supported`, `ui_automation_allowed`). Zero pre-auth disclosure in `ServerHello`.
   - Bounded pending request/response oneshot map in `DirectNativeHandle::inspect_ui(req, timeout)` with automatic cleanup on timeout or disconnect.
4. **Windows 11 Sandbox Semantic UI Tree (`sandbox.rs`):**
   - Synthesize structured `UiElementNode` trees for active Sandbox windows (Notepad, PowerShell, Calculator, File Explorer, Settings, Run dialog, Start Menu, Desktop icons, Taskbar) with exact click centers.
5. **Session Manager, Config, MCP #17, REST & Built-in AI (`session_manager.rs`, `store/config.rs`, `types.rs`, `mcp/mod.rs`, `server/sessions.rs`, `agent/tools.rs`, `agent/runner.rs`, `agent/providers/harness.rs`):**
   - `DesktopSession::inspect_ui(opts)`: Native (`0x29`/`0x1A`) / Sandbox + optional `desktop::ocr` fallback (`Auto` triggers when UIA unavailable or `<= 3` semantic nodes).
   - Expose `ui_automation_supported` & `ui_automation_allowed` on `SessionInfo` and `AgentDefaultsConfig.ui_automation_for_agent` (default `true`).
   - **MCP Tool #17:** `desktop_inspect_ui` (read-only, logged in `mcp_activities`, never triggers submit confirmation gate).
   - **REST Route:** `GET` & `POST /api/sessions/{id}/ui-tree` guarded by `security_guard_middleware`.
   - **Built-in AI Co-Pilot:** Add read-only `inspect_ui` tool (`DesktopAction::InspectUi`, bypasses Co-Pilot confirmation gate) + attach bounded compact active-window UI summary (`~40` interactive nodes / `<= 2.5 KB`) on `StepTurnContext` when `ui_automation_for_agent` is enabled + update `harness.rs` MCP prompt to advertise `desktop_inspect_ui`.
6. **Tests & Review Gate:** Unit + integration tests in `engine_tests.rs`, `cargo clippy -D warnings`, `cargo test`, then mandatory `review-versyxdesk-pr` subagent review (fix all findings until **Approve**).

---

## Phase 2 — Native Win32 `IUIAutomation` Worker, Host Card Toggle & IPC (`versyxdesk-host`)

1. **Win32 `IUIAutomation` Engine (`crates/versyxdesk-host/src/ui_automation.rs`):**
   - Enable `Win32_UI_Accessibility`, `Win32_System_Variant`, `Win32_System_Ole` in `crates/versyxdesk-host/Cargo.toml`.
   - Dedicated `versyxdesk-host-uia` OS thread (`COINIT_MULTITHREADED`, parked at 0 wakeups/sec on `mpsc::Receiver::recv()`, owns its own `InputDesktopTracker` so Tokio `spawn_blocking` threads are never mutated).
   - Walks foreground window / desktop / point via `IUIAutomation` + `IUIAutomationCacheRequest`, bounded by `maxDepth <= 12`, `maxNodes <= 600`, and `1500 ms` deadline.
   - Normalizes bounding rects into active-monitor-relative coordinates `(x - mon.x, y - mon.y)` matching `SendInput` and DXGI capture.
   - Redacts `IsPassword == true` & credential heuristics unconditionally, suppresses `value` on ALL `Edit`/`Document` controls while on `Winlogon`, and returns clean process basename only (`QueryFullProcessImageNameW`).
2. **Host Server, IPC & Host Card (`main.rs`, `ipc.rs`, `ui.rs`, `update_ui.rs`, `assets.rs`):**
   - `HostAgentConfig.allow_ui_automation` (default `true`), `--no-ui-automation` CLI flag, `SharedHostState.allow_ui_automation` + `set_allow_ui_automation(bool)`.
   - Per-client negotiation & gating (legacy `<= v0.1.8` clients never receive `0x1A`), per-client rate limiting & 1-in-flight serialization to prevent UIA DoS.
   - Named Pipe IPC `PermissionKind::UiAutomation` + `HostSnapshot.allow_ui_automation` (`default_true`) + `service_lacks_ui_automation_ipc()` mismatch guard for pre-`v0.1.9` services.
   - Host Card 6th live permission row **"UI inspection"** (`Allowed` / `Blocked` / `Update service`), clean window height adjustment (`408 × 712`).
3. **Tests & Review Gate:** Unit tests in `versyxdesk-host`, `cargo clippy -D warnings`, `cargo test`, then mandatory `review-versyxdesk-pr` subagent review (fix all findings until **Approve**).

---

## Phase 3 — Desktop Workbench Integration (`versyxdesk-app`)

1. **Agent Composer Toggle (`sidebar/agent_tab.rs`, `state.rs`):**
   - Add persisted **`UI Tree`** toggle pill right beside **`Grid On`** in the Agent composer bar (backed by `CONFIG_STORE.set_ui_automation_for_agent(bool)`).
   - Render `DesktopAction::InspectUi` step cards and `desktop_inspect_ui` MCP activity rows cleanly.
2. **Controls Capability Indicator (`sidebar/controls_tab.rs`):**
   - Surface compact UI Automation status row (`UI Inspection: Active / Blocked on Host / OCR Fallback`) on connected sessions.
3. **Tests & Review Gate:** Unit tests in `versyxdesk-app`, `cargo clippy -D warnings`, `cargo test`, then mandatory `review-versyxdesk-pr` subagent review (fix all findings until **Approve**).

---

## Phase 4 — Docs, Full-Diff PR & Security Audit, Live Windows QA & Commit

1. Update `docs/NATIVE-PROTOCOL.md`, `docs/AGENT-API.md` (17 MCP tools + `/api/sessions/{id}/ui-tree`), `docs/ARCHITECTURE.md`, `README.md`, `AGENTS.md`, and `docs/ROADMAP.md` (`[~]` until released as `v0.1.9`).
2. Full-diff `review-versyxdesk-pr` + `security-audit-versyxdesk` across all 3 trust boundaries — fix 100% of findings until **Approve**.
3. Isolated live Windows QA:
   - Real loopback `versyxdesk-host` + `versyxdesk` live Win32 `IUIAutomation` query via `POST /mcp` (`desktop_inspect_ui`) and `POST /api/sessions/{id}/ui-tree`.
   - Live Host Card toggle blocking/re-enabling `desktop_inspect_ui` instantaneously.
   - Real Local Windows OCR (`ocrFallback: "always"` / `"auto"`) recognition on live desktop pixels.
   - Built-in Windows 11 Sandbox `desktop_inspect_ui` + 17-tool MCP check.
   - Clean borderless screenshots of the updated Host Card (`408×712`) and Agent tab (`UI Tree` toggle) visually inspected via `read_file`.
4. Cleanup temp dirs/processes and commit cleanly on `develop`.
