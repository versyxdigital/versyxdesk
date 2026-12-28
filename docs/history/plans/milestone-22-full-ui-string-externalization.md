# Milestone 22 Implementation Plan — Full UI String Externalization (Client Workbench, Host Card & Core)

- **Roadmap source:** [docs/ROADMAP.md](../../ROADMAP.md) — Section `## 22. Full UI String Externalization (Client Workbench, Host Card & Core)`
- **Target branch & release strategy:** `develop` (targeting a single **`v0.2.0`** release once Milestones 21–24 complete; Milestone 21's finalized plan and `[~]` status are committed in `8f0dd14`)
- **Target crates:** `versyxdesk-core`, `versyxdesk-app`, `versyxdesk-host`
- **Dependency impact:** **Zero new third-party crates** and **zero `Cargo.lock` churn** — reuses Milestone 21's `versyxdesk_core::i18n` engine, `gpui-component` locale sync, DirectWrite `FontFallbacks`, and existing Windows GDI/Shell APIs (`scripts/audit-licenses.ps1 -Check` stays green).

---

## Goal Description

Externalize **every human-facing string** across VersyxDesk's Client Workbench (`versyxdesk-app`), Host Agent Card / Win32 Tray / Privacy Curtain (`versyxdesk-host`), and Core user-facing copy (`playbooks.rs`, `updater.rs`, `dvr_export.rs`) into typed compile-time `MsgKey` entries in [crates/versyxdesk-core/locales/en.json](../../../crates/versyxdesk-core/locales/en.json), and harden every layout against `+35%` pseudo-locale (`qps-ploc`) expansion so Milestones 23–24 can drop in all 11 translations with zero Rust UI surgery.

---

## Architectural Decisions & Invariants

1. **Scalable Compile-Time `MsgKey` + Single Canonical `locales/en.json`:**
   - Extract `define_msg_keys!` from [crates/versyxdesk-core/src/i18n/mod.rs](../../../crates/versyxdesk-core/src/i18n/mod.rs) into a dedicated `crates/versyxdesk-core/src/i18n/keys.rs` submodule (re-exported via `pub use keys::MsgKey;` with zero breaking API changes).
   - Keep [crates/versyxdesk-core/locales/en.json](../../../crates/versyxdesk-core/locales/en.json) as the single canonical English catalog file using consistent dot-namespaced keys (`common.*`, `lang.*`, `chrome.*`, `launcher.*`, `palette.*`, `modal.host.*`, `modal.vault.*`, `modal.update.*`, `help.*`, `viewport.*`, `monitor.*`, `sidebar.agent.*`, `sidebar.controls.*`, `sidebar.dvr.*`, `sidebar.providers.*`, `files.*`, `shell.*`, `color.*`, `notify.*`, `toast.*`, `host.card.*`, `host.update.*`, `host.tray.*`, `host.curtain.*`, `core.playbook.*`, `core.updater.*`, `core.dvr.*`) so Milestones 23–24 maintain one clean JSON file per language with `O(1)` slice indexing and zero runtime allocation on static lookups.
   - Enforce SOV-safe single-pass named `{placeholder}` interpolation (`t_fmt`) and CLDR pluralization (`t_plural`) — **zero** English word-order string-fragment concatenation.
2. **Strict Human-Facing vs Machine-Facing Boundary:**
   - **Externalize:** All GUI labels, buttons, tooltips, tabs, popovers, modal copy, placeholders, disabled reasons, HUD banners, Ghost Action Previews, Action Center toasts, Host Card controls, Win32 tray menus/tooltips, Privacy Curtain GDI notice, built-in Playbook display metadata, updater progress stages, and Markdown DVR audit logs.
   - **Preserve verbatim (never translate):** User-authored content (saved host names/descriptions/tags, custom Playbooks, chat messages, thread titles, LLM responses, terminal ConPTY streams, remote file paths/names, clipboard contents) and all machine-facing contracts (**25 canonical English MCP tools**, Native v2 wire enums, REST/config JSON keys, persisted `builtin-*` Playbook IDs, Diagnostics technical bundle keys & MCP JSON snippets, and internal `tracing` logs).
3. **Bilingual `Ctrl+K` Command Palette Search:**
   - Every Command Palette item displays its localized `title` and `subtitle` while always preserving canonical English search terms alongside localized terms in `keywords`, so power users can always search by either their active display language or canonical English terms (`laser`, `vault`, `curtain`, `shell`, `guides`).
4. **DVR Export Localization Without Font-Crate Bloat (`dvr_export.rs`):**
   - **Markdown DVR audit logs (`render_dvr_markdown_audit_localized`):** Full UTF-8 localization across headings, metadata labels, table headers, empty states, source labels, and redacted-input notices (preserving existing `render_dvr_markdown_audit(...)` delegating with `ResolvedLanguage::ENGLISH` for backwards compatibility).
   - **5×7 Pixel Bitmap HUD (`paint_hud_caption_bar`):** Renders via an embedded ASCII-only 5×7 bitmap font (`to_ascii_hud`). Keep HUD status tags/labels ASCII-safe whenever the active locale uses non-ASCII scripts so exported WebP/GIF/MP4 replays never render blank spaces (`[     ]`) in Cyrillic/CJK/accented locales, while avoiding new font-rasterizer dependencies.
5. **Privacy Curtain Unicode GDI Hardening (`curtain.rs`):**
   - Switch `CreateFontW` from `FONT_CHARSET(0)` (`ANSI_CHARSET`) to `FONT_CHARSET(1)` (`DEFAULT_CHARSET`) with locale-appropriate GDI font face selection (`Yu Gothic UI` for `ja`, `Microsoft YaHei UI` for `zh-CN`, `Malgun Gothic` for `ko`, `Segoe UI` for Latin/Polish/Cyrillic).
   - Switch `DrawTextW` from `DT_SINGLELINE | DT_NOCLIP` to `DT_CENTER | DT_WORDBREAK` with generous vertical rects so `+35%` expanded `Ctrl+Alt+Del` / `Ctrl+Alt+Esc` unlock instructions never clip off narrow monitors, and add `CurtainCmd::SetLanguage(ResolvedLanguage)` so changing Host Card language while Privacy Curtain is active immediately repaints the physical overlay.
6. **GPUI, DirectWrite & Security Invariants ([AGENTS.md](../../../AGENTS.md) §4):**
   - Preserve `.flex().flex_col().overflow_hidden()` around every `h_resizable` and `overflow_y_scrollbar()`, `window.paint_image` + `window.drop_image`, `WindowControlArea::Drag` (`>= 48 px` floor at `480 px` under `+35%` pseudo-locale), `12 px` hysteresis in `topbar/layout.rs`, zero GPUI `RefCell` re-entrancy, zero circular entity borrows across `VersyxDeskWorkbench` and `MonitorWindowView`, `0.0%` idle CPU in `versyxdesk-host` tray/curtain, and all three security trust boundaries.

---

## Phased Breakdown

### Phase 1 — Scalable Key Registry (`i18n/keys.rs`), Core User-Facing Copy (`playbooks.rs`, `updater.rs`, `dvr_export.rs`) & Client Chrome (`topbar/*`, `launcher.rs`, `command_palette.rs`)

- **Goal & Roadmap Coverage:** Establish the scalable key registry, complete the Core copy portion of Roadmap Item 3, and complete the chrome/launcher/palette portion of Roadmap Item 1.
- **Files to Add / Modify:**
  - `crates/versyxdesk-core/src/i18n/keys.rs` *(new)* — move `define_msg_keys!` here and add `common.*`, `core.*`, `chrome.*`, `launcher.*`, and `palette.*` keys; re-export `MsgKey` from [i18n/mod.rs](../../../crates/versyxdesk-core/src/i18n/mod.rs).
  - [en.json](../../../crates/versyxdesk-core/locales/en.json) — add matching canonical English strings & CLDR plural forms.
  - [playbooks.rs](../../../crates/versyxdesk-core/src/playbooks.rs) — add `localize_builtin_playbook_display(&Playbook, ResolvedLanguage)` without mutating persisted IDs or execution prompts.
  - [updater.rs](../../../crates/versyxdesk-core/src/updater.rs) — add `DownloadStage::localized_label(ResolvedLanguage)` and localized `InstallEligibility` user-facing summaries.
  - [dvr_export.rs](../../../crates/versyxdesk-core/src/desktop/dvr_export.rs) — add `render_dvr_markdown_audit_localized(..., ResolvedLanguage)` and ensure ASCII-safe HUD labels for non-ASCII locales.
  - `crates/versyxdesk-app/src/topbar/{mod,commands,layout,titlebar,session_row,popovers}.rs` — externalize Title Bar, Session Row, Popovers, `commands.rs` labels/disabled reasons, and pass localized labels into `topbar/layout.rs` measurement.
  - [launcher.rs](../../../crates/versyxdesk-app/src/launcher.rs) — externalize Mission Control Hero, search/tag filters, host cards, reachability labels, Sandbox card, Wake-on-LAN actions, and empty states.
  - [command_palette.rs](../../../crates/versyxdesk-app/src/command_palette.rs) — externalize all Command Palette titles, subtitles, category badges, and footer hints while preserving canonical English keywords alongside localized titles.
- **Per-Phase Verification:** `cargo check --locked --workspace`, `cargo clippy --locked --workspace --all-targets -- -D warnings`, `cargo test --locked -p versyxdesk-core -p versyxdesk-app`, `pwsh -File scripts/audit-licenses.ps1 -Check`, plus read-only `research` subagent review/fix/re-review until `APPROVE`.

### Phase 2 — Client Modals, Help Drawer & Rich Control Chrome (`host_modal.rs`, `vault_modal.rs`, `update_modal.rs`, `help_drawer.rs`, `color_picker.rs`, `markdown.rs`, `mermaid.rs`)

- **Goal & Roadmap Coverage:** Complete the remainder of Roadmap Item 1 and the modal/utility control portion of Roadmap Item 2.
- **Files to Modify:**
  - `crates/versyxdesk-core/src/i18n/keys.rs` & [en.json](../../../crates/versyxdesk-core/locales/en.json) — add `modal.host.*`, `modal.vault.*`, `modal.update.*`, `help.*`, `color.*`, `md.*` keys.
  - [host_modal.rs](../../../crates/versyxdesk-app/src/host_modal.rs) — externalize Add/Edit Host modal, Quick Pair, LAN/Tailscale discovery, Native Transport / Direct RDP Multi-Monitor & Shared Drive fields, SSH Jump Host / Bastion probe & key picker.
  - [vault_modal.rs](../../../crates/versyxdesk-app/src/vault_modal.rs) — externalize Vault Lock screen, Windows Hello / Master Passphrase settings, auto-lock presets, and `.vxdbackup` Export / Preview / Import wizard.
  - [update_modal.rs](../../../crates/versyxdesk-app/src/update_modal.rs) — externalize release notes viewer, progress stages, SHA-256 verification labels, and action buttons.
  - [help_drawer.rs](../../../crates/versyxdesk-app/src/help_drawer.rs) — externalize `About`, `Shortcuts`, `MCP Setup`, `Diagnostics` UI chrome, and `Licenses` tabs (keeping generated Diagnostics technical keys and MCP client snippets canonical English).
  - [color_picker.rs](../../../crates/versyxdesk-app/src/color_picker.rs), [markdown.rs](../../../crates/versyxdesk-app/src/markdown.rs), [mermaid.rs](../../../crates/versyxdesk-app/src/mermaid.rs) — externalize Grid color popover chrome and `Copy`/`Copied`/`Diagram`/`Source` controls.
- **Per-Phase Verification:** Full workspace check/clippy + `cargo test --locked -p versyxdesk-core -p versyxdesk-app` + read-only `research` subagent review/fix/re-review until `APPROVE`.

### Phase 3 — Client Viewport, Pop-Out Windows, Drawers & Action Center Notifications (`viewport.rs`, `monitor_window.rs`, `file_browser.rs`, `shell_drawer.rs`, `notifications.rs`)

- **Goal & Roadmap Coverage:** Complete the viewport, pop-out window, drawer, and Win32 notification portion of Roadmap Item 2.
- **Files to Modify:**
  - `crates/versyxdesk-core/src/i18n/keys.rs` & [en.json](../../../crates/versyxdesk-core/locales/en.json) — add `viewport.*`, `monitor.*`, `files.*`, `shell.*`, `notify.*` keys.
  - [viewport.rs](../../../crates/versyxdesk-app/src/viewport.rs) — externalize connection/reconnecting HUDs, Knock-to-Connect overlay, 15s Display Keep/Revert banner, Ghost Action Previews & Approve/Deny strip, Privacy Curtain pill, Annotations toolbar, Support Chat drawer chrome, Fullscreen floating pill, and Active Lease HUD.
  - [monitor_window.rs](../../../crates/versyxdesk-app/src/monitor_window.rs) — externalize pop-out titlebar labels, Fullscreen pill, Scale/Grab/Relative Mouse tooltips, and disconnected/unplugged overlays.
  - [file_browser.rs](../../../crates/versyxdesk-app/src/file_browser.rs) — externalize Quick Places/Drives chrome, filter placeholders, Upload/Pull/New Folder/Rename/Delete confirmation dialogs, and status labels.
  - [shell_drawer.rs](../../../crates/versyxdesk-app/src/shell_drawer.rs) — externalize ConPTY drawer header, PowerShell/CMD tab chrome, opt-in guidance, and status/error prompts (preserving live PTY output verbatim).
  - [notifications.rs](../../../crates/versyxdesk-app/src/notifications.rs) — verify localized UTF-16 Action Center notification helpers preserve surrogate-pair-safe truncation.
- **Per-Phase Verification:** Full workspace check/clippy + `cargo test --locked -p versyxdesk-core -p versyxdesk-app` + read-only `research` subagent review/fix/re-review until `APPROVE`.

### Phase 4 — Client Sidebars & Workbench Toasts (`sidebar/*`, `state.rs`)

- **Goal & Roadmap Coverage:** Complete the remaining Client UI portion of Roadmap Item 2.
- **Files to Modify:**
  - `crates/versyxdesk-core/src/i18n/keys.rs` & [en.json](../../../crates/versyxdesk-core/locales/en.json) — add `sidebar.agent.*`, `sidebar.controls.*`, `sidebar.dvr.*`, `sidebar.providers.*`, `toast.*` keys.
  - [sidebar/mod.rs](../../../crates/versyxdesk-app/src/sidebar/mod.rs) — externalize primary sidebar tab labels (`Agent`, `DVR`, `Controls`, `Providers`).
  - `crates/versyxdesk-app/src/sidebar/agent/{mod,chat_view,activity_view,board_view,playbooks_view}.rs` — externalize context header, MCP gate selector, Emergency Stop & Approvals strip, secondary nav, Thread controls/composer/reply/branch chrome, Activity filters & trace labels, Team Board & Co-Agent spawner, Playbooks library/editor/recorder/Fleet Dispatch.
  - [controls_tab.rs](../../../crates/versyxdesk-app/src/sidebar/controls_tab.rs) — externalize Display & Resolution, Privacy Curtain, Video Codec, RDP Shared Drive, Key Deck, File Transfers, two-step Remote Power confirmation, Region Watchers, and Remote Host Self-Update cards.
  - [dvr_tab.rs](../../../crates/versyxdesk-app/src/sidebar/dvr_tab.rs) — externalize DVR timeline, `+ Snap`, zoom modal, export options/status, and pass `wb.resolved_language` to `render_dvr_markdown_audit_localized`.
  - [providers_tab.rs](../../../crates/versyxdesk-app/src/sidebar/providers_tab.rs) — externalize all 6 provider subtabs, OAuth/model controls, Max Concurrent Agents selector, and MCP quick-setup card.
  - [state.rs](../../../crates/versyxdesk-app/src/state.rs) — externalize user-facing HUD toasts, validation/error banners, Region Watcher desktop notifications, dynamic input placeholders (refreshed on language switch), and window title formatting.
- **Per-Phase Verification:** Full workspace check/clippy + `cargo test --locked -p versyxdesk-core -p versyxdesk-app` + read-only `research` subagent review/fix/re-review until `APPROVE`.

### Phase 5 — Host Agent Card, Update Dialogs, Win32 Tray & Privacy Curtain GDI Overlay (`versyxdesk-host`)

- **Goal & Roadmap Coverage:** Complete the Host Agent portion of Roadmap Item 3.
- **Files to Modify:**
  - `crates/versyxdesk-core/src/i18n/keys.rs` & [en.json](../../../crates/versyxdesk-core/locales/en.json) — add `host.card.*`, `host.update.*`, `host.tray.*`, `host.curtain.*` keys.
  - [versyxdesk-host/src/ui.rs](../../../crates/versyxdesk-host/src/ui.rs) — externalize the fixed `408 × 712` Host Card (`Overview | Access | Chat | Activity`, permission toggles, Knock-to-Connect approval cards, Privacy Curtain & Annotations banners, VDD guide, Scoped Token creator, Chat chrome, Activity audit chrome, `⚙` Settings & `?` Help popovers, toasts) and harden row wrapping/truncation against `+35%` expansion.
  - [versyxdesk-host/src/update_ui.rs](../../../crates/versyxdesk-host/src/update_ui.rs) — externalize inline update banner, update modal, progress stages, and service version mismatch notices.
  - [versyxdesk-host/src/tray.rs](../../../crates/versyxdesk-host/src/tray.rs) — externalize every Win32 right-click popup menu item and dynamic tooltip formatter (UTF-16 refreshed live via `WM_TRAY_UPDATE`, `0.0%` idle CPU).
  - [versyxdesk-host/src/curtain.rs](../../../crates/versyxdesk-host/src/curtain.rs) & [versyxdesk-host/src/main.rs](../../../crates/versyxdesk-host/src/main.rs) — externalize Privacy Curtain GDI title & unlock escape subtitle, switch to `DEFAULT_CHARSET` + locale-aware GDI font face + `DT_CENTER | DT_WORDBREAK`, and wire `CurtainCmd::SetLanguage(ResolvedLanguage)` live repainting.
  - [versyxdesk-host/src/audit.rs](../../../crates/versyxdesk-host/src/audit.rs) — add localized plain-text audit summary helper for clipboard copy while keeping persisted `audit-history.json` strictly canonical English.
- **Per-Phase Verification:** Full workspace check/clippy + `cargo test --locked -p versyxdesk-host` + `scripts/audit-licenses.ps1 -Check` + read-only `research` subagent review (including `.agents/skills/security-audit-versyxdesk/SKILL.md` §§1–3) until `APPROVE`.

### Phase 6 — Full `+35%` Pseudo-Locale Verification, Catalog Completeness Tests, Isolated Smoke QA & Docs/Roadmap Sync

- **Goal & Roadmap Coverage:** Verify zero layout regressions across all externalized surfaces under `+35%` pseudo-locale, enforce automated catalog parity/quality gates, and update docs & roadmap status.
- **Files to Modify:**
  - `crates/versyxdesk-core/src/i18n/mod.rs` & `catalog.rs` — expand automated tests verifying 100% `MsgKey::ALL` ↔ `en.json` bijection, valid placeholder syntax, zero empty entries, and plural form coverage across the complete Milestone 22 catalog.
  - `crates/versyxdesk-app/src/topbar/layout.rs`, `command_palette.rs`, `crates/versyxdesk-host/src/{tray,curtain,ui}.rs` — add unit tests for localized chrome measurement under `+35%` pseudo-locale, bilingual Command Palette search, localized tray menu/tooltip builders, and `curtain.rs` GDI font/charset selection.
  - [docs/ARCHITECTURE.md](../../ARCHITECTURE.md), [docs/UI-GUIDE.md](../../UI-GUIDE.md), [AGENTS.md](../../../AGENTS.md), [docs/ROADMAP.md](../../ROADMAP.md) — document Milestone 22 externalization conventions and mark Milestone 22 `[~]` *(In Progress on `develop`, targeting `v0.2.0`)*.

---

## Milestone-End Verification, Isolated QA & Disk Hygiene

1. Final holistic read-only review via fresh `research` subagent scoped to the entire Milestone 22 diff.
2. Full workspace CI suite (`cargo check`, `cargo clippy -D warnings`, `cargo test --locked --workspace`, `scripts/audit-licenses.ps1 -Check`).
3. Security hygiene scan (`.agents/skills/security-audit-versyxdesk/SKILL.md` §4).
4. Full `+35%` pseudo-locale isolated live smoke QA across headless server, GPUI Client, and loopback Host Card.
5. Clean up temp QA directories and reclaim debug build artifacts (`cargo clean --profile dev`).
6. Commit & push to `origin/develop` (updating PR #41) and watch GitHub Actions CI until green.
