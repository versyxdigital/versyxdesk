---
name: review-versyxdesk-pr
description: >-
  Performs a structured, read-only code review of staged changes, branch diffs
  (e.g. main...HEAD or main...develop), or pull requests against VersyxDesk's
  Rust, GPUI/Taffy, VRAM, threading, Windows OS hygiene, security, and testing
  standards. Use when asked to review a diff, branch, commit, or PR.
---

# Review VersyxDesk Diff / Pull Request

Perform a thorough, **read-only** code review (do not edit files unless the user explicitly asks to apply fixes). Focus on real bugs, regressions, and violated project invariants rather than stylistic nitpicks.

## 1. Gather Scope & Diff Context

Determine what is being reviewed and inspect the full diff plus surrounding context:

```powershell
# Current branch and working tree status
git status -s
git branch --show-current

# Inspect uncommitted changes, or compare develop/feature branch against main
git diff
git diff --cached
git log --oneline main..HEAD
git diff --stat main...HEAD
```

Read modified files around every changed hunk so invariants outside the immediate diff lines are checked too.

## 2. VersyxDesk-Specific Review Lenses

Check every changed crate against its domain invariants:

### A. Rust Correctness & Concurrency (All Crates)
- No `.unwrap()` / `.expect()` on fallible runtime I/O, network packets, IPC frames, or user input.
- No blocking Win32, filesystem, or synchronous IPC calls on async Tokio worker threads (`spawn_blocking` or dedicated OS threads only).
- `watch::Sender::send_replace()` (never `send()`) used for framebuffer publication so headless MCP capture works with zero UI subscribers.
- Child processes on Windows set `creation_flags(0x0800_0000)` (`CREATE_NO_WINDOW`); URL launches use `cx.open_url(url)` rather than `cmd.exe /c start`.
- `Cargo.lock` stays in sync with `Cargo.toml` (`--locked` builds succeed).

### B. GPUI, Taffy & Host Card UI (`versyxdesk-app`, `versyxdesk-host`)
- `.flex().flex_col().overflow_hidden()` on `flex_1().min_h(px(0.))` wrappers around `h_resizable` or `overflow_y_scrollbar()` (never `Display::Block`).
- Remote desktop and DVR frames painted via `window.paint_image(...)` (never `gpui::Img`), with `window.drop_image(prev)` on every `Arc<RenderImage>` replacement or teardown to keep VRAM flat.
- 60 FPS frame swaps remain isolated inside `DesktopFrameView`; `versyxdesk-host` stays event-driven (`0.0%` CPU when idle).
- `gpui-component` input rules: `.multi_line(true).soft_wrap(true)` + `theme::styled_textarea` (never `.auto_grow()`), `<Input as gpui::Styled>::h(...)`, no `.border_color(...)` chained directly on `Input`, fixed-point checks for synced inputs, no `.overflow_hidden()` on auto-height CSS Grid cards, `.w_full()` paired with `.truncate()` in `flex_col()`.
- `WindowControlArea::Drag` only on empty spacer siblings (never wrapping interactive buttons).
- No synchronous Win32 modal/tray/shell calls inside GPUI `cx.update(...)` / `Window` borrows (`RefCell` re-entrancy); shell launches run on a dedicated COM STA thread with `ShellExecuteExW` (`SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI`), `AssocQueryStringW`, and fallbacks.

### C. Security & Privacy (Cross-check `security-audit-versyxdesk` if touching auth/net/IPC/ACL/server)
- TLS 1.3 strict, pre-auth zero disclosure, constant-time HMAC/token verification, bounded packet/file sizes, filename traversal sanitization.
- `security_guard_middleware`, non-human guardrails (`win+l`, protected zones), and MCP Co-Pilot gates intact.
- `%ProgramData%\VersyxDesk-Host` stays `SYSTEM` + `Administrators` only; secrets masked; no real tokens, API keys, private IPs, or personal paths in code, tests, docs, or screenshots.

### D. Tests, Docs & Diff Discipline
- New behavior or bug fixes include targeted unit/integration tests (`engine_tests.rs` or module `#[cfg(test)]`).
- Relevant docs (`AGENTS.md`, `docs/*.md`, `README.md`) updated if protocol, MCP/REST API, CLI flags, or invariants changed.
- Diff stays focused with no unrelated reformatting or stray untracked files.

## 3. Verification Check (Optional / Read-Only)

If helpful and the working tree is buildable, run read-only verification commands and report results:

```powershell
cargo check --locked --workspace
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
```

## 4. Structured Review Output Format

Present findings grouped by severity with exact clickable file/line references and a brief explanation of impact + concrete fix:

1. **Verdict:** `Approve`, `Approve with minor comments`, or `Request changes` (1–2 sentence summary).
2. **Blockers** (correctness bugs, panics, VRAM leaks, security/ACL regressions, broken invariants).
3. **Warnings** (edge cases, missing tests, potential UI/concurrency regressions, docs/lockfile drift).
4. **Suggestions / Nits** (optional clarity or maintainability improvements).
5. **Verification Status** (what was checked/run vs. what still needs live Sandbox or Host Card testing).
