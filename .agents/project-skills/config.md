# Project Skills Configuration

Shared settings for `.agents/project-skills/` read by `init-roadmap`, `plan-roadmap-milestone`, `review-changes`, `prepare-release`, and `content-formatting`.

## Roadmap

- **Path:** `docs/ROADMAP.md`

## Branch & Git Conventions

- **Default branch:** `develop` (all feature, fix, and release-prep work lands on `develop` before merging to `main` via PR)
- **Release branch:** `main` (merges trigger `.github/workflows/release.yml`)
- **Commit convention:** Conventional Commits (`type(scope): concise summary`, e.g. `feat(app): ...`, `fix(host): ...`, `docs(readme): ...`, `chore(release): ...`); include `[skip ci]` on docs-only commits merged directly to `main` to skip release builds

## Canonical Verification Commands

```powershell
cargo check --locked --workspace
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
```

Clean-build and disk-space hygiene (`AGENTS.md` §4.13): run `cargo clean` before fresh `cargo build --locked --release --workspace` builds, and reclaim space with `cargo clean --profile dev` (or `cargo clean --release` / `cargo clean` after staging) once verification completes.

## Repository Conventions

- **Primary agent & contributor docs:** `AGENTS.md`, `CLAUDE.md`, `CONTRIBUTING.md`, `docs/ARCHITECTURE.md`, `docs/NATIVE-PROTOCOL.md`, `docs/UI-GUIDE.md`, `docs/AGENT-API.md`
- **Spelling & copy style:** US English; keep `README.md` scannable and end-user focused (internal crate/protocol details belong in `docs/`); keep `AGENTS.md` and `docs/*.md` concise and invariant-driven. Use RFC-5737 IPs (`192.0.2.x`, `198.51.100.x`, `203.0.113.x`) and `VXD-DEMO-...` placeholders in tests, docs, and screenshots.
