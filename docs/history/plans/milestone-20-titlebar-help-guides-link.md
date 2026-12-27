# Milestone 20 Implementation Plan — Title Bar Help Guides Link

- **Roadmap source:** [docs/ROADMAP.md](../../ROADMAP.md) — Section `## 20. Title Bar Help Guides Link *(Next Up)*`
- **Target branch:** `develop` (built on top of `v0.1.35`; no commits or pushes until explicitly requested)
- **Target crate:** `versyxdesk-app` (zero changes to `versyxdesk-core`, `versyxdesk-host`, `Cargo.toml`, or `Cargo.lock`)

---

## Architectural & UX Decisions

1. **Single URL & Command Source of Truth:**
   - Define `pub const HELP_GUIDES_URL: &str = "https://versyx.digital/versyxdesk/#guides";`, `pub const HELP_GUIDES_DISPLAY_URL: &str = "versyx.digital/versyxdesk/#guides";`, and `ChromeCommandId::OpenHelpGuides` in [commands.rs](../../../crates/versyxdesk-app/src/topbar/commands.rs).
   - Dispatch safely via `wb.open_system_url(HELP_GUIDES_URL, cx)` — which validates the URL through `versyxdesk_core::updater::sanitize_external_url` and launches it via GPUI's native `cx.open_url(&safe_url)` (strictly upholding `AGENTS.md` §4.8, never spawning `cmd.exe /c start`).
   - Before launching the browser, disarm any active keyboard grab (`wb.disarm_keyboard_grab_and_release(cx)`), dismiss active topbar popovers (`wb.close_topbar_popovers()`), and resync grab arming (`wb.sync_keyboard_grab_arming(window)`).

2. **Menu Ordering, Icons & Keyboard-Index Sync:**
   - Place **Help Guides** directly after **MCP Quick-Setup** (index `3`) in both the Title Bar `?` Help dropdown and the `< 900 px` `More (···)` → `WORKBENCH` overflow section, keeping all four documentation/help entries grouped together above **Security Vault & Backup** and preserving **About & Diagnostics** at index `0`:
     0. `About & Diagnostics` (`IconName::Info`)
     1. `Keyboard Shortcuts` (`VersyxIcon::Keyboard`)
     2. `MCP Quick-Setup` (`IconName::SquareTerminal`)
     3. **`Help Guides`** (`VersyxIcon::BookOpen` leading icon + trailing `IconName::ExternalLink`, tooltip showing `versyx.digital/versyxdesk/#guides`)
     4. `Security Vault & Backup` (`VersyxIcon::ShieldCheck`)
     5. `Check for updates` (`VersyxIcon::RefreshCw` / `VersyxIcon::Download`)
     6. *(Help popover only, below divider)* `Hide / Show Windows Sandbox` — shifted from index `5` to `6` so keyboard selection on `Check for updates` (`idx == 5`) never collides with `help-sandbox`.
   - Use a shared `HELP_MENU_COMMANDS` array and a pure, unit-testable `compute_popover_commands(...)` helper in [popovers.rs](../../../crates/versyxdesk-app/src/topbar/popovers.rs) so `ActiveChromePopover::Help`, `< 900 px` `ActiveChromePopover::MoreMenu`, and `↑`/`↓`/`Enter`/`Space` keyboard navigation can never drift out of sync.

3. **Trailing External-Link Affordance (`IconName::ExternalLink`):**
   - Extend `help_row` (in `render_help_popover`) and `menu_command_row` (in `render_more_menu_popover`) to render a muted `12 px` trailing `IconName::ExternalLink` (`theme::chrome_text_secondary()`) flush-right on **Help Guides**.
   - Keep `VersyxIcon::BookOpen` (already bundled and unit-tested in [assets.rs](../../../crates/versyxdesk-app/src/assets.rs)) as the leading `14 px` icon — zero new SVG assets or crate dependencies needed.

