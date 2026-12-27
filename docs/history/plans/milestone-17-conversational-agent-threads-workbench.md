# Agent Panel Redesign — Conversation Threads & Operational Views

## Goal Description

Redesign the VersyxDesk **Agent** sidebar around **one conversation thread per task, per remote host**, cleanly separating ongoing human–agent conversations from individual agent executions (`AgentRunState`), MCP tool telemetry (`McpActivityRecord`), cooperative multi-agent state (`SessionCoopSnapshot`), and reusable workflows (`Playbook`).

Currently, [agent_tab.rs](../../../crates/versyxdesk-app/src/sidebar/agent_tab.rs) stacks the Provider bar, MCP Gate, Team Roster, Pending Approvals, Shared Coordination Board, Live MCP Stream, Playbooks, and newest-first bordered Run Cards into a single scrolling feed. Every prompt creates an isolated run card above previous runs, follow-up replies lack conversation history, and live MCP stream insertions shift the chat viewport.

This redesign delivers:
1. **Per-host Conversation Threads** with chronological message order (`oldest → newest`), newest-threads-first selector, auto-generated editable titles, inline **Reply** quoting (`reply_to_message_id`), **Branch** from any message (`parent_thread_id`, `parent_message_id`), and true multi-turn conversation context injected into all 6 AI providers & Local CLI harnesses.
2. **4-View Secondary Bottom Navigation** (`Chat`, `Activity`, `Board`, `Playbooks`) with independent scroll containers so live MCP activity never moves the conversation, while keeping **Pending Approvals** and **Emergency Stop** accessible across every view.
3. **De-carded Assistant Responses** featuring clean identity headers, inline rich Markdown/tables/Mermaid diagrams, hover actions (`Reply`, `Copy`, `Branch`), and a clickable execution summary (`✓ 6 steps · 57.3s ›`) that opens **Activity** pre-filtered to that exact execution.
4. **Anchored Composer** with `Ctrl+Enter` send, `Enter` newline, `Ctrl+Shift+N` new thread, `/` Playbook search & insert, `@` co-agent addressing, `Esc` stop/dismiss, per-thread drafts, and sticky scroll preservation with a floating **`↓ New messages`** pill.
5. **Separated Data Model & Modular GPUI Architecture** across `versyxdesk-core` and a refactored `crates/versyxdesk-app/src/sidebar/agent/` module tree.

### Visual Reference

*(Reference mockup attached in the original planning conversation.)*

---

## User Review Required

