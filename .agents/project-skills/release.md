# Project Release Overlay

Loaded on demand by `prepare-release`. `prepare-release` keeps its approval gate and **never** commits, tags, publishes, or pushes unless explicitly asked.

## Release Branch & Tag Policy

- **Release flow:** Develop and prepare releases on `develop`, then merge `develop` → `main` via PR. Pushing or merging to `main` triggers `.github/workflows/release.yml`, which compiles Windows x64 release binaries plus optional signed universal/ABI-split Android APKs (when Android signing secrets are configured), generates a unified `SHA256SUMS.txt`, and atomically publishes a GitHub Release when tag `vX.Y.Z` does not already exist on `origin`.
- **Mobile store distribution:** `.github/workflows/mobile-release.yml` builds and signs iOS TestFlight IPAs (`ios-testflight` on `xcode-27` / iOS 27 SDK) and Google Play `.aab` bundles (`android-play-store` on `ubuntu-latest`) via `workflow_dispatch` (from any branch) or `mobile-vX.Y.Z` / `mobile-ios-vX.Y.Z` / `mobile-android-vX.Y.Z` tags. See `docs/MOBILE-RELEASE.md` for signing secrets, monotonic build numbers, and store checklists.
- **Tag format:** `vX.Y.Z` for desktop + direct Android APK GitHub Releases (derived automatically in CI from `[workspace.package].version` in `Cargo.toml`); optional `mobile-vX.Y.Z`, `mobile-ios-vX.Y.Z`, or `mobile-android-vX.Y.Z` for mobile store uploads.
- **Skip-CI / docs-only convention:** Include `[skip ci]` in the merge or head commit message for docs-only commits merged directly to `main` that should not trigger `.github/workflows/release.yml`.

## Owned Version Files & Artefacts

- **Version-bearing files:**
  - `Cargo.toml` (`[workspace.package].version`)
  - `Cargo.lock` (refresh workspace package versions via `cargo update --workspace` and verify with `cargo check --locked --workspace`)
  - `mobile/android/app/build.gradle.kts` (`versyxVersionName` matching `X.Y.Z` and fallback `versyxVersionCode = MAJOR*10000 + MINOR*100 + PATCH`; CI release workflows scale to `base_code * 1000 [+ github.run_number]`)
  - `mobile/ios/project.yml` (shared `settings.base` `MARKETING_VERSION` matching `X.Y.Z` and bumped `CURRENT_PROJECT_VERSION`, inherited verbatim by both `VersyxDesk` and `VersyxShareExtension`)
  - `docs/ROADMAP.md` (header `current release: vX.Y.Z`, shipped milestone checkboxes, and `*(vX.Y.Z)*` annotations)
  - `docs/history/plans/README.md` (update shipped milestone's Release cell from `` `In Progress` `` to `` `vX.Y.Z` ``)
- **Clean local release build & disk hygiene:** Set `$env:CARGO_INCREMENTAL = "0"` and run `cargo clean` before `cargo build --locked --release --workspace` so stale artifacts never accumulate. After verifying or staging release binaries, reclaim disk space (`cargo clean`, or `cargo clean --release` / `cargo clean --profile dev`) and remove temporary QA/screenshot directories.
- **Release artefacts (matching `.github/workflows/release.yml` & `.github/workflows/mobile-release.yml`):**

| Build output | Published asset / package name |
|---|---|
| `target/release/versyxdesk.exe` | `VersyxDesk.exe` |
| `target/release/versyxdesk-host.exe` | `VersyxDesk-Host.exe` |
| `target/release/versyxdesk-server.exe` | `VersyxDesk-Server.exe` |
| `mobile/android/app/build/outputs/apk/release/app-universal-release.apk` *(when keystore secrets configured)* | `VersyxDesk-Android-universal.apk` |
| `mobile/android/app/build/outputs/apk/release/app-arm64-v8a-release.apk` *(when keystore secrets configured)* | `VersyxDesk-Android-arm64-v8a.apk` |
| `mobile/android/app/build/outputs/apk/release/app-x86_64-release.apk` *(when keystore secrets configured)* | `VersyxDesk-Android-x86_64.apk` |
| `LICENSE` | `LICENSE` |
| `NOTICE` | `NOTICE` |
| `THIRD_PARTY_LICENSES.txt` | `THIRD_PARTY_LICENSES.txt` |
| `THIRD_PARTY_LICENSES_MOBILE.txt` | `THIRD_PARTY_LICENSES_MOBILE.txt` |
| `dist/SHA256SUMS.txt` | `SHA256SUMS.txt` |
| `VersyxDesk.ipa` (`mobile-release.yml`) | Apple TestFlight / App Store Connect + workflow artifact |
| `app-release.aab` + R8 `mapping.txt` (`mobile-release.yml`) | Google Play Console (`internal`/`alpha`/`beta`) + workflow artifact |

## Required Release Notes Callouts

- **PR (`develop` → `main`) & release notes:** Include the target tag `vX.Y.Z`, a concise summary of user-facing changes and security/bug fixes, and verification checklist results (`cargo check`, `cargo clippy -D warnings`, `cargo test`, `soak_tests`, `audit-licenses.ps1 -Check`, plus live `mobile-ci.yml` / Sandbox / Host Card checks).
- **`VersyxDeskHost` `SYSTEM` service upgrade note:** Explicitly note when `SYSTEM` service users need to re-run elevated `VersyxDesk-Host.exe --install-service` (or use `--update-service` / Host Card update) to refresh the installed service binary when host, IPC, or service behavior changed.

## Companion Release Hooks

### Pre-Tag Checks
- **Before every release (and whenever `Cargo.toml` / `Cargo.lock`, mobile manifests, or bundled assets changed):** Run `pwsh -File scripts/audit-licenses.ps1 -Check` (or `-Update` to refresh `THIRD_PARTY_LICENSES.txt` and `THIRD_PARTY_LICENSES_MOBILE.txt` after dependency updates).
- **Before every release (and whenever protocol, auth, IPC, ACL, vault, guardrails, server, companion, shell, file-transfer, or mobile code changed):** Run `.agents/skills/security-audit-versyxdesk/SKILL.md` (all four trust boundaries and §5 secret/path hygiene scan).
- **When UI, GPUI layout, Sandbox, MCP, REST API, or Host Card changed:** Run `.agents/skills/smoke-test-versyxdesk/SKILL.md` in an isolated temp data directory and non-default ports.
- **When visible client workbench or Host Card UI changed:** Refresh affected documentation screenshots under `docs/assets/` using `.agents/skills/capture-docs-screenshots/SKILL.md`.
- **When drafting user-facing release notes or updating `README.md` / `docs/MOBILE-RELEASE.md`:** Apply `content-formatting` for concise, scannable human copy.
