# Project Release Overlay

Loaded on demand by `prepare-release`. `prepare-release` keeps its approval gate and **never** commits, tags, publishes, or pushes unless explicitly asked.

## Release Branch & Tag Policy

- **Release flow:** Develop and prepare releases on `develop`, then merge `develop` → `main` via PR. Pushing or merging to `main` triggers `.github/workflows/release.yml`, which compiles Windows x64 release binaries, generates `SHA256SUMS.txt`, and atomically publishes a GitHub Release when tag `vX.Y.Z` does not already exist on `origin`.
- **Tag format:** `vX.Y.Z` (derived automatically in CI from `[workspace.package].version` in `Cargo.toml`)
- **Skip-CI / docs-only convention:** Include `[skip ci]` in the merge or head commit message for docs-only commits merged directly to `main` that should not trigger `.github/workflows/release.yml`.

## Owned Version Files & Artefacts

- **Version-bearing files:**
  - `Cargo.toml` (`[workspace.package].version`)
  - `Cargo.lock` (refresh workspace package versions via `cargo update --workspace` and verify with `cargo check --locked --workspace`)
  - `docs/ROADMAP.md` (header `current release: vX.Y.Z`, shipped milestone checkboxes, and `*(vX.Y.Z)*` annotations)
- **Clean local release build & disk hygiene:** Run `cargo clean` before `cargo build --locked --release --workspace` so stale artifacts never accumulate. After verifying or staging release binaries, reclaim disk space (`cargo clean`, or `cargo clean --release` / `cargo clean --profile dev`) and remove temporary QA/screenshot directories.
- **Release artefacts (matching `.github/workflows/release.yml`):**

| Build output | Published asset / package name |
|---|---|
| `target/release/versyxdesk.exe` | `VersyxDesk.exe` |
| `target/release/versyxdesk-host.exe` | `VersyxDesk-Host.exe` |
| `target/release/versyxdesk-server.exe` | `VersyxDesk-Server.exe` |
| `LICENSE` | `LICENSE` |
| `NOTICE` | `NOTICE` |
| `THIRD_PARTY_LICENSES.txt` | `THIRD_PARTY_LICENSES.txt` |
| `dist/SHA256SUMS.txt` | `SHA256SUMS.txt` |

## Required Release Notes Callouts

- **PR (`develop` → `main`) & release notes:** Include the target tag `vX.Y.Z`, a concise summary of user-facing changes and security/bug fixes, and verification checklist results (`cargo check`, `cargo clippy -D warnings`, `cargo test`, plus any live Sandbox or Host Card checks).
- **`VersyxDeskHost` `SYSTEM` service upgrade note:** Explicitly note when `SYSTEM` service users need to re-run elevated `VersyxDesk-Host.exe --install-service` (or use `--update-service` / Host Card update) to refresh the installed service binary when host, IPC, or service behavior changed.

## Companion Release Hooks

### Pre-Tag Checks
- **Before every release (and whenever `Cargo.toml` / `Cargo.lock` or bundled assets changed):** Run `pwsh -File scripts/audit-licenses.ps1 -Check` (or `-Update` to refresh `THIRD_PARTY_LICENSES.txt` after dependency updates).
- **Before every release (and whenever protocol, auth, IPC, ACL, vault, guardrails, server, shell, or file-transfer code changed):** Run `.agents/skills/security-audit-versyxdesk/SKILL.md` (trust-boundary audit and secret/path hygiene scan).
- **When UI, GPUI layout, Sandbox, MCP, REST API, or Host Card changed:** Run `.agents/skills/smoke-test-versyxdesk/SKILL.md` in an isolated temp data directory and non-default ports.
- **When visible client workbench or Host Card UI changed:** Refresh affected documentation screenshots under `docs/assets/` using `.agents/skills/capture-docs-screenshots/SKILL.md`.
- **When drafting user-facing release notes or updating `README.md`:** Apply `content-formatting` for concise, scannable human copy.