> [!IMPORTANT]
> **Key Design Decisions — Please confirm or adjust before implementation:**
> 1. **Thread Persistence (`agent-threads.json`)**: Threads will persist across reconnects and app restarts in `<data_dir>/agent-threads.json` (atomic writes + owner-only Windows DACL via `restrict_path_to_owner`, capped at 50 threads/host & 200 messages/thread, never storing `secret: true` playbook values or base64 thumbnails). REST endpoints under `/api/threads/*` remain behind `security_guard_middleware` (`423 Locked` when Vault is locked) and are **never** exposed to `/mcp`.
> 2. **Compact Context Bar under Sidebar Tabs**: Because [sidebar/mod.rs](../../../crates/versyxdesk-app/src/sidebar/mod.rs#L48-L90) already renders the `Agent | DVR | Controls | Providers` tab bar at the top, the Agent panel's top row will display `● <HOST_NAME>` (plus a subtle active co-agent count chip when `>1` agent is live) on the left and the compact `🛡 MCP Auto ▾` dropdown on the right — avoiding a duplicate `"Agent"` label directly under the `"Agent"` tab while preserving the exact visual hierarchy of the mockup.
> 3. **Automatic Thread Titles**: Generated instantaneously offline in pure Rust from the first user prompt (stripping polite filler like *"Can you..."*, collapsing whitespace/backticks, capitalizing cleanly, max ~44 chars) and immediately editable inline via the thread header or selector dropdown — zero extra LLM latency or API cost, working identically across Local CLI harnesses and Ollama.
> 4. **`@` Co-Agent Addressing Semantics**:
>    - Mentioning an **active co-agent** (e.g. `@Agent 2 check the Docker tab`) appends the user message to the active thread AND dispatches it immediately as a targeted operator steer note (`target: Some("Agent 2")`) to the Shared Coordination Board so the running agent receives it on its next turn without consuming another agent slot.
>    - Selecting **`@New Co-Agent…`** from the `@` popover opens the scoped Co-Agent spawner pre-filled with the prompt text.
> 5. **Composer Scope Across Sub-Views**: The composer remains permanently anchored at the bottom of the **Chat** view (above the 4-view bottom bar). Switching to **Activity**, **Board**, or **Playbooks** gives those operational tools the full sidebar height (Board has its own `Steer` input & `+ Co-Agent` spawner), while **Pending Approvals** and **Emergency Stop** remain pinned at the top across all 4 views.
> 6. **Local CLI Harness Step/Tool Summaries**: `McpActivityRecord` will gain `run_id: Option<String>` populated from `HarnessMcpGrantInfo` / `LeaseCursorTag`, so Codex/Claude/Antigravity MCP runs display accurate tool execution counts (e.g. `✓ 6 tools · 57.3s ›`) and clicking the pill opens **Activity** filtered cleanly to that run's MCP tool calls and steps.

---

## Architecture Overview

### Data Model & Ownership Graph

```mermaid
flowchart TD
    H["Remote Host (host_id)"] --> T["ConversationThread (agent-threads.json)"]
    T --> M["ThreadMessage (role, reply_to_message_id, run_id)"]
    T -. "parent_thread_id / parent_message_id" .-> T
    M --> R["AgentRunState (thread_id, tool_call_count)"]
    R --> S["AgentStepRecord (step_number, thought, action, duration_ms)"]
    R --> E["McpActivityRecord (run_id, tool, args, result, duration_ms)"]
    S --> A["Activity View (Unified Steps + MCP Stream)"]
    E --> A
    H --> B["Board View (Co-Agents, Leases, Claims, Notes)"]
    H --> P["Playbooks View (Library, Recorder, Editor, Fleet)"]
```

### Agent Sidebar Layout Hierarchy

```text
┌────────────────────────────────────────────────────┐
│  Agent      DVR      Controls      Providers       │  ← Existing 36px SidebarTab bar
├────────────────────────────────────────────────────┤
│  ● HOMESERVER   [2 live]        [🛡 MCP Auto ▾]    │  ← 32px Context Bar (all 4 views)
├────────────────────────────────────────────────────┤
│  [!] Pending Approvals (if any) + [■ Stop] (live)  │  ← Pinned Safety Strip (all 4 views)
├────────────────────────────────────────────────────┤
│  [Chat View]:                                      │
│  ┌──────────────────────────────────────────────┐  │
│  │ ↺ Repair Ubuntu on WSL ▾      [+ New thread] │  │  ← 36px Thread Bar (Chat only)
│  ├──────────────────────────────────────────────┤  │
│  │  (scrollable chronological message feed,     │  │  ← Independent ScrollHandle
│  │   oldest → newest, de-carded assistant turns,│  │    + per-thread scroll offset
│  │   hover actions, clickable execution pills)  │  │    + floating [↓ New messages]
│  ├──────────────────────────────────────────────┤  │
│  │  [optional / Playbook or @ Co-Agent popover] │  │
│  │  [optional ↩ Replying to ... banner]         │  │
│  │  ┌────────────────────────────────────────┐  │  │
│  │  │ Reply in this thread...                │  │  │  ← Anchored Composer (Chat only)
│  │  │ [🤖 Codex] [⚡ Auto ▾]   Ctrl+Enter [↑]│  │  │
│  │  └────────────────────────────────────────┘  │  │
│  └──────────────────────────────────────────────┘  │
├────────────────────────────────────────────────────┤
│  ═══Chat═══    Activity     Board     Playbooks    │  ← Fixed 42px Secondary Bottom Nav
│  (emerald top bar, pulsing green dot on Activity,  │    (visible in all 4 views)
│   amber/count badge on Board, red rec dot on PB)   │
└────────────────────────────────────────────────────┘
```

---

## Proposed Changes

### 1. Core Data Model, Thread Store & Multi-Turn Context (`crates/versyxdesk-core`)

Separate threads, messages, runs, steps, and MCP events cleanly in `versyxdesk-core` so both the native GPUI app and headless REST API share one canonical state engine.

#### [MODIFY] [types.rs](../../../crates/versyxdesk-core/src/types.rs)
- Add conversation thread domain types (`#[serde(rename_all = "camelCase")]`):
  - `ThreadMessageRole` (`User`, `Assistant`, `System`)
  - `RunExecutionSummary` (`run_id`, `status`, `step_count`, `tool_call_count`, `duration_ms`, `error`)
  - `ThreadMessage` (`id`, `thread_id`, `role`, `content`, `created_at`, `reply_to_message_id`, `reply_quote_preview`, `target_agent_label`, `run_id`, `agent_label`, `agent_color`, `provider`, `model`, `execution_summary`)
  - `ConversationThread` (`id`, `host_id`, `title`, `title_edited`, `created_at`, `updated_at`, `parent_thread_id`, `parent_message_id`, `parent_thread_title`, `archived`, `messages`)
  - `ThreadSummary` (lightweight metadata for selector dropdowns & `GET /api/threads` lists)
- Extend `AgentRunState` with backwards-compatible `#[serde(default, skip_serializing_if = "Option::is_none")]` fields:
  - `thread_id: Option<String>`
  - `user_message_id: Option<String>`
  - `assistant_message_id: Option<String>`
  - `reply_to_message_id: Option<String>`
  - `tool_call_count: u32` (`#[serde(default)]`)
- Extend `McpActivityRecord` with backwards-compatible fields:
  - `run_id: Option<String>`
  - `result_summary: Option<String>`

#### [NEW] `crates/versyxdesk-core/src/agent/threads.rs`
- Implement `ThreadStore` with global `pub static THREAD_STORE: LazyLock<ThreadStore>` and monotonic `revision: AtomicU64` (matching `AGENT_RUNNER.revision()`).
- Storage & security:
  - Persists to `CONFIG_STORE.get_data_dir().join("agent-threads.json")` via `atomic_write_bytes` + `restrict_path_to_owner` (debounced/atomic on create, message commit, run finalize, rename, branch, delete — never on every streaming token).
  - Enforces strict bounds: max `50` threads per `host_id`, max `400` total threads, max `200` messages per thread, max `120` chars for titles, sanitized single-line titles & quote previews (stripping BiDi/control chars).
  - Respects `CONFIG_STORE.is_vault_locked()` on mutating operations.
- Core operations:
  - `list_threads_for_host(host_id: &str) -> Vec<ConversationThread>` (sorted **newest `updated_at` first**).
  - `list_all_threads() -> Vec<ConversationThread>` (newest first).
  - `get_thread(thread_id: &str) -> Option<ConversationThread>`.
  - `create_thread(host_id: &str, title: Option<&str>) -> Result<ConversationThread, String>`.
  - `ensure_active_thread_for_host(host_id: &str) -> ConversationThread` (returns most recent non-archived thread or creates `"New thread"`).
  - `rename_thread(thread_id: &str, title: &str) -> Result<ConversationThread, String>` (sets `title_edited = true`).
  - `delete_thread(thread_id: &str) -> bool`.
  - `append_user_message(...) -> Result<ThreadMessage, String>`:
    - Auto-generates short title from first user prompt when `!thread.title_edited && thread.title == "New thread"`.
    - Resolves `reply_to_message_id` within the same thread and snapshots `reply_quote_preview` (sanitized, max 120 chars).
  - `append_or_update_assistant_message_for_run(thread_id, run: &AgentRunState)`:
    - Creates or updates the assistant `ThreadMessage` linked to `run.run_id`, syncing final markdown response, error, agent identity, and `RunExecutionSummary`.
  - `branch_thread(parent_thread_id: &str, parent_message_id: &str, custom_title: Option<&str>) -> Result<ConversationThread, String>`:
    - Copies messages `0..=parent_message_index` into a new self-contained `ConversationThread` with `parent_thread_id`, `parent_message_id`, `parent_thread_title`, and clean title (`"<Parent Title> (Branch)"`).
  - `build_conversation_context(thread_id: &str, exclude_message_id: Option<&str>, reply_to_message_id: Option<&str>) -> Option<String>`:
    - Formats up to the last `12` completed turns (capped at `6,000` chars) chronologically in XML-escaped `<conversation_history>` blocks, plus an explicit `<quoted_reply_target>` block when replying to an earlier message.
  - `generate_thread_title(prompt: &str) -> String`:
    - Pure-Rust deterministic title generator (strips code fences, markdown markers, leading filler phrases like `"can you"`, `"please"`, `"could you"`, `"help me"`, collapses whitespace, capitalizes, truncates on word boundary `<= 44` chars).

#### [MODIFY] [agent/mod.rs](../../../crates/versyxdesk-core/src/agent/mod.rs)
- Export `pub mod threads;`.

#### [MODIFY] [agent/tools.rs](../../../crates/versyxdesk-core/src/agent/tools.rs)
- Add `pub conversation_context: Option<String>` to `StepTurnContext`.
- In `build_turn_user_text(ctx)`: when `ctx.conversation_context` is `Some(ctx_text)`, prepend the bounded prior thread context before `Goal: ...` so all 5 API/local vision providers (`anthropic`, `openai_sub`, `gemini`, `openai_compat`, `ollama`) and VisionLoop harnesses naturally maintain multi-turn thread awareness and answer follow-up questions accurately.

#### [MODIFY] [agent/providers/harness.rs](../../../crates/versyxdesk-core/src/agent/providers/harness.rs)
- Extend `HarnessCoopPromptContext` (or pass `conversation_context: Option<&str>`) into `build_harness_mcp_prompt_with_coop(...)` and `run_harness_mcp_task_with_coop(...)` so Local CLI Harnesses (`codex`, `claude`, `agy`, `opencode`, `gemini`, `custom`) receive prior thread context and quoted reply targets right above `User Goal: ...`.

#### [MODIFY] [agent/runner.rs](../../../crates/versyxdesk-core/src/agent/runner.rs)
- Extend `StartAgentRunInput` with:
  - `pub thread_id: Option<String>`
  - `pub reply_to_message_id: Option<String>`
  - `pub target_agent_label: Option<String>`
- In `start_run`:
  - Resolve or ensure a thread on `session.host.id` (for child co-agents spawned via `parent_run_id`, inherit the parent's `thread_id` without appending a duplicate user bubble).
  - For user-initiated runs, append the user `ThreadMessage` (strictly using redacted `visible_goal`, never raw `execution_goal` when `has_secret_goal == true`) and capture `conversation_context` from `THREAD_STORE.build_conversation_context(...)` (skipping context injection if `has_secret_goal` to avoid any cross-turn secret bleed).
  - Create a placeholder/live assistant `ThreadMessage` ID linked to `run.run_id`.
- Add `pub fn increment_run_tool_calls(&self, run_id: &str)` called whenever an MCP tool executes under a `run_id`, updating `AgentRunState.tool_call_count` and bumping revision.
- In `finish_run`: commit the completed/errored/stopped `AgentRunState` (final markdown summary, error, step count, tool call count, total duration) into `THREAD_STORE.append_or_update_assistant_message_for_run(...)`.
- Ensure `sync_run` / `sync_step` keep live execution state reflected so the Chat view renders streaming progress seamlessly in place.

#### [MODIFY] [session_manager.rs](../../../crates/versyxdesk-core/src/desktop/session_manager.rs) & [mcp/mod.rs](../../../crates/versyxdesk-core/src/mcp/mod.rs)
- Populate `McpActivityRecord.run_id = cursor_tag.map(|t| t.run_id.clone())` inside `track_mcp_call_with_coop_policy` (and `pending_mcp_approval_items`), plus capture bounded single-line `result_summary` on completion where useful (e.g., screenshot dimensions, UI element count, action label).
- When `run_id` corresponds to a live `AgentRunner` run (not external `mcp:...`), call `AGENT_RUNNER.increment_run_tool_calls(run_id)` on tool start/completion so Local CLI Harness runs accurately reflect their tool-call count in Chat's execution summary (`✓ 6 steps · 57.3s ›`).
- Increase the per-session `mcp_activities` ring buffer from `100` to `250` so multi-run Activity filtering retains richer history.

#### [MODIFY] [server/mod.rs](../../../crates/versyxdesk-core/src/server/mod.rs)
- Extend `StartRunBody` (`POST /api/agent/run`) with optional `threadId` and `replyToMessageId`.
- Add REST thread endpoints (all protected by existing `security_guard_middleware`, excluded from `/mcp`):
  - `GET /api/threads` (optional `?hostId=...`)
  - `POST /api/threads`
  - `GET /api/threads/{id}`
  - `PATCH /api/threads/{id}`
  - `DELETE /api/threads/{id}`
  - `POST /api/threads/{id}/branch`

---

### 2. Workbench State, Keyboard Shortcuts & Scroll Mechanics (`crates/versyxdesk-app`)

#### [MODIFY] [theme.rs](../../../crates/versyxdesk-app/src/theme.rs)
- Add `AgentSubView` enum:
  ```rust
  #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
  pub enum AgentSubView {
      #[default]
      Chat,
      Activity,
      Board,
      Playbooks,
  }
  ```
- Add subtle helper tokens for chat bubbles (`bg_user_bubble()`, `border_user_bubble()`), composer card surface (`bg_composer_box()`), and active bottom-nav emerald indicator (`signal_live()`).

#### [MODIFY] [assets.rs](../../../crates/versyxdesk-app/src/assets.rs)
- Verify and expose any needed Lucide icons (using `gpui-kit-assets` bundled SVGs or custom `VersyxIcon` variants where `IconName` does not wrap them directly — e.g. `Activity`, `BookOpen`, `GitBranch`, `History`, `Reply`, `LayoutGrid`, `Zap`, `ArrowDown`, `Sparkles` / `ShieldCheck`).

#### [MODIFY] [main.rs](../../../crates/versyxdesk-app/src/main.rs)
- Keep existing `AgentChatCopyContextRun` & `AgentChatCopyConversation` actions and add `AgentChatReplyMessage` / `AgentChatBranchMessage` context actions if helpful for right-click menus on messages.

#### [MODIFY] [state.rs](../../../crates/versyxdesk-app/src/state.rs)
- **Agent Sub-View & Navigation State**:
  - `pub agent_sub_view: AgentSubView` (`Chat` default)
  - Separate independent `ScrollHandle` per view:
    - `pub agent_chat_scroll: ScrollHandle` (replaces overloaded `agent_feed_scroll` for Chat)
    - `pub agent_activity_scroll: ScrollHandle`
    - `pub agent_board_scroll: ScrollHandle`
    - `pub agent_playbooks_scroll: ScrollHandle`
  - Activity filtering & expansion:
    - `pub activity_filter_run_id: Option<String>` (set when clicking `✓ 6 steps · 57.3s ›` in Chat!)
    - `pub activity_filter_kind: ActivityFilterKind` (`All`, `Tools`, `Steps`, `Errors`)
    - `pub expanded_activity_ids: HashSet<String>`
  - Board unread / attention tracking:
    - `pub board_last_seen_rev: HashMap<String, u64>` (per `session_id` — drives the Board bottom-nav notification dot/badge whenever peer notes/claims/approvals change while user is on another sub-view!)
- **Thread Management, Per-Thread Drafts, Reply & Scroll Preservation**:
  - `last_seen_threads_rev: u64`
  - `pub threads_cache: Vec<ConversationThread>` (synced from `THREAD_STORE` on revision change)
  - `pub active_thread_by_host: HashMap<String, String>` (remembers selected thread per remote `host_id` when switching session tabs!)
  - `pub thread_dropdown_open: bool`
  - `pub thread_rename_id: Option<String>` + `pub thread_rename_input: Entity<InputState>`
  - `pub mcp_gate_popover_open: bool`
  - `pub composer_mode_popover_open: bool` (houses `Auto`/`Confirm`/`Ask` + `Grid`, `UI Tree`, `Max Steps`, `Save as Playbook`)
  - `pub reply_to_message_id: Option<String>` (with cached `(author_label, quote_preview)` for the composer reply strip)
  - `pub thread_drafts: HashMap<String, String>` (preserves unsent composer text per thread when switching threads or hosts!)
  - `pub thread_scroll_offsets: HashMap<String, f32>` (preserves exact scroll position per thread!)
  - `pub chat_pinned_to_bottom: bool` & `pub chat_has_unread_below: bool` (when user scrolls up away from `max_offset().y`, incoming messages preserve scroll offset and show floating **`↓ New messages`** button; clicking it or scrolling back to bottom clears the flag).
  - `pub pending_chat_scroll_bottom: bool` & `pub pending_scroll_to_message_id: Option<String>` (applied cleanly after render layout via `ScrollHandle::scroll_to_bottom()` / `set_offset()`).
- **Inline Composer `/` Playbook & `@` Co-Agent Mention Popovers**:
  - `pub composer_slash_query: Option<String>` + `pub composer_slash_index: usize`
  - `pub composer_mention_query: Option<String>` + `pub composer_mention_index: usize`
  - `pub composer_target_agent: Option<String>` (set when picking `@Agent 2`)
  - Subscribe to `agent_goal_input` `InputEvent::Change`:
    - Save draft to `thread_drafts[active_thread_id]`.
    - Detect leading `/<query>` → activate Playbook picker popover (filtered live against visible host + global playbooks).
    - Detect `@<query>` token at end of text (start or after whitespace) → activate Co-Agent picker popover (listing live session agents + `New Co-Agent…`).
- **Keyboard Shortcuts (`intercept_keystrokes` & `handle_global_escape`)**:
  - `Ctrl + Shift + N` (when Agent sidebar is open, not Vault-locked, not Keyboard-Grabbed, no blocking modal): switches to `AgentSubView::Chat`, creates a new thread for the active host, and focuses `agent_goal_input`.
  - When `/` or `@` composer popover is open and `agent_goal_input` is focused:
    - `Up` / `Down` navigate items, `Enter` / `Tab` accepts selection (inserting playbook prompt or launching action sequence / selecting `@Agent`), `Esc` closes the popover without stopping the agent.
  - `Ctrl + Enter` (focused in `agent_goal_input`): submits message in active thread (or steers targeted `@Agent` if addressing a live co-agent).
  - `Enter`: continues inserting newline cleanly.
  - `Esc`: closes composer popovers / dropdowns first, otherwise stops active agent execution across all sub-views (preserving existing safety invariant).
- **Cross-Module Integration Updates**:
  - Update `open_new_playbook_editor`, `open_edit_playbook_editor`, `trigger_playbook`, `stop_playbook_recording_for_review`, `open_fleet_dispatch`: automatically switch `agent_sub_view = AgentSubView::Playbooks` and scroll `agent_playbooks_scroll` to top!
  - Update `open_co_agent_composer`: switch `agent_sub_view = AgentSubView::Board` so the co-agent composer opens cleanly inside the Board view!
  - Update `attach_session`: restore `active_thread_by_host[host_id]` (or create default thread), swap composer draft, clear `activity_filter_run_id`, and restore that thread's scroll position.
  - Update `is_coop_board_visible()`: returns `true` when `show_sidebar && sidebar_tab == SidebarTab::Agent && agent_sub_view == AgentSubView::Board && active_session.is_some()`.
  - Update `copy_visible_agent_conversation`: copies the active thread's full chronological Markdown transcript (including quoted replies and agent attributions).

---

### 3. Modular Agent Panel UI (`crates/versyxdesk-app/src/sidebar/agent/`)

Refactor the monolithic 6,904-line `agent_tab.rs` into focused, maintainable submodules while preserving every GPUI layout invariant from [docs/UI-GUIDE.md](../../../docs/UI-GUIDE.md) (`Display::Flex` wrappers on all `.flex_1().min_h(px(0.))` scroll containers, `theme::styled_textarea`, `w_full().truncate()`, zero `RefCell` re-entrancy, contained text selection).

#### [DELETE] [agent_tab.rs](../../../crates/versyxdesk-app/src/sidebar/agent_tab.rs) *(replaced by `sidebar/agent/` directory module)*
#### [MODIFY] [sidebar/mod.rs](../../../crates/versyxdesk-app/src/sidebar/mod.rs)
- Replace `pub mod agent_tab;` with `pub mod agent;` and re-export `pub use agent as agent_tab;` (keeps call sites in `launcher.rs`, `state.rs`, and tests clean with zero churn).

#### [NEW] `crates/versyxdesk-app/src/sidebar/agent/mod.rs`
- Public entry `render_agent_tab(...)` + shared formatting helpers (`format_run_markdown`, `format_conversation_markdown`, `format_thread_markdown`, `format_duration_ms`, `format_time_hhmm`, `run_total_duration_ms`, `render_unified_approvals_card`).
- **Top Context Header (`32px`)**:
  - Left: emerald live dot + `HOMESERVER` uppercase mono host label (or muted `No session` when on Mission Control), plus clickable compact live co-agent pill (`2 live`) when multiple agents run concurrently (clicks jump to `Board`).
  - Right: `[🛡 MCP Auto ▾]` pill button toggling an anchored popover for `Auto`, `Confirm Submits`, `Confirm All` (showing amber tint when gated).
- **Pinned Safety Strip (mounted across ALL 4 sub-views)**:
  - Compact **Active Execution / Emergency Stop** bar whenever `live_count > 0` on the active session (shows active agent dots + status + prominent `■ Stop` / `■ Stop All` button).
  - **Unified Pending Approvals Card** whenever `has_session && !wb.all_pending_approvals.is_empty()` (with Approve / Deny / Jump / Focus; Mission Control `launcher.rs` continues owning it when `active_info.is_none()`).
- **Active View Router**: flex-1 `min_h(0)` container rendering `chat_view`, `activity_view`, `board_view`, or `playbooks_view` (each with its own independent scroll container).
- **Fixed Secondary Bottom Navigation Bar (`42px`)**:
  - 4 equal tabs: **Chat**, **Activity**, **Board**, **Playbooks**.
  - Active tab: `2px` flush top emerald bar (`theme::signal_live()`), white label, green icon (matching mockup).
  - **Activity** indicator: live emerald indicator dot while any agent run or MCP tool is executing.
  - **Board** indicator: amber attention badge when a co-agent awaits approval or unread peer activity/claims arrived, or subtle count chip when `>=2` co-agents are active.
  - **Playbooks** indicator: rose dot while recording a Playbook or emerald dot while a Fleet Dispatch is running.

#### [NEW] `crates/versyxdesk-app/src/sidebar/agent/chat_view.rs`
- **Thread Bar (`36px`)**:
  - Left: clickable `[History icon] <Thread Title> ▾` button opening an anchored thread dropdown listing all threads for the active host (**newest first**), showing message count, relative timestamp, branch badge (`⑂`), active running dot if a live run belongs to that thread, inline **Rename** (`✎`) and **Delete** (`×`) actions, and an optional `"Show other hosts"` toggle when multiple hosts have threads.
  - Supports inline title editing right in the thread bar (`Enter` saves, `Esc` cancels).
  - Right: `[+ New thread]` button (`Ctrl+Shift+N`).
- **Branch Provenance Bar** (shown when `thread.parent_thread_id.is_some()`):
  - Compact clickable link `⑂ Branched from "<Parent Title>"` to navigate back to the origin thread.
- **Chronological Message Feed (`oldest → newest`, `.contain_text_selection("agent-chat-thread")`)**:
  - **User Message Bubble** (right-aligned, max-width `88%`, `bg_card`, subtle hairline border, rounded `8px`):
    - Optional quoted reply reference inside top of bubble (`2px` emerald vertical accent bar + `↩ <quote preview>`, clickable to scroll to original message).
    - Optional `@Agent N` mention chip.
    - Selectable text with inline `` `code` `` chip styling (matching `ext4.vhdx` in the mockup).
    - Subtle hover toolbar (`Reply`, `Branch`, `Copy`, `Save Playbook`).
  - **Assistant Turn** (borderless, de-carded — no repeated `DONE` badges or nested accordions):
    - Identity row: `22×22` rounded-sm tinted bot icon (colored by agent palette), bold `Agent 1`, muted model name (`Codex`), dim timestamp (`13:17`), and hover-revealed `↩ Reply`, `Copy`, `⑂ Branch` actions.
    - Rich rendered response via `render_markdown(...)` (tables, fenced code, native Mermaid diagrams, links, inline code).
    - If live/in-flight: compact live progress row (`◌ Step 3 · Clicking OK…` or streaming output excerpt) without collapsing or shifting prior messages.
    - If errored/stopped: compact rose inline callout (preserving copy button).
    - **Clickable Execution Summary Row** below response: `✓ 6 steps · 57.3s ›` (or `✓ 6 tools · 57.3s ›` for MCP harness runs, `✕ 2 steps · 8.1s ›` for errors). Clicking sets `activity_filter_run_id = Some(run_id)` and switches to `AgentSubView::Activity`!
  - **Floating `↓ New messages` Pill**:
    - Positioned absolutely at bottom-center above the composer whenever `!wb.chat_pinned_to_bottom && wb.chat_has_unread_below`; clicking smoothly scrolls to bottom and clears unread state.
- **Anchored Composer**:
  - Anchored `/` Playbook popover & `@` Co-Agent popover directly above the composer box.
  - Conditional `↩ Replying to <Author>: "<preview>" [×]` bar docked cleanly at top of composer.
  - Unified dark bordered composer box containing:
    - `theme::styled_textarea(&wb.agent_goal_input, 68., window, cx)` with placeholder `"Reply in this thread…"` (or `"Start a conversation…"` when empty).
    - Bottom controls bar:
      - `[Bot icon] Codex` (clickable provider badge → opens Providers tab on active provider).
      - `[⚡ Auto ▾]` (clickable popover for `Auto` / `Confirm` / `Ask` + `Grid` toggle + `UI Tree` toggle + `Max Steps` + `Save as Playbook`).
      - `Ctrl + Enter` hint + `[↑]` emerald send CTA (or `[■]` stop CTA when at agent cap).

#### [NEW] `crates/versyxdesk-app/src/sidebar/agent/activity_view.rs`
- Dedicated independent scrolling view (`wb.agent_activity_scroll`) combining:
  - **Filter Header**:
    - When `activity_filter_run_id` is set: prominent filter chip showing the linked run's agent + prompt excerpt (`Filtered: Agent 1 · 6 events`) with `[← Back to Chat]` and `[× Show All]` buttons.
    - Category filter pills: `All`, `MCP Tools`, `Steps`, `Errors`.
    - Live status indicator (`● Executing…` when any MCP tool or step is active).
  - **Unified Chronological / Reverse-Chronological Execution Feed**:
    - Renders both `McpActivityRecord` entries (tool name, `UI` semantic badge, agent badge, status, `duration_ms`, inline Approve/Deny for `AwaitingApproval`, expandable **Arguments**, **Result**, and **Error** details) and built-in `AgentStepRecord` entries (step `#N`, action summary, `UI` badge, duration, expandable **Reasoning**, **Output**, and **Error** rendered via compact Markdown).
    - Clean empty state when no tool calls or steps have occurred yet.

#### [NEW] `crates/versyxdesk-app/src/sidebar/agent/board_view.rs`
- Dedicated independent scrolling view (`wb.agent_board_scroll`) housing all multi-agent collaboration tools moved cleanly out of Chat:
  - **Session Roster & Team Header** (`TEAM N / MAX`, active input lease holder + FIFO waiter queue visualization, individual agent status pills `[LEASE]` / `[WAIT #1]` / `[THINKING]` / `[APPROVAL]` with per-agent Stop button, `Stop All`, and `+ Co-Agent` button).
  - **Inline Add Co-Agent Composer** (role label, subtask goal, Full Desktop / Saved Region / Remote Window scope picker).
  - **Active Claims** chips (`Agent 1 → billing-form`).
  - **Shared Coordination Notes** (`OPERATOR`, `CLAIM`, `DONE`, `NOTE` feed with `Clear` button).
  - **Recent Peer Actions** redacted log.
  - **Anchored `Steer` Operator Note Input** (posts directly to the Shared Coordination Board with `Enter`).

#### [NEW] `crates/versyxdesk-app/src/sidebar/agent/playbooks_view.rs`
- Dedicated independent scrolling view (`wb.agent_playbooks_scroll`) housing the complete Playbooks & Fleet workflow suite:
  - Header with `Host` | `All` scope toggle, `Rec` (Record-to-Playbook toggle with live step counter), `Fleet` toggle, and `+ New` button.
  - Inline **Recording Review & Parameterize** card (`render_playbook_recording_review_card`).
  - Inline **Multi-Host Fleet Playbook Dispatch** drawer & live progress cards (`pub fn render_fleet_dispatch_panel`, shared with `launcher.rs`).
  - Inline **Playbook Editor** (`Prompt` & `ActionSequence`, live `{{param}}` auto-detection, secret flags).
  - Playbook rows with 1-click **Run**, **Fleet**, **Edit**, **Delete**, and inline parameter runner.

---

### 4. Documentation & Roadmap Updates

#### [MODIFY] [ROADMAP.md](../../../docs/ROADMAP.md), [UI-GUIDE.md](../../../docs/UI-GUIDE.md), [AGENT-API.md](../../../docs/AGENT-API.md)
- Document the new Agent panel thread architecture, 4-view secondary navigation, keyboard shortcuts, and `/api/threads` REST endpoints after verification.

---

## Verification Plan

### Automated Tests

Run from the repository root (`<repo-root>`):

```powershell
cargo check --locked --workspace
cargo test --locked --workspace
cargo clippy --locked --workspace --all-targets -- -D warnings
```

New unit & integration tests to add:
1. **`versyxdesk-core` (`agent/threads.rs` & `tests/engine_tests.rs`)**:
   - Auto-title generation (`generate_thread_title`) across filler phrases, backticks, multiline inputs, and truncation boundaries; manual rename sets `title_edited` and prevents overwrite.
   - Thread ordering (**newest `updated_at` first**), message ordering (**oldest → newest**), per-host scoping, and atomic persistence round-trip (`agent-threads.json` reload).
   - **Reply** quoting (`reply_to_message_id` + sanitized `reply_quote_preview`) and **Branch** creation (`parent_thread_id`, `parent_message_id`, prefix copy isolation when parent is modified/deleted).
   - `build_conversation_context` formatting (chronological turns, bounded char budget, XML escaping, `<quoted_reply_target>` inclusion, and zero leakage of `secret: true` playbook parameters).
   - `McpActivityRecord.run_id` propagation and `AgentRunState.tool_call_count` incrementing.
   - REST API tests for `/api/threads` CRUD + `/api/threads/{id}/branch` + `423 Locked` Vault enforcement + verification that `/mcp` tool count remains strictly unchanged (25 external tools, zero thread exposure).
2. **`versyxdesk-app` (`sidebar/agent/`)**:
   - Formatting helpers (`format_thread_markdown`, `format_run_markdown`, `format_conversation_markdown`, `format_time_hhmm`, `format_duration_ms`).
   - `/` slash Playbook query matching and `@` co-agent mention detection/parsing.
   - Activity filtering by `run_id` and category (`All` / `Tools` / `Steps` / `Errors`).
   - Sticky-bottom scroll threshold math and unread-below state transitions.

### Manual Verification (Isolated Local Smoke Test)

Launch VersyxDesk in an isolated temp data directory so user config and live ports stay untouched:

```powershell
$env:VERSYXDESK_DATA_DIR = "$env:TEMP\versyxdesk-agent-redesign-test"
$env:VERSYXDESK_PORT     = "4692"
cargo run -p versyxdesk-app --bin versyxdesk
```

Verify against the built-in **Windows 11 Sandbox** (and/or loopback host):
1. **Thread Flow**: Send an initial prompt → verify auto-generated short title, right-aligned user bubble with inline code rendering, borderless assistant turn (`Agent 1 · model · HH:MM`), and clickable execution summary (`✓ N steps · X.Xs ›`). Send a follow-up answer → verify chronological append at bottom and multi-turn awareness.
2. **Reply & Branch**: Click `↩ Reply` on an earlier assistant question → verify composer quote strip, quoted reference inside the new user bubble, and agent awareness. Click **Branch** on an earlier message → verify new thread starts from that point with `⑂ Branched from ...` banner, and switching back via the thread dropdown preserves both threads' drafts and scroll positions.
3. **Scroll Stability & `↓ New messages`**: Scroll up in a multi-turn thread while an execution runs / MCP tools fire → verify the conversation does **not** jump, and the floating **`↓ New messages`** pill appears and scrolls to bottom when clicked.
4. **4-View Bottom Navigation**:
   - Click `✓ N steps · X.Xs ›` on a response → opens **Activity** filtered to that execution, showing expandable tool args/results/timings; verify live pulsing emerald dot while running.
   - Switch to **Board** → spawn a scoped co-agent, post a `Steer` note, verify live lease/claims/notes and unread attention badge when returning to Chat.
   - Switch to **Playbooks** → verify Host/All filtering, editor, Record-to-Playbook, and Fleet Dispatch all function cleanly.
5. **Shortcuts & Cross-View Safety**: Test `Ctrl+Enter` send, `Enter` newline, `Ctrl+Shift+N` new thread, `/` Playbook autocomplete, `@` co-agent mention, and `Esc` stop. Trigger a `Confirm` approval while viewing `Activity` or `Playbooks` → verify the pinned Approval banner and Emergency Stop stay immediately actionable.
6. **Layout & Visual QA**: Resize sidebar (`350px`–`600px`) and toggle `Fit` / `Fill` / `1:1` viewport scaling → confirm zero Taffy vertical collapse, zero horizontal clipping, and clean Versyx monochrome aesthetics matching the reference mockup.
