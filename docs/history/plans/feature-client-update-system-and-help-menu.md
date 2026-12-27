# Implementation Plan: VersyxDesk Client Update System & Titlebar Help Menu

This plan adds user-controlled GitHub Release update checking and SHA-256 verified in-place updating to **VersyxDesk (`VersyxDesk.exe`)**, backed by a shared update engine in `versyxdesk-core` so `VersyxDesk-Host.exe` can reuse it cleanly in a future iteration.

> [!IMPORTANT]
> **Core Principle — Never Automatic:** Updates are **never** downloaded or installed automatically. Startup checks run quietly in the background and only show a subtle indicator dot on the Help (`?`) button and a badge inside the Help dropdown. Every download, checksum verification, skip decision, and install/restart is explicitly initiated by the user.

---

## Architecture Overview

```mermaid
flowchart LR
    GH["GitHub Releases API<br/>(versyxdigital/versyxdesk)"] -->|"HTTPS + ETag<br/>(Check on launch / manual)"| Core["versyxdesk-core::updater<br/>SemVer · Allowlist · SHA-256 · Swap"]
    Core -->|"UpdateState & progress"| App["versyxdesk-app (GPUI)"]
    App --> TopBar["TopBar Help (? ▾)<br/>Active bg only when open<br/>Subtle emerald dot when update ready"]
    TopBar --> Menu["Help Dropdown<br/>• About VersyxDesk (Soon)<br/>• Check for updates / Update available<br/>• Version footer"]
    Menu --> Modal["Update Modal<br/>Markdown release notes · SHA-256 progress<br/>Skip / Not Now / Download & Restart"]
    Modal -->|"User clicks Install & Restart"| Swap["Atomic Rename-Swap<br/>VersyxDesk.exe → .old<br/>verified .new → VersyxDesk.exe<br/>Spawn new PID + cx.quit()"]
```

---

## Proposed Changes

### 1. Shared Update Engine (`crates/versyxdesk-core`)

Create a pure-Rust, zero-new-dependency update engine in `versyxdesk-core` (reusing existing `reqwest`, `sha2`, `subtle`, `url`, `serde`, `tokio`, and `windows` workspace crates).

#### [NEW] [updater.rs](../../../crates/versyxdesk-core/src/updater.rs)
- **Target Abstraction (`UpdateTarget`)**:
  - `UpdateTarget::Client` (`"VersyxDesk.exe"`), `UpdateTarget::Host` (`"VersyxDesk-Host.exe"`), `UpdateTarget::Server` (`"VersyxDesk-Server.exe"`).
  - Requires **both** the matching binary asset and `SHA256SUMS.txt` on the GitHub release before reporting an update as installable.
- **SemVer 2.0.0 Parser & Comparator (`SemVer`)**:
  - Parses optional `v` prefix, `major.minor.patch`, optional `-prerelease`, and ignores `+build` metadata.
  - Compares versions accurately (`0.10.0 > 0.2.0`, `0.1.3 > 0.1.3-rc.1`).
  - Ignores GitHub `draft: true` and `prerelease: true` releases.
- **Strict Network & Redirect Security**:
  - Queries `https://api.github.com/repos/versyxdigital/versyxdesk/releases/latest` with `User-Agent: VersyxDesk/<version>`, `Accept: application/vnd.github+json`, and `X-GitHub-Api-Version: 2022-11-28`.
  - Supports conditional `If-None-Match` (`ETag`) caching to stay well within GitHub's unauthenticated API rate limits, plus clean handling of HTTP `403`/`429` rate limits and `404` (no releases).
  - Enforces a custom `reqwest::redirect::Policy` validating **every** request and redirect hop against HTTPS + strict GitHub domain allowlist (`api.github.com`, `github.com`, `objects.githubusercontent.com`, `release-assets.githubusercontent.com`, or subdomain of `.githubusercontent.com`).
  - Supports `VERSYXDESK_UPDATE_URL` (restricted to loopback `http://127.0.0.1` / `http://localhost` for isolated local testing) and `VERSYXDESK_DISABLE_STARTUP_UPDATE_CHECK=1`.
