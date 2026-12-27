# Project Milestone Planning Overlay

Loaded on demand by `plan-roadmap-milestone` when scoping phases, mapping architecture layers, and defining phase vs milestone verification steps (and optionally consulted by `init-roadmap` Mode A when populating **Architecture Layers**). `plan-roadmap-milestone` keeps its approval gate, per-phase read-only review/fix/re-review loops, final holistic review, and prohibition on committing or pushing unless explicitly asked.

## Architecture Layer Mapping

| Target layer | Paths | Reference docs / companion skills |
|---|---|---|
| `versyxdesk-core` | `crates/versyxdesk-core/` | `AGENTS.md`, `docs/ARCHITECTURE.md`, `docs/AGENT-API.md`, `docs/NATIVE-PROTOCOL.md`, `.agents/skills/security-audit-versyxdesk/SKILL.md`, `.agents/skills/smoke-test-versyxdesk/SKILL.md` |
| `versyxdesk-host` | `crates/versyxdesk-host/` | `AGENTS.md`, `docs/NATIVE-PROTOCOL.md`, `docs/ARCHITECTURE.md`, `.agents/skills/security-audit-versyxdesk/SKILL.md`, `.agents/skills/debug-versyxdesk-host-service/SKILL.md`, `.agents/skills/smoke-test-versyxdesk/SKILL.md` |
| `versyxdesk-app` | `crates/versyxdesk-app/` | `AGENTS.md`, `docs/UI-GUIDE.md`, `docs/ARCHITECTURE.md`, `.agents/skills/smoke-test-versyxdesk/SKILL.md`, `.agents/skills/capture-docs-screenshots/SKILL.md` |
| `.github/workflows/` | `.github/workflows/` | `CONTRIBUTING.md`, `AGENTS.md`, `.agents/project-skills/release.md` |

## Planning Constraints & Invariants

- **Mandatory engineering invariants:** Account for all applicable constraints in `AGENTS.md` §4 in every phase plan (GPUI `Display::Flex` / `window.paint_image` / `window.drop_image` / `InputState` / `RefCell` isolation; `watch::Sender::send_replace()`; `CREATE_NO_WINDOW`; TLS 1.3 & zero pre-auth disclosure; Media Foundation / WinRT / DXGI drop-order and async MFT rules; `security_guard_middleware` & fail-closed Vault gate; DPAPI/passphrase encryption & owner-only ACLs).
- **Trust-boundary & MCP isolation:** Destructive, host-physical, filesystem, shell, Vault, backup, and SSH-bastion capabilities remain strictly opt-in (default `false`), primary `Owner`-scoped, and human-only (never exposed via external `/mcp` or autonomous AI).
- **Lockfile & workspace sync:** Any dependency or workspace version change in `Cargo.toml` keeps `Cargo.lock` synchronized so `--locked` CI checks pass.
- **Same-phase documentation updates:** When protocol opcodes, MCP tools/resources, REST endpoints, CLI flags, UI design tokens, or critical invariants change, update the corresponding docs (`AGENTS.md`, `docs/ARCHITECTURE.md`, `docs/AGENT-API.md`, `docs/NATIVE-PROTOCOL.md`, `docs/UI-GUIDE.md`, `docs/ROADMAP.md`, and `README.md` if user-facing) within the milestone.
- **Archive accepted plans (`docs/history/plans/`):** Immediately after the user approves the phased implementation plan (before or alongside starting Phase 1, and updated if the accepted plan is later amended), copy the finalized plan to `docs/history/plans/milestone-<NN>-<short-slug>.md` (sanitized with repo-relative links and zero machine-local paths, private IPs, or secrets) and register it in `docs/history/plans/README.md`.
- **Isolated local testing & disk hygiene:** Live QA always uses isolated temp data directories and non-default ports (see `AGENTS.md` §3 and `.agents/skills/smoke-test-versyxdesk/SKILL.md`), and finished dev runs reclaim space with `cargo clean --profile dev` and remove temporary QA directories.

## Verification Hooks

### Per-Phase Checks
- Run `cargo check --locked --workspace`, `cargo clippy --locked --workspace --all-targets -- -D warnings`, and targeted tests (`cargo test --locked -p versyxdesk-core` or full `cargo test --locked --workspace`) after each implementation phase.
- Pass `.agents/project-skills/config.md`, `.agents/project-skills/review.md`, and any triggered companion audit skills (such as `.agents/skills/security-audit-versyxdesk/SKILL.md`) to every read-only phase-review subagent.

### Milestone-End & Conditional QA Hooks
- **When `crates/versyxdesk-app/`, `crates/versyxdesk-host/`, `crates/versyxdesk-core/src/server/`, `crates/versyxdesk-core/src/mcp/`, or `crates/versyxdesk-core/src/desktop/sandbox.rs` changes:** Follow `.agents/skills/smoke-test-versyxdesk/SKILL.md` in an isolated temp data directory and non-default ports.
- **When protocol, auth, IPC, ACL, vault, guardrails, server, shell, or file-transfer code changes:** Run `.agents/skills/security-audit-versyxdesk/SKILL.md` (all three trust boundaries plus §4 hygiene scan).
- **When visible client workbench or Host Card UI changes:** Refresh affected screenshots under `docs/assets/` using `.agents/skills/capture-docs-screenshots/SKILL.md` (client-area borderless capture, sanitized content).
- **Before final milestone sign-off:** Run the full verification suite in `.agents/project-skills/config.md`, confirm the accepted plan is archived in `docs/history/plans/` and indexed in `docs/history/plans/README.md`, update `docs/ROADMAP.md` checkboxes, and reclaim debug build space (`cargo clean --profile dev`).
