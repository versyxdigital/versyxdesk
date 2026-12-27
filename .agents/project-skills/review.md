# Project Review Overlay

Loaded on demand by `review-changes` (and passed to read-only review subagents). `review-changes` remains strictly **read-only** and owns the verdict (`APPROVE | CHANGES REQUESTED`) and **Blockers / Warnings / Suggestions / Nits** rubric.

## Domain Review Lenses

Cross-check touched code against the full engineering invariants in `AGENTS.md` §4. Focus reviewers on high-signal failure modes:

### Rust Core, Streaming & Windows OS Hygiene (`crates/versyxdesk-core/`, `crates/versyxdesk-host/`)
- No `.unwrap()` or `.expect()` on fallible runtime I/O, network packets, IPC frames, or user input.
- No blocking Win32, filesystem, or synchronous IPC calls on async Tokio worker threads (`spawn_blocking` or dedicated OS threads only).
- Framebuffer watch channels use `watch::Sender::send_replace()` (never `send()`) so headless MCP capture works with zero UI subscribers.
- Spawned Windows child processes set `creation_flags(0x0800_0000)` (`CREATE_NO_WINDOW`); URL launches use `cx.open_url(url)` rather than `cmd.exe /c start`.
- Media Foundation / WinRT / DXGI drop-order and async MFT invariants (`AGENTS.md` §4.10): `_mf: MfRuntimeGuard` and `owner_lease: DxgiOwnerLease` remain the last declared struct fields; WinRT MTA is pinned once via `ensure_winrt_mta()` (never scoped `CoInitializeEx`/`CoUninitialize` or `RoInitialize`/`RoUninitialize`); never call blocking `IMFMediaEventGenerator::GetEvent(0)` on async GPU MFTs; never silently drop encoded H.264/HEVC P-frames on full channels.
- `Cargo.lock` stays synchronized with `Cargo.toml` so `--locked` CI builds pass.

### GPUI, Taffy & Host Card UI (`crates/versyxdesk-app/`, `crates/versyxdesk-host/src/ui.rs`, `crates/versyxdesk-host/src/tray.rs`)
- Chain `.flex().flex_col().overflow_hidden()` (`Display::Flex`, never `Display::Block`) on `flex_1().min_h(px(0.))` wrappers around `h_resizable` or `overflow_y_scrollbar()`.
- Paint remote desktop and DVR frames via `window.paint_image(...)` (never `gpui::Img`), call `window.drop_image(prev)` on every `Arc<RenderImage>` replacement/drop to keep VRAM flat, and keep 60 FPS frame swaps isolated in `DesktopFrameView` (`versyxdesk-host` stays event-driven at 0.0% idle CPU).
- Enforce `gpui-component` input and grid rules (`AGENTS.md` §4.4): `.multi_line(true).soft_wrap(true)` + `theme::styled_textarea` (never `.auto_grow()`), `<Input as gpui::Styled>::h(...)`, never chain `.border_color(...)` on `Input`, fixed-point checks for synced inputs, no `.overflow_hidden()` on auto-height CSS Grid cards, `.w_full()` paired with `.truncate()` in `flex_col()`.
- Place `WindowControlArea::Drag` only on empty flexible spacer siblings (never wrapping interactive buttons).
- No synchronous Win32 modal loops, tray callbacks, or `ShellExecuteW`/`ShellExecuteExW` inside GPUI `cx.update(...)` / `Window` borrows (`RefCell` re-entrancy); shell launches run on a dedicated COM STA thread with `ShellExecuteExW` (`SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI`), `AssocQueryStringW`, and fallbacks; `SYSTEM`-mode logs go through local IPC rather than loosening service directory ACLs.