- **Streaming Download & Mandatory SHA-256 Verification**:
  - Stages downloads in `<data_dir>\updates\v<version>\` with `restrict_path_to_owner(...)` applied.
  - Downloads `SHA256SUMS.txt` (64 KB cap), parses `<64-hex>  <filename>` entries (LF/CRLF), and requires a valid entry for `target.asset_name()`.
  - Streams binary to `VersyxDesk.exe.part` (256 MB cap) while updating a live `Sha256` hasher and publishing `DownloadProgress` (`downloaded_bytes`, `total_bytes`, `stage`) via a callback / channel.
  - Verifies Windows PE magic (`b"MZ"`) and constant-time SHA-256 match (`subtle::ConstantTimeEq`) before atomically renaming `.part` → `VersyxDesk.exe` in the staging directory. Removes `.part` on any error or cancellation.
- **Install Eligibility & Scriptless Windows Rename-Swap**:
  - `check_install_eligibility(exe_path)`:
    - `Supported { exe_path }` — writable installed/portable location.
    - `CargoCheckout { exe_path }` — detects Cargo workspace `target/` build directory (same check as `config::resolve_data_dir()`), preventing accidental overwrite of developer builds.
    - `ReadOnlyDirectory { exe_path }` — detects write-protected folders (e.g. `C:\Program Files\VersyxDesk\`), cleanly falling back to **Save Verified EXE…** / **Open GitHub Release**.
  - `apply_staged_update_and_relaunch(staged_exe, expected_sha256)`:
    1. Re-verifies staged file SHA-256 immediately prior to swap (TOCTOU defense).
    2. Copies staged exe to `<exe_dir>\VersyxDesk.exe.new` (same NTFS volume) and flushes.
    3. Removes any stale `<exe_dir>\VersyxDesk.exe.old`.
    4. Renames running `<exe_dir>\VersyxDesk.exe` → `<exe_dir>\VersyxDesk.exe.old` (permitted on Windows for running executables).
    5. Renames `<exe_dir>\VersyxDesk.exe.new` → `<exe_dir>\VersyxDesk.exe` (on failure, immediately rolls back `.old` → `.exe`).
    6. Spawns the new `<exe_dir>\VersyxDesk.exe --post-update-wait-pid <current_pid>` directly via `std::process::Command` (zero PowerShell/batch scripts, zero console flash). On spawn failure, rolls back `.old` → `.exe`.
  - `handle_startup_update_handoff()` (called at the top of `versyxdesk-app`'s `main()` before binding port `4680`):
    - If `--post-update-wait-pid <pid>` is passed, waits for parent exit via Win32 `OpenProcess(SYNCHRONIZE)` + `WaitForSingleObject` (up to 10s timeout) so port `4680` and the `.old` file handle are cleanly released.
    - Deletes **only** `<current_exe>.old` derived strictly from `std::env::current_exe()` (never accepts an arbitrary delete path from CLI flags!), with brief retries in case Windows Defender holds a transient scan lock, and prunes stale staging folders in `<data_dir>\updates\`.
    - Also performs best-effort cleanup of `<current_exe>.old` on normal startups.

#### [MODIFY] [lib.rs](../../../crates/versyxdesk-core/src/lib.rs)
- Export `pub mod updater;`.

#### [MODIFY] [types.rs](../../../crates/versyxdesk-core/src/types.rs) & [config.rs](../../../crates/versyxdesk-core/src/store/config.rs)
- Add backwards-compatible `UpdatePreferences` (`#[serde(default)]` on `AppConfig` and `SanitizedConfig`):
  - `check_on_launch: bool` (default `true`)
  - `skipped_version: Option<String>` (default `None`)
- Add `ConfigStore::get_update_preferences()` and `ConfigStore::set_skipped_update_version(Option<String>)`.

---

### 2. CI Release Workflow Hardening (`.github/workflows`)

#### [MODIFY] [release.yml](../../../.github/workflows/release.yml)
- Create the GitHub Release with `--draft` while uploading `VersyxDesk.exe`, `VersyxDesk-Host.exe`, `VersyxDesk-Server.exe`, and `SHA256SUMS.txt`, then immediately publish via `gh release edit $tag --draft=false`.
- Prevents any race condition where an existing client checks `/releases/latest` while assets are still uploading.

---

### 3. Client Icons, Titlebar Help Menu & Update Modal (`crates/versyxdesk-app`)

#### [NEW] Custom Lucide Icons & Asset Wrapper
- [assets/icons/circle-help.svg](../../../crates/versyxdesk-app/assets/icons/circle-help.svg) (Lucide `circle-help`, 24×24, `stroke="currentColor"`, `stroke-width="2"`)
- [assets/icons/refresh-cw.svg](../../../crates/versyxdesk-app/assets/icons/refresh-cw.svg) (Lucide `refresh-cw`)
- [assets/icons/download.svg](../../../crates/versyxdesk-app/assets/icons/download.svg) (Lucide `download`)
- [assets.rs](../../../crates/versyxdesk-app/src/assets.rs): Defines `VersyxAssets` (`gpui::AssetSource` delegating fallback icons to `gpui_component_assets::Assets`) and `VersyxIcon` (`gpui_component::IconNamed`).

