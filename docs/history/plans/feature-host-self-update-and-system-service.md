# VersyxDesk-Host Self-Update & SYSTEM Service Update Plan

## Goal

Bring first-class, SHA-256-verified self-updating to **`VersyxDesk-Host.exe`** across every deployment mode — **Standalone User Mode**, **`NT AUTHORITY\SYSTEM` Windows Service Mode**, and **Headless Admin CLI** — while preserving VersyxDesk's strict security boundaries (`%ProgramFiles%` binary isolation, `%ProgramData%\VersyxDesk-Host` ACL lock-down, zero arbitrary-path elevated writes, zero pre-auth metadata leakage) and surfacing stale-host visibility in **`VersyxDesk.exe`**.

Baseline workspace version on `develop`: **`v0.1.4`** ([Cargo.toml](../../../Cargo.toml#L9-L10)).

---

## Architecture Overview: SYSTEM Service Mode Update Flow

Updating a Windows Service running as `NT AUTHORITY\SYSTEM` has three subtleties that the desktop client (`VersyxDesk.exe`) does not face:

1. **Privilege & Trust Boundary:** The service binary lives in admin-only `%ProgramFiles%\VersyxDesk\VersyxDesk-Host.exe` and its state in `SYSTEM`/`Administrators`-only `%ProgramData%\VersyxDesk-Host`, whereas the interactive Host Card runs unelevated in the user's desktop session.
2. **Split-Process Locking (`ERROR_SHARING_VIOLATION`):** Even after stopping the Session-0 service supervisor and its Job-Object-bound Session-1 worker, the interactive Host Card (Process C) may itself be executing directly out of `%ProgramFiles%\VersyxDesk\VersyxDesk-Host.exe`. A naive `fs::copy` fails with `ERROR_SHARING_VIOLATION`; an NTFS atomic rename swap (`<exe>` → `<exe>.old`, `<exe>.new` → `<exe>`) succeeds even while Process C is running.
3. **Zero Remote-Lockout Guarantee:** Users frequently update a host *through* an active VersyxDesk session (where SYSTEM service mode renders the UAC Secure Desktop remotely). If the new service fails to boot, the updater must automatically roll back to the previous binary and restart the service so remote access is never lost.

```mermaid
sequenceDiagram
    actor User
    participant Card as "Host Card (Unelevated User Session)"
    participant GH as "GitHub Releases (Pinned HTTPS)"
    participant UAC as "Elevated --update-service (Admin)"
    participant SCM as "Windows SCM + Session-0 Supervisor"
    participant Worker as "Session-1 SYSTEM Worker (IPC + :4685)"

    Card->>GH: "Check releases/latest (UpdateTarget::Host + ETag)"
    GH-->>Card: "vX.Y.Z metadata + SHA256SUMS.txt URL"
    User->>Card: "Click Download & Update"
    Card->>GH: "Download SHA256SUMS.txt & VersyxDesk-Host.exe"
    Card->>Card: "Verify PE MZ + SHA-256 -> %LOCALAPPDATA%\\VersyxDesk-Host\\updates\\vX.Y.Z\\"
    User->>Card: "Click Install & Restart Service"
    Card->>UAC: "ShellExecuteExW(runas) trusted EXE --update-service --version X.Y.Z --staged <path> --expected-sha256 <hex>"
    User-->>UAC: "Approve UAC Prompt (also visible remotely via SYSTEM service)"
    UAC->>GH: "Independently fetch pinned HTTPS SHA256SUMS.txt for vX.Y.Z"
    UAC->>UAC: "Copy staged -> %ProgramFiles%\\VersyxDesk\\VersyxDesk-Host.exe.new & verify PE + SHA-256 (zero TOCTOU)"
    UAC->>SCM: "Stop VersyxDeskHost service (terminates Worker via Job Object)"
    UAC->>UAC: "Atomic rename: exe -> exe.old, exe.new -> exe"
    UAC->>SCM: "Refresh firewall/config & StartServiceW (verify RUNNING + IPC version)"
    alt "Start / health check fails"
        UAC->>UAC: "Rollback exe.old -> exe & restart previous service"
        UAC-->>Card: "Exit code 14 (rolled back)"
    else "Healthy"
        SCM->>Worker: "Spawn updated Session-1 worker (preserves ProgramData config & TLS cert)"
        UAC-->>Card: "Exit code 0 (success)"
        Card->>Card: "Relaunch updated Host Card (--post-update-wait-pid <pid>) & quit"
        SCM->>SCM: "SYSTEM supervisor deletes VersyxDesk-Host.exe.old once old Card exits"
    end
```

---

## Security & Trust Boundary Design

> [!IMPORTANT]
> Every elevated path enforces fail-closed security invariants so an unprivileged local process cannot escalate privileges or hijack the `SYSTEM` service binary:

1. **No Arbitrary Target or Output Paths:** `--update-service` always targets the hardcoded constant `service::service_install_exe_path()` (`%ProgramFiles%\VersyxDesk\VersyxDesk-Host.exe`) and writes diagnostics strictly to ACL-locked `%ProgramData%\VersyxDesk-Host\service.log`. Status is returned to the Host Card via structured process exit codes (`SEE_MASK_NOCLOSEPROCESS` + `GetExitCodeProcess`), eliminating arbitrary-file-overwrite attacks.
2. **Zero TOCTOU Across User → Admin Boundary:** `--update-service` rejects symlinks/NTFS junctions on both source and destination, copies `--staged` into admin-only `%ProgramFiles%\VersyxDesk\VersyxDesk-Host.exe.new` *first*, and validates the PE `MZ` header and constant-time SHA-256 on the admin-owned copy before stopping the service.
3. **Independent GitHub Re-Verification Inside Elevated Boundary (Env-Injection Proof):** Because Windows UAC (`ShellExecuteExW("runas")`) inherits the caller's environment variables, elevated `--update-service` **ignores `VERSYXDESK_UPDATE_URL`** and strictly fetches `https://github.com/versyxdigital/versyxdesk/releases/download/v<ver>/SHA256SUMS.txt` over pinned GitHub HTTPS hosts (`github.com` / `*.githubusercontent.com`, default port 443, no HTTPS→HTTP downgrade). Even if an attacker manipulated CLI flags and tricked a UAC click, any binary not published in the official release checksums is rejected.
4. **Anti-Downgrade Enforcement:** `--update-service` parses `<ver>` via `SemVer::parse`, rejects pre-releases, and rejects versions `<=` the currently installed version (unless `--install-service` is invoked directly by an admin).
5. **No Unsolicited Outbound Network From `SYSTEM`:** Neither `--service` nor `--session-worker` performs background update checks. Only the interactive Host Card (unelevated user session) or an explicit admin CLI command (`--check-update` / `--update-service`) contacts GitHub.
6. **Preserved Post-Auth Protocol Hygiene:** Host version reporting over Versyx Native v2 lives strictly in `AuthResultPayload` (post-HMAC mutual auth), never in pre-auth `ServerHelloPayload`.

---

## Proposed Changes

### Phase 1 — Core Updater Primitives (`crates/versyxdesk-core`)

#### [MODIFY] [updater.rs](../../../crates/versyxdesk-core/src/updater.rs)

* **Custom data-dir helpers** (so `versyxdesk-host` stages in `%LOCALAPPDATA%\VersyxDesk-Host\updates\` or `%ProgramData%\VersyxDesk-Host\updates\` instead of the desktop client's `%APPDATA%\VersyxDesk\`):
  * `download_and_verify_update_in_dir(release, target, data_dir, on_progress)`
  * `handle_startup_update_handoff_in_dir(data_dir: &Path) -> bool`
* **CLI-argument-preserving relaunch:**
  * `apply_staged_update_and_relaunch_with_args(staged, extra_args: &[OsString]) -> Result<(), String>` (existing `apply_staged_update_and_relaunch` delegates with `&[]`).
  * `relaunch_current_exe_with_wait_pid(exe_path: &Path, extra_args: &[OsString]) -> Result<(), String>` (used by Process C in SYSTEM Service mode when `%ProgramFiles%\VersyxDesk\VersyxDesk-Host.exe` was already swapped by the elevated updater and only needs relaunching).
* **Strict pinned-HTTPS tag checksum verifier (for elevated service updates):**
  * `fetch_official_release_sha256(version: &SemVer, target: UpdateTarget) -> Result<String, String>` — always uses official pinned GitHub HTTPS (`https://github.com/versyxdigital/versyxdesk/releases/download/v{version}/SHA256SUMS.txt`), ignoring `VERSYXDESK_UPDATE_URL`, plus `fetch_release_sha256_with_url(...)` for race-free unit/integration tests.
  * `check_for_official_update(target, current_version)` — pinned-GitHub-only variant for headless elevated `--update-service` CLI mode.
* **Resilient `.old` rotation & verified target swap:**
  * Expose `swap_executable_files_verified(target_exe, staged_exe, expected_sha256_hex) -> Result<PathBuf, String>` (copies into `<target>.new`, verifies PE + SHA-256 during copy, rotates `<target>.old` → `<target>.old.<uuid>` if an older `.old` is still mapped by a lingering tray card, and schedules `MoveFileExW(..., MOVEFILE_DELAY_UNTIL_REBOOT)` when elevated).
  * Expose `rollback_swapped_executable(target_exe, old_path) -> String` so `service.rs` can trigger rollback on post-swap service start failure.
  * Extend cleanup to `cleanup_old_executables_for(exe_path: &Path, retry: bool)` removing both `<exe>.old` and any `<exe>.old.*` leftovers safely (always rejecting symlinks/reparse points).

---

### Phase 2 — SYSTEM Service Updater, IPC Version & Host CLI (`crates/versyxdesk-host`)

#### [MODIFY] [ipc.rs](../../../crates/versyxdesk-host/src/ipc.rs)

* Add `#[serde(default)] pub host_version: String` to `HostSnapshot`, populated with `env!("CARGO_PKG_VERSION").to_string()` in `HostSnapshot::from_shared()`.
  * Backwards-compatible: older service workers (e.g., `v0.1.4`) omit the field and deserialize cleanly as `""`.

#### [MODIFY] [service.rs](../../../crates/versyxdesk-host/src/service.rs)

* **Structured update exit codes** (`pub mod update_exit`):
  * `0`: Success
  * `10`: Elevation required (`!is_elevated_admin()`)
  * `11`: Invalid arguments / invalid version / downgrade blocked / missing staged file
  * `12`: GitHub `SHA256SUMS.txt` or PE/SHA-256 verification failed (service untouched)
  * `13`: Service stop or atomic executable swap failed (rolled back if partial)
  * `14`: Updated service failed health check (`SERVICE_RUNNING` / worker startup) and was automatically rolled back to previous version
  * `15`: Update failed and automatic rollback also failed (logged to `service.log`)
* **Elevated launch + exit-code wait helper:**
  * `launch_elevated_exe_and_wait_sync(exe_path: &Path, args: String, timeout: Duration) -> Result<u32, ElevatedLaunchError>` using `ShellExecuteExW("runas")` with `SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI | SEE_MASK_NOCLOSEPROCESS` on a dedicated COM STA thread (`CoInitializeEx(COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE)`), waiting on `sei.hProcess` and returning `GetExitCodeProcess`.
* **Hardened `update_installed_service(...)`:**
  * Supports both:
    * **Staged mode** (`--update-service --version <ver> --staged <path> [--expected-sha256 <hex>]`): independently fetches official GitHub `SHA256SUMS.txt`, copies staged binary to `%ProgramFiles%\VersyxDesk\VersyxDesk-Host.exe.new` while verifying PE `MZ` + SHA-256, stops service, swaps atomically, refreshes firewall/ACL/SCM config, starts service, verifies health (`SERVICE_RUNNING` + IPC `host_version == target_ver` when an interactive console session exists), rolls back automatically on failure.
    * **Standalone CLI mode** (`--update-service` with no `--staged`): checks GitHub Releases for latest `UpdateTarget::Host`, downloads directly into admin-only `%ProgramData%\VersyxDesk-Host\updates\v<ver>\`, verifies, and executes the exact same atomic stop/swap/start/health-check/rollback pipeline.
* **Upgrade existing `install_and_start()`:**
  * Replace the raw `fs::copy(&current_exe, &install_exe)` loop ([service.rs](../../../crates/versyxdesk-host/src/service.rs#L510-L535)) with the atomic move-while-running swap so `--install-service` upgrades also succeed cleanly when a Host Card is running out of `%ProgramFiles%\VersyxDesk\VersyxDesk-Host.exe`.
* **Background `.old` cleanup in Session-0 supervisor:**
  * In `supervise_session_worker()`, run best-effort `updater::cleanup_old_executables_for(&current_exe, false)` on startup and after ~5s / ~30s so `%ProgramFiles%\VersyxDesk\VersyxDesk-Host.exe.old` is reliably removed as `SYSTEM` once the old unelevated Host Card exits.

#### [MODIFY] [main.rs](../../../crates/versyxdesk-host/src/main.rs)

* Add CLI flags:
  * `-V, --version` — prints `VersyxDesk-Host v<version>`
  * `--check-update` — checks GitHub Releases (`UpdateTarget::Host`) and prints current vs latest status
  * `--update-service` (with optional `--version <ver>`, `--staged <path>`, `--expected-sha256 <hex>`) — runs `service::update_installed_service(...)` and exits with the mapped exit code
  * `--post-update-wait-pid <pid>` — explicitly parsed and stripped from forwarded relaunch flags
* Call `updater::handle_startup_update_handoff_in_dir(&data_dir)` at startup (for standalone & Host Card modes, **before** probing IPC or binding port `4685`) and add brief `AddrInUse` retry (up to 3s, 20 × 150ms) when `is_post_update == true` — matching [versyxdesk-app/src/main.rs](../../../crates/versyxdesk-app/src/main.rs#L197-L225).
* Preserve safe standalone CLI flags (`--bind`, `--port`, `--fps`, `--monitor`, `--data-dir`, `--transfers-dir`, `--minimized`) into `HostLaunchContext` so standalone self-updates relaunch with the exact same configuration (never forwarding `--reset-token` or `--post-update-wait-pid`).
* Ensure a `tokio::runtime::Runtime` is passed into `ui::run_host_gui_service(...)` (lightweight 2-worker runtime) as well as `ui::run_host_gui_local(...)` (reusing `rt`) so `reqwest` / `updater` async calls never panic outside Tokio.

---

### Phase 3 — Host Card Update UX, Tray Menu & Preferences (`crates/versyxdesk-host`)

#### [NEW] `crates/versyxdesk-host/src/update_ui.rs`

* **User-private preferences** (`%LOCALAPPDATA%\VersyxDesk-Host\ui-prefs.json`, owner-only ACL, atomic write):
  * `check_on_launch: bool` (default `true`)
  * `skipped_version: Option<String>`
  * Kept separate from `%ProgramData%\VersyxDesk-Host\host.json` so unelevated Host Cards never touch service-locked files.
* **Update state machine** (`HostUpdateState` mirroring `versyxdesk-app`'s `UpdateUiState`):
  * `Idle`, `Checking`, `UpToDate`, `Available`, `Downloading`, `ReadyToInstall`, `Installing { stage_label }`, `Error`
* **Compact inline Update Overlay inside the 408×752 Host Card:**
  * Styled in the exact Versyx monochrome + emerald/amber/rose palette.
  * Shows version transition (`v0.1.4 → v0.1.5`), target mode (`SYSTEM Service` vs `Standalone`), scrollable release notes (strictly following GPUI Invariant #1: `.flex().flex_col().overflow_hidden()` around `.overflow_y_scrollbar()`), download progress bar, active-client disconnect warning if `snapshot.clients` is non-empty, UAC elevation note in Service mode, `Skip vX.Y.Z`, `View on GitHub ↗`, `Download & Save EXE…` fallback when in a Cargo checkout or read-only standalone folder.
* **All 4 Post-Download Apply Paths handled cleanly:**
  1. **SYSTEM Service Mode — Card running from `%ProgramFiles%\VersyxDesk\`:** Runs elevated `--update-service` (preferring trusted `%ProgramFiles%\VersyxDesk\VersyxDesk-Host.exe` if `service_version >= 0.1.5`, else `current_exe`), waits for exit code `0`, spawns updated `%ProgramFiles%\VersyxDesk\VersyxDesk-Host.exe --post-update-wait-pid <pid>` unelevated, shuts down tray, quits.
  2. **SYSTEM Service Mode — Card running from a separate portable EXE:** Runs elevated `--update-service` first; on exit code `0`, checks `check_install_eligibility(&current_exe)` and — if writable and not a Cargo checkout — also swaps the portable EXE in place via `apply_staged_update_and_relaunch_with_args` so both copies stay in sync.
  3. **Service/Card Version Mismatch (e.g., user ran a newer `VersyxDesk-Host.exe` while an older `v0.1.4` service was running):** Surfaces a compact amber banner (`"Service v0.1.4 · Card v0.1.5"`) with a 1-click **"Upgrade Service"** action invoking elevated `--install-service`.
  4. **Standalone Mode (`HostBackend::Local`):** Checks `current_install_eligibility()`; if `Supported`, cleanly tears down local listener (`shared.request_shutdown()`), calls `apply_staged_update_and_relaunch_with_args`, shuts down tray, and quits. Otherwise offers `Download & Save EXE…` via `cx.prompt_for_new_path` + `copy_verified_update_to_destination`.

#### [MODIFY] [ui.rs](../../../crates/versyxdesk-host/src/ui.rs) & [tray.rs](../../../crates/versyxdesk-host/src/tray.rs)

* **Titlebar:** Add subtle clickable mono version pill (`v0.1.4`) to the right of the drag region (outside `WindowControlArea::Drag` per Invariant #5) with an emerald notification dot when a non-skipped update is available.
* **Card body:** Show a compact 1-row update/mismatch banner when applicable (verify 408×752 layout fits without overflow/clipping).
* **Quiet background checks:** Run ~2s after launch (when `check_on_launch` is enabled and `!updater::startup_update_check_disabled()`) plus a 24-hour periodic re-check using cached `ETag` (`If-None-Match` → `304 Not Modified`, zero rate-limit burn for long-running tray hosts).
* **Post-update toast:** When `is_post_update == true`, show a confirmation toast (`"Updated VersyxDesk Host to vX.Y.Z"`).
* **Tray right-click menu (`tray.rs`):** Add `Check for Updates…` (dynamically changing to `Update Available (vX.Y.Z)…` when available), dispatching `TrayAction::OpenUpdates` which restores the Host Card window and opens the Update overlay.

---

### Phase 4 — Post-Auth Remote Host Version Visibility in Desktop App (`versyxdesk-core` + `versyxdesk-app`)

#### [MODIFY] [native_proto.rs](../../../crates/versyxdesk-core/src/desktop/native_proto.rs), [direct_native.rs](../../../crates/versyxdesk-core/src/desktop/direct_native.rs), [session_manager.rs](../../../crates/versyxdesk-core/src/desktop/session_manager.rs), [types.rs](../../../crates/versyxdesk-core/src/types.rs)

* Add `#[serde(default)] pub host_version: String` to post-auth `AuthResultPayload` (never in pre-auth `ServerHelloPayload`).
* Populate `host_version: env!("CARGO_PKG_VERSION").to_string()` in `versyxdesk-host/src/main.rs` on successful client auth.
* Carry `host_version: Option<String>` through `DirectNativeEvent::Ready` → `DesktopSession` → `SessionInfo` (also exposed in `/api/sessions` and MCP `list_sessions`).

#### [MODIFY] [controls_tab.rs](../../../crates/versyxdesk-app/src/sidebar/controls_tab.rs) (and/or [topbar.rs](../../../crates/versyxdesk-app/src/topbar.rs))

* For connected Versyx Native sessions where `host_version` is older than the desktop client (or empty, indicating a pre-`0.1.5` host) or older than the latest known GitHub Release:
  * Display a subtle amber info banner/badge in the session Controls tab: e.g., **`Host v0.1.4 · Update available`** with concise guidance (*"Open VersyxDesk Host on the remote PC to update, or run `VersyxDesk-Host.exe --update-service`"*).

---

## Explicitly Deferred (Optional Future Phase 5): Zero-Touch Remote Push Update

> [!NOTE]
> Triggering a `SYSTEM` service self-update **directly from the remote desktop app over Native v2** (without opening the Host Card or clicking UAC — e.g., while the remote PC is unattended at the Lock Screen) is **intentionally left out of Phases 1–4** by default.

* **Why:** Allowing a Native v2 client to cause `NT AUTHORITY\SYSTEM` to download and swap executables remotely expands the trust boundary of the Access Token.
* **How it would work if desired later:** Opt-in host-side flag (`allow_remote_updates: false` by default), where the Session-0 supervisor spawns a detached `SYSTEM` `--update-service` helper *outside* the worker's Job Object that downloads **strictly from pinned official GitHub Releases + `SHA256SUMS.txt`** (never accepting binaries uploaded by the client).

---

## Verification Plan

### Automated Tests (`cargo test --locked --workspace` & `cargo clippy --locked --workspace --all-targets -- -D warnings`)

1. **`versyxdesk-core` unit & integration tests (`updater.rs` + `engine_tests.rs`):**
   * `UpdateTarget::Host` check/download/verify end-to-end against local mock HTTP server (`check_for_update_with_endpoint`, `download_and_verify_update_to_dir`).
   * `fetch_release_sha256_with_url` checksum parsing, redirect-downgrade rejection, and tag canonicalization.
   * `swap_executable_files_verified`:
     * Normal atomic swap + rollback on simulated promotion failure.
     * Locked `.old` file handling (rotates to `.old.<uuid>` and cleans up via `cleanup_old_executables_for`).
     * Symlink / NTFS junction rejection on staged, `.new`, `.old`, and target paths.
   * `relaunch_args` sanitization (preserves safe flags, strips `--post-update-wait-pid` and `--reset-token`).
   * Native v2 `AuthResultPayload` backward-compatibility tests (missing `hostVersion` deserializes as `""`; present `hostVersion` round-trips cleanly; pre-auth `ServerHelloPayload` never contains `host_version`).
2. **`versyxdesk-host` unit tests (`service.rs`, `ipc.rs`, `ui.rs`, `update_ui.rs`):**
   * `HostSnapshot` backward-compatibility when `hostVersion` is absent.
   * `format_update_service_args(...)` Windows `CommandLineToArgvW` quoting & trailing-backslash edge cases.
   * Exit code → user error message mapping (`10..=15`).
   * `ui-prefs.json` atomic save/load + `skipped_version` suppression logic.
   * Anti-downgrade SemVer guard tests.

### Live Isolated Smoke Tests (Windows 11)

1. **Standalone Host Card QA (isolated `--bind 127.0.0.1 --port 14685 --data-dir %TEMP%\vxd-host-qa` + local mock release server via `VERSYXDESK_UPDATE_URL`):**
   * Verify quiet launch check, titlebar version pill + emerald indicator dot, tray menu `Update Available` item, inline Update overlay layout inside 408×752 (zero overflow/clipping), progress bar, `Download & Save EXE…` in Cargo checkout, and in-place self-update + relaunch from a copied non-checkout temp folder (`%TEMP%\vxd-standalone-bin\VersyxDesk-Host.exe`).
2. **SYSTEM Service Mode QA (elevated test on local Windows 11 machine):**
   * Install `VersyxDeskHost` service from `%ProgramFiles%\VersyxDesk\VersyxDesk-Host.exe`.
   * Launch Host Card **directly from `%ProgramFiles%\VersyxDesk\VersyxDesk-Host.exe`** (verifying the locked-image move-while-running path!) AND from a separate portable folder (verifying dual-binary sync!).
   * Verify UAC prompt targets `%ProgramFiles%\VersyxDesk\VersyxDesk-Host.exe`, service stops/swaps/restarts with preserved `%ProgramData%\VersyxDesk-Host\host.json` & TLS cert, Host Card relaunches to the new version, and `VersyxDesk-Host.exe.old` is automatically deleted by `SYSTEM`.
3. **Desktop Client Stale-Host Notice QA:**
   * Connect `VersyxDesk.exe` (isolated `VERSYXDESK_DATA_DIR` + `VERSYXDESK_PORT=4690`) to a loopback `VersyxDesk-Host.exe` and verify `host_version` appears in `/api/sessions` and stale-host notice renders cleanly in the Controls tab when versions differ.
