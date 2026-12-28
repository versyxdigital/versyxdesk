# Milestone 24 Implementation Plan — East Asian (CJK) Locales & Complete 12-Language Polish (`ja`, `zh-CN`, `ko`)

**Roadmap Reference:** [docs/ROADMAP.md](../../ROADMAP.md) — **Section 24: East Asian (CJK) Locales & Complete 12-Language Polish (`ja`, `zh-CN`, `ko`)**  
**Target Branch:** `develop` (targeting combined `v0.2.0` release after Milestones 21–24; `[workspace.package].version` stays `0.1.37` and `Cargo.lock` stays untouched)  
**Target Crates:** `versyxdesk-core`, `versyxdesk-app`, `versyxdesk-host`  
**Catalog Scope:** **2,690 compile-time `MsgKey` entries** (`2,594` `Text` + `96` 1-form CLDR `Plural` `other`) × **3 East Asian locales** = **8,070 translated message entries**, completing all **12 × 2,690 = 32,280 entries** across lazily loaded `LazyLock<IndexedCatalog>` tables with zero new third-party crates.

---

## 1. Goals & Scope Boundaries

### In Scope
1. **East Asian (CJK) Terminology Glossary & Script Validators:**
   - Extend [docs/LOCALIZATION-GLOSSARY.md](../../LOCALIZATION-GLOSSARY.md) with the 3-locale CJK terminology matrix (`ja`, `zh-CN`, `ko`), register/politeness guidance, spacing conventions, and SOV placeholder rules.
   - Strengthen `validate_locale_quality` in [catalog.rs](../../../crates/versyxdesk-core/src/i18n/catalog.rs) with CJK cross-script separation (`ja`: Kana + Kanji, zero Hangul; `zh-CN`: Simplified Han, zero Kana/Hangul; `ko`: Hangul, zero Kana), verbatim critical shortcut enforcement, 1-form CLDR `{"other": "..."}` plural parity, and `>= 92%` multi-word translation coverage.
2. **Japanese (`ja`), Standard Chinese (`zh-CN`), and Korean (`ko`) Catalogs:**
   - Author complete, native-quality 2,690-key JSON catalogs (`ja.json`, `zh-CN.json`, `ko.json`) using idiomatic native computing terminology, consistent register, clean full-width/half-width spacing, and SOV-safe named `{placeholder}` ordering with zero English word-order concatenation.
3. **CJK Typography, Mermaid Widths & Windows IME Composition Hardening:**
   - **Windows IME Composition Safety (`is_composing()`):** Guard `cx.intercept_keystrokes` in [state.rs](../../../crates/versyxdesk-app/src/state.rs) (`escape`, Command Palette `up`/`down`/`enter`, Session/New-Session overflow picker `enter`, and Agent Chat `/` & `@` popover `up`/`down`/`tab`/`enter`) and [ui.rs](../../../crates/versyxdesk-host/src/ui.rs) (`escape` across `token_label_input` & `chat_input`) using `gpui-component`'s public `is_composing()` check so Japanese, Chinese, and Korean Windows IME candidate selection (`Up`/`Down`/`Enter`) and pre-edit cancellation (`Esc`) are never hijacked.
   - **CJK Mermaid Diagram Measurement ([mermaid.rs](../../../crates/versyxdesk-app/src/mermaid.rs)):** Replace raw `.chars().count()` heuristics in `measure_graph_node`, edge label pills, sequence participant boxes, and Source-mode horizontal-scroll threshold with a CJK-aware `display_width_units(s: &str) -> f32` helper (weighting full-width CJK / Kana / Hangul / full-width punctuation at `1.8` Latin units) so CJK Mermaid diagram labels never clip.
   - **DirectWrite Fallbacks & CJK Wrapping:** Verify regional font ordering (`Yu Gothic UI` / `Meiryo` for `ja`, `Microsoft YaHei UI` for `zh-CN`, `Malgun Gothic` for `ko`), `topbar/layout.rs` CJK full-width measurement & character-boundary truncation (`480 px`–`4K`), and Win32 GDI Privacy Curtain / Tray UTF-16 encoding.
4. **Complete `12 × 12` Production Picker Activation, Regression Gates & Docs Sync:**
   - Activate `ja`, `zh-CN`, and `ko` in `Locale::is_production_ready()` (all 12 locales active in production; `qps-ploc` remains dev/QA gated).
   - Add automated multi-surface CJK tests across `versyxdesk-core`, `versyxdesk-app`, and `versyxdesk-host`, run isolated live CJK smoke QA, and synchronize [README.md](../../../README.md), [docs/UI-GUIDE.md](../../UI-GUIDE.md), [docs/ARCHITECTURE.md](../../ARCHITECTURE.md), [AGENTS.md](../../../AGENTS.md), and [docs/ROADMAP.md](../../ROADMAP.md).

