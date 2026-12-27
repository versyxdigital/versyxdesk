# Milestone 11 Implementation Plan — Semantic AI, Record-to-Playbook & Multi-Host Orchestration

## Goal Description

Implement all five feature pillars of **Milestone 11** from [ROADMAP.md](../../../docs/ROADMAP.md) on branch `develop`:

1. **Semantic UI-Targeted Actions (`desktop_click_element` & `desktop_type_element`)** — Atomic UIA/OCR control resolution right before clicking or typing across the built-in AI Co-Pilot, external MCP clients (expanding MCP from 20 → 22 tools), and deterministic Playbook action sequences, with full Protected Zone guardrails and Ghost Action Preview integration.
2. **Record-to-Playbook ("Show, Don't Prompt" Workflow Recorder)** — Zero-latency human input recording on live sessions that snaps clicks asynchronously to semantic Windows UI Automation controls (with coordinate fallback), coalesces typing/hotkeys, auto-detects password fields as `secret: true`, and compiles directly into parameterized `ActionSequence` Playbooks.
3. **Additional Native AI Providers (Google Gemini, OpenAI-Compatible Endpoints & ToS-Compliant Antigravity CLI `agy` Harness)** — First-class multimodal **Google Gemini** (`x-goog-api-key` + `generateContent` function calling), **OpenAI-Compatible** (`OpenRouter`, `LM Studio`, `vLLM`, `Azure OpenAI`, `LiteLLM`, `Custom`) with full Windows DPAPI/Vault secret sealing, `.vxdbackup` support, SSRF validation, and 2×3 GPUI Provider cards — plus a first-class **Antigravity CLI (`agy`)** Local Harness preset restricted strictly to **MCP-native mode** (`HarnessMode::Mcp`, zero OAuth extraction, zero raw model proxying, 100% compliant with Section 6 of Google Antigravity Additional Terms of Service).
4. **Concurrent Per-Session Agent Runs & Fleet Playbook Dispatch** — Upgrade `AgentRunner` from a single global active run to independent concurrent per-session runs across all open sessions, add a unified cross-session Co-Pilot + MCP Approval Queue, and add batch **"Run Playbook Across Selected Hosts"** fan-out orchestration.
5. **Visual Region Watchers & Smart Alerts ("Watch This Region")** — Reactive frame-driven + change-gated offline Windows OCR region monitors per session that fire native Windows 10/11 notifications or trigger Playbooks when visuals settle or OCR text matches a pattern.

### Execution & Review Gate Contract

Every phase follows a strict build → test → review → resolve → re-verify loop before advancing:

```mermaid
flowchart TD
    P1["Phase 1: Semantic UI Actions<br/>(core + host + app)"] --> R1["/review-versyxdesk-pr (Phase 1)<br/>Resolve & verify all findings"]
    R1 --> P2["Phase 2: Record-to-Playbook<br/>(core + app)"]
    P2 --> R2["/review-versyxdesk-pr (Phase 2)<br/>Resolve & verify all findings"]
    R2 --> P3["Phase 3: Gemini, OpenAI-Compat & agy Harness<br/>(core + app)"]
    P3 --> R3["/review-versyxdesk-pr (Phase 3)<br/>Resolve & verify all findings"]
    R3 --> P4["Phase 4: Concurrent Agent Runs & Fleet Dispatch<br/>(core + app)"]
    P4 --> R4["/review-versyxdesk-pr (Phase 4)<br/>Resolve & verify all findings"]
    R4 --> P5["Phase 5: Visual Region Watchers & Smart Alerts<br/>(core + app)"]
    P5 --> R5["/review-versyxdesk-pr (Phase 5)<br/>Resolve & verify all findings"]
    R5 --> DOCS["Docs Sync & Isolated Sandbox Smoke QA<br/>(ROADMAP, AGENT-API, AGENTS)"]
    DOCS --> RF["Final /review-versyxdesk-pr (Full Milestone)<br/>Resolve & verify all findings"]
    RF --> DEPLOY["/versyxdesk-local-deploy<br/>Build release EXEs & stage to C:\\Shared"]
```

> [!NOTE]
> **Why Phase 1 precedes Phase 2:** Implementing `click_element` and `type_element` first allows Phase 2's Record-to-Playbook compiler to emit first-class semantic `ActionSequence` steps (`click_element` / `type_element` with `fallbackX`/`fallbackY`) natively rather than retrofitting coordinate-only steps later.

---

## User Review Required

> [!IMPORTANT]
> **Playbook `ActionSequence` Step Limit (`8` → `24`):**
> Saved `ActionSequence` Playbooks are currently capped at `MAX_PLAYBOOK_STEPS = 8`. Real recorded workflows (open app → focus field → type → click confirm → verify) commonly need 10–20 steps. This plan raises `MAX_PLAYBOOK_STEPS` to **`24`** (and `MAX_PLAYBOOK_SEQUENCE_BYTES` to `64 KiB`) for saved Playbook execution, while keeping single-turn MCP `desktop_action_sequence` capped at **`8`** steps per agent checkpoint (with `prompts/get` chunking >8-step sequences clearly).

> [!IMPORTANT]
> **Native Windows Notifications Without MSIX / External Crates:**
> Unpackaged portable Windows EXEs silently drop WinRT `ToastNotificationManager` toasts unless a registered Start Menu `.lnk` + AUMID exists. To guarantee reliable Windows 10/11 Action Center notifications from portable `versyxdesk.exe` with zero new Cargo crates and zero registry pollution, Phase 5 uses Win32 `Shell_NotifyIconW` (`NIF_INFO` + embedded app icon on a dedicated STA thread, plus `FlashWindowEx` when backgrounded and in-app toast banners).

