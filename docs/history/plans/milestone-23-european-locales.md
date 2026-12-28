# Milestone 23 Implementation Plan — European Locales: Western, Central & Slavic (`fr`, `it`, `de`, `pl`, `es`, `pt-BR`, `ru`, `uk`)

**Roadmap Reference:** [docs/ROADMAP.md](../../ROADMAP.md) — **Section 23: European Locales — Western, Central & Slavic (`fr`, `it`, `de`, `pl`, `es`, `pt-BR`, `ru`, `uk`)**  
**Target Branch:** `develop` (targeting combined `v0.2.0` release after Milestones 21–24; `[workspace.package].version` stays `0.1.37` and `Cargo.lock` stays untouched)  
**Target Crates:** `versyxdesk-core`, `versyxdesk-app`, `versyxdesk-host`  
**Catalog Scope:** **2,690 compile-time `MsgKey` entries** (`2,594` `Text` + `96` CLDR `Plural`) × **8 European locales** = **21,520 translated message entries** embedded via lazy `LazyLock<IndexedCatalog>` loaders (zero startup/RAM overhead for inactive locales, zero new third-party crates).

---

## 1. Goals & Scope Boundaries

### In Scope
1. **Shared European Terminology Glossary & Catalog Quality Gates:**
   - Establish an authoritative remote-desktop & AI-workbench glossary in [docs/LOCALIZATION-GLOSSARY.md](../../LOCALIZATION-GLOSSARY.md) covering all 8 European locales (and ready to extend for Milestone 24 CJK).
   - Add automated quality, script-hygiene, placeholder-safety, and untranslated-leak validators in [crates/versyxdesk-core/src/i18n/catalog.rs](../../../crates/versyxdesk-core/src/i18n/catalog.rs).
2. **Western European & Brazilian Portuguese Catalogs (`fr`, `it`, `de`, `es`, `pt-BR`):**
   - Author complete, native-quality 2,690-key JSON catalogs (`fr.json`, `de.json`, `es.json`, `it.json`, `pt-BR.json`) following locale-authentic punctuation, register, and CLDR plural rules (`0`/`1` → `one` for `fr` & `pt-BR`; `1` → `one` for `de`, `it`, `es`).
3. **Central & Eastern European / Slavic Catalogs (`pl`, `ru`, `uk`):**
   - Author complete, native-quality 2,690-key JSON catalogs (`pl.json`, `ru.json`, `uk.json`) with full **4-form Slavic CLDR pluralization (`one` / `few` / `many` / `other`)**, natural grammatical case agreement, crisp Polish diacritics (`ą ć ę ł ń ó ś ź ż`), and strict Russian vs. Ukrainian Cyrillic separation.
4. **Production Language Picker Activation & Multi-Surface Verification:**
   - Enable all 8 European locales in `Locale::is_production_ready()` (bringing production pickers from `1` locale to `9`: `en`, `de`, `es`, `fr`, `it`, `pl`, `pt-BR`, `ru`, `uk`), while keeping East Asian CJK (`ja`, `zh-CN`, `ko`) and `qps-ploc` gated until Milestone 24.
   - Verify verbose-locale layout resilience across `480 px`–`4K` Client windows (`topbar/layout.rs`, pop-out windows) and the fixed `408 × 712` Host Card, bilingual `Ctrl+K` Command Palette search, Win32 tray UTF-16 menus/tooltips, Action Center toasts, and Privacy Curtain GDI overlays (`Ctrl+Alt+Del` & `Ctrl+Alt+Esc` preserved verbatim).