### Strictly Preserved Boundaries (Unchanged)
- **Zero new third-party crates** and **zero `Cargo.lock` churn** (`pwsh -File scripts/audit-licenses.ps1 -Check` remains green).
- **Zero changes to machine-facing contracts:** all **25 MCP tools**, Native v2 wire enums/notices, REST/WS/config JSON keys, persisted `audit-history.json`, `builtin-*` Playbook IDs & execution prompts, Diagnostics technical bundle keys, MCP setup snippets, legal license bodies, and `tracing` logs stay strictly canonical English.
- **User-authored content** stays verbatim; **5×7 bitmap DVR HUD** stays ASCII-safe while Markdown DVR audit exports localize in full UTF-8 CJK.
- **`gpui-component 1.1.0`:** `ja`, `zh-CN`, and `ko` all map natively through `gpui_component::set_locale(...)` (`"ja"`, `"zh-CN"`, `"ko"`).
- **No version bump or PR merge** in this milestone (`Cargo.toml` stays `0.1.37`; [docs/ROADMAP.md](../../ROADMAP.md) marks Milestone 24 `[~]` *(In Progress on `develop`, targeting `v0.2.0`)*).

---

## 2. East Asian (CJK) Terminology Glossary (Accepted Baseline)

| English | Japanese (`ja` — 日本語) | Standard Chinese (`zh-CN` — 简体中文) | Korean (`ko` — 한국어) |
| :--- | :--- | :--- | :--- |
| **Host** | ホスト | 主机 | 호스트 |
| **Session** | セッション | 会话 | 세션 |
| **Playbook** | プレイブック | 剧本 | 플레이북 |
| **Privacy Curtain** | プライバシーカーテン | 隐私幕布 | 프라이버시 커튼 |
| **Knock to Connect** | 接続承認リクエスト | 连接请求审批 | 연결 승인 요청 |
| **Security Vault** | セキュリティ保管庫 | 安全保管库 | 보안 금고 |
| **Scoped Token** | スコープ付きトークン | 限定权限令牌 | 범위 제한 토큰 |
| **Take over** (short pill) | 引き継ぐ | 接管控制 | 제어 인수 |
| **Protected Zone** | 保護ゾーン | 受保护区域 | 보호 구역 |
| **Saved Region** | 保存済み領域 | 已保存区域 | 저장된 영역 |
| **Co-Pilot** | Co-Pilot | 副驾驶 | 코파일럿 |
| **Watch** (mode) | 閲覧 | 仅观看 | 보기 |
| **Control** (mode) | 操作 | 控制 | 제어 |
| **Remote Shell** | リモートシェル | 远程终端 | 원격 셸 |
| **File Browser** | ファイルブラウザー | 文件浏览器 | 파일 브라우저 |
| **Virtual Display** | 仮想ディスプレイ | 虚拟显示器 | 가상 디스플레이 |
| **Region Watcher** | 領域ウォッチャー | 区域监视器 | 영역 감시기 |
| **Pop-out** | 別ウィンドウ | 独立窗口 | 팝아웃 |
| **Board** (tab) | ボード | 协作板 | 보드 |
| **Activity** (tab) | アクティビティ | 活动 | 활동 |
| **Controls** (tab) | コントロール | 控制 | 제어 |
| **Providers** (tab) | プロバイダー | 模型提供商 | 공급자 |
| **Sandbox** | サンドボックス | 沙盒 | 샌드박스 |

---

## 3. Phased Execution Plan

### Phase 1 — CJK Terminology Glossary & Script Hygiene Validators
- **Files:** `docs/history/plans/milestone-24-east-asian-cjk-and-12-language-polish.md`, `docs/history/plans/README.md`, `docs/LOCALIZATION-GLOSSARY.md`, `crates/versyxdesk-core/src/i18n/{catalog.rs,mod.rs}`
- **Verification & Review:** `cargo check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --locked -p versyxdesk-core --lib i18n`, read-only review loop.

### Phase 2 — Japanese (`ja`), Standard Chinese (`zh-CN`), and Korean (`ko`) Catalogs
- **Files:** `crates/versyxdesk-core/locales/{ja,zh-CN,ko}.json`, `crates/versyxdesk-core/src/i18n/mod.rs`
- **Verification & Review:** `cargo check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --locked -p versyxdesk-core --lib i18n`, read-only CJK linguistic & contract review loop.

### Phase 3 — CJK Typography, Mermaid Display Widths & Windows IME Composition Hardening
- **Files:** `crates/versyxdesk-app/src/{mermaid.rs,state.rs}`, `crates/versyxdesk-host/src/ui.rs`
- **Verification & Review:** `cargo check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --locked -p versyxdesk-app && cargo test --locked -p versyxdesk-host`, read-only review loop.

### Phase 4 — Complete `12 × 12` Production Picker Activation, Multi-Surface CJK QA, Docs & Roadmap Sync
- **Files:** `crates/versyxdesk-core/src/i18n/mod.rs`, `crates/versyxdesk-app/src/{language_picker.rs,topbar/layout.rs,command_palette.rs,notifications.rs}`, `crates/versyxdesk-host/src/{ui.rs,tray.rs,curtain.rs}`, `README.md`, `docs/ARCHITECTURE.md`, `docs/UI-GUIDE.md`, `AGENTS.md`, `docs/ROADMAP.md`
- **Verification & Review:** Full workspace CI (`cargo check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --locked --workspace`, `pwsh -File scripts/audit-licenses.ps1 -Check`), isolated live CJK smoke QA (`smoke-test-versyxdesk`), security hygiene scan, per-phase & final holistic read-only review (`APPROVE`), and disk cleanup (`cargo clean --profile dev`).