> [!IMPORTANT]
> **Zero-Dependency Linear-Time OCR Pattern Matching (No `regex` Crate):**
> Phase 5's OCR matcher supports `Contains`, `Exact`, and `Wildcard` (`*`, `?`, and `|` OR-alternation, e.g. `Build succeeded|Finished|error:`), plus `caseSensitive` and `invert` (fire when pattern disappears) in guaranteed linear/bounded time with zero ReDoS risk and zero new Cargo dependencies (`--locked` friendly).

> [!WARNING]
> **Security & Human-Only MCP Boundaries:**
> - **Exposed to MCP (20 → 22 tools):** `desktop_click_element` and `desktop_type_element` — both resolve target elements *before* entering Co-Pilot/MCP approval, enforce host `ProtectedZone` + `blocked_hotkeys` guardrails, display live Ghost Action Previews (bounding box + reticle), and redact password controls.
> - **Strictly Human-Only / Excluded from MCP:** Fleet Playbook Dispatch (`POST /api/playbooks/{id}/fleet-run`) and Region Watchers (`POST /api/sessions/{id}/watchers`) are REST + GPUI only so autonomous external agents cannot silently fan out actions across 16 hosts or arm persistent background playbook triggers without operator control.
> - **Provider Credential & Antigravity ToS Hygiene:** Gemini uses the `x-goog-api-key` header (never `?key=` URL query strings), both Gemini and OpenAI-Compatible keys are sealed via Windows DPAPI / Vault DEK (`config.rs`) and stripped of sealed blobs in `.vxdbackup` (`backup.rs`), and all outbound provider URLs pass `validate_outbound_provider_url` (SSRF metadata guard, no HTTP redirects). For **Antigravity CLI (`agy`)**, VersyxDesk invokes only the unmodified `agy -p` binary in **MCP-native mode** (`HarnessMode::Mcp`) using the user's own official Antigravity authentication — strictly prohibiting `VisionLoop` raw model proxying and never reading/extracting Antigravity OAuth tokens (complying with Section 6 of Google Antigravity Additional Terms of Service).

---

## Confirmed Decisions

- **Workspace version & Roadmap status:** Keep `Cargo.toml` at `0.1.22` on `develop` and mark Milestone 11 items `[~]` in [ROADMAP.md](../../../docs/ROADMAP.md) per [AGENTS.md](../../../AGENTS.md) until merged to `main` via `/release-versyxdesk`.
- **OCR Watcher pattern matching (Phase 5):** Use zero-dependency linear-time `Contains` / `Exact` / `Wildcard` (`*`, `?`, `|` OR-alternation) with `caseSensitive` and `invert` toggles (zero ReDoS risk, zero `Cargo.lock` churn).
- **Antigravity CLI (`agy`) Harness (Phase 3):** Include as a ToS-compliant MCP-only preset inside `LocalHarness` alongside direct Google Gemini API and OpenAI-Compatible providers.

---

## Proposed Changes

### Phase 1: Semantic UI-Targeted Actions (`desktop_click_element` & `desktop_type_element`)

#### [MODIFY] [ui_automation.rs](../../../crates/versyxdesk-host/src/ui_automation.rs)
- **Clickable-point refinement:** Inside `extract_node`, for non-offscreen non-empty controls, query `IUIAutomationElement::GetClickablePoint` and, if valid and within the control's bounding rectangle and monitor bounds, use it as `(rect.cx, rect.cy)` (falling back to geometric center). Improves click accuracy on inset or partially overlapped Win32/WinUI controls.
- **Interactive ancestor promotion on `UiInspectScope::Point`:** When `ElementFromPoint` hits a non-interactive decorative leaf (`text`, `image`, unnamed `custom`/`group`), walk up to 3 parent levels to include the nearest interactive control (`button`, `menuitem`, `hyperlink`, `tabitem`, `checkbox`, `radio`, `combobox`, `edit`, `listitem`, `treeitem`, `splitbutton`, `document`) in the returned `Point` result while keeping `UiTreeResponsePayload` 100% wire-compatible with `v0.1.9+` clients and strictly read-only.
- Add unit tests for clickable-point clamping and interactive-ancestor promotion rules.

#### [MODIFY] [ui_tree.rs](../../../crates/versyxdesk-core/src/desktop/ui_tree.rs)
- Add `UiTextMatchMode` (`Contains` default, `Exact`, `StartsWith`), `UiElementSelector`:
  ```rust
  #[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
  #[serde(rename_all = "camelCase")]
  pub struct UiElementSelector {
      #[serde(default, skip_serializing_if = "Option::is_none")]
      pub node_id: Option<String>,
      #[serde(default, skip_serializing_if = "Option::is_none")]
      pub role: Option<String>,
      #[serde(default, skip_serializing_if = "Option::is_none")]
      pub name: Option<String>,
      #[serde(default, skip_serializing_if = "Option::is_none")]
      pub automation_id: Option<String>,
      #[serde(default, skip_serializing_if = "Option::is_none")]
      pub match_mode: Option<UiTextMatchMode>,
      #[serde(default, skip_serializing_if = "Option::is_none")]
      pub index: Option<usize>,
      #[serde(default, skip_serializing_if = "Option::is_none")]
      pub scope: Option<UiInspectScope>,
      #[serde(default, skip_serializing_if = "Option::is_none")]
      pub region: Option<ScreenRegion>,
      #[serde(default, skip_serializing_if = "Option::is_none")]
      pub region_name: Option<String>,
      #[serde(default, skip_serializing_if = "Option::is_none")]
      pub ocr_fallback: Option<OcrFallbackMode>,
      #[serde(default, skip_serializing_if = "Option::is_none")]
      pub fallback_x: Option<i32>,
      #[serde(default, skip_serializing_if = "Option::is_none")]
      pub fallback_y: Option<i32>,
  }
  ```