### Strictly Preserved Boundaries (Unchanged)
- **Zero new third-party crates** and **zero `Cargo.lock` churn** (`pwsh -File scripts/audit-licenses.ps1 -Check` remains green).
- **Zero changes to machine-facing contracts:** all **25 MCP tools** (names, schemas, responses), Native v2 wire enums/notices, REST/WS/config JSON keys, persisted `audit-history.json`, `builtin-*` Playbook IDs & execution prompts, Diagnostics technical bundle keys, MCP setup snippets, legal license notice bodies, and internal `tracing` logs remain strictly canonical English.
- **User-authored content** (host names, threads, LLM responses, ConPTY output, remote file paths, clipboard content) remains verbatim.
- **5×7 bitmap DVR HUD** remains ASCII-safe while Markdown DVR audit exports localize in full UTF-8.
- **`gpui-component 1.1.0` widget chrome:** `fr`, `es`, `pt-BR`, `ru`, and `uk` pass through natively to `gpui_component::set_locale(...)`, while `de`, `it`, and `pl` continue mapping safely to `en` for upstream widget internals.
- **No version bump or PR merge** in this milestone (`Cargo.toml` stays `0.1.37`; [docs/ROADMAP.md](../../ROADMAP.md) marks Milestone 23 `[~]` *(In Progress on `develop`, targeting `v0.2.0`)*).

---

## 2. Shared European Terminology Glossary (Accepted Baseline)

| English | `fr` (French) | `it` (Italian) | `de` (German) | `es` (Spanish) | `pt-BR` (Portuguese BR) | `pl` (Polish) | `ru` (Russian) | `uk` (Ukrainian) |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **Host** | Hôte | Host | Host | Host | Host | Host | Хост | Хост |
| **Session** | Session | Sessione | Sitzung | Sesión | Sessão | Sesja | Сессия | Сесія |
| **Playbook** | Playbook | Playbook | Playbook | Playbook | Playbook | Playbook | Плейбук | Плейбук |
| **Privacy Curtain** | Rideau de confidentialité | Schermo privacy | Sichtschutz | Cortina de privacidad | Cortina de privacidade | Kurtyna prywatności | Шторка приватности | Шторка приватності |
| **Knock to Connect** | Demande d’accès | Bussa per connetterti | Anklopfen zum Verbinden | Llamar para conectar | Solicitar para conectar | Prośba o połączenie | Запрос на подключение | Запит на підключення |
| **Security Vault** | Coffre-fort de sécurité | Cassaforte di sicurezza | Sicherheitstresor | Bóveda de seguridad | Cofre de segurança | Sejf bezpieczeństwa | Хранилище безопасности | Сховище безпеки |
| **Scoped Token** | Jeton restreint | Token con ambito | Eingeschränktes Token | Token con alcance | Token com escopo | Token z zakresem | Ограниченный токен | Обмежений токен |
| **Take over** | Prendre la main | Prendi il controllo | Übernehmen | Tomar el control | Assumir o controle | Przejmij kontrolę | Перехватить | Перехопити |
| **Protected Zone** | Zone protégée | Zona protetta | Geschützte Zone | Zona protegida | Zona protegida | Strefa chroniona | Защищённая зона | Захищена зона |
| **Saved Region** | Région enregistrée | Regione salvata | Gespeicherter Bereich | Región guardada | Região salva | Zapisany obszar | Сохранённая область | Збережена область |
| **Co-Pilot** | Copilote | Co-Pilot | Co-Pilot | Copiloto | Copiloto | Co-Pilot | Копилот | Копілот |
| **Watch** (mode) | Observer | Osserva | Beobachten | Observar | Observar | Podgląd | Наблюдение | Спостереження |
| **Control** (mode) | Contrôler | Controllo | Steuern | Control | Controle | Sterowanie | Управление | Керування |
| **Remote Shell** | Terminal distant | Shell remota | Remote-Shell | Shell remota | Shell remoto | Zdalna powłoka | Удалённый терминал | Віддалений термінал |
| **File Browser** | Explorateur de fichiers | Gestore file | Dateibrowser | Explorador de archivos | Explorador de arquivos | Przeglądarka plików | Файловый менеджер | Файловий менеджер |
| **Virtual Display** | Écran virtuel | Schermo virtuale | Virtuelles Display | Pantalla virtual | Tela virtual | Wirtualny ekran | Виртуальный дисплей | Віртуальний дисплей |
| **Region Watcher** | Moniteur de région | Monitor di regione | Bereichswächter | Monitor de región | Monitor de região | Monitor obszaru | Наблюдатель области | Спостерігач області |
| **Sandbox** | Bac à sable | Sandbox | Sandbox | Sandbox | Sandbox | Piaskownica | Песочница | Пісочниця |

