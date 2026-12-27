# Milestone 19 Implementation Plan — Agent Chat & File Transfer Bug Fixes

- **Roadmap source:** [docs/ROADMAP.md](../../../docs/ROADMAP.md) — Section `## 19. Agent Chat & File Transfer Bug Fixes *(Next Up)*`
- **Target branch:** `develop` (no commits or pushes until explicitly requested)
- **Target crates:** `versyxdesk-core`, `versyxdesk-app`

---

## Root-Cause Summary (From Codebase Inspection)

1. **Wide Markdown Tables Clip Without a Horizontal Scrollbar (`versyxdesk-app`)**
   - [markdown.rs](../../../crates/versyxdesk-app/src/markdown.rs) sets `table.overflow.x = Some(Overflow::Scroll)` on `TextViewStyle`.
   - In pinned `gpui-base =1.1.0` (`text/node.rs::render_table` + `scrollable_mask.rs::horizontal_scroll_area`), horizontally overflowing tables bind a keyed `ScrollHandle` (`("table-scroll", span.start)`) and mount `ScrollableMask::new(Axis::Horizontal, &scroll_handle)` (handling trackpad horizontal swipes and `Shift + Wheel`), **but never mount a visible `Scrollbar::horizontal(...)`**. On Windows with a standard mouse wheel, overflowing columns look silently clipped on the right with no visual cue or draggable thumb.
   - Replacing `Node::Table` with a custom `MarkdownPlugin` block would degrade selection to atomic whole-table selection (`CustomBlockElement`). Keeping `gpui-base`'s native `BlockNode::Table` and attaching a dark-themed `Scrollbar::horizontal(&scroll_handle)` via `TextView::table_actions` preserves full cell-level mouse text selection, GFM alignments, inline formatting/links, vertical scrolling, and `Shift + Wheel`/trackpad sync.

2. **Completed, Cancelled, and Failed File Transfer Cards Stay Stuck (`versyxdesk-core`, `versyxdesk-app`)**
   - [session_manager.rs](../../../crates/versyxdesk-core/src/desktop/session_manager.rs) stores up to 32 chunked transfers in `SessionMutableState::transfers` with only `list_transfers`, `cancel_transfer`, and `cancel_transfer_batch` — no API to dismiss terminal entries (`Completed`, `Cancelled`, `Failed`) or auto-clear finished uploads.
   - [controls_tab.rs](../../../crates/versyxdesk-app/src/sidebar/controls_tab.rs) only renders `Cancel`/`Resume` on active/paused cards and `Open Folder` on completed downloads — giving completed uploads, cancelled, and failed cards zero dismissal controls and no batch clear action.

---

## Key Design Decisions & Defaults