- Add `ResolvedUiTarget` (`source`: `"uia" | "sandbox" | "ocr" | "coordinate_fallback"`, `x`, `y`, `rect`, `node_id`, `role`, `name`, `automation_id`, `is_password`, `display_label`) and deterministic pure-Rust scoring/matching functions (`match_ui_element_from_result`, `rebind_cached_node_in_result`, `pick_best_point_hit_node`).
- Update `format_ui_tree_for_agent` to include node IDs (e.g. `- [n12 button] "Save" @(820,410) 80x30`) so built-in AI agents can reference `nodeId` directly in `click_element` / `type_element` calls.

#### [MODIFY] [types.rs](../../../crates/versyxdesk-core/src/types.rs)
- Re-export `UiElementSelector`, `UiTextMatchMode`, `ResolvedUiTarget`.
- Add `DesktopAction::ClickElement` and `DesktopAction::TypeElement` variants carrying `target: UiElementSelector` plus post-resolution metadata (`resolved_x`, `resolved_y`, `resolved_rect`, `resolved_label`, `resolved_is_password`) for Ghost Action Previews, guardrails, and DVR highlights.
- Update `DesktopAction::clamp_to_desktop` and `DesktopAction::prepare_for_preview` to clamp/sanitize `ClickElement` & `TypeElement` (never echoing password control text or exceeding preview char budgets).

#### [MODIFY] [guardrails.rs](../../../crates/versyxdesk-core/src/desktop/guardrails.rs)
- Enforce `ProtectedZone` checks on `ClickElement` / `TypeElement` resolved coordinates `(resolved_x, resolved_y)` (and `fallback_x`/`fallback_y` if unresolved).
- Enforce `blocked_hotkeys` checks on `TypeElement` (`clear_first` checks `ctrl+a` / `backspace`, `method == Paste` checks `ctrl+v`, `submit == true` checks `enter`, embedded newlines check `enter`/`shift+enter`).

#### [MODIFY] [session_manager.rs](../../../crates/versyxdesk-core/src/desktop/session_manager.rs)
- Maintain a bounded ring (`VecDeque<CachedUiSnapshot>`, cap 3) of recent `UiInspectResult` snapshots per session so `nodeId` lookups can re-bind safely by `{ automation_id, role, name, nearest rect }` during fresh live re-resolution (rejecting stale `nodeId`s if the window changed).
- Add `DesktopSession::resolve_semantic_target(&self, selector: &UiElementSelector) -> Result<ResolvedUiTarget, String>` and `DesktopSession::prepare_semantic_action(&self, action: DesktopAction) -> Result<(DesktopAction, Option<ResolvedUiTarget>), String>`:
  - Always performs a fresh live `inspect_ui` right before acting (no blind stale-coordinate clicks).
  - Returns helpful error feedback listing up to 5 closest visible controls on mismatch so AI agents self-correct in 1 turn.
- Update `execute_action_with_redaction` to resolve `ClickElement` / `TypeElement` freshly before dispatching mouse/keyboard input, re-verify guardrails on the freshly resolved point, focus + optional `Ctrl+A` + `Backspace` when `clear_first: true`, redact text telemetry when `redact_text_telemetry || resolved_is_password`, and record DVR highlights on the resolved `(x, y)`.
- Update `execute_action_sequence_with_redaction`, `format_action_label`, `redact_action_text_payload`, `extract_action_highlight`, and `request_mcp_human_approval` to support `ClickElement` / `TypeElement` (including resolving before MCP per-step approval so Ghost Preview shows exact element bounds & point).

#### [MODIFY] [tools.rs](../../../crates/versyxdesk-core/src/agent/tools.rs) & [runner.rs](../../../crates/versyxdesk-core/src/agent/runner.rs)
- Add `click_element` and `type_element` tool specs in `desktop_tool_specs_for(include_ui_tool)` (and system prompt guidance favoring semantic tools when UIA elements are present).
- Update `tool_call_to_desktop_action`, `parse_strict_sequence_action`, and `classify_submit_action` for `click_element` / `type_element`.
- In `runner.rs`: before entering `AutonomyMode::Confirm` approval wait on `ClickElement` / `TypeElement`, call `session.prepare_semantic_action(...)` so the Ghost Action Preview and `AgentCursor` highlight the exact live control rect & coordinates before the operator approves; re-verify resolution on execution after approval.

#### [MODIFY] [mcp/mod.rs](../../../crates/versyxdesk-core/src/mcp/mod.rs) & [playbooks.rs](../../../crates/versyxdesk-core/src/playbooks.rs)
- Add MCP tools #21 and #22: `desktop_click_element` and `desktop_type_element`.
- Resolve semantic target *before* `track_mcp_call` approval gating so Ghost Action Preview displays exact target geometry + Protected Zone warnings while `AwaitingApproval`. Return `{ ok, resolved: { source, x, y, rect, role, name, automationId } }` (never echoing password values).
- Allow `click_element` and `type_element` in `is_allowed_sequence_action` inside `playbooks.rs`.

#### [MODIFY] [viewport.rs](../../../crates/versyxdesk-app/src/viewport.rs)
- Extend `is_spatial_ghost_action` and `render_ghost_spatial_overlay` to paint `ClickElement` and `TypeElement` resolved UIA bounding boxes (`resolved_rect` amber/rose outline + translucent fill) alongside the click reticle and semantic badge (`CLICK [button] "Save"` / `TYPE [edit] "Search"`).
- For `TypeElement`, render **both** the spatial element overlay on the frame AND the text-draft preview card above the approval banner so operators see where it clicks and what text it types in a single glance.

