# VersyxDesk Localization Glossary & Style Guide

Canonical domain terminology and locale formatting conventions for VersyxDesk UI translation catalogs under [`crates/versyxdesk-core/locales/`](../crates/versyxdesk-core/locales/).

Every translator and reviewer must keep these terms consistent across **Client Workbench** (`versyxdesk-app`), **Host Card / Tray / Privacy Curtain** (`versyxdesk-host`), and **Core Copy** (built-in Playbooks, Updater, Markdown DVR exports in `versyxdesk-core`).

---

## 1. Core European Terminology Matrix (`fr`, `it`, `de`, `es`, `pt-BR`, `pl`, `ru`, `uk`)

| English | French (`fr`) | Italian (`it`) | German (`de`) | Spanish (`es`) | Portuguese BR (`pt-BR`) | Polish (`pl`) | Russian (`ru`) | Ukrainian (`uk`) |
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
| **Pop-out** | Détacher | Finestra separata | Ausdocken | Separar ventana | Destacar janela | Odłącz okno | Открепить | Відкріпити |
| **Board** (tab) | Tableau | Bacheca | Board | Tablero | Quadro | Tablica | Доска | Дошка |
| **Activity** (tab) | Activité | Attività | Aktivität | Actividad | Atividade | Aktywność | Активность | Активність |
| **Controls** (tab) | Contrôles | Controlli | Steuerung | Controles | Controles | Sterowanie | Управление | Керування |
| **Providers** (tab) | Fournisseurs | Provider | Anbieter | Proveedores | Provedores | Dostawcy | Провайдеры | Провайдери |
| **Sandbox** | Bac à sable | Sandbox | Sandbox | Sandbox | Sandbox | Piaskownica | Песочница | Пісочниця |

---

## 1b. East Asian (CJK) Terminology Matrix (`ja`, `zh-CN`, `ko`)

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

## 2. Tokens Kept Verbatim Across All Locales

Do **not** translate or alter these brand names, protocol tokens, file extensions, or OS shortcut keys:

- **Product & brand:** `VersyxDesk`, `VersyxDesk-Host`, `Versyx Digital`, `Mission Control`, `DVR`, `Windows Hello`
- **Protocols & standards:** `QUIC`, `TCP`, `UDP`, `TLS 1.3`, `RDP`, `VNC`, `SSH`, `MCP`, `REST`, `WebSocket`, `HTTP`, `HTTPS`, `OCR`, `UIA`, `H.264`, `HEVC`, `Opus`, `PCM`, `DXGI`, `GDI`, `WASAPI`, `DPAPI`, `ConPTY`, `Tailscale`, `mDNS`, `Wake-on-LAN`, `UTF-8`, `SHA-256`, `IPv4`, `IPv6`, `HMAC`, `Argon2id`, `XChaCha20`
- **AI providers & CLIs:** `Anthropic`, `OpenAI`, `Gemini`, `Ollama`, `Claude`, `Codex`, `GitHub`
- **Shortcuts & keys:** `Ctrl+Alt+Del`, `Ctrl+Alt+Esc`, `Ctrl+K`, `Ctrl+Enter`, `Ctrl+Shift+N`, `Esc`, `Shift`, `Alt`, `Tab`, `F6`, `F10`, `Win`
- **Formats & filenames:** `.vxdbackup`, `config.json`, `host.json`, `MP4`, `MKV`, `GIF`, `WebP`, `PNG`, `JSON`, `Markdown`, `Mermaid`

---

## 3. Locale-Specific Typography, Register & Plural Rules

### Western European & Brazilian Portuguese (`fr`, `de`, `es`, `it`, `pt-BR`)
- **French (`fr`):**
  - Use a non-breaking space (`\u{00A0}`) or narrow non-breaking space (`\u{202F}`) before double punctuation (`:`, `?`, `!`, `;`) and inside guillemets (`«\u{00A0}…\u{00A0}»`).
  - Use polite *vous* in explanations and concise infinitives on action buttons.
  - **CLDR plural:** `one` (`n == 0 || n == 1`), `other` (`n >= 2`). Ensure `0` and `1` both read grammatically singular (`0 seconde`, `1 seconde`, `2 secondes`).
- **German (`de`):**
  - Use formal *Sie* in instructions/dialogs and concise infinitive or noun labels on buttons/tabs to preserve narrow (`480 px` / `408 px`) layout headroom.
  - Use standard German orthography (`ß` where standard, e.g., *Schließen*, *Größe*).
  - **CLDR plural:** `one` (`n == 1`), `other` (`n != 1`).
- **Spanish (`es`):**
  - Use neutral modern software Spanish with proper opening punctuation (`¿`, `¡`).
  - **CLDR plural:** `one` (`n == 1`), `other` (`n != 1`).