#### [MODIFY] [main.rs](../../../crates/versyxdesk-app/src/main.rs)
- Register `mod assets;` and `mod update_modal;`.
- Call `versyxdesk_core::updater::handle_startup_update_handoff()` at startup **before** `start_server(&host, port, None)` so restarted updated builds cleanly inherit port `4680` and delete `.old`.
- Switch `.with_assets(gpui_component_assets::Assets)` to `.with_assets(assets::VersyxAssets)`.
- Mount `.when_some(update_modal::render_update_modal(self, window, cx), |root, modal| root.child(modal))` alongside `host_modal` and `dvr_zoom_modal`.

#### [MODIFY] [topbar.rs](../../../crates/versyxdesk-app/src/topbar.rs)
- **Help (`? ▾`) Titlebar Button**:
  - Placed in the Right Command Bar directly to the right of `AI` (`tb-ai-sidebar`) and left of the vertical separator + native Windows 11 caption controls (`–`, `□`, `×`), outside all `WindowControlArea::Drag` spacers.
  - Visible in both Mission Control and live remote desktop sessions.
  - Uses `Icon::new(VersyxIcon::CircleHelp)` + subtle `Icon::new(IconName::ChevronDown)`.
  - **Background behavior**: Transparent at rest (`rgba(0x00000000)`), subtle hover wash (`theme::bg_hover()`), and active filled background (`theme::bg_selected()`) **only when `wb.help_popover_open` is `true`**.
  - **Subtle Update Indicator Dot**: When a newer un-skipped version is available (or verified and waiting to install), renders a crisp `6px` emerald dot (`theme::signal_live()`) with a `1px` `bg_topbar()` ring on the top-right corner of the `circle-help` icon.
- **Help Dropdown Popover** (rendered in `render_topbar_popovers` with click-away / right-click / Escape dismissal):
  - Right-aligned directly under the `? ▾` button (`bg_topbar()`, `border_hairline()`, `RADIUS_MD`, `shadow_lg()`).
  - Row 1 — **`About VersyxDesk`** placeholder: `IconName::Info` + `"About VersyxDesk"` + subtle muted `"Soon"` mono caption (disabled / non-interactive placeholder preserving the exact layout slot for the future Help sidebar).
  - Row 2 — **`Check for updates`**:
    - Default / up-to-date: `VersyxIcon::RefreshCw` + `"Check for updates"`.
    - Checking: `IconName::LoaderCircle` + `"Checking for updates…"`.
    - Update available (un-skipped): `VersyxIcon::Download` + `"Update available"` + emerald mono pill `vX.Y.Z`.
    - Ready to restart: `IconName::CircleCheck` + `"Restart to update"` + emerald mono pill `vX.Y.Z`.
    - Clicking closes the Help dropdown and opens the Update Modal (automatically starting a fresh check if idle/up-to-date/errored, or displaying the already-discovered/staged release immediately).
  - Subtle `1px` divider + compact mono footer showing current version (`v0.1.2`) and status.

#### [NEW] [update_modal.rs](../../../crates/versyxdesk-app/src/update_modal.rs)
- Follows Versyx Digital monochrome dark-chrome modal design (`host_modal.rs` conventions) and all GPUI/Taffy layout invariants (`.flex().flex_col().overflow_hidden()` wrapping `.overflow_y_scrollbar()` for release notes).
- Renders clean, distinct views for every update lifecycle state:
  - **Checking**: Spinner + status text.
  - **Up to Date**: Emerald check badge, current version, **Check Again**, **GitHub Releases ↗**, **Close**.
  - **Update Available**:
    - Version transition header (`v0.1.2 → v0.1.3`), published date, asset size.
    - Scrollable GitHub Markdown release notes rendered via `markdown::render_markdown(...)`.
    - Non-blocking warning banner if active remote sessions / AI runs are open, or if running from a Cargo checkout / read-only folder.
    - Explicit user actions: **Skip vX.Y.Z**, **View on GitHub ↗**, **Not Now**, and **Download & Update** (or **Save Verified EXE…** when in-place swap is unavailable).
  - **Downloading & Verifying**: Stage label, byte count, monochrome progress bar, **Cancel** button.
  - **Verified & Ready**: Emerald SHA-256 verification confirmation (short hash preview), **Later**, and **Install & Restart Now**.
  - **Installing**: Status spinner while rename-swap & relaunch executes.
  - **Error**: Rose error panel with actionable message, **Retry**, **GitHub Releases ↗**, **Close**.