4. **`Ctrl+K` Command Palette Parity & Help Drawer Link:**
   - Add a `wb:help-guides` item (`title: "Help Guides"`, `subtitle: "Open online VersyxDesk guides at versyx.digital/versyxdesk/#guides"`) in [command_palette.rs](../../../crates/versyxdesk-app/src/command_palette.rs) backed directly by `PaletteAction::ChromeCommand(ChromeCommandId::OpenHelpGuides)` and rendered with a subtle trailing `IconName::ExternalLink` alongside its `WORKBENCH` category badge.
   - Add a **Help Guides** external-link pill (`"help-link-guides"`) inside the **Resources & Updates** card on the **About** tab of [help_drawer.rs](../../../crates/versyxdesk-app/src/help_drawer.rs), reusing `crate::topbar::commands::HELP_GUIDES_URL` and routing `external_link_btn` through `this.open_system_url(url, cx)` so all external Help Drawer links share the same sanitized `cx.open_url(...)` path.

---

## Phased Breakdown

### Phase 1 — Command Registry, `?` Help Dropdown, `< 900 px` More-Menu Overflow & Keyboard Navigation

- **Goal & Roadmap Coverage:** Deliver the core `ChromeCommandId::OpenHelpGuides` command, the **Help Guides** row with trailing `IconName::ExternalLink` in the Title Bar `?` Help dropdown, its `< 900 px` `More (···)` overflow parity, and synchronized `↑`/`↓`/`Enter`/`Space` keyboard navigation.
- **Files to Modify:**
  - [commands.rs](../../../crates/versyxdesk-app/src/topbar/commands.rs)
    - Add `pub const HELP_GUIDES_URL: &str = "https://versyx.digital/versyxdesk/#guides";`.
    - Add `ChromeCommandId::OpenHelpGuides` to the `ChromeCommandId` enum.
    - Return `CommandAvailability::enabled(false)` in `evaluate_command` regardless of session/protocol/token/connection state (Home and active sessions).
    - Dispatch `ChromeCommandId::OpenHelpGuides` in `dispatch_command`: disarm keyboard grab (`disarm_keyboard_grab_and_release`), close popovers (`close_topbar_popovers`), launch safely (`open_system_url(HELP_GUIDES_URL, cx)`), resync grab arming (`sync_keyboard_grab_arming(window)`), and call `cx.notify()`.
  - [popovers.rs](../../../crates/versyxdesk-app/src/topbar/popovers.rs)
    - Define `HELP_MENU_COMMANDS: [ChromeCommandId; 6]` placing `OpenHelpGuides` at index `3` (after `OpenHelpMcp`, before `OpenSecurityVault` and `CheckUpdates`).
    - Extract pure `compute_popover_commands(...)` used by `active_popover_commands(...)` for both `ActiveChromePopover::Help` and `ActiveChromePopover::MoreMenu` (when `!l.titlebar.show_help_in_bar` at `< 900 px`).
    - Extend `menu_command_row(...)` with an optional `trailing_icon: Option<IconName>` parameter (passing `None` for existing rows and `Some(IconName::ExternalLink)` for `OpenHelpGuides` in `render_more_menu_popover` when `help_in_more` is true).
    - Extend `help_row(...)` in `render_help_popover(...)` to support an optional trailing `IconName::ExternalLink` and tooltip, add the `"help-guides"` row at index `3` dispatching `dispatch_command(this, ChromeCommandId::OpenHelpGuides, None, window, cx)`, and update subsequent row indices (`help-vault` → `4`, `help-updates` → `5`, `help-sandbox` → `6`).
  - [titlebar.rs](../../../crates/versyxdesk-app/src/topbar/titlebar.rs)
    - Polish the `?` Help button tooltip to `"Help Guides, Shortcuts, MCP Setup & Updates"`.
- **Key Invariants & Edge Cases:**
  - Safe URL launch only (`updater::sanitize_external_url` → `cx.open_url`, never `cmd.exe /c start`; `AGENTS.md` §4.8).
  - No `WindowControlArea::Drag` changes, no `Display::Block` scroll regressions, and `.truncate()` stays paired with `.min_w_0()` inside flex rows so `248 px` (`Help`) and `276 px` (`More`) popovers never clip or wrap (`AGENTS.md` §4.1, §4.4, §4.5).
  - Verify `< 900 px` (`899 px`, `800 px`, `640 px`) vs `>= 900 px` (`900 px`, `1280 px`) transitions cleanly without duplicating `Help Guides` in `More` when the `?` button is visible in the bar, and works identically on both Home and attached sessions.
  - Ensure `help-sandbox` uses index `6` so highlighting `Check for updates` (index `5`) via keyboard arrows never double-highlights two rows.
