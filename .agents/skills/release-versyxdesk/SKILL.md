---
name: release-versyxdesk
description: >-
  Prepares, verifies, and packages a VersyxDesk release from the develop branch
  into main (version bump, CI lint/test checks, release EXE builds, SHA-256
  checksums, and PR template). Use when bumping versions, preparing a GitHub
  Release, building release binaries, or merging develop into main.
---

# Release VersyxDesk (`develop` -> `main`)

Follow this runbook when preparing a new VersyxDesk release or merging `develop` into `main`.

## 1. Check Branch & Working Tree Hygiene

1. Confirm you are on `develop` (not committing feature/fix work straight to `main`).
2. Run `git status` and verify no untracked scratch files, `.versyxdesk/` configs, secrets, API keys, or local tooling files are staged or committed.
3. Confirm `Cargo.lock` is in sync with `Cargo.toml` so `--locked` commands pass in CI.

## 2. Bump Workspace Version (When Publishing a New Tag)

If this merge should publish a new GitHub Release in `.github/workflows/release.yml`:

1. Update `[workspace.package].version` in `Cargo.toml` (for example `"0.1.1"` -> `"0.1.2"`).
2. Run `cargo update --workspace` to refresh the bumped workspace package versions in `Cargo.lock`, then verify with `cargo check --locked --workspace`.
3. Note: `.github/workflows/release.yml` automatically skips creating a duplicate GitHub Release if tag `v<version>` already exists on `origin`.
4. For docs-only commits merged directly to `main` that should not trigger a Windows build, include `[skip ci]` in the merge/head commit message.

## 3. Run Full CI Verification Locally

Run all three checks from the repository root and require zero warnings / zero failures:

```powershell
cargo check --locked --workspace
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
```

If UI, scaling, layout, or the Host Card changed, visually verify in an isolated temp data dir and refresh affected screenshots using the `capture-docs-screenshots` skill.

## 4. Build & Verify Release Executables

Ensure `target\` is clean before building fresh release binaries (clears leftover debug builds, incremental caches, and old release artifacts):

```powershell
cargo clean
cargo build --locked --release --workspace
```

Verify all three binaries are freshly built and match `.github/workflows/release.yml` artifact mapping:

| Cargo Output | Release Asset Name |
| :--- | :--- |
| `target\release\versyxdesk.exe` | `VersyxDesk.exe` |
| `target\release\versyxdesk-host.exe` | `VersyxDesk-Host.exe` |
| `target\release\versyxdesk-server.exe` | `VersyxDesk-Server.exe` |

After the release binaries have been verified and staged/published, reclaim disk space by removing old/superseded local release builds and clearing `target\` (`cargo clean`, or `cargo clean --profile dev` / `cargo clean --release` as needed).

## 5. Draft the `develop` -> `main` PR Description

Include:
- Target release tag (`v<version>`) and concise summary of user-facing changes and security/bug fixes.
- Explicit note if `VersyxDeskHost` `SYSTEM` service users need to re-run `VersyxDesk-Host.exe --install-service` (elevated) to update `%ProgramFiles%\VersyxDesk\VersyxDesk-Host.exe`.
- Verification checklist results (`cargo check`, `cargo clippy -D warnings`, `cargo test`, and any live Sandbox / Host Card checks).
