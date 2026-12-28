# Milestone 21 Implementation Plan — Localization Foundation, Language Picker & Multi-Script Typography

- **Roadmap source:** [docs/ROADMAP.md](../../ROADMAP.md) — Section `## 21. Localization Foundation, Language Picker & Multi-Script Typography *(Next Up)*`
- **Target branch:** `develop` (built on top of `v0.1.37`; no commits or pushes until explicitly requested)
- **Target crates:** `versyxdesk-core`, `versyxdesk-app`, `versyxdesk-host`
- **Dependency impact:** **Zero new third-party crates** and **zero `Cargo.lock` churn** — adds only the `"Win32_Globalization"` feature to the already-locked `windows = "0.61"` dependency in `versyxdesk-core`, reuses `serde_json` + `gpui_kit_assets::IconName::Globe` + `gpui_component::set_locale(...)`, and keeps `scripts/audit-licenses.ps1 -Check` green.

---

## Goal Description

Build VersyxDesk's complete end-to-end **localization foundation** across all three workspace crates so that Milestones 22–24 can extract UI copy and ship all 12 languages cleanly without touching core architecture or breaking GPUI, DirectWrite, IPC, security, or disk-hygiene invariants:

1. **Pure-Rust `versyxdesk_core::i18n` engine** covering **English (`en`)** + all 11 target languages (**`fr`**, **`it`**, **`de`**, **`pl`**, **`es`**, **`pt-BR`**, **`ru`**, **`uk`**, **`ja`**, **`zh-CN`**, **`ko`**) plus `System Default` OS-locale detection, CLDR-compliant pluralization (including 4-form Slavic rules), SOV-safe single-pass `{placeholder}` interpolation, locale-aware date/time/number/duration formatting, the full `12 × 12` `<Native Name> (<Name in Enabled Language>)` formatter, and a dev/QA `+35%` pseudo-locale (`qps-ploc`) transformer.
2. **Persistence, Backup, REST, Host IPC & `gpui-component` synchronization** across `config.json` (`UiPreferences.language`), `.vxdbackup`, human-only `GET /api/config` + `PUT /api/config/ui`, `host.json` (`language`), Named Pipe IPC (`IpcRequest::SetLanguage` + `HostSnapshot.language`), and live `gpui_component::set_locale(...)` updates — while keeping MCP tools (`25` canonical English tools), Native v2 wire enums, REST/config JSON keys, Diagnostics technical keys, and `tracing` logs strictly canonical English.
3. **Monochrome Language Picker Dropdown UI, Locale-Ordered DirectWrite Font Fallbacks & Pseudo-Locale Stress Harness** in both **Client** (Title Bar `?` Help menu + `< 900 px` `More` overflow, Mission Control Home header, `Ctrl+K` Command Palette) and **Host Card** (`⚙` Settings popover + Win32 tray hot-refresh), with locale-ordered DirectWrite CJK fallbacks over bundled `Geist` / `Geist Mono`, `topbar/layout.rs` DirectWrite cache invalidation, and production visibility gating so no release exposes half-translated screens.

---

## Architectural Decisions & Invariants

1. **Compile-Time Safe `MsgKey` + Embedded JSON Catalogs (`O(1)` Lookup):**
   - Catalog source files live in `crates/versyxdesk-core/locales/*.json` (starting with `en.json`), embedded at compile time via `include_str!` so `VersyxDesk.exe` and `VersyxDesk-Host.exe` remain single self-contained portable EXEs.
   - A macro-defined `MsgKey` enum maps 1:1 to flat dot-namespaced JSON keys. On first access, `LazyLock` parses `en.json` once into a contiguous `Vec<CatalogEntry>` indexed by `key as usize` (`O(1)` slice indexing, zero hashing and zero heap allocation on static lookups during 60 FPS GPUI renders, and graceful fallback so runtime panics are impossible).
   - Custom serde `MapAccess` visitor rejects duplicate JSON keys loudly in tests, and reusable catalog-validation helpers enforce 100% key parity, placeholder parity, and required CLDR plural-form coverage across Milestones 21–24.