- **Automated Tests:**
  - In [commands.rs](../../../crates/versyxdesk-app/src/topbar/commands.rs): unit test confirming `ChromeCommandId::OpenHelpGuides` is visible & enabled on Home, Native, Direct RDP, Watch mode, view-only tokens, and offline sessions, and confirming `versyxdesk_core::updater::sanitize_external_url(HELP_GUIDES_URL)` returns `Some("https://versyx.digital/versyxdesk/#guides")`.
  - In [popovers.rs](../../../crates/versyxdesk-app/src/topbar/popovers.rs): unit tests covering `compute_popover_commands` for `ActiveChromePopover::Help` (exact ordering and index `3` for `OpenHelpGuides`), `ActiveChromePopover::MoreMenu` with `ChromeLayoutResolver` at `>= 900 px` (excluded) vs `< 900 px` (`899 px` and `800 px`, included in exact order on both Home and active session).
- **Per-Phase Verification:**
  - `cargo check --locked --workspace`
  - `cargo clippy --locked --workspace --all-targets -- -D warnings`
  - `cargo test --locked -p versyxdesk-app`
  - Read-only review via fresh `research` subagent propagating `review-changes` (`SKILL.md` + `references/review-rubric.md`), `.agents/project-skills/config.md`, `.agents/project-skills/review.md`, and Milestone 20 Phase 1 scope/invariants.

---

### Phase 2 — `Ctrl+K` Command Palette Parity, Help Drawer Link, Documentation & Roadmap Sync

- **Goal & Roadmap Coverage:** Deliver `Ctrl+K` Command Palette registry parity for **Help Guides**, add the matching **Help Guides** external link in the Help Drawer's **About** tab, add targeted fuzzy-search & dispatch tests, and synchronize documentation and roadmap status.
- **Files to Modify:**
  - [command_palette.rs](../../../crates/versyxdesk-app/src/command_palette.rs)
    - Extract a clean helper `pub fn help_guides_palette_item() -> PaletteItem` (included in `build_palette_items` right alongside `wb:help`) with:
      - `id`: `"wb:help-guides"`
      - `category`: `PaletteCategory::Workbench`
      - `title`: `"Help Guides"`
      - `subtitle`: `"Open online VersyxDesk guides at versyx.digital/versyxdesk/#guides"` (interpolating `HELP_GUIDES_DISPLAY_URL`)
      - `keywords`: `"help guides documentation docs manual online web browser"` (with `versyx.digital` matched directly via `subtitle`)
      - `action`: `PaletteAction::ChromeCommand(ChromeCommandId::OpenHelpGuides)`
    - Render a subtle `12 px` `IconName::ExternalLink` indicator before the `WORKBENCH` badge when `matches!(item.action, PaletteAction::ChromeCommand(ChromeCommandId::OpenHelpGuides))`.
    - In `execute_palette_action`, add `ChromeCommandId::OpenHelpGuides` to the `deferred_restore_focus = false` branch under `PaletteAction::ChromeCommand(cmd)` so launching the external browser does not eagerly pull focus back onto the remote canvas or re-arm keyboard grab.
  - [help_drawer.rs](../../../crates/versyxdesk-app/src/help_drawer.rs)
    - Add a **Help Guides** external-link pill (`"help-link-guides"`, trailing `IconName::ExternalLink`) in `render_about_tab` → `"Resources & Updates"` right after **Check for Updates…**, reusing `crate::topbar::commands::HELP_GUIDES_URL`.
    - Route `external_link_btn` click handling through `this.open_system_url(url, cx)` so all external Help Drawer links validate via `updater::sanitize_external_url` before calling `cx.open_url(...)`.
  - [UI-GUIDE.md](../../UI-GUIDE.md)
    - Briefly note the **Help Guides** external link in the `?` Help menu / `< 900 px` More overflow / `Ctrl+K` Command Palette / Help Drawer About tab under §2.11 and §2.15.
  - [ROADMAP.md](../../ROADMAP.md)
    - Mark Milestone 20's checkbox as `[~]` (*In Progress* on `develop`, to be marked `[x]` with the release version on `main` via `/prepare-release`).