- **Auto-clear policy (completed uploads only):** Chunked uploads that reach `FileTransferState::Completed` schedule a weak-referenced `5 s` confirmation-window timer in `DesktopSession`, then automatically dismiss themselves and broadcast removal. Completed downloads (which carry `Open Folder`), `Cancelled`, and `Failed` transfers never auto-clear and remain dismissible individually (`×`) or together (`Clear` / `Clear finished`).
- **Authoritative session state + REST parity:** Dismissal and clearing mutate `DesktopSession`'s `transfers` list and broadcast a new `SessionStreamEvent::FileTransfersCleared { transfer_ids }` event, so switching tabs or starting new transfers never resurrects dismissed cards. Human-only REST routes `DELETE /api/sessions/{id}/transfers/{transfer_id}` and `DELETE /api/sessions/{id}/transfers` are added alongside existing `/transfers` endpoints (strictly excluded from `/mcp`, keeping MCP at 25 tools).
- **Table horizontal scrollbar placement:** Mounted in a sleek `12–14 px` rail directly *below* overflowing tables (never overlapping the bottom row's text or hitboxes) via `TextView::table_actions`, keyed to the table's exact `ScrollHandle`, hidden automatically whenever the table fits within its container, and synced immediately on first layout or sidebar resize.

---

## Phased Breakdown

### Phase 1 — Core File Transfer Dismissal, Batch Clearing & Completed-Upload Auto-Clear (`versyxdesk-core`)

- **Goal & Roadmap Item:** Build the authoritative core engine lifecycle for **Dismissible & Auto-Clearing Completed File Transfers** so terminal transfers can be dismissed individually or cleared together, completed uploads auto-clear after a brief `5 s` confirmation window, and active/paused transfers + folder batch counters remain completely safe.
- **Files to Modify:**
  - [crates/versyxdesk-core/src/types.rs](../../../crates/versyxdesk-core/src/types.rs) — Add `SessionStreamEvent::FileTransfersCleared { transfer_ids: Vec<u64> }` (`#[serde(rename = "file_transfers_cleared", rename_all = "camelCase")]`).
  - [crates/versyxdesk-core/src/desktop/session_manager.rs](../../../crates/versyxdesk-core/src/desktop/session_manager.rs) —
    - Add `COMPLETED_UPLOAD_AUTO_CLEAR_DELAY` (`Duration::from_secs(5)`), `DismissTransferResult` (e.g. `Dismissed`, `NotTerminal`, `NotFound`), `DesktopSession::dismiss_transfer(&self, transfer_id: u64) -> DismissTransferResult`, and `DesktopSession::clear_finished_transfers(&self) -> usize`.
    - Enforce strictly that only `FileTransferState::is_terminal()` entries (`Completed`, `Cancelled`, `Failed`) can be removed — `Pending`, `InProgress`, and `Paused` entries are never touched.
    - Broadcast `SessionStreamEvent::FileTransfersCleared { transfer_ids }` whenever one or more entries are removed.
    - Schedule a weak-`Arc` (`Arc::downgrade`) auto-clear task when a chunked upload transitions to `FileTransferState::Completed` (with a crate-internal/testable delay helper so unit tests verify auto-clear deterministically without multi-second sleeps).
    - In `upsert_transfer_progress_locked`, propagate `batch_files_done = t.batch_files_done.max(info.batch_files_done)` across sibling entries sharing the same `batch_id` so dismissing or auto-clearing earlier completed files in a recursive folder upload never causes the active batch progress counter (`done/total files`) to regress.
  - [crates/versyxdesk-core/src/server/sessions.rs](../../../crates/versyxdesk-core/src/server/sessions.rs) — Wire human-only `DELETE /api/sessions/{id}/transfers` (`200 { ok: true, cleared }`) and `DELETE /api/sessions/{id}/transfers/{transfer_id}` (`200 { ok: true, transferId }`, `409 Conflict` if active/paused, `404 Not Found` if missing). Strictly excluded from `/mcp` and protected by `security_guard_middleware` + fail-closed `423 Locked` Vault gate.
  - [crates/versyxdesk-core/tests/engine_tests.rs](../../../crates/versyxdesk-core/tests/engine_tests.rs) — Add unit & integration tests covering individual dismiss, active/paused protection (`NotTerminal` / `409`), batch `clear_finished_transfers`, `FileTransfersCleared` event emission, completed-upload auto-clear (and verifying completed downloads, cancelled, and failed transfers do **not** auto-clear), folder batch progress monotonicity after dismissal, REST `DELETE` routes (including Vault/origin guardrails), and MCP tool count remaining strictly `25`.
  - [docs/AGENT-API.md](../../../docs/AGENT-API.md) — Document `DELETE /api/sessions/{id}/transfers`, `DELETE /api/sessions/{id}/transfers/{transferId}`, and the `file_transfers_cleared` WebSocket event.
- **Invariants & Edge Cases:**
  - Preserve lock ordering (`resumable_transfers` → `transfer_cancels` → `state`); dismissal only touches `state` on terminal rows that are already removed from `resumable_transfers`.
  - Weak `Arc` timer never keeps a disposed `DesktopSession` alive; manual dismissal before the 5 s window makes the timer a clean no-op without double-broadcasting.
  - Existing `native_v2_chunked_file_transfer_and_remote_pull_e2e` test (which reads `/api/sessions/{id}/transfers` immediately after upload) remains unaffected within the 5 s window.
- **Per-Phase Verification:**
  - `cargo check --locked --workspace`
  - `cargo clippy --locked --workspace --all-targets -- -D warnings`
  - `cargo test --locked -p versyxdesk-core`
  - Read-only review via fresh `research` subagent with `.agents/project-skills/config.md`, `.agents/project-skills/review.md`, and `.agents/skills/security-audit-versyxdesk/SKILL.md` (server + file-transfer boundary).

---

### Phase 2 — Dismissible & Clearable File Transfer Cards UI (`versyxdesk-app`)

- **Goal & Roadmap Item:** Complete **Dismissible & Auto-Clearing Completed File Transfers** in the GPUI client workbench and Controls sidebar (`File Transfer (Direct to PC)`).
- **Files to Modify:**
  - [crates/versyxdesk-app/src/state.rs](../../../crates/versyxdesk-app/src/state.rs) —
    - Handle `SessionStreamEvent::FileTransfersCleared { transfer_ids }` in event draining by retaining active/paused rows and non-matching rows in `self.active_transfers` (setting `changed = true`).
    - When receiving `SessionStreamEvent::FileTransferProgress { transfer }`:
      - Latch parent directory into `self.remote_transfers_dir` if `None` and `transfer.remote_path` is present, so auto-clearing a completed upload never drops the confirmed remote destination folder display.
      - Mirror sibling `batch_files_done` max propagation on matching `batch_id` entries in `self.active_transfers`.
    - Add `VersyxDeskWorkbench::dismiss_file_transfer(&mut self, transfer_id: u64, cx)` and `VersyxDeskWorkbench::clear_finished_file_transfers(&mut self, cx)` calling `DesktopSession::dismiss_transfer` / `clear_finished_transfers`, syncing `self.active_transfers`, and notifying GPUI.
  - [crates/versyxdesk-app/src/sidebar/controls_tab.rs](../../../crates/versyxdesk-app/src/sidebar/controls_tab.rs) —
    - Add a pure, unit-testable helper summarizing transfer card state (`active_count`, `finished_count`, prioritized visible rows, clear-action label).
    - Render a compact summary/action strip above the transfer list whenever `finished_count > 0` (e.g., `2 finished` + `Clear` / `Clear finished` button with tooltip `"Dismiss all completed, cancelled, and failed transfers"`), avoiding any crowding of the card header (`Downloads`, `+ Folder`, `+ Upload`).
    - Add an individual dismiss (`×`) button (`xfer-dismiss`, tooltip `"Dismiss transfer"`, neutral monochrome hover styling distinct from rose `Cancel`) on every terminal card (`Completed`, `Cancelled`, `Failed`), positioned neatly alongside `Open Folder` on completed downloads while keeping `Cancel` and `Resume` untouched on active/paused cards.
    - Add unit tests in `controls_tab.rs` verifying transfer card prioritization, dismissibility classification (`Completed`/`Cancelled`/`Failed` dismissible; `Pending`/`InProgress`/`Paused` not dismissible), clear-all summary text, and `Open Folder` preservation on completed downloads.
  - [docs/UI-GUIDE.md](../../../docs/UI-GUIDE.md) — Briefly note dismissible/clearable transfer cards and auto-clearing completed uploads in §2.11.
- **Invariants & Edge Cases:**
  - Never mutate `Display::Flex` / `.overflow_y_scrollbar()` containers or add `.overflow_hidden()` to auto-height CSS grids.
  - Pair `.truncate()` with `.w_full()` / `.flex_1().min_w_0()` on filename & status rows so adding the `×` button never clips or overflows narrow (`320 px`) sidebars.
  - Completed download cards retain both `Open Folder` and `×` side by side without wrapping awkwardly (`flex_none()`).
  - Dismissing a visible card when >6 terminal transfers exist cleanly surfaces the next tracked transfer; clicking `Clear` removes all tracked terminal transfers (including those beyond the 6-card display cap).
- **Per-Phase Verification:**
  - `cargo check --locked --workspace`
  - `cargo clippy --locked --workspace --all-targets -- -D warnings`
  - `cargo test --locked --workspace`
  - Read-only review via fresh `research` subagent with `.agents/project-skills/config.md` and `.agents/project-skills/review.md`.

---

### Phase 3 — Horizontal Scrollbar for Wide Markdown Tables (`versyxdesk-app`) & Roadmap Sync

- **Goal & Roadmap Item:** Deliver **Horizontal Scrollbar for Wide Markdown Tables in Agent Chat** across both `MarkdownVariant::Response` (Agent Chat responses & user messages with code) and `MarkdownVariant::Compact` (Activity trace drawers & Update modal notes), and update roadmap status.
- **Files to Modify:**
  - [crates/versyxdesk-app/src/markdown.rs](../../../crates/versyxdesk-app/src/markdown.rs) —
    - Attach `.table_actions(render_table_horizontal_scrollbar)` inside `render_markdown(...)`.
    - Inside `render_table_horizontal_scrollbar(table: &TableData, window: &mut Window, cx: &mut App)`:
      - Return empty `div()` safely if `table.span` is `None`.
      - Acquire the table's exact keyed `ScrollHandle` via `window.use_keyed_state(("table-scroll", span.start), cx, |_, _| ScrollHandle::default())` (same key and GPUI element-ID stack depth as `gpui-base =1.1.0`'s `render_table`) and a keyed `Rc<Cell<bool>>` overflow latch (`("table-x-overflow", span.start)`).
      - Implement a lightweight `TableHorizontalScrollbar` (`gpui::Element`) that:
        1. In `request_layout`: collapses to `0 × 0 px` when `!overflowing.get()`, or lays out a sleek `12 px`-tall full-width dark monochrome scrollbar rail (`rounded(px(theme::RADIUS_SM))`, subtle `rgba(0xffffff07)` track, hover tint, `rgba(0xffffff3a)` / `rgba(0xffffff5c)` / `rgba(0xffffff7a)` pill thumb via `Scrollbar::horizontal(&scroll_handle).id(("md-table-xsb", span.start)).viewport_from_layout().mode(ScrollbarMode::Always)`), plus `GlobalState::suppress_text_selection(cx)` on left mouse-down over the rail.
        2. In `prepaint` (which runs *after* the sibling table viewport prepaints in the exact same frame): probes `let now_overflowing = scroll_handle.max_offset().x > px(0.5);` and, if changed, updates `overflowing.set(now_overflowing)` and calls `window.request_animation_frame()` (since `window.refresh()` is a no-op during draw; guaranteed non-oscillating because the rail sits vertically below the table and never alters horizontal width).
        3. In `paint`: delegates to the child rail when laid out.
    - Add unit tests in `markdown.rs` verifying overflow threshold/predicate helper logic, dark-theme table style configuration (`Overflow::Scroll` preserved for both `Response` and `Compact`), and wide multi-column GFM table AST parsing + span preservation (including nested tables and multiple tables in one message).
  - [docs/UI-GUIDE.md](../../../docs/UI-GUIDE.md) — Update §2.7 to document the interactive horizontal scrollbar rail for overflowing GFM Markdown tables.
  - [docs/ROADMAP.md](../../../docs/ROADMAP.md) — Mark both Milestone 19 checkboxes as `[~]` (*In Progress on `develop`*, to be promoted to `[x]` when released on `main` via `/prepare-release`).