2. **Locale-Ordered DirectWrite `FontFallbacks` Over Bundled `Geist` / `Geist Mono`:**
   - Bundled `Geist` and `Geist Mono` natively include 100% of Western Latin diacritics (`fr`, `it`, `de`, `es`, `pt-BR`), Polish (`ąćęłńóśźż`), Russian Cyrillic (`ёЁ`), and Ukrainian Cyrillic (`іїєґІЇЄҐ`), while omitting CJK glyphs.
   - Setting `.font(ui_font_for_locale(locale))` with `FontFallbacks::from_fonts(...)` on root views (`main.rs`, `vault_modal.rs`, `monitor_window.rs`, `versyxdesk-host/src/ui.rs`) inherits `font_fallbacks` across child `.font_family(MONO_FONT)` spans and maps cleanly to Windows `IDWriteFontFallbackBuilder`:
     - `Ja` → `["Yu Gothic UI", "Meiryo UI", "Meiryo", "Segoe UI"]` (prevents Han-unification drift to Simplified Chinese glyph shapes)
     - `ZhCn` → `["Microsoft YaHei UI", "Microsoft YaHei", "SimSun", "Segoe UI"]`
     - `Ko` → `["Malgun Gothic", "Segoe UI"]`
     - Latin/Polish/Cyrillic → `["Segoe UI", "Yu Gothic UI", "Microsoft YaHei UI", "Malgun Gothic"]`