- **Key Invariants & Edge Cases:**
  - Command Palette and Help Drawer both reuse `topbar::commands::HELP_GUIDES_URL` and `open_system_url` (single source of truth, zero duplicated URL strings).
  - Command Palette stays gated out when the Vault is locked, another modal is open, or `Grab All Keys` is armed (existing root invariant preserved).
- **Automated Tests:**
  - In [command_palette.rs](../../../crates/versyxdesk-app/src/command_palette.rs): unit tests verifying `help_guides_palette_item()` uses `PaletteAction::ChromeCommand(ChromeCommandId::OpenHelpGuides)` and `filter_palette_items(...)` matches and ranks it cleanly for `"help guides"`, `"guides"`, `"versyx.digital"`, and `"online docs"`.
- **Per-Phase Verification:**
  - `cargo check --locked --workspace`
  - `cargo clippy --locked --workspace --all-targets -- -D warnings`
  - `cargo test --locked --workspace`
  - Read-only review via fresh `research` subagent propagating `review-changes` (`SKILL.md` + `references/review-rubric.md`), `.agents/project-skills/config.md`, `.agents/project-skills/review.md`, and `content-formatting` (for human-facing docs prose in `docs/UI-GUIDE.md` and `docs/ROADMAP.md`).

---

## Milestone-End Verification, Isolated QA & Disk Hygiene

After both phases pass read-only review/re-review (`APPROVE`):

1. **Final Holistic Read-Only Review:** Delegate to a fresh `research` subagent scoped to the complete Milestone 20 diff, passing `review-changes`, `.agents/project-skills/config.md`, `.agents/project-skills/review.md`, and `content-formatting`.
2. **Full CI Verification Suite:**
   - `cargo check --locked --workspace`
   - `cargo clippy --locked --workspace --all-targets -- -D warnings`
   - `cargo test --locked --workspace`
3. **Conditional QA Companion Hooks (per `.agents/project-skills/plan.md`):**
   - **Isolated GPUI Smoke Test (`.agents/skills/smoke-test-versyxdesk/SKILL.md`):** Launch `versyxdesk` in an isolated temp `$env:VERSYXDESK_DATA_DIR` and non-default port (`4692`):
     - Open the Title Bar `?` Help dropdown (`>= 900 px`) and verify **Help Guides** displays with `VersyxIcon::BookOpen` + trailing `IconName::ExternalLink`, opens `https://versyx.digital/versyxdesk/#guides`, and works with `↑`/`↓`/`Enter` keyboard navigation (confirming `Check for updates` and `Hide/Show Windows Sandbox` never double-highlight).
     - Resize the window below `900 px` (e.g. `820 px`) and verify **Help Guides** overflows cleanly into `More (···)` → `WORKBENCH` with its trailing `IconName::ExternalLink` and keyboard navigation intact.
     - Press `Ctrl+K`, search `"guides"` / `"help guides"`, confirm the **Help Guides** item appears with its external-link icon and launches the URL cleanly on `Enter` / click.
     - Open **About & Diagnostics** from the `?` menu and verify the **Help Guides** button in **Resources & Updates** renders cleanly alongside the other link pills and launches `https://versyx.digital/versyxdesk/#guides`.
   - **Docs Screenshots (`.agents/skills/capture-docs-screenshots/SKILL.md`):** Confirm whether any existing `docs/assets/*.png` depicts an open `?` Help dropdown; skip unnecessary image churn if none of the hero screenshots show the open Help menu.
4. **Archive & Cleanup:**
   - Confirm `docs/history/plans/milestone-20-titlebar-help-guides-link.md` and [docs/history/plans/README.md](README.md) match the final accepted plan.
   - Stop isolated QA processes, delete `$env:TEMP\versyxdesk-*` temp directories created for QA, and reclaim debug build space (`cargo clean --profile dev`) per `AGENTS.md` §4.13.
   - Do **not** commit or push unless explicitly asked.