- **Invariants & Edge Cases:**
  - **Text selection preserved:** Native `gpui-base` `BlockNode::Table` cells keep full character/cell/cross-block selection (`Ctrl+C`), while dragging/clicking the scrollbar rail suppresses text selection and calls `cx.stop_propagation()`.
  - **Vertical scrolling preserved:** Vertical mouse wheel over the table and over the chat feed continues scrolling Agent Chat vertically (`ScrollableMask` only consumes horizontal deltas / `Shift + Wheel` / trackpad horizontal swipes).
  - **No `RefCell` / entity borrow conflicts:** Uses `Rc<Cell<bool>>` inside `prepaint` (zero `Entity::update` inside `prepaint`).
  - **Zero `Cargo.toml` / `Cargo.lock` churn:** Uses existing pinned `gpui =0.3.0` / `gpui-component =1.1.0` public APIs cleanly.
  - **Multiple tables & sidebar resize:** Each table is scoped by `("md-view", scope_id)` + `span.start`; widening/narrowing the sidebar dynamically hides/shows the scrollbar rail with zero oscillation.
- **Per-Phase Verification:**
  - `cargo check --locked --workspace`
  - `cargo clippy --locked --workspace --all-targets -- -D warnings`
  - `cargo test --locked --workspace`
  - Read-only review via fresh `research` subagent with `.agents/project-skills/config.md` and `.agents/project-skills/review.md`.