- **Italian (`it`):**
  - Use crisp modern software Italian, keeping established IT loanwords (`Host`, `Playbook`, `Token`, `Sandbox`, `Provider`) where idiomatic.
  - **CLDR plural:** `one` (`n == 1`), `other` (`n != 1`).
- **Portuguese (Brazil) (`pt-BR`):**
  - Use authentic Brazilian Portuguese terminology (*tela*, *arquivo*, *mouse*, *área de transferência*, *salvar*, *usuário*, *conexão*, *pasta*) — never European Portuguese variants (*ecrã*, *ficheiro*, *rato*, *guardar*, *utilizador*).
  - **CLDR plural:** `one` (`n == 0 || n == 1`), `other` (`n >= 2`).

### Central & Eastern European / Slavic (`pl`, `ru`, `uk`)
- **Polish (`pl`):**
  - Use full Polish diacritics (`ą ć ę ł ń ó ś ź ż`) and natural grammatical case agreement around `{placeholder}` tokens.
  - **CLDR 4-form plural:** `one` (`n == 1`), `few` (`2–4`, `22–24`, not `12–14`), `many` (`0`, `5–21`, `25–31`, `112`), `other` (fallback/fractional).
- **Russian (`ru`):**
  - Use idiomatic modern Russian desktop terminology and accurate declension across all 4 CLDR forms (`one`: `1, 21, 101`; `few`: `2–4, 22–24`; `many`: `0, 5–20, 11, 111`; `other`: fallback).
  - Never include Ukrainian-only Cyrillic letters (`і`, `ї`, `є`, `ґ`).
- **Ukrainian (`uk`):**
  - Use authentic idiomatic Ukrainian desktop terminology (`налаштування`, `сховище`, `підключення`, `файли`, `екран`) rather than Russian calques, with accurate 4-form CLDR declension (`one`: `1, 21, 101`; `few`: `2–4, 22–24`; `many`: `0, 5–20, 11, 111`; `other`: fallback).
  - Never include Russian-only Cyrillic letters (`ы`, `э`, `ъ`, `ё`).

### East Asian / CJK (`ja`, `zh-CN`, `ko`)
- **Japanese (`ja`):**
  - Use polite *desu/masu* (`です`/`ます`) in prose and instructions, and concise noun/verb forms on buttons and tabs.
  - Use standard Japanese punctuation (`。`, `、`, `「…」`, `：`) and natural SOV `{placeholder}` ordering with zero English word-order concatenation.
  - Never include Korean Hangul syllables/jamo.
  - **CLDR plural:** 1-form `other` using natural Japanese counters (`秒`, `分`, `時間`, `件`, `個`, `回`).
- **Standard Chinese (`zh-CN`):**
  - Use idiomatic Mainland Simplified Chinese desktop terminology (`剪贴板`, `分辨率`, `快捷键`, `设置`, `文件`, `文件夹`, `复制`, `粘贴`, `鼠标`, `屏幕`).
  - Use standard Chinese punctuation (`。`, `，`, `“…”`, `：`) and clean half-width/full-width spacing around Latin and numeric tokens.
  - Never include Japanese Kana or Korean Hangul characters.
  - **CLDR plural:** 1-form `other` using natural Chinese counters (`秒`, `分钟`, `小时`, `个`, `项`, `次`).
- **Korean (`ko`):**
  - Use consistent polite Korean software style (`합니다`/`하세요` in prose, concise action nouns/verbs on buttons) with natural spacing (`띄어쓰기`) and SOV `{placeholder}` ordering.
  - Frame dynamic `{placeholder}` values neutrally (e.g., quotes, parentheses, or noun labels) so Korean particles (`은/는`, `이/가`, `을/를`) never mismatch unknown runtime names.
  - Never include Japanese Kana characters.
  - **CLDR plural:** 1-form `other` using natural Korean counters (`초`, `분`, `시간`, `개`, `건`, `회`).

---

## 4. Machine-Contract Exclusion Rule

Never translate:
- The **25 canonical English MCP tool names, schemas, and responses** (`crates/versyxdesk-core/src/mcp/`)
- Native v2 wire enums and disconnect/auth notices (`crates/versyxdesk-core/src/desktop/native_proto.rs`)
- REST / WebSocket / `config.json` / `host.json` JSON property names
- Persisted `audit-history.json` entries and `builtin-*` Playbook IDs / execution prompts
- Diagnostics technical bundle keys, MCP setup snippets, legal license bodies, and `tracing` logs
- The 5×7 bitmap DVR HUD (ASCII-safe; Markdown DVR audit exports localize in full UTF-8)
