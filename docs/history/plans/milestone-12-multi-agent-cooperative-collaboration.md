# Milestone 12 Implementation Plan — Multi-Agent Cooperative Desktop Collaboration

Enable up to **8 AI agents** (default **4**, configurable `1..=8` slider) to collaborate cleanly on the **same live Windows desktop** — whether autonomously decomposed by a built-in provider (ChatGPT Sub, Claude, Gemini, OpenAI-Compatible, Ollama), driven by a Local Harness's native subagents (`agy`, Claude Code, Codex, OpenCode) over MCP, or spawned manually by the operator — with **zero input trampling**, **guaranteed screenshot freshness**, **strict human preemption**, and **zero overhead when running solo**.

> [!IMPORTANT]
> **Branching, Versioning & Quality Gates**
> - Work on `develop`, keeping root [Cargo.toml](../../../Cargo.toml) at `0.1.23` (`Cargo.lock` untouched — **zero new external crates**) and marking Milestone 12 items `[~]` *(on `develop`)* in [docs/ROADMAP.md](../../../docs/ROADMAP.md) until `/release-versyxdesk` (`v0.1.24`).
> - **Mandatory `/review-versyxdesk-pr` Gate after EVERY Phase (Phases 1–4):** Every blocker, warning, suggestion, and nit is resolved and re-verified before advancing to the next phase.
> - **Mandatory Final Full-Milestone Review:** Full diff review across all 4 phases (`origin/main...HEAD`), resolving and verifying every finding, followed by isolated live smoke tests and `/versyxdesk-local-deploy`.

---

## Architecture Overview

```mermaid
flowchart LR
    subgraph BuiltIn["Built-In Co-Pilot (ChatGPT Sub / Claude / Gemini / Ollama)"]
        Lead["Lead Agent\n(optional spawn_agents, depth=1)"]
        W1["Co-Agent 1 (Emerald)"]
        W2["Co-Agent 2 (Sky)"]
        Lead -. "delegates subtasks" .-> W1 & W2
    end

    subgraph Harness["Local Harness / External MCP (agy, Claude Code, Codex)"]
        M1["MCP Subagent A"]
        M2["MCP Subagent B"]
    end

    subgraph Core["DesktopSession + SessionCoopState"]
        Lease["FIFO Input Lease\n(tokio::sync::Mutex)"]
        Fresh["Freshness Gate\n(input_epoch + frame_seq + visual_diff)"]
        Settle["Post-Action Settle Barrier\n(<= 280ms frame_rx.changed)"]
        Board["Shared Coordination Board\n(Notes, Claims, Redacted Peer Log)"]
    end

    subgraph Target["Remote Desktop"]
        Host["Versyx Native v2 Host\n(SendInput + Window Focus)\nor Sandbox / RDP / VNC"]
    end

    Lead & W1 & W2 & M1 & M2 -- "LLM inference in parallel" --> Fresh
    Lead & W1 & W2 & M1 & M2 <-- "post_note / desktop_coop_board\n(no lease needed)" --> Board
    Fresh -- "Acquire FIFO lease" --> Lease
    Lease -- "Stale? Re-observe" --> W1
    Lease -- "Focus HWND + Atomic Input" --> Host
    Host -- "Updated RgbaFrame (seq++)" --> Settle
    Settle -- "Release lease & bump input_epoch" --> Lease
```

### Confirmed Design Decisions

1. **Configurable Concurrency Cap (`1..=8`, default `4`):**
   - Persisted as `agent.maxAgentsPerSession` in `config.json` (clamped `1..=8`, default `4`; global active run cap `MAX_TOTAL_ACTIVE_AGENT_RUNS = 24`).
   - Curated **8-color high-contrast reticle palette**: Emerald (`#22c55e`), Sky (`#38bdf8`), Amber (`#f59e0b`), Violet (`#a78bfa`), Rose (`#fb7185`), Cyan (`#22d3ee`), Lime (`#a3e635`), Orange (`#fb923c`).
   - Setting the slider to `1` disables cooperative delegation completely (zero extra prompt tokens, solo-only).
