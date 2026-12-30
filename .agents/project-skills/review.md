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

### Native Mobile Clients, UniFFI SDK & CI Packaging (`crates/versyxdesk-mobile-core/`, `mobile/ios/`, `mobile/android/`, `.github/workflows/mobile-*.yml`)
- Never name a `#[derive(uniffi::Error)]` variant field `message` (collides with `kotlin.Exception.message` in UniFFI `0.29.5`); always use `detail: String`.
- Keep `versyxdesk-core --no-default-features` pure-Rust (`ring`, zero OpenSSL/CMake/desktop deps) and keep generated UniFFI bindings (`mobile/ios/Generated/`, `mobile/android/app/src/main/java/uniffi/`) and prebuilt mobile libraries (`mobile/ios/Frameworks/*.xcframework/`, `mobile/android/app/src/main/jniLibs/`) gitignored and uncommitted.
- Verify iOS secrets live strictly in non-sync Keychain (`WhenUnlockedThisDeviceOnly`), Android secrets live strictly inside `AndroidKeyStore` AES-256-GCM `vault.vxdenc` (Companion tokens excluded from `.vxdbackup`), `423`/`4423`/`4401` disconnects wipe cached Companion state from RAM, Lock Screen notifications omit hostnames/prompts/secrets, Android ships zero Google Play Services / ML Kit and maintains 16 KB ELF page alignment (JNA `>= 5.17.0`, NDK `27.2.12479018`), and CI/release workflows have zero `${{ ... }}` expression injection in `run:`/`script:` blocks, sanitize Base64 secrets (`tr -d '[:space:]'`), use per-target iOS provisioning via `.xcconfig`, and clean up credentials in `if: always()`.

### Security, Privacy & Docs Discipline (All Crates, Mobile & `docs/`)
- Preserve TLS 1.3 strict mode, pre-auth zero metadata disclosure, constant-time HMAC/token verification, bounded packet/file sizes, filename/reparse/junction sanitization, opt-in primary `Owner`-only human-only capabilities (`AGENTS.md` §4.9), `security_guard_middleware` + fail-closed `423 Locked` Vault gate (`AGENTS.md` §4.11), and DPAPI/passphrase secret encryption + masking (`AGENTS.md` §4.12).
- Never commit `.versyxdesk/`, real tokens, API keys, private LAN/Tailscale IPs, or personal local paths; use RFC-5737 IPs and `VXD-DEMO-...` placeholders.
- Confirm new behavior or bug fixes include targeted tests (`crates/versyxdesk-core/tests/engine_tests.rs` or module `#[cfg(test)]`) and update affected docs (`AGENTS.md`, `docs/*.md`, `README.md`) when protocol, MCP/REST API, CLI flags, or invariants change.

## Conditional Companion Skills

When the diff touches matching paths or areas, also read and apply the companion skill's **read-only** inspection checklists (never execute build, test, format, or mutating commands during review):

| When diff touches | Companion skill | Read-only focus |
|---|---|---|
| `crates/versyxdesk-core/src/desktop/native_proto.rs`, `crates/versyxdesk-core/src/desktop/direct_native.rs`, `crates/versyxdesk-core/src/desktop/quic_transport.rs`, `crates/versyxdesk-core/src/desktop/ssh_tunnel.rs`, `crates/versyxdesk-core/src/desktop/guardrails.rs`, `crates/versyxdesk-core/src/companion/`, `crates/versyxdesk-core/src/server/`, `crates/versyxdesk-core/src/mcp/`, `crates/versyxdesk-core/src/store/`, `crates/versyxdesk-host/src/`, `crates/versyxdesk-mobile-core/`, `mobile/ios/`, `mobile/android/` | `.agents/skills/security-audit-versyxdesk/SKILL.md` | Sections 1–4 trust-boundary checklists (Versyx Native v2 TLS/HMAC/file bounds, local HTTP/WS/MCP & Companion Bridge middleware/guardrails, `SYSTEM` service ACLs/IPC/Secure Desktop, and Native Mobile Clients & UniFFI SDK Keychain/Keystore/Oboe/Companion isolation). Do **not** run Section 5 shell commands inside `review-changes`. |
| `README.md`, `CONTRIBUTING.md`, `docs/*.md`, `mobile/ios/README.md`, `mobile/android/README.md` (human-facing prose; exclude agent contracts `AGENTS.md` / `CLAUDE.md`) | `content-formatting` | Read-only readability, scannability, and zero engineering-context leakage audit on user-facing copy. |
| `docs/assets/*.png` | `.agents/skills/capture-docs-screenshots/SKILL.md` | Verify content sanitization (RFC-5737 IPs, masked/`VXD-DEMO-...` tokens, no personal data) and flag borderless client-area edge validation if unverified. |

## Domain Verification Gaps to Flag

Report these under **Verification Gaps** whenever relevant areas change (do not run them inside `review-changes`):

- **Workspace CI, soak & license suite:** `cargo check --locked -p versyxdesk-core --no-default-features`, `cargo clippy --locked -p versyxdesk-core --no-default-features -- -D warnings`, `cargo check --locked --workspace`, `cargo clippy --locked --workspace --all-targets -- -D warnings`, `cargo clippy --locked -p versyxdesk-mobile-core --features cli --all-targets -- -D warnings`, `cargo test --locked -p versyxdesk-mobile-core --test soak_tests`, `cargo test --locked --workspace -j 2`, and `pwsh -File scripts/audit-licenses.ps1 -Check` (must pass with zero warnings and zero failures).
- **Mobile CI & Store packaging:** When `crates/versyxdesk-mobile-core/`, `mobile/ios/`, `mobile/android/`, `scripts/*mobile*`/`*ios*`/`*android*`, or `.github/workflows/mobile-*.yml` changes, flag unrun native `macos-latest` (`swift test`, `build-ios-xcframework.sh`, `xcodegen`, Simulator `xcodebuild test`, `iphoneos` build) and `ubuntu-latest` (`cargo ndk` 16 KB build, Gradle `:app:testDebugUnitTest`/`:app:assembleDebug`/`:app:bundleRelease`, `verify-android-16kb-alignment.sh`, KVM API 34 Emulator `run-android-instrumented.sh`) checks until verified on GitHub Actions or native hosts.
- **Isolated Sandbox, MCP/REST, GPUI & Host Card QA:** When `crates/versyxdesk-app/`, `crates/versyxdesk-host/`, `crates/versyxdesk-core/src/server/`, `crates/versyxdesk-core/src/mcp/`, or `crates/versyxdesk-core/src/desktop/sandbox.rs` changes, verify via `.agents/skills/smoke-test-versyxdesk/SKILL.md` (`Fit`/`Fill`/`1:1` scaling, coordinate accuracy, zero console flash or `RefCell` errors, `/api/health`, 25 MCP tools).
- **Security hygiene & automated security tests:** When auth, protocol, IPC, ACL, vault, guardrails, server, companion, shell, file-transfer, or mobile code changes, verify `.agents/skills/security-audit-versyxdesk/SKILL.md` §5 checks (secret/path hygiene scan and full workspace security test suite).
- **Borderless documentation screenshots:** When visible client workbench or Host Card UI changes, confirm whether `docs/assets/*.png` need refreshing via `.agents/skills/capture-docs-screenshots/SKILL.md`.