### Security, Privacy & Docs Discipline (All Crates & `docs/`)
- Preserve TLS 1.3 strict mode, pre-auth zero metadata disclosure, constant-time HMAC/token verification, bounded packet/file sizes, filename/reparse/junction sanitization, opt-in primary `Owner`-only human-only capabilities (`AGENTS.md` §4.9), `security_guard_middleware` + fail-closed `423 Locked` Vault gate (`AGENTS.md` §4.11), and DPAPI/passphrase secret encryption + masking (`AGENTS.md` §4.12).
- Never commit `.versyxdesk/`, real tokens, API keys, private LAN/Tailscale IPs, or personal local paths; use RFC-5737 IPs and `VXD-DEMO-...` placeholders.
- Confirm new behavior or bug fixes include targeted tests (`crates/versyxdesk-core/tests/engine_tests.rs` or module `#[cfg(test)]`) and update affected docs (`AGENTS.md`, `docs/*.md`, `README.md`) when protocol, MCP/REST API, CLI flags, or invariants change.

## Conditional Companion Skills

When the diff touches matching paths or areas, also read and apply the companion skill's **read-only** inspection checklists (never execute build, test, format, or mutating commands during review):

| When diff touches | Companion skill | Read-only focus |
|---|---|---|
| `crates/versyxdesk-core/src/desktop/native_proto.rs`, `crates/versyxdesk-core/src/desktop/direct_native.rs`, `crates/versyxdesk-core/src/desktop/quic_transport.rs`, `crates/versyxdesk-core/src/desktop/ssh_tunnel.rs`, `crates/versyxdesk-core/src/desktop/guardrails.rs`, `crates/versyxdesk-core/src/server/`, `crates/versyxdesk-core/src/mcp/`, `crates/versyxdesk-core/src/store/`, `crates/versyxdesk-host/src/` | `.agents/skills/security-audit-versyxdesk/SKILL.md` | Sections 1–3 trust-boundary checklists (Versyx Native v2 TLS/HMAC/file bounds, local HTTP/WS/MCP middleware & guardrails, `SYSTEM` service ACLs, Named Pipe IPC, Secure Desktop, secret hygiene). Do **not** run Section 4 shell commands inside `review-changes`. |
| `README.md`, `CONTRIBUTING.md`, `docs/*.md` (human-facing prose; exclude agent contracts `AGENTS.md` / `CLAUDE.md`) | `content-formatting` | Read-only readability, scannability, and zero engineering-context leakage audit on user-facing copy. |
| `docs/assets/*.png` | `.agents/skills/capture-docs-screenshots/SKILL.md` | Verify content sanitization (RFC-5737 IPs, masked/`VXD-DEMO-...` tokens, no personal data) and flag borderless client-area edge validation if unverified. |

## Domain Verification Gaps to Flag

Report these under **Verification Gaps** whenever relevant areas change (do not run them inside `review-changes`):

- **Workspace CI suite:** `cargo check --locked --workspace`, `cargo clippy --locked --workspace --all-targets -- -D warnings`, and `cargo test --locked --workspace` (must pass with zero warnings and zero failures).
- **Isolated Sandbox, MCP/REST, GPUI & Host Card QA:** When `crates/versyxdesk-app/`, `crates/versyxdesk-host/`, `crates/versyxdesk-core/src/server/`, `crates/versyxdesk-core/src/mcp/`, or `crates/versyxdesk-core/src/desktop/sandbox.rs` changes, verify via `.agents/skills/smoke-test-versyxdesk/SKILL.md` (`Fit`/`Fill`/`1:1` scaling, coordinate accuracy, zero console flash or `RefCell` errors, `/api/health`, 25 MCP tools).
- **Security hygiene & automated security tests:** When auth, protocol, IPC, ACL, vault, guardrails, server, shell, or file-transfer code changes, verify `.agents/skills/security-audit-versyxdesk/SKILL.md` §4 checks (secret/path hygiene scan and full workspace security test suite).
- **Borderless documentation screenshots:** When visible client workbench or Host Card UI changes, confirm whether `docs/assets/*.png` need refreshing via `.agents/skills/capture-docs-screenshots/SKILL.md`.