#### [MODIFY] [state.rs](../../../crates/versyxdesk-app/src/state.rs) & [markdown.rs](../../../crates/versyxdesk-app/src/markdown.rs)
- Add `UpdateUiState` enum, `help_popover_open: bool`, `update_modal_open: bool`, `update_etag: Option<String>`, and `update_task_abort` handle to `VersyxDeskWorkbench`.
- Wire `help_popover_open` and `update_modal_open` into `has_active_overlay()`, `dismiss_active_overlay()`, `close_topbar_popovers()`, and `focus_viewport()` (releasing held remote modifiers when opened).
- Kick off a quiet background update check ~1.5s after launch in `VersyxDeskWorkbench::new(...)` (respecting `check_on_launch` and `VERSYXDESK_DISABLE_STARTUP_UPDATE_CHECK`, never popping modals or error toasts on launch failures).
- Implement `check_for_updates(manual: bool)`, `start_update_download()`, `cancel_update_download()`, `save_verified_update_as()`, `install_staged_update_and_restart()`, and `skip_available_update()`.
  - On `install_staged_update_and_restart()`: cleanly stops any active agent run, detaches/closes active sessions, performs `apply_staged_update_and_relaunch(...)`, and on success calls `cx.quit()` so `main()` shuts down the embedded HTTP/MCP server cleanly.
- **Markdown link safety hardening (`markdown.rs`)**: Ensure `cx.open_url(url)` only opens `https://` or `http://` URLs when rendering release notes (and AI markdown responses).

#### [MODIFY] [docs/ARCHITECTURE.md](../../../docs/ARCHITECTURE.md)
- Document `VERSYXDESK_UPDATE_URL` and `VERSYXDESK_DISABLE_STARTUP_UPDATE_CHECK` alongside existing environment variables.

---

## Verification Plan

### Automated Tests (`cargo test --locked --workspace` & `cargo clippy --locked --workspace --all-targets -- -D warnings`)
1. **SemVer parsing & comparison**: Standard versions, `v` prefix, multi-digit components (`0.10.0 > 0.2.0`), pre-release precedence, malformed input rejection.
2. **`SHA256SUMS.txt` parser**: Multiple entries, LF/CRLF, case-insensitive hex, missing target binary, invalid hash length rejection.
3. **Network & redirect allowlist**: Accepts `api.github.com`, `github.com`, `objects.githubusercontent.com`, `release-assets.githubusercontent.com`; rejects `http://`, lookalike hosts (`github.com.evil.com`, `evilgithub.com`), and disallowed redirect hops.
4. **End-to-end local mock GitHub Release server test (Axum on `127.0.0.1:0`)**:
   - `UpToDate` when latest tag matches current version.
   - `UpdateAvailable` when newer tag has both `VersyxDesk.exe` and `SHA256SUMS.txt`.
   - Incomplete release (missing `SHA256SUMS.txt` or `VersyxDesk.exe`) not falsely offered.
   - `ETag` / `304 Not Modified` caching and `403` rate-limit handling.
   - `download_and_verify_update` succeeds for valid PE (`MZ` header) with matching SHA-256, and fails + deletes `.part` on SHA-256 mismatch or non-PE payload.
5. **Rename-swap & rollback test** (in isolated temp directory):
   - Verifies `.exe` → `.old` and `.new` → `.exe` swap, `.old` cleanup, and atomic rollback when replacement fails.
6. **Config backwards compatibility**:
   - Loading a legacy `config.json` without `updates` defaults cleanly; persisting/clearing `skippedVersion` round-trips atomically.

### Isolated Live UI & End-to-End Smoke Verification
- Launch `versyxdesk` in an isolated temp data directory (`VERSYXDESK_DATA_DIR`, `VERSYXDESK_PORT=4690`) pointed at a local mock GitHub release server (`VERSYXDESK_UPDATE_URL=http://127.0.0.1:<mock_port>/latest`):
  - Verify Help (`? ▾`) icon sits to the right of `AI` and left of caption controls, transparent at rest, active background **only** when dropdown is open.
  - Verify emerald indicator dot appears on `?` after silent launch check detects a mock newer release, with zero modal popup.
  - Verify Help dropdown shows `About VersyxDesk` (`Soon`) + `Update available (v9.9.9)` + version footer; verify click-away and `Esc` dismissal.
  - Verify Update modal renders Markdown release notes cleanly with scrollable body (no Taffy collapse), downloads & verifies mock PE checksum with live progress bar, shows Cargo-checkout safety notice when running from `target/`, and test full rename-swap + relaunch on a copied standalone exe in `%TEMP%`!