---

## Milestone-End Verification, QA & Cleanup

After all 3 phases pass per-phase review/re-review:
1. **Final Holistic Read-Only Review:** Fresh `research` subagent reviewing the entire Milestone 19 diff against `docs/ROADMAP.md` §19, `AGENTS.md` §4, `.agents/project-skills/config.md`, `.agents/project-skills/review.md`, and `.agents/skills/security-audit-versyxdesk/SKILL.md` (plus `content-formatting` for any human-facing prose updates).
2. **Full CI Verification Suite:**
   - `cargo check --locked --workspace`
   - `cargo clippy --locked --workspace --all-targets -- -D warnings`
   - `cargo test --locked --workspace`
3. **Conditional QA Companion Hooks (per `.agents/project-skills/plan.md`):**
   - **Smoke Test (`.agents/skills/smoke-test-versyxdesk/SKILL.md`):** Isolated temp `$env:VERSYXDESK_DATA_DIR` & non-default port `4690` / `4691`:
     - Verify `/api/health`, Sandbox session, `DELETE /api/sessions/{id}/transfers*`, and MCP `tools/list` (`25` tools).
     - Launch isolated GPUI `versyxdesk` + loopback `versyxdesk-host` (`127.0.0.1:14685`) to visually inspect:
       - Wide GFM Markdown table in Agent Chat (visible interactive horizontal scrollbar rail, thumb drag, track click, vertical chat scroll intact, cell text selection intact, narrow table hides scrollbar, compact trace drawer works).
       - File Transfer cards (completed upload auto-clears after ~5 s, manual `×` dismiss works on completed/cancelled/failed cards, `Clear` clears all finished while preserving active/paused `Cancel`/`Resume` and completed download `Open Folder`).
   - **Security Audit Hygiene (`.agents/skills/security-audit-versyxdesk/SKILL.md` §4):** Run secret/path hygiene scan and confirm zero MCP exposure of new transfer dismissal endpoints and Vault `423 Locked` protection.
   - **Screenshots (`.agents/skills/capture-docs-screenshots/SKILL.md`):** Check whether any `docs/assets/*.png` screenshot is affected; skip unnecessary image churn if existing hero docs shots are unaffected.
4. **Disk Hygiene (`AGENTS.md` §4.13):** Stop all isolated QA processes, delete `$env:TEMP\versyxdesk-*` temp directories, and run `cargo clean --profile dev`.
