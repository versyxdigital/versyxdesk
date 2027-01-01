# Contributing to VersyxDesk

Thank you for your interest in contributing to **VersyxDesk**! Whether you are contributing by hand or working alongside an AI coding agent (Claude Code, Codex, Antigravity, OpenCode, Cursor, etc.), this guide gets your environment set up and explains our engineering standards and release workflow.

---

## 1. Prerequisites

VersyxDesk targets **Windows 10 / 11 (x64)** natively using Rust, GPUI, and Direct3D/DXGI.

- **Rust toolchain:** Stable Rust via [rustup](https://rustup.rs) (`x86_64-pc-windows-msvc` target, `clippy` component installed)
- **Visual Studio Build Tools** with the *Desktop development with C++* workload and Windows 10/11 SDK
- **Git**

Verify your setup from PowerShell:

```powershell
rustc --version
cargo --version
cargo clippy --version
```

---

## 2. Building & Running Locally

```powershell
git clone --recurse-submodules https://github.com/versyxdigital/versyxdesk.git
cd versyxdesk

# If you already cloned without --recurse-submodules, populate .agents/plugins/project-skills:
git submodule update --init --recursive

# Check compilation, strict lints, and tests
cargo check --locked --workspace
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace

# Build optimized release executables (target\release\versyxdesk*.exe)
cargo build --locked --release --workspace
```

### Running in Isolation (Recommended for Dev & QA)

To avoid modifying your daily `%LOCALAPPDATA%\VersyxDesk` config or colliding with a running `VersyxDesk-Host.exe` on port `4685`, always isolate data directories and ports during development:

```powershell
# Desktop workbench + embedded HTTP/MCP server on a dev port
$env:VERSYXDESK_DATA_DIR = "$env:TEMP\versyxdesk-dev"
$env:VERSYXDESK_PORT     = "4690"
cargo run -p versyxdesk-app --bin versyxdesk

# Windows Host companion on loopback + custom port
cargo run -p versyxdesk-host --bin versyxdesk-host -- `
  --bind 127.0.0.1 --port 14685 --data-dir "$env:TEMP\versyxdesk-host-dev"

# Headless REST + MCP server only (no GUI window)
cargo run -p versyxdesk-core --bin versyxdesk-server -- --host 127.0.0.1 --port 4691
```

You can test almost every desktop, AI, DVR, file transfer, and MCP feature immediately with zero external hardware by clicking **Launch Sandbox** inside the app (or starting a session on `sandbox-win11` via REST/MCP).

### Disk Space & Clean Builds

Be mindful of disk space when developing and building VersyxDesk — Rust/GPUI `target\` directories can grow rapidly across debug, test, and release profiles:

- **Ensure `target\` is clean for fresh builds:** Run `cargo clean` before cutting fresh release builds so stale incremental caches and older outputs do not linger.
- **Clear up debug builds and old releases:** Run `cargo clean --profile dev` after finishing local check/test/debug loops, clean `target\release\` (`cargo clean --release` or `cargo clean`) once release binaries are packaged/published, and delete superseded local release artifacts and temporary `$env:TEMP\versyxdesk-*` directories.

---

## 3. Working with AI Coding Agents

This repository is structured for high-signal agentic development:

- **[AGENTS.md](AGENTS.md)** is the canonical engineering guide covering workspace layout, workflow commands, and critical invariants (GPUI/Taffy layout rules, `RenderImage` VRAM lifecycle, `InputState` observer safety, Windows titlebar hit-testing, TLS 1.3 protocol security, and `CREATE_NO_WINDOW` hygiene).
- **[CLAUDE.md](CLAUDE.md)** automatically imports `@AGENTS.md` for Claude Code.
- **Workflow skills & project overlays:** `.agents/plugins/project-skills/` (Git submodule) and `.agents/project-skills/` (`config.md`, `review.md`, `plan.md`, `release.md`) configure `/init-roadmap`, `/plan`, `/review-changes`, `/content-formatting`, `/prepare-release`, and `/configure-project-skills`, wired to the companion skills under `.agents/skills/`.
- **Deep technical specs** live in `docs/`:
  - [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) — Crate responsibilities, threading, storage, and testing
  - [docs/NATIVE-PROTOCOL.md](docs/NATIVE-PROTOCOL.md) — Versyx Native v2 wire format, TLS/HMAC auth, DXGI capture, and host agent
  - [docs/UI-GUIDE.md](docs/UI-GUIDE.md) — Versyx Digital monochrome design system and GPUI patterns
  - [docs/AGENT-API.md](docs/AGENT-API.md) — 25 MCP tools, REST endpoints, WebSockets, Mobile Companion Bridge, and AI provider integrations
  - [docs/history/plans/README.md](docs/history/plans/README.md) — Archive of finalized (accepted) roadmap milestone and feature implementation plans

### Expectations for Agent-Assisted PRs

- Read `AGENTS.md` before making changes, and treat every invariant in Section 4 as mandatory.
- Copy finalized (accepted) implementation plans into `docs/history/plans/` (`milestone-<NN>-<short-slug>.md` or `feature-<short-slug>.md`), sanitized with repo-relative links, and update `docs/history/plans/README.md`.
- Keep diffs focused — do not reformat unrelated files or introduce unused dependencies.
- Never commit `.versyxdesk/`, API keys, OAuth tokens, access tokens, private IPs, or personal hostnames. Use RFC-5737 IPs (`192.0.2.x`) and `VXD-DEMO-...` placeholders in tests and documentation.
- Be mindful of disk space: clear finished debug builds (`cargo clean --profile dev`), old release artifacts, and temporary QA folders, and ensure `target\` is clean (`cargo clean`) before fresh builds.
- Verify UI changes visually against the built-in Windows 11 Sandbox before opening a PR.

---

## 4. Branching, CI & Release Workflow

- **Pull Requests (`ci.yml`):** Every PR automatically runs on `windows-latest`:
  1. `cargo clippy --locked --workspace --all-targets -- -D warnings`
  2. `cargo test --locked --workspace`
- **Merges to `main` (`release.yml`):** Pushing or merging to `main` builds the three Windows release binaries (`VersyxDesk.exe`, `VersyxDesk-Host.exe`, `VersyxDesk-Server.exe`) + `SHA256SUMS.txt` and publishes a GitHub Release when `[workspace.package].version` in `Cargo.toml` does not yet have a matching `v<version>` tag.
- **Skipping CI on docs/chore commits:** Include `[skip ci]` in the commit message (or merge/squash commit message on GitHub) when making documentation-only changes that do not need a new Windows build.

---

## 5. Code Style & Quality Guidelines

- **Rust idioms:** Keep `cargo clippy --locked --workspace --all-targets -- -D warnings` completely clean. Avoid `.unwrap()` / `.expect()` on fallible runtime I/O, network packets, or user input.
- **Testing:** Add focused unit or integration tests in `crates/versyxdesk-core/tests/engine_tests.rs` (or module `#[cfg(test)]` blocks) for protocol framing, guardrails, visual diffing, config hygiene, and MCP/REST behavior.
- **Security first:** Treat all network input on port `4685` and HTTP/MCP requests as untrusted. Enforce strict size bounds, constant-time secret comparisons, path traversal sanitization, and owner-only file permissions.
- **End-user docs hygiene:** Keep `README.md` end-user friendly; place internal crate architecture, GPUI details, and wire-level specs under `docs/`.

---

## 6. Reporting Security Issues

If you discover a security vulnerability in VersyxDesk's TLS/HMAC authentication, input/file-transfer handling, or local HTTP/MCP security middleware, please **do not** open a public issue with exploit details. Contact **Versyx Digital** privately via [https://versyx.digital](https://versyx.digital) or GitHub's private vulnerability reporting on the repository.

---

## License

By contributing to VersyxDesk, you agree that your contributions will be licensed under the **Apache-2.0 License**.