### Locale Style & Typography Conventions
- **French (`fr`):** Narrow/non-breaking space (`\u{00A0}` / `\u{202F}`) before `:`, `?`, `!`, `;`; guillemets `«\u{00A0}…\u{00A0}»`; CLDR `one` applies to both `0` and `1`.
- **German (`de`):** Formal *Sie* in prose/explanations, concise infinitive/noun action labels on buttons, standard `ß` orthography, compact compounds to preserve `480 px` / `408 px` layout margins.
- **Spanish (`es`):** Neutral international Spanish (`usted` or direct imperative/infinitive UI verbs), proper opening `¿` and `¡`.
- **Italian (`it`):** Crisp modern software Italian, consistent technical nouns (`Host`, `Playbook`, `Token`, `Sandbox`).
- **Portuguese (Brazil) (`pt-BR`):** Idiomatic Brazilian Portuguese (never European Portuguese variants such as *ecrã*, *ficheiro*, or *rato*); CLDR `one` applies to both `0` and `1`.
- **Polish (`pl`):** Natural Polish diacritics (`ą ć ę ł ń ó ś ź ż`), accurate 4-form CLDR declension (`1` → `one`; `2–4, 22–24` → `few`; `0, 5–21, 25–31, 112` → `many`; `other` fallback).
- **Russian (`ru`):** Modern Russian software terminology, accurate 4-form CLDR declension (`1, 21, 101` → `one`; `2–4, 22–24` → `few`; `0, 5–20, 11, 111` → `many`; `other` fallback), zero Ukrainian-only letters (`і`, `ї`, `є`, `ґ`).
- **Ukrainian (`uk`):** Authentic idiomatic Ukrainian (`і`, `ї`, `є`, `ґ`), accurate 4-form CLDR declension (`1, 21, 101` → `one`; `2–4, 22–24` → `few`; `0, 5–20, 11, 111` → `many`; `other` fallback), zero Russian-only letters (`ы`, `э`, `ъ`, `ё`).
- **Brand, protocol & shortcut tokens kept verbatim across all locales:** `VersyxDesk`, `VersyxDesk-Host`, `Versyx Digital`, `Mission Control`, `DVR`, `QUIC`, `TCP`, `TLS 1.3`, `RDP`, `VNC`, `SSH`, `MCP`, `REST`, `WebSocket`, `HTTP`, `HTTPS`, `OCR`, `UIA`, `H.264`, `HEVC`, `Opus`, `DXGI`, `WASAPI`, `DPAPI`, `Windows Hello`, `Tailscale`, `mDNS`, `Wake-on-LAN`, `ConPTY`, `Anthropic`, `OpenAI`, `Gemini`, `Ollama`, `Claude`, `Codex`, `GitHub`, `UTF-8`, `SHA-256`, `Ctrl+Alt+Del`, `Ctrl+Alt+Esc`, `Ctrl+K`, `Esc`.

---

## 3. Phased Execution Plan

### Phase 1 — Terminology Glossary & Core Catalog Quality Validation Harness
- **Goal:** Document the shared European localization glossary and build reusable catalog quality/parity validators in `versyxdesk-core` so every locale catalog authored in Phases 2–4 is automatically audited for completeness, placeholder parity, CLDR plural grammar, script integrity, and untranslated prose leaks.
- **Files:**
  - `docs/history/plans/milestone-23-european-locales.md` & `docs/history/plans/README.md`
  - `docs/LOCALIZATION-GLOSSARY.md`
  - `crates/versyxdesk-core/src/i18n/catalog.rs` (`validate_locale_quality`)
  - `crates/versyxdesk-core/src/i18n/mod.rs` (`assert_translated_locale_complete` test helper + unit tests + `IndexedCatalog::empty()` fallback test)
- **Verification & Review:** `cargo check --locked --workspace`, `cargo clippy --locked --workspace --all-targets -- -D warnings`, `cargo test --locked -p versyxdesk-core i18n`, read-only review loop.