**Phase 1 Review Gate:** `cargo check --locked --workspace`, `cargo clippy --locked --workspace --all-targets -- -D warnings`, `cargo test --locked --workspace` (including new Sandbox & unit tests for semantic click/type, stale `nodeId` rejection, OCR fallback, Protected Zone blocking, and Ghost Preview metadata), followed by **`/review-versyxdesk-pr`** — resolve & verify every blocker, warning, suggestion, and nit before Phase 2.

---

### Phase 2: Record-to-Playbook ("Show, Don't Prompt" Workflow Recorder)

#### [NEW] [recorder.rs](../../../crates/versyxdesk-core/src/recorder.rs)
- Pure-Rust, zero-GUI workflow recorder state machine and Playbook compiler:
  - `RecordedStep`, `RecordedControlSnap` (`role`, `name`, `automation_id`, `is_password`, `rect`, `window_title`, `process_name`), `RecordedStepParamConfig` (`enabled`, `param_name`, `default_value`, `required`, `secret`).
  - `PlaybookRecorder`:
    - Records human clicks (`Left`, `Right`, `Middle`, automatic double-click coalescing within `500ms` & `<= 6px`, drag detection when down→up delta `> 8px`), printable keys (coalesced into contiguous text buffers with Backspace folding and Enter submit handling), modifier hotkeys (`Win+R`, `Ctrl+S`, etc.), and explicit text/hotkey injections.
    - `attach_uia_snap(step_id, snap)` attaches async `Point` UIA results non-blockingly; if `snap.is_password == true`, automatically converts subsequent typing on that control into a masked `{{password}}` (`secret: true`, `default_value: None`) parameter and redacts the literal preview.
    - `compile_to_upsert_input(...)`: merges snapped `edit`/`combobox`/`document` click + immediately following typing into a single atomic `type_element` step (preserving `fallbackX`/`fallbackY`), emits `click_element` with `fallbackX`/`fallbackY` for snapped clicks (or raw `click` when toggled to Coordinates or when UIA wasn't available), deduplicates auto-generated `PlaybookParam` definitions, and produces a validated `UpsertPlaybookInput` (`PlaybookKind::ActionSequence`).
    - Enforces `MAX_PLAYBOOK_STEPS = 24` with clear step counter feedback.

#### [MODIFY] [lib.rs](../../../crates/versyxdesk-core/src/lib.rs), [playbooks.rs](../../../crates/versyxdesk-core/src/playbooks.rs) & [session_manager.rs](../../../crates/versyxdesk-core/src/desktop/session_manager.rs)
- Export `pub mod recorder;`.
- Raise `MAX_PLAYBOOK_STEPS` to `24` and `MAX_PLAYBOOK_SEQUENCE_BYTES` to `64 * 1024` in `playbooks.rs`, and pass `max_steps` explicitly (`8` for MCP/REST `action-sequence`, `MAX_PLAYBOOK_STEPS` for Playbook execution) into `execute_action_sequence_with_redaction`.
- Update `render_playbook_as_mcp_prompt` so >8-step `ActionSequence` playbooks are formatted cleanly as ordered <=8-step chunks for MCP clients.

#### [MODIFY] [state.rs](../../../crates/versyxdesk-app/src/state.rs), [viewport.rs](../../../crates/versyxdesk-app/src/viewport.rs), [agent_tab.rs](../../../crates/versyxdesk-app/src/sidebar/agent_tab.rs) & [topbar.rs](../../../crates/versyxdesk-app/src/topbar.rs)
- Wire non-blocking human input recording hooks into viewport mouse-down/up, `handle_viewport_key_down`, `send_human_hotkey`, and `send_human_type_text` when `playbook_recording` is active on the current session:
  - On `mouse_down`, immediately forward input (`0ms` delay) AND fire a bounded 600ms async `session.inspect_ui(Point)` lookup on `tokio_rt` to snap the target control *before* the click dismisses dialogs/menus!
- Add `● Record` CTA in the Agent tab Playbooks header + live floating `● REC · N steps · Stop & Review` HUD pill in `viewport.rs` (also accessible when sidebar is collapsed).
- Add an interactive **Review & Parameterize Recording** panel inside the Agent tab Playbooks section:
  - Per-step list with semantic `[UIA: button "Save"]` vs `(x, y)` toggle, 1-click **`{{param}}`** toggle on text steps (auto-named from control label, editable param name + default + **`Secret`** toggle), move up/down, delete step, Playbook name/description/scope (`Global` / `This Host`), and **Save Playbook** CTA.
  - Strictly obey GPUI/Taffy invariants (`flex().flex_col().overflow_hidden()`, `theme::styled_input` / `theme::styled_textarea`, fixed-point input sync, no `.overflow_hidden()` on grid cards).

**Phase 2 Review Gate:** Unit + integration tests for coalescing, double-click/drag detection, UIA snap attachment, password auto-masking, `{{param}}` compilation, and Sandbox replay of a recorded `ActionSequence` playbook, followed by **`/review-versyxdesk-pr`** — resolve & verify every blocker, warning, suggestion, and nit before Phase 3.

---

### Phase 3: Additional Native AI Providers (Google Gemini, OpenAI-Compatible Endpoints & Antigravity CLI `agy` Harness)

#### [MODIFY] [types.rs](../../../crates/versyxdesk-core/src/types.rs) & [tools.rs](../../../crates/versyxdesk-core/src/agent/tools.rs)
- Add `ProviderId::Gemini` (`"gemini"`) and `ProviderId::OpenAICompat` (`"openai-compat"`).
- Add `HarnessPreset::Antigravity` (`"antigravity"`, `command_name() -> "agy"`) to `HarnessPreset`!
- Add `GeminiProviderConfig`, `SanitizedGeminiConfig`, `OpenAICompatAuthStyle` (`Bearer`, `ApiKeyHeader`, `None`), `OpenAICompatProviderConfig`, `SanitizedOpenAICompatConfig` with `#[serde(default)]` on `ProvidersConfig` for zero-breakage upgrades from `v0.1.22`.
- Add `to_gemini_tools_for(include_ui_tool: bool)` in `agent/tools.rs` converting desktop tool schemas (including Phase 1's `click_element` & `type_element`) to Gemini `functionDeclarations`.

#### [MODIFY] [harness.rs](../../../crates/versyxdesk-core/src/agent/providers/harness.rs) & [diagnostics.rs](../../../crates/versyxdesk-core/src/diagnostics.rs)
- Add `(HarnessPreset::Antigravity, "Antigravity CLI (agy)", "agy", true)` to `KNOWN_HARNESSES` for automatic PATH discovery (`agy.exe` / `agy`).
- **Strict Section 6 ToS Compliance Guard:**
  - `HarnessPreset::Antigravity` runs **exclusively in `HarnessMode::Mcp`** (never raw `VisionLoop` proxying, never extracting/touching OAuth tokens). If a caller attempts `run_harness_step` (`VisionLoop`) with `HarnessPreset::Antigravity`, return a clear error explaining that Antigravity CLI runs in MCP Native mode only so Antigravity remains the agent harness.
  - In `run_harness_mcp_task`, create an isolated ephemeral workspace temp directory (cleaned up via RAII drop guard + stale-dir sweeper, owner-restricted ACL) containing `.agents/mcp_config.json` with `"versyxdesk": { "serverUrl": "<mcp_url>", "headers"? }` (passing `Authorization: Bearer` from env ONLY if `VERSYXDESK_API_TOKEN` is set, never persisted). Run `agy -p --output-format text --dangerously-skip-permissions` (or `--mode plan` when `ask_only == true` so Ask mode cannot mutate files/tools) with `current_dir(&ephemeral_ws)` and optional `--model <validated_model>` + `extra_args`! *(During implementation we will smoke-test that `agy -p` picks up `<cwd>/.agents/mcp_config.json` cleanly, and support passing `--add-dir` / fallback instructions cleanly.)*
  - Add `list_antigravity_models()` helper parsing `agy models` output (with `CREATE_NO_WINDOW`, 6s timeout) so operators can pick from their live available Antigravity models (`gemini-4-neon-*`, `gemini-4-carbon-*`, `gemini-4-hydrogen-*`, etc.) in the UI!
- Update `diagnostics.rs`: add `ProviderId::Gemini` / `ProviderId::OpenAICompat` to `provider_label` and zero-secret provider summary table (redacting custom base URLs when `mask_hosts == true`), and refine `McpClientKind::Antigravity` hint to note `~/.gemini/config/mcp_config.json` or `agy mcp add --type http versyxdesk <url>`.

#### [NEW] [gemini.rs](../../../crates/versyxdesk-core/src/agent/providers/gemini.rs)
- Implement `fetch_gemini_models()` (`GET {base}/v1beta/models` with `x-goog-api-key` header, filtering `generateContent`-capable models, with curated Gemini 2.5/2.0 fallbacks).
- Implement `run_gemini_step(ctx)`:
  - Validates `base_url` via `validate_outbound_provider_url`.
  - Sends `POST {base}/v1beta/models/{model}:generateContent` with `x-goog-api-key` header (never query param), `systemInstruction`, PNG `inlineData`, `tools: [{ functionDeclarations }]`, optional `thinkingConfig`.
  - Parses `thought` parts, `text` parts, and `functionCall` → `tool_call_to_desktop_action` (with JSON-text fallback).
  - Unit tests for request construction, model filtering, and response/error parsing.

#### [NEW] [openai_compat.rs](../../../crates/versyxdesk-core/src/agent/providers/openai_compat.rs)
- Define 1-click preset metadata (`OpenRouter`, `LM Studio`, `vLLM`, `Azure OpenAI`, `LiteLLM`, `Custom`).
- Implement `fetch_openai_compat_models()` (`GET {base}/models`, optional `?api-version=...`, auth header per `OpenAICompatAuthStyle`).
- Implement `run_openai_compat_step(ctx)`:
  - Validates `base_url` via `validate_outbound_provider_url` (allowing loopback `127.0.0.1`/`localhost` for LM Studio/vLLM/LiteLLM while blocking link-local/metadata SSRF).
  - Sends `POST {base}/chat/completions` (supporting Azure `?api-version=...` and `api-key` header) with `image_url` data URI + OpenAI function `tools`.
  - Automatically falls back to JSON-block mode if `supports_tools == false` or server returns a tools-unsupported error.
  - Extracts `reasoning_content` / `reasoning`, `content`, and `tool_calls[0]` cleanly.
  - Unit tests for auth modes, Azure URL/query composition, tool-call parsing, and JSON fallback.

#### [MODIFY] [providers/mod.rs](../../../crates/versyxdesk-core/src/agent/providers/mod.rs), [runner.rs](../../../crates/versyxdesk-core/src/agent/runner.rs), [config.rs](../../../crates/versyxdesk-core/src/store/config.rs), [backup.rs](../../../crates/versyxdesk-core/src/store/backup.rs) & [server/providers.rs](../../../crates/versyxdesk-core/src/server/providers.rs)
- Wire `Gemini` and `OpenAICompat` into `test_provider`, `AgentRunner::start_run` / `execute_run_loop`, `ConfigStore::update_provider_config` (also auto-forcing `HarnessMode::Mcp` when `HarnessPreset::Antigravity` is saved!), `get_sanitized_config`, `unseal_config_from_disk` / `seal_config_for_disk` (DPAPI + Passphrase Vault!), `sanitize_providers_for_backup`, and REST endpoints (`/api/providers/gemini/*`, `/api/providers/openai-compat/*`, `/api/providers/local-harness/antigravity/models`).

#### [MODIFY] [theme.rs](../../../crates/versyxdesk-app/src/theme.rs), [state.rs](../../../crates/versyxdesk-app/src/state.rs), [providers_tab.rs](../../../crates/versyxdesk-app/src/sidebar/providers_tab.rs) & [agent_tab.rs](../../../crates/versyxdesk-app/src/sidebar/agent_tab.rs)
- Add `ProvidersSubTab::Gemini` and `ProvidersSubTab::OpenAICompat`.
- Expand the provider selector in `providers_tab.rs` to a clean 2×3 grid (no `.overflow_hidden()` on auto-height grid cards!).
- Add dedicated **Google Gemini** and **OpenAI-Compatible** configuration cards (preset chips, secret API key input, auth-style segmented control, live model discovery dropdown + custom model entry, Base URL, optional Azure API version, Tools toggle, Save & Activate + Test).
- Update **Local Harness** card in `providers_tab.rs` to include the **`Antigravity (agy)`** preset chip, lock its execution mode pill to **MCP Native** (with a concise tooltip explaining ToS-compliant MCP-only mode), and offer quick model chips / discovery from `agy models`.
- Update active provider summary pill in `agent_tab.rs`.

**Phase 3 Review Gate:** Unit + integration tests for Vault DPAPI/Passphrase roundtrip & `.vxdbackup` sealing on Gemini/OpenAI-Compat keys, SSRF URL blocking, mock-HTTP provider inference/model discovery tests, `Antigravity` harness MCP-only guard & ephemeral `.agents/mcp_config.json` generation, REST routes, and `clippy -D warnings`, followed by **`/review-versyxdesk-pr`** — resolve & verify every blocker, warning, suggestion, and nit before Phase 4.

---

### Phase 4: Concurrent Per-Session Agent Runs & Fleet Playbook Dispatch

#### [MODIFY] [runner.rs](../../../crates/versyxdesk-core/src/agent/runner.rs) & [session_manager.rs](../../../crates/versyxdesk-core/src/desktop/session_manager.rs)
- Upgrade `AgentRunner` from singleton `active_run` / `abort_tx` to per-session maps:
  - `active_runs: Mutex<HashMap<String, AgentRunState>>` (keyed by `session_id`)
  - `abort_txs: Mutex<HashMap<String, (String, watch::Sender<bool>)>>` (keyed by `session_id`)
  - `pending_approvals: Mutex<HashMap<String, PendingAgentApproval>>` (tracking `session_id`, `run_id`, `step_id`, `tx`)
  - `history: Mutex<Vec<AgentRunState>>` (cap 60 across all sessions)
- Provide per-session & global methods (`get_active_run_for_session`, `list_active_runs`, `stop_run_for_session`, `stop_run_by_id`, `stop_all_runs`, `list_pending_approvals`) while keeping backwards-compatible `get_active_run()` / `stop_run()`.
- Update `RunCleanupGuard` to only clean up its own `session_id` + `run_id`.
- Hook `SESSION_MANAGER.delete_session` to call `AGENT_RUNNER.stop_run_for_session(&id)` and Vault lock to call `AGENT_RUNNER.stop_all_runs()`.

#### [NEW] [fleet.rs](../../../crates/versyxdesk-core/src/fleet.rs)
- Add `FLEET_DISPATCHER` managing concurrent batch Playbook dispatches across selected saved hosts (capped at `MAX_CONCURRENT_SESSIONS = 16`, strictly validated against `ConfigStore` hosts, honoring `ui.show_sandbox`, never accepting arbitrary hostnames/credentials):
  - Validates parameters once via `render_playbook_for_execution` before fanning out (never storing secret param values in dispatch status or history).
  - Reuses connected sessions or auto-connects new sessions (waiting up to `connect_timeout_ms` for liveness & first frame; respects host Knock-to-Connect).
  - Runs `Prompt` playbooks via concurrent per-session `AGENT_RUNNER.start_run` and `ActionSequence` playbooks via concurrent per-session `execute_action_sequence_with_redaction` (enforcing per-host guardrails and secret telemetry redaction).
  - Tracks live `FleetDispatchRun` + per-target `FleetTargetStatus` (`Queued | Connecting | Running | AwaitingApproval | PausedBeforeSubmit | Completed | Failed | Cancelled`) with `cancel_dispatch(dispatch_id)`.

#### [MODIFY] [types.rs](../../../crates/versyxdesk-core/src/types.rs), [server/mod.rs](../../../crates/versyxdesk-core/src/server/mod.rs) & [server/playbooks.rs](../../../crates/versyxdesk-core/src/server/playbooks.rs)
- Add unified `PendingApprovalItem` (`kind: AgentStep | McpCall`, `session_id`, `host_name`, `item_id`, `label`, `action_summary`, `timestamp`).
- Update `GET /api/health` (add `activeAgentRuns` alongside `activeAgentRun`), `GET /api/agent/run?sessionId=...` (returns `activeRun`, `activeRuns`, `history`), `POST /api/agent/stop` (accepts optional `{ sessionId?, runId?, all? }`), and add `GET /api/approvals`.
- Add human-only REST routes: `POST /api/playbooks/{id}/fleet-run`, `GET /api/playbooks/fleet`, `GET /api/playbooks/fleet/{dispatchId}`, `POST /api/playbooks/fleet/{dispatchId}/cancel`.

#### [MODIFY] [state.rs](../../../crates/versyxdesk-app/src/state.rs), [agent_tab.rs](../../../crates/versyxdesk-app/src/sidebar/agent_tab.rs), [topbar.rs](../../../crates/versyxdesk-app/src/topbar.rs) & [launcher.rs](../../../crates/versyxdesk-app/src/launcher.rs)
- Scope `AgentTab` active run & Stop button to the active session, with a `This Session | All (N active)` filter toggle so operators can inspect any concurrent session's run.
- Add **Unified Co-Pilot Approval Queue** card in `agent_tab.rs` + clickable amber badge in `topbar.rs` / session tabs showing pending Co-Pilot & MCP approvals across ALL open sessions with **`Jump`**, **`Approve`**, and **`Deny`** actions.
- Add per-tab running / approval-waiting indicator dots in `render_session_tabbar`.
- Add **Fleet Playbook Dispatch** drawer/panel launchable from any Playbook row (`Fleet`) in `agent_tab.rs` AND from a `"Run Playbook Across Hosts"` action in Mission Control (`launcher.rs`): host multi-select checkboxes, `{{param}}` form (secret-masked), live per-host status cards with `Jump` / `Stop Fleet`.

**Phase 4 Review Gate:** Unit + integration tests for concurrent multi-session runs on independent Sandbox sessions, isolated per-session stop & approval resolution, session-disposal run abort, unified approval queue, and multi-host fleet dispatch (both `Prompt` and `ActionSequence`, secret redaction, cancel), followed by **`/review-versyxdesk-pr`** — resolve & verify every blocker, warning, suggestion, and nit before Phase 5.

---

### Phase 5: Visual Region Watchers & Smart Alerts ("Watch This Region")

#### [NEW] [watchers.rs](../../../crates/versyxdesk-core/src/desktop/watchers.rs)
- Implement `REGION_WATCHER_MANAGER` (bounded: `MAX_WATCHERS_PER_SESSION = 8`, `MAX_TOTAL_WATCHERS = 24`):
  - `RegionWatcherConfig`: `name`, `region` / `region_name`, `trigger` (`VisualSettle`, `VisualChange`, `OcrMatch { pattern, match_mode: Contains | Exact | Wildcard, case_sensitive, invert }`), `poll_interval_ms` (`500..=60_000`), `cooldown_ms`, `repeating`, `notify_toast`, optional `trigger_playbook_id` + non-secret `playbook_params` (rejects `secret: true` params).
  - Pure-Rust linear-time pattern matcher (`match_ocr_pattern`) supporting `Contains`, `Exact`, and `Wildcard` (`*`, `?`, `|` OR-alternation) with `case_sensitive` and `invert`.
  - Reactive per-watcher Tokio task holding `Weak<DesktopSession>` (zero session leaks): subscribes to `frame_tx`, diffs region samples on `spawn_blocking` only when `frame.seq` advances, invokes `run_local_windows_ocr` on `spawn_blocking` only on initial check or when pixels actually changed, fires `SessionStreamEvent::RegionWatcherTriggered` + optional Playbook trigger (respecting host guardrails).
  - Auto-cancels watchers on `SESSION_MANAGER.delete_session(&id)` and Vault Lock.

#### [MODIFY] [desktop/mod.rs](../../../crates/versyxdesk-core/src/desktop/mod.rs), [types.rs](../../../crates/versyxdesk-core/src/types.rs), [session_manager.rs](../../../crates/versyxdesk-core/src/desktop/session_manager.rs) & [server/sessions.rs](../../../crates/versyxdesk-core/src/server/sessions.rs)
- Export `watchers` module and add `SessionStreamEvent::RegionWatcherUpdate` / `RegionWatcherTriggered`.
- Add human-only REST routes: `GET /api/watchers`, `GET/POST /api/sessions/{id}/watchers`, `DELETE /api/sessions/{id}/watchers/{watcherId}`, `POST /api/sessions/{id}/watchers/{watcherId}/toggle`.
- Clean up session watchers inside `SESSION_MANAGER.delete_session`.

#### [NEW] [notifications.rs](../../../crates/versyxdesk-app/src/notifications.rs)
- Dedicated Win32 STA notification worker thread (zero GPUI `RefCell` re-entrancy, zero new crates):
  - Lazily registers a single hidden message-only window + `Shell_NotifyIconW` (`NIF_INFO` + embedded app icon) to deliver native Windows 10/11 Action Center toast notifications when a Region Watcher fires (and cleans up `NIM_DELETE` cleanly on app exit).
  - Clicking the Windows notification restores & focuses the main VersyxDesk window (via channel → GPUI) and switches to the alerting session tab.
  - Also flashes the taskbar softly via `FlashWindowEx` when VersyxDesk is unfocused.

#### [MODIFY] [main.rs](../../../crates/versyxdesk-app/src/main.rs), [state.rs](../../../crates/versyxdesk-app/src/state.rs), [controls_tab.rs](../../../crates/versyxdesk-app/src/sidebar/controls_tab.rs) & [viewport.rs](../../../crates/versyxdesk-app/src/viewport.rs)
- Extend `ViewportDrawTarget` with `RegionWatcher` so clicking **"+ Watch Region"** lets operators drag-select any rectangle directly over the live remote desktop canvas (reusing the exact same drag-to-draw flow as Saved Regions & Protected Zones!).
- Add a 1-click **"Watch"** button on every Saved Region row in `controls_tab.rs`.
- Add a **"Region Watchers & Smart Alerts"** card in `controls_tab.rs` for creating, pausing/resuming, re-arming, and deleting watchers (Mode: `Visual Settle` | `Visual Change` | `OCR Text`, pattern + case/invert toggles, Notify Windows Toast checkbox, optional Playbook auto-trigger dropdown, live status badge + last OCR snippet).
- Render active watched regions as subtle emerald/cyan dashed overlays with `[WATCH]` / `[TRIGGERED]` badges on `viewport.rs` when overlays are active or a watcher is armed.
- Surface triggered alerts as clickable in-app banners (`Jump to Session`) alongside native Windows notifications.

**Phase 5 Review Gate:** Unit + integration tests for visual-settle and visual-change watcher triggers on Sandbox, OCR pattern matching (`Contains`, `Exact`, `Wildcard`, `|`, `invert`, `case_sensitive`), secret-param rejection on Playbook triggers, session-disposal cleanup, and REST endpoints, followed by **`/review-versyxdesk-pr`** — resolve & verify every blocker, warning, suggestion, and nit.

---

### Final Milestone Verification, Docs Sync & Local Deploy

#### [MODIFY] [ROADMAP.md](../../../docs/ROADMAP.md), [AGENT-API.md](../../../docs/AGENT-API.md) & [AGENTS.md](../../../AGENTS.md)
- Update `docs/ROADMAP.md` Milestone 11 checkboxes.
- Update `docs/AGENT-API.md` with the 22 MCP tools (`desktop_click_element`, `desktop_type_element`), Gemini & OpenAI-Compatible provider routes, concurrent per-session `/api/agent/*` & `/api/approvals`, Fleet Playbook Dispatch routes, and Region Watchers routes (explicitly documenting human-only exclusions).
- Update `AGENTS.md` workspace map (`recorder.rs`, `fleet.rs`, `watchers.rs`, `gemini.rs`, `openai_compat.rs`, `notifications.rs`).

---

## Verification Plan

### Automated Tests (Run After Every Phase & Before Final Review)

```powershell
cargo check --locked --workspace
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
```

New unit & integration tests added across `crates/versyxdesk-core/tests/engine_tests.rs` and module `#[cfg(test)]` suites:
1. **Phase 1:** Semantic `desktop_click_element` & `desktop_type_element` against Sandbox UIA (by `nodeId`, `{ role, name }`, `automationId`, `index`, `clearFirst`, `submit`), stale `nodeId` rejection, OCR fallback matching, Protected Zone guardrail blocking on resolved coords, Ghost Action Preview metadata & clamping, host UIA clickable-point & interactive-ancestor unit tests.
2. **Phase 2:** `PlaybookRecorder` click/double-click/drag/typing/backspace/hotkey coalescing, async UIA snap attachment, `is_password` auto-secret parameterization, `ActionSequence` compilation (up to 24 steps), end-to-end replay against Sandbox with secret telemetry redaction.
3. **Phase 3:** Gemini & OpenAI-Compatible request/response/tool-call/fallback parsing, Azure `api-key` + `api-version` handling, SSRF URL rejection, Windows DPAPI / Passphrase Vault seal/unseal roundtrip + `.vxdbackup` sanitization, `HarnessPreset::Antigravity` MCP-only enforcement & ephemeral `.agents/mcp_config.json` generation, REST `/api/providers/gemini/*`, `/api/providers/openai-compat/*`, & `/api/providers/local-harness/antigravity/models`.
4. **Phase 4:** Concurrent `AgentRunner` runs across 2+ independent Sandbox sessions, isolated per-session stop and approval resolution, session-disposal run abort, `GET /api/approvals` unified queue, `FLEET_DISPATCHER` batch execution (`Prompt` & `ActionSequence`, secret redaction, cancel, host validation).
5. **Phase 5:** `REGION_WATCHER_MANAGER` visual-change and visual-settle triggers on Sandbox, linear-time OCR pattern matching (`Contains`, `Exact`, `Wildcard`, `|`, `invert`), Playbook auto-trigger + secret-param rejection, session disposal cleanup, REST `/api/sessions/{id}/watchers`.

### Isolated Live Smoke Verification

Launch `versyxdesk.exe` against an isolated temp data directory and port:

```powershell
$env:VERSYXDESK_DATA_DIR = "$env:TEMP\versyxdesk-m11-smoke"
$env:VERSYXDESK_PORT     = "4691"
cargo run -p versyxdesk-app --bin versyxdesk
```

Verify interactively against the built-in **Windows 11 Agent Sandbox** (and optionally a local isolated `versyxdesk-host --bind 127.0.0.1 --port 14685 --data-dir "$env:TEMP\versyxdesk-host-m11"`):
- `POST /mcp` (`initialize`, `tools/list` → 22 tools, `desktop_click_element`, `desktop_type_element` with Ghost Action Preview in `ConfirmAll` mode).
- Record a multi-step Sandbox workflow (`Record` → click Calculator/Notepad controls → type text → `Stop & Review` → mark `{{param}}` → Save → 1-click Run).
- Switch through all 6 Provider cards in `Providers` tab (`Fit`/`Fill`/`1:1` viewport responsiveness, zero layout collapse, zero console/RefCell errors).
- Open 2 sessions simultaneously, verify per-session agent runs, unified Approval Queue, and Fleet Playbook Dispatch.
- Draw a Region Watcher over Sandbox Notepad/Calculator, trigger visual settle / OCR match, confirm native Windows notification & in-app alert banner.

### Final Full-Milestone Review & Local Deploy

1. Execute **`/review-versyxdesk-pr`** across the complete Milestone 11 diff (`main...HEAD`), checking all Rust, GPUI/Taffy, VRAM, threading, Windows OS hygiene, and security invariants.
2. Resolve and verify **every** blocker, warning, suggestion, and nit (re-running `cargo check`, `cargo clippy -D warnings`, and `cargo test`).
3. Execute **`/versyxdesk-local-deploy`**:
   ```powershell
   cargo build --locked --release --workspace
   Copy-Item "target\release\versyxdesk.exe"        "<staging-dir>\VersyxDesk.exe"        -Force
   Copy-Item "target\release\versyxdesk-host.exe"   "<staging-dir>\VersyxDesk-Host.exe"   -Force
   Copy-Item "target\release\versyxdesk-server.exe" "<staging-dir>\VersyxDesk-Server.exe" -Force
   ```
   Verify file sizes and timestamps in `<staging-dir>\VersyxDesk*.exe` before reporting completion.