3. **`gpui-component 1.1.0` Built-In Locale Sync:**
   - Calls `gpui_component::set_locale(locale.gpui_component_tag())` on startup and every live switch (`en`, `es`, `fr`, `ja`, `ko`, `pt-BR`, `ru`, `uk`, `zh-CN` match `gpui-component`'s bundled `locales/ui.yml` directly; `de`, `it`, `pl` fall back cleanly to `en`).
4. **Production Visibility Gate vs Dev QA Preview:**
   - `Locale::is_production_ready(self)` returns `true` only for locales with 100% verified catalog coverage (`En` in Milestone 21; expanded in Milestones 23 and 24).
   - `LanguagePreference::Pseudo` (`"qps-ploc"`) is accepted only when `cfg!(debug_assertions)` or `VERSYXDESK_ENABLE_PSEUDO_LOCALE=1` is set (and stripped to `System` on `.vxdbackup` export/import).
   - `VERSYXDESK_PREVIEW_ALL_LOCALES=1` (dev/QA only) optionally exposes all 12 `<Native Name> (<Localized Name>)` picker rows in Milestone 21 so every script (Latin, Polish, Cyrillic, Japanese, Simplified Chinese, Korean) can be visually QA'd live in DirectWrite before Milestones 23–24 populate the full translations.
5. **Security & Trust-Boundary Preservation (`AGENTS.md` §4.9, §4.11, §4.12):**
   - `GET /api/config` and `PUT /api/config/ui` sit behind `security_guard_middleware` (loopback `Host`, non-loopback `Origin` rejection on `PUT`, optional constant-time Bearer token, fail-closed `423 Locked` Vault gate) with `DefaultBodyLimit::max(16 * 1024)`.
   - `/mcp` remains unchanged at **25 canonical English tools** — no language or UI preference mutation via MCP.
   - `host.json` writes remain atomic + DPAPI-sealed with Protected DACLs (`SYSTEM`+`Admins` in service mode, owner-only in standalone mode). Named Pipe IPC remains local-only (`PIPE_REJECT_REMOTE_CLIENTS`) and bounded (`16 KiB` request cap).
   - Zero synchronous Win32 or IPC blocking calls inside GPUI `cx.update(...)` / `render()` (`AGENTS.md` §4.6) and zero circular entity borrows across `VersyxDeskWorkbench` and `MonitorWindowView` (`docs/UI-GUIDE.md` §2.9).

---

## Phased Breakdown

### Phase 1 — Pure-Rust `versyxdesk-core::i18n` Engine, 12-Locale Registry, CLDR Pluralization, `12 × 12` Name Matrix & Pseudo-Locale Generator

- **Goal & Roadmap Coverage:** Complete Roadmap Item 1 (*Core i18n Engine, 12-Locale Registry, CLDR Pluralization & Endonym/Exonym Formatter*) plus the core `+35%` pseudo-locale transformer required by Item 3.
- **Files to Add / Modify:**
  - [Cargo.toml](../../../crates/versyxdesk-core/Cargo.toml) — add `"Win32_Globalization"` feature to `windows`.
  - [lib.rs](../../../crates/versyxdesk-core/src/lib.rs) — export `pub mod i18n;`.
  - `crates/versyxdesk-core/locales/en.json` *(new)* — canonical English catalog for Milestone 21 UI chrome and foundation plural/interpolated entries.
  - `crates/versyxdesk-core/src/i18n/mod.rs` *(new)* — `Locale`, `LanguagePreference`, `ResolvedLanguage`, OS-locale detection, CLDR pluralization, `MsgKey`, `t`/`t_fmt`/`t_plural`, single-pass interpolation, locale-aware date/time/number/duration formatters, and `+35%` pseudo-locale transformer.
  - `crates/versyxdesk-core/src/i18n/names.rs` *(new)* — full `12 × 12` language-name matrix + `format_language_picker_label` + `format_system_default_label`.
  - `crates/versyxdesk-core/src/i18n/catalog.rs` *(new)* — strict duplicate-key-rejecting JSON loader, placeholder extraction, and parity validators.
- **Per-Phase Verification:** `cargo check --locked --workspace`, `cargo clippy --locked --workspace --all-targets -- -D warnings`, `cargo test --locked -p versyxdesk-core`, `pwsh -File scripts/audit-licenses.ps1 -Check`, plus read-only `research` subagent review/fix/re-review until `APPROVE`.

### Phase 2 — Locale Persistence, `.vxdbackup`, Human-Only `/api/config` & Host `host.json` + Named Pipe IPC

- **Goal & Roadmap Coverage:** Complete the storage, backup, REST API, and Host `SYSTEM`-service IPC portion of Roadmap Item 2.
- **Files to Modify:**
  - [types.rs](../../../crates/versyxdesk-core/src/types.rs) — add `UiPreferences.language`.
  - [config.rs](../../../crates/versyxdesk-core/src/store/config.rs) — add `set_language(...)`.
  - [backup.rs](../../../crates/versyxdesk-core/src/store/backup.rs) — round-trip `ui.language` cleanly and strip dev-only `Pseudo` → `System`.
  - [server/mod.rs](../../../crates/versyxdesk-core/src/server/mod.rs) — add human-only `GET /api/config` and `PUT /api/config/ui` behind `security_guard_middleware` (never exposed on `/mcp`).
  - [versyxdesk-host/src/main.rs](../../../crates/versyxdesk-host/src/main.rs) — persist `language` in `HostAgentConfig` / `host.json` and `SharedHostState`.
  - [versyxdesk-host/src/ipc.rs](../../../crates/versyxdesk-host/src/ipc.rs) — add `HostSnapshot.language` and `IpcRequest::SetLanguage`.
  - [versyxdesk-host/src/update_ui.rs](../../../crates/versyxdesk-host/src/update_ui.rs) — add `service_lacks_m21_ipc(...)`.
- **Per-Phase Verification:** Full workspace check/clippy/test + read-only `research` subagent review including `.agents/skills/security-audit-versyxdesk/SKILL.md`.

### Phase 3 — Client Localization Runtime, DirectWrite Multi-Script Font Fallbacks, `topbar/layout.rs` Cache Invalidation & Language Picker Dropdown UI

- **Goal & Roadmap Coverage:** Complete Client `gpui-component` sync (Item 2) and Client Language Picker Dropdown, DirectWrite font fallbacks, `topbar/layout.rs` cache invalidation, and `+35%` pseudo-locale layout harness (Item 3).
- **Files to Add / Modify:**
  - [theme.rs](../../../crates/versyxdesk-app/src/theme.rs) — `font_fallbacks_for_locale`, `ui_font_for_locale`, `sync_gpui_locale`.
  - [topbar/layout.rs](../../../crates/versyxdesk-app/src/topbar/layout.rs) — key `ChromeMeasureCache` by `(scale_key, locale)`, attach `FontFallbacks` to `TextRun`, update CJK `estimate_text_width`, add pseudo-locale & CJK layout tests.
  - `crates/versyxdesk-app/src/language_picker.rs` *(new)* — monochrome GPUI Language Picker Dropdown component.
  - [main.rs](../../../crates/versyxdesk-app/src/main.rs), [vault_modal.rs](../../../crates/versyxdesk-app/src/vault_modal.rs), [monitor_window.rs](../../../crates/versyxdesk-app/src/monitor_window.rs), [state.rs](../../../crates/versyxdesk-app/src/state.rs) — live locale state, root `.font(...)`, pop-out window lock-free sync, `.vxdbackup` import resync.
  - [topbar/commands.rs](../../../crates/versyxdesk-app/src/topbar/commands.rs), [topbar/popovers.rs](../../../crates/versyxdesk-app/src/topbar/popovers.rs), [launcher.rs](../../../crates/versyxdesk-app/src/launcher.rs), [command_palette.rs](../../../crates/versyxdesk-app/src/command_palette.rs) — Title Bar `?` + `< 900 px` `More` overflow, Mission Control Home header picker, and `Ctrl+K` Command Palette entries.
- **Per-Phase Verification:** Full workspace check/clippy + `cargo test --locked -p versyxdesk-app` + read-only `research` subagent review until `APPROVE`.

### Phase 4 — Host Card Language Picker Dropdown, DirectWrite Fallbacks, `gpui-component` Sync, Tray Hot-Refresh & Docs/Roadmap Sync

- **Goal & Roadmap Coverage:** Complete Host `gpui-component` sync (Item 2), Host Card `⚙` Settings popover Language Picker dropdown, DirectWrite font fallbacks, and Win32 tray hot-refresh (Item 3), plus docs and roadmap status updates.
- **Files to Modify:**
  - [versyxdesk-host/src/tray.rs](../../../crates/versyxdesk-host/src/tray.rs) — `TrayHandle::set_language(...)` + UTF-16 hot-refresh.
  - [versyxdesk-host/src/ui.rs](../../../crates/versyxdesk-host/src/ui.rs) — `ui_font_for_locale`, `gpui_component::set_locale`, `service_lacks_m21_ipc`, inline Language Picker Dropdown in `render_settings_popover`, async IPC / background persistence.
  - [docs/ARCHITECTURE.md](../../ARCHITECTURE.md), [docs/UI-GUIDE.md](../../UI-GUIDE.md), [AGENTS.md](../../../AGENTS.md), [docs/ROADMAP.md](../../ROADMAP.md) — document localization foundation & mark Milestone 21 `[~]` on `develop`.
- **Per-Phase Verification:** Full workspace check/clippy/test + `audit-licenses.ps1 -Check` + read-only `research` subagent review including `security-audit-versyxdesk` and `content-formatting`.

---

## Milestone-End Verification, Isolated QA & Disk Hygiene

1. Final holistic read-only review via fresh `research` subagent scoped to the entire Milestone 21 diff.
2. Full CI verification (`cargo check`, `cargo clippy -D warnings`, `cargo test`, `scripts/audit-licenses.ps1 -Check`).
3. Security hygiene scan (`.agents/skills/security-audit-versyxdesk/SKILL.md` §4).
4. Isolated smoke test (`.agents/skills/smoke-test-versyxdesk/SKILL.md`) across headless server (`/api/config`, `PUT /api/config/ui`, 25 MCP tools), Client (Mission Control, `?` Help, `< 900 px` More, `Ctrl+K`, Pseudo-Locale `+35%`, 12-locale DirectWrite preview), and loopback Host Card (`⚙` Settings picker, `host.json` persistence, tray refresh).
5. Clean up temp QA directories and reclaim debug build artifacts (`cargo clean --profile dev`).