### Phase 2 — Western European Translations (`fr`, `de`, `es`)
- **Goal:** Author complete, native-quality 2,690-key catalogs for French (`fr.json`), German (`de.json`), and Spanish (`es.json`), wire lazy embedded loaders in `versyxdesk-core`, and verify 100% parity, interpolation, and linguistic quality.
- **Files:**
  - `crates/versyxdesk-core/locales/fr.json`
  - `crates/versyxdesk-core/locales/de.json`
  - `crates/versyxdesk-core/locales/es.json`
  - `crates/versyxdesk-core/src/i18n/mod.rs`
- **Verification & Review:** `cargo check`, `cargo clippy --all-targets -- -D warnings`, `cargo test -p versyxdesk-core i18n`, read-only linguistic & contract review loop.

### Phase 3 — Italian & Brazilian Portuguese Translations (`it`, `pt-BR`)
- **Goal:** Author complete, native-quality 2,690-key catalogs for Italian (`it.json`) and Brazilian Portuguese (`pt-BR.json`), wire lazy embedded loaders in `versyxdesk-core`, and verify 100% parity, interpolation, and `pt-BR` fidelity.
- **Files:**
  - `crates/versyxdesk-core/locales/it.json`
  - `crates/versyxdesk-core/locales/pt-BR.json`
  - `crates/versyxdesk-core/src/i18n/mod.rs`
- **Verification & Review:** `cargo check`, `cargo clippy --all-targets -- -D warnings`, `cargo test -p versyxdesk-core i18n`, read-only linguistic & contract review loop.

### Phase 4 — Central & Eastern European / Slavic Translations (`pl`, `ru`, `uk`)
- **Goal:** Author complete, native-quality 2,690-key catalogs with full 4-form Slavic CLDR pluralization (`one`/`few`/`many`/`other`) for Polish (`pl.json`), Russian (`ru.json`), and Ukrainian (`uk.json`), wire lazy embedded loaders in `versyxdesk-core`, and verify grammatical declensions, diacritics, and Cyrillic separation.
- **Files:**
  - `crates/versyxdesk-core/locales/pl.json`
  - `crates/versyxdesk-core/locales/ru.json`
  - `crates/versyxdesk-core/locales/uk.json`
  - `crates/versyxdesk-core/src/i18n/mod.rs`
- **Verification & Review:** `cargo check`, `cargo clippy --all-targets -- -D warnings`, `cargo test -p versyxdesk-core i18n`, read-only Slavic linguistic & contract review loop.

### Phase 5 — Production Picker Activation, Verbose-Locale Layout QA, Bilingual Search, Docs & Roadmap Sync
- **Goal:** Activate all 8 European locales in Client and Host production Language Pickers, verify verbose-locale layout resilience and bilingual search across automated tests and isolated live Windows QA, fix any UI clipping/overflow discovered, and synchronize docs and roadmap.
- **Files:**
  - `crates/versyxdesk-core/src/i18n/mod.rs` (`Locale::is_production_ready()`, gate & fallback tests)
  - `crates/versyxdesk-app/src/language_picker.rs`, `crates/versyxdesk-app/src/topbar/layout.rs`, `crates/versyxdesk-app/src/command_palette.rs`, `crates/versyxdesk-app/src/notifications.rs`
  - `crates/versyxdesk-host/src/ui.rs`, `crates/versyxdesk-host/src/tray.rs`, `crates/versyxdesk-host/src/curtain.rs`
  - `docs/ARCHITECTURE.md`, `docs/UI-GUIDE.md`, `AGENTS.md`, `docs/ROADMAP.md`
- **Verification & Review:** Full workspace `cargo check` / `cargo clippy --all-targets -- -D warnings` / `cargo test --locked --workspace` / `pwsh -File scripts/audit-licenses.ps1 -Check`, isolated smoke QA (`smoke-test-versyxdesk`) across verbose European locales, security hygiene scan, final holistic read-only review (`APPROVE`), and disk cleanup (`cargo clean --profile dev`).