2. **Smart Hybrid Screenshot Freshness:**
   - **Pre-observation wait:** If a peer currently holds `input_lease`, wait cleanly (bounded, abort-aware) for the peer's action + settle barrier to finish before taking a screenshot so no agent observes a half-finished stroke or partial typing.
   - **Pre-execution freshness gate (inside `input_lease`):**
     - `input_epoch` unchanged → execute immediately (0 ms overhead).
     - Peer mutated a disjoint `workspace_region` → run off-thread `visual_diff` inside the agent's own region; if zero significant pixel change occurred (and target window is re-focused inside the lease), execute without wasting an LLM call!
     - Overlapping / shared canvas (e.g., MS Paint) or changed target region → defer execution cleanly, release the lease, and re-ground with a fresh screenshot + UIA snapshot (up to `MAX_STALE_RETRIES_PER_STEP = 2` free retries per step so peers don't burn `max_steps` while preventing livelock).
   - **Post-action settle barrier (inside `input_lease`):** Wait up to `280 ms` (abort-aware) for `frame_rx.changed()` (`RgbaFrame.seq` advance) before handing off the lease so the next queued agent immediately observes the updated desktop.
3. **Security & MCP Boundary (Option B + Built-In Lead Delegation):**
   - **Built-in providers (ChatGPT Sub, Claude, Gemini, OpenAI-Compat, Ollama):** Lead agent receives `spawn_agents` when `maxAgentsPerSession > 1` (strictly **depth-1** via `parent_run_id` — children can never spawn grandchildren; Co-Pilot approval gated in `Confirm` mode; inherits autonomy mode without escalation; `Esc` / Stop All stops the lead and its spawned team together).
   - **Local Harnesses (`agy`, Claude Code, Codex, OpenCode) & External MCP (22 → 25 tools):** Spawning built-in API agents stays strictly **excluded from MCP** (zero risk of external MCP burning API keys), while MCP gains **3 cooperative tools** (`desktop_list_windows`, `desktop_focus_window`, `desktop_coop_board`) plus shared FIFO `input_lease`, `inputEpoch` / `frameSeq` returned from `desktop_screenshot`, and optional `expectedInputEpoch` / `agentLabel` / `workspaceRegion` freshness checks — all obeying MCP Co-Pilot approval gates, Protected Zones, `allow_input`, and `423 Locked` Vault gating.

---

## Phase 1 — Multi-Agent Per-Session Runtime, Configurable Cap & Cooperative Input Lease Engine

**Goal:** Upgrade `AgentRunner` and `DesktopSession` to run up to `maxAgentsPerSession` (`1..=8`) concurrent agents safely on one session with fair FIFO atomic input leasing, ref-counted `ControlMode` restoration, built-in lead-agent `spawn_agents` delegation, and immediate human preemption.

### Proposed Changes

#### [NEW] `crates/versyxdesk-core/src/desktop/coop.rs`
- Define `SessionCoopState` (owned per `DesktopSession` via `Arc<SessionCoopState>`):
  - `input_lease: tokio::sync::Mutex<()>` — fair FIFO async mutex serializing atomic desktop mutations (`DesktopAction`, `ActionSequence` Playbooks, MCP mutating tool calls, and clipboard-paste combos) while LLM inference and approval waits hold **zero** lease locks.
  - `input_epoch: AtomicU64` — incremented on every completed leased mutation and every human mouse/keyboard event.
  - `human_yield_until_ms: AtomicI64` — bumped by `600 ms` on live human mouse/keyboard events so queued agent leases politely yield while the human is actively interacting.
  - `active_lease: Mutex<Option<ActiveInputLease>>` & `queued_waiters: Mutex<Vec<LeaseWaiterInfo>>` + `revision: AtomicU64` (lock-free UI polling).
  - RAII `InputLeaseGuard` guaranteeing lease release, waiter cleanup, `AgentLeaseUpdate` broadcast, and automatic modifier-key release (`release_modifier_keys_to_target`) even on cancellation/error.
  - Per-session `Autonomous` control-mode refcount (`acquire_auto_mode` / `release_auto_mode`) so `ControlMode::Human → Autonomous` restores `prev_mode` **only** when the last `Autonomous` run on that session exits (and only if the operator didn't manually change mode).

#### [MODIFY] [types.rs](../../../crates/versyxdesk-core/src/types.rs) & [config.rs](../../../crates/versyxdesk-core/src/store/config.rs)
- Add `max_agents_per_session: u32` (`#[serde(default = "default_max_agents_per_session")]`, default `4`, clamped `1..=8`) to `AgentConfig` in `types.rs` and normalize/persist cleanly in `config.rs` (including `.vxdbackup` round-trip).
- Add backwards-compatible (`#[serde(default, skip_serializing_if = "Option::is_none")]`) fields on `AgentRunState`:
  - `parent_run_id: Option<String>` (enforces strict depth-1 spawning)
  - `agent_label: Option<String>`
  - `agent_color: Option<String>`
  - `workspace_region: Option<ScreenRegion>` & `workspace_region_name: Option<String>`
  - `target_window: Option<AgentWindowTarget>`
  - `stale_retries: u32`
- Add `AgentStepStatus::StaleRetried`, `DesktopAction::SpawnAgents { agents: Vec<SpawnCoAgentSpec> }`, `ActiveInputLease`, `LeaseWaiterInfo`, `SessionLeaseSnapshot`, `AgentWindowTarget`, `RemoteWindowInfo`, `CoopBoardEntry`, `CoopBoardKind`, `CoopClaimInfo`, `SessionCoopBoardSnapshot`.
- Extend `SessionStreamEvent::AgentCursor` with optional `run_id`, `agent_label`, `agent_color` and add `SessionStreamEvent::AgentLeaseUpdate { session_id, lease }`.
- Extend `PendingApprovalItem` with optional `agent_label`, `agent_color`.

#### [MODIFY] [runner.rs](../../../crates/versyxdesk-core/src/agent/runner.rs) & [tools.rs](../../../crates/versyxdesk-core/src/agent/tools.rs)
- Re-key `active_runs` and `abort_txs` by **`run_id`** (replacing `session_id` keys):
  - Enforce configured `max_agents_per_session` (`1..=8`) and global `MAX_TOTAL_ACTIVE_AGENT_RUNS = 24` atomically under `active_runs.lock()`.
  - Auto-assign lowest unused slot `0..8` (`Agent 1`..`Agent 8` + 8-color palette) when label/color is omitted.
  - Add `list_active_runs_for_session(session_id) -> Vec<AgentRunState>` while keeping `get_active_run_for_session(session_id)` backwards-compatible.
  - `stop_run_for_session(session_id)` stops **all** live runs on that session; `stop_run_by_id(run_id)` stops that run — and when stopping a lead run, optionally cascades cleanly to its spawned children (`stop_run_and_children_by_id` vs single worker stop).
  - Wire **`spawn_agents`** tool in `tools.rs` & `runner.rs` (offered ONLY to non-child lead runs when `max_agents_per_session > 1` and `autonomy_mode != AutonomyMode::Ask`):
    - In `Confirm` mode: pauses for explicit human Co-Pilot approval showing the proposed team roster & goals before launching!
    - In `Autonomous` mode: spawns child runs atomically (capped by remaining slots up to `max_agents_per_session`), inheriting provider, model, `autonomy_mode`, and bounded `max_steps`, with `parent_run_id = Some(lead.run_id)`.
    - Inject live peer/child run status summary into the lead agent's turn prompt so it can work alongside them or wait and summarize cleanly.
  - Default `TypeText` / `TypeElement` to Unicode typing (`TypeMethod::Keys`) whenever >1 live agent is active on the session unless `Paste` was explicitly requested (eliminating shared clipboard contention).

#### [MODIFY] [session_manager.rs](../../../crates/versyxdesk-core/src/desktop/session_manager.rs) & [server/mod.rs](../../../crates/versyxdesk-core/src/server/mod.rs)
- Attach `coop: Arc<SessionCoopState>` to `DesktopSession`, unifying `action_sequence_lock` into `coop.input_lease` and routing MCP mutating actions through the same FIFO `input_lease`.
- Hook `coop.record_human_input()` in human mouse/key dispatch (`ActionSource::Human`) and add `release_modifier_keys_to_target()`.
- Extend `POST /api/agent/run` with optional `agentLabel`, `agentColor`, `workspaceRegion`, `workspaceRegionName`, `targetWindow`; add `GET /api/agent/runs` (optional `?sessionId=`); ensure `POST /api/agent/stop` supports `{ runId }`, `{ sessionId }`, or `{ all: true }` (all `423 Locked` Vault-gated).

### Phase 1 Verification & Review Gate
- Unit & integration tests (`coop.rs` + `engine_tests.rs`): configurable `1..=8` cap enforcement, 2–8 concurrent runs on one Sandbox session, lead-agent `spawn_agents` (depth-1 enforcement, `Confirm` approval gate, child cleanup on lead stop), fair FIFO lease handoff, human preemption yield, ref-counted `ControlMode` restoration, Vault Lock stop-all, and REST `/api/agent/runs`.
- Run `cargo clippy --locked --workspace --all-targets -- -D warnings` + `cargo test --locked --workspace`.
- Run `/review-versyxdesk-pr` on Phase 1 diff; resolve and re-verify every blocker, warning, suggestion, and nit before Phase 2.

---

## Phase 2 — Screenshot Freshness: Fresh-Frame Turn Barrier & Optimistic Frame-Epoch Verification

**Goal:** Guarantee collaborating agents (both built-in Co-Pilot runs and external MCP subagents) never act on stale screenshots or capture mid-action frames, while skipping unnecessary LLM retries when peers work in disjoint screen regions.

### Proposed Changes

#### [MODIFY] `crates/versyxdesk-core/src/desktop/coop.rs`
- Define `ObservationStamp { input_epoch: u64, frame_seq: u64, region_sample: Option<FrameSample>, region: Option<ScreenRegion> }`.
- Implement `wait_for_idle_before_observe(abort_rx, max_wait = 1500ms)`: if a peer holds `input_lease`, wait cleanly until the peer's action + frame settle completes before taking a screenshot (zero wait when idle).
- Implement `post_action_frame_settle(frame_rx, pre_seq, max_wait = 280ms, abort_rx)`: called at the tail of an acquired `input_lease` right after injecting input so `frame_rx` advances to the updated frame before releasing the lease (~16–50 ms on 60 FPS DXGI / Sandbox; bounded at 280 ms).
- Implement `evaluate_freshness(stamp, current_epoch, current_frame, dw, dh, action)` off-thread via `spawn_blocking` (`visual_diff::extract_region_sample_from_rgba` + `compare_frame_samples`):
  - `FreshnessVerdict::Fresh`: `current_epoch == stamp.input_epoch` (fast path, 0 ms) OR disjoint `workspace_region` had `!diff.significant` (and action targets inside that region).
  - `FreshnessVerdict::Stale { reason }`: `input_epoch` advanced AND (unscoped shared desktop OR `diff.significant` inside target region OR action falls outside unchanged region).

#### [MODIFY] [runner.rs](../../../crates/versyxdesk-core/src/agent/runner.rs), [tools.rs](../../../crates/versyxdesk-core/src/agent/tools.rs) & [mcp/mod.rs](../../../crates/versyxdesk-core/src/mcp/mod.rs)
- Built-in runner:
  - Call `coop.wait_for_idle_before_observe(...)` before `capture_screenshot` and record `ObservationStamp` (computing `region_sample` off-thread only when >1 live agent is active — 0 CPU overhead when solo).
  - Inside `input_lease`, verify freshness before executing (including post-approval in `Confirm` mode): on `Stale`, release lease, mark step `AgentStepStatus::StaleRetried`, increment `run.stale_retries`, and retry with a fresh screenshot without burning `step_num` up to `MAX_STALE_RETRIES_PER_STEP = 2`.
  - After mutating execution inside `input_lease`, bump `input_epoch` and run `post_action_frame_settle(...)` before releasing `InputLeaseGuard`.
- External MCP freshness support:
  - `desktop_screenshot` returns `inputEpoch` and `frameSeq` metadata alongside the image (waiting briefly for in-flight leased actions so subagents never snapshot mid-stroke).
  - Mutating MCP tools (`desktop_click`, `desktop_drag`, `desktop_type`, `desktop_click_element`, `desktop_type_element`, etc.) accept optional `expectedInputEpoch` and `agentLabel` — if `expectedInputEpoch` is supplied and stale, return a clean structured `staleFrame: true` error prompting the MCP subagent to re-screenshot instead of misclicking!

### Phase 2 Verification & Review Gate
- Deterministic unit & integration tests (`coop.rs` + `engine_tests.rs`):
  - Peer mutating shared canvas bumps `input_epoch` → Agent 2 defers with `StaleRetried` and re-observes fresh frame before acting.
  - Peer mutating disjoint quadrant (`x: 640..1280`) while Agent 1 targets (`x: 0..640`) with zero pixel change in Agent 1's region → `FreshnessVerdict::Fresh` (zero wasted LLM retry).
  - Post-action frame-settle barrier ensures Agent 2 observes Agent 1's updated `RgbaFrame.seq`.
  - MCP `desktop_screenshot` returns `inputEpoch`/`frameSeq` and `expectedInputEpoch` mismatch fails closed with `staleFrame: true` without executing input.
  - Bounded `MAX_STALE_RETRIES_PER_STEP` prevents infinite livelock under continuous animation.
- Run `cargo clippy --locked --workspace --all-targets -- -D warnings` + `cargo test --locked --workspace`.
- Run `/review-versyxdesk-pr` on Phase 2 diff; resolve and re-verify all findings before Phase 3.

---

## Phase 3 — Window-Scoped & Region-Scoped Workspaces, Shared Coordination Board & Cooperative MCP Tools

**Goal:** Enable atomic Win32 window targeting (Chrome windows, terminals) and Saved Region workspaces, add the ephemeral Shared Coordination Board, and wire the 3 cooperative MCP tools (`desktop_list_windows`, `desktop_focus_window`, `desktop_coop_board`) + Local Harness prompt guidance.

### Proposed Changes

#### [MODIFY] [native_proto.rs](../../../crates/versyxdesk-core/src/desktop/native_proto.rs), [direct_native.rs](../../../crates/versyxdesk-core/src/desktop/direct_native.rs) & `crates/versyxdesk-host/src/`
- Add backwards-compatible Versyx Native v2 wire tags (`0x30..0x3F` client→host, `0x40..0x5F` host→client):
  - `TAG_WINDOW_CONTROL_REQUEST = 0x35` (`WindowControlRequestPayload`: `List` | `Focus { hwnd: u64 }`, bounded `256 B`).
  - `TAG_WINDOW_CONTROL_RESPONSE = 0x46` (`WindowControlResponsePayload`: `ok`, `windows: Vec<RemoteWindowInfo>` max 32, `focused_hwnd: Option<u64>`, `error`, bounded `16 KiB`).
  - Advertise `window_control_supported: bool` in `AuthResultPayload` (`#[serde(default)]`, `false` on `< v0.1.24` hosts).
- **Host implementation (`crates/versyxdesk-host/src/ui_automation.rs` & `main.rs`):**
  - Run `List` (`EnumWindows` filtered to visible, uncloaked `DWMWA_CLOAKED == 0`, monitor-overlapping top-level windows, sanitized titles + process basenames, zero `Winlogon` exposure) and `Focus` (`IsWindow` + `IsWindowVisible` + non-`Winlogon` + `IsIconic` → `ShowWindowAsync(SW_RESTORE)` + `SetForegroundWindow` + `BringWindowToTop`) on the dedicated host worker thread (never Tokio workers).
  - Enforce permissions: `List` requires `allow_screen || allow_ui_automation`; `Focus` requires `allow_input` (both host policy & scoped token permissions).

#### [MODIFY] [sandbox.rs](../../../crates/versyxdesk-core/src/desktop/sandbox.rs) & [session_manager.rs](../../../crates/versyxdesk-core/src/desktop/session_manager.rs)
- Native `list_remote_windows()` and `focus_remote_window(hwnd)` on both **Sandbox** (exposing `SandboxWindow` entries as synthetic HWNDs `1..N`) and **Versyx Native v2** (graceful fallback message on legacy hosts / RDP / VNC).
- Enforce `workspace_region` coordinate bounds and atomic `focus_remote_window` inside `input_lease` right before executing window-scoped actions.

#### [MODIFY] `crates/versyxdesk-core/src/desktop/coop.rs`, [tools.rs](../../../crates/versyxdesk-core/src/agent/tools.rs), [harness.rs](../../../crates/versyxdesk-core/src/agent/providers/harness.rs), [mcp/mod.rs](../../../crates/versyxdesk-core/src/mcp/mod.rs) & [server/sessions.rs](../../../crates/versyxdesk-core/src/server/sessions.rs)
- Add `SessionCoopBoard` inside `SessionCoopState`:
  - Bounded ephemeral memory (`MAX_COOP_NOTES = 24`, `MAX_COOP_CLAIMS = 16`, `MAX_PEER_ACTIONS = 12`, 240 chars/entry, control/bidi stripped, password-sensitive actions strictly redacted, auto-releases claims when an agent stops, wiped on `delete_session` / `dispose_all` / `lock_vault`).
  - Inject XML-escaped `<peer_coordination_board>` into `StepTurnContext` whenever ≥2 live agents are active (or operator notes exist).
  - Add built-in `post_note` tool (`note` | `claim` | `done`, executes immediately without `input_lease`) exposed in cooperative mode.
- **3 Cooperative MCP Tools (Option B — 22 → 25 MCP tools total):**
  - `desktop_list_windows` (read-only; lists visible windows, rects, process names, and `hwnd`s).
  - `desktop_focus_window` (mutating; subject to MCP Co-Pilot approval gates, `allow_input`, and FIFO `input_lease` + bumps `input_epoch`).
  - `desktop_coop_board` (`action: "read" | "post" | "claim" | "done"`; reads/updates the session's ephemeral Shared Coordination Board with strict size/character/redaction bounds).
  - **Built-in agent spawning (`POST /api/agent/run`) remains strictly excluded from MCP!**
- **Local Harness Prompt Guidance (`harness.rs`):** When `maxAgentsPerSession > 1`, append a concise note to `run_harness_mcp_task` informing the harness (`agy`, Claude Code, Codex, OpenCode) that VersyxDesk supports up to `N` concurrent subagents on this session with `desktop_list_windows`, `desktop_focus_window`, `desktop_coop_board`, and `expectedInputEpoch` freshness checks.
- Add human-only REST routes (`423 Locked` Vault-gated, `DefaultBodyLimit`):
  - `GET /api/sessions/{id}/windows`
  - `GET /api/sessions/{id}/coop`
  - `POST /api/sessions/{id}/coop/notes` (`4096 B` cap)
  - `DELETE /api/sessions/{id}/coop/notes`

### Phase 3 Verification & Review Gate
- Unit & integration tests (`native_proto`, `versyxdesk-host`, `coop.rs`, `engine_tests.rs`):
  - Native v2 `WindowControlRequest` / `WindowControlResponse` wire round-trip, bounds rejection, legacy host gating, and scoped token `allow_input` enforcement.
  - Sandbox window listing & atomic focus inside `input_lease` with two window-scoped agents driving two Sandbox windows concurrently.
  - Shared Coordination Board bounds, claim auto-release, password redaction, XML escaping, `423 Locked` Vault gate, and MCP 25-tool suite verification (including verifying `spawn_agents` / Vault / Fleet / Watchers remain strictly absent from MCP).
- Run `cargo clippy --locked --workspace --all-targets -- -D warnings` + `cargo test --locked --workspace`.
- Run `/review-versyxdesk-pr` on Phase 3 diff; resolve and re-verify all findings before Phase 4.

---

## Phase 4 — Multi-Agent Viewport Overlays, Configurable Limit Slider & Team Roster UX

**Goal:** Deliver a clean, calm Versyx-monochrome UI for configuring max agents (`1..=8`), watching multiple color-coded agents collaborate live, steering via the Shared Board, and stopping individual or all agents while keeping solo usage uncluttered.

### Proposed Changes

#### [MODIFY] [state.rs](../../../crates/versyxdesk-app/src/state.rs) & [viewport.rs](../../../crates/versyxdesk-app/src/viewport.rs)
- Replace single `agent_cursor: Option<CursorOverlay>` with `agent_cursors: HashMap<String, CursorOverlay>` (keyed by `run_id` or `"mcp:<agentLabel>"`, 8-color palette + label pills, 3s TTL per cursor) so multiple agents' click reticles and drag vectors render simultaneously.
- Render subtle color-coded dashed workspace outlines for active region/window-scoped runs and a compact **Active Lease** badge when ≥2 agents are active on the viewport.
- Update `resolve_ghost_action_preview` to support selecting the pending approval for the currently selected agent run (falling back to any pending approval on the active session) and display `[Agent N]` in the preview label (plus team-spawn preview cards when `spawn_agents` awaits Co-Pilot approval).
- Add `selected_agent_run_id: Option<String>`, `session_coop_snapshot`, `session_windows_cache`, and dedicated `AgentCoopInputs` (`co_agent_label`, `co_agent_goal`, `coop_board_note`) strictly owned by `sidebar/agent_tab.rs` (zero duplicate `Entity<InputState>` mounting!).
- Gate `background_tick` on lock-free `coop.revision()` and clear all multi-agent transient state cleanly on `attach_session`, `detach_session`, `lock_vault_headless`, and update teardown.

#### [MODIFY] [agent_tab.rs](../../../crates/versyxdesk-app/src/sidebar/agent_tab.rs), [providers_tab.rs](../../../crates/versyxdesk-app/src/sidebar/providers_tab.rs) & [launcher.rs](../../../crates/versyxdesk-app/src/launcher.rs)
- **Max Concurrent Agents per Session control (`1..=8`):** Clean segmented slider/stepper (`1`..`8`, default `4`) in `providers_tab.rs` (Agent Settings card) + quick indicator in the Agent Roster bar showing `active / max` (e.g. `2 / 8`).
- **Compact Session Agent Roster Bar** in `agent_tab.rs`: color-dot pills for each live agent on the active session (`● Agent 1 [LEASE]`, `● Agent 2 [THINKING]`, `● Agent 3 [WAITING]`), 1-click transcript switcher, per-agent `Stop`, `Stop All`, and `+ Co-Agent` button (disabled cleanly at configured `maxAgentsPerSession`).
- **Inline Add Co-Agent Composer:** Optional Name/Role, Scope selector (`Full Desktop` | Saved Region pills | Live Window picker with Refresh), Goal textarea (`.multi_line(true).soft_wrap(true)` + `theme::styled_textarea`), and `Spawn Co-Agent` CTA.
- **Collapsible Shared Coordination Board** (when ≥2 agents or notes exist): live Claims badges, Peer Notes / Redacted Peer Action log, Clear button, and operator **Steer Team** input.
- Display agent color dot + label badge on `PendingApprovalItem` cards in both `launcher.rs` and `agent_tab.rs`.

#### [MODIFY] Documentation
- Sync [AGENTS.md](../../../AGENTS.md), [README.md](../../../README.md), [docs/ROADMAP.md](../../../docs/ROADMAP.md) (`[~]` on `develop`), [docs/AGENT-API.md](../../../docs/AGENT-API.md) (25 MCP tools + new `/api/sessions/{id}/windows` & `/api/sessions/{id}/coop*` routes), [docs/NATIVE-PROTOCOL.md](../../../docs/NATIVE-PROTOCOL.md) (`0x35`/`0x46` Window Control), and [docs/ARCHITECTURE.md](../../../docs/ARCHITECTURE.md), plus [smoke-test-versyxdesk/SKILL.md](../../../.agents/skills/smoke-test-versyxdesk/SKILL.md) (25 MCP tools).

### Phase 4 Verification, Final Review & Local Deploy
- Unit tests in `versyxdesk-app` (`viewport.rs`, `agent_tab.rs`, `state.rs`) for 8-color multi-agent cursors/TTL, Ghost Action Preview agent selection, and roster/scope helpers.
- Isolated live smoke test against built-in Windows 11 Sandbox (`versyxdesk-server.exe` + `versyxdesk.exe` in temp data dir & dev ports): verify 25 MCP tools (`desktop_list_windows`, `desktop_focus_window`, `desktop_coop_board`), multi-agent `/api/agent/runs`, `/api/sessions/{id}/windows`, `/api/sessions/{id}/coop`, `expectedInputEpoch` stale check, zero GPUI panics / `RefCell` errors, and responsive layout (`Fit`/`Fill`/`1:1`).
- Run Phase 4 `/review-versyxdesk-pr` (resolve & verify all findings), then run **Final Full-Milestone `/review-versyxdesk-pr`** across all 4 phases (`origin/main...HEAD`), resolving and verifying every blocker, warning, suggestion, and nit.
- Execute `/versyxdesk-local-deploy` to build and stage release binaries to `<staging-dir>`.
