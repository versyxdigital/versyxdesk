# Milestone 15 Implementation Plan — Integrated Remote Shell & Advanced File Management (`v0.1.28`)

## Goal Description

Deliver both Milestone 15 roadmap items from [docs/ROADMAP.md](../../../docs/ROADMAP.md) across `versyxdesk-core`, `versyxdesk-host`, and `versyxdesk-app`:

1. **Opt-In Integrated Remote Shell (ConPTY over Native v2 TLS 1.3):**
   Multiplex an opt-in (`allow_remote_shell`, default `false`) interactive Windows ConPTY PowerShell/CMD terminal drawer directly over the existing Versyx Native v2 TLS 1.3 tunnel — letting operators run quick commands, check services, or tail logs without disturbing the active GUI session or configuring OpenSSH.
2. **Recursive Folder Transfers, Resumable Chunked Sync & Opt-In Remote File Browser:**
   Extend chunked Native v2 file transfers (`<= 2 GiB`) with recursive folder streaming, automatic resume across network blips (aligned `256 KiB` offset + prefix & full-file SHA-256 verification), and an opt-in (`allow_file_browser`, default `false`) Remote File Browser for navigating host directories while preserving strict reparse-point/junction safety and `SYSTEM` user impersonation.

> [!IMPORTANT]
> **Security & Trust Boundary Guarantees**
> - Both `allow_remote_shell` and `allow_file_browser` are strictly **opt-in** (`default = false` in `host.json`), **human-only** (never exposed via MCP or autonomous AI tools), and **Owner-scoped** (`TokenPermissions::owner()` only; unconditionally blocked for `TokenRole::AiAgent`, `ViewOnly`, `SupportGuest`, and default `Custom` tokens).
> - In Windows `SYSTEM` service mode, both ConPTY process creation (`WTSQueryUserToken` + `CreateEnvironmentBlock` + `CreateProcessAsUserW`) and Remote File Browser I/O (`ActiveUserImpersonationGuard`) **fail closed** if no interactive user is signed in — never spawning a `NT AUTHORITY\SYSTEM` shell or browsing/writing arbitrary user paths as `SYSTEM`.
> - Every active ConPTY process is bound to a dedicated `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` Job Object so closing the shell, disconnecting the client, or toggling `allow_remote_shell` off terminates the entire child process tree cleanly.
> - Every file browser path and recursive relative subpath enforces UNC/device-path blocking, reserved Windows device name rejection, and `validate_dir_chain_no_disallowed_reparse` / `GetFinalPathNameByHandleW` verification (while preserving Windows 11 OneDrive `IO_REPARSE_TAG_CLOUD*` compatibility).

---

## Architecture Overview

```mermaid
flowchart LR
    subgraph Client["versyxdesk-app (GPUI)"]
        SD["Remote Shell Drawer<br/>(Focus-isolated VT100/ANSI)"]
        FB["Remote File Browser &<br/>Folder/Resume Controls"]
    end

    subgraph Core["versyxdesk-core"]
        EMU["terminal_emu.rs<br/>(Pure-Rust VT100/CSI/OSC)"]
        SM["DesktopSession<br/>(Shell mux, Folder batches,<br/>Auto-Resume on reconnect)"]
        DN["DirectNativeHandle<br/>(TLS 1.3 · 0x3B..0x3D / 0x49..0x4B)"]
    end

    subgraph Host["versyxdesk-host (Standalone / SYSTEM Service)"]
        SH["shell.rs (ConPTY + Job Object)<br/>WTSQueryUserToken + CreateProcessAsUserW"]
        HFB["file_browser.rs + Resumable Transfer Engine<br/>Impersonation + Reparse Guards + .vxd-resume-*.part"]
        POL["Host Card Settings & IPC<br/>allow_remote_shell / allow_file_browser (default false)"]
    end

    SD --> EMU
    SD --> SM
    FB --> SM
    SM --> DN
    DN <-->|"TLS 1.3 Multiplexed<br/>ctrl > audio > frame > shell > bulk"| SH
    DN <-->|"TLS 1.3 Multiplexed"| HFB
    POL -.-> SH
    POL -.-> HFB
```

### Wire Protocol Additions (Zero Legacy Regression)

All new tags sit in unused ranges and are strictly capability-gated via `ClientAuthPayload` (`remote_shell_capable`, `file_browser_capable`) and `AuthResultPayload` (`remote_shell_supported`, `remote_shell_allowed`, `file_browser_supported`, `file_browser_allowed`):

| Tag | Name | Direction | Limit | Summary |
| :--- | :--- | :--- | :--- | :--- |
| `0x3B` | `ShellControl` | Client → Host | `1 KiB` JSON | `Open { shellId, kind, cols, rows, initialCwd? }` \| `Resize { shellId, cols, rows }` \| `Close { shellId }` |
| `0x3C` | `ShellInput` | Client → Host | `16 KiB` Binary | `shell_id: u32 BE` + raw UTF-8/VT input bytes |
| `0x3D` | `FileBrowserRequest` | Client → Host | `4 KiB` JSON | `ListRoots` \| `ListDir` \| `WalkFolder` (paginated) \| `CreateDir` \| `Rename` \| `Delete` |
| `0x49` | `ShellOutput` | Host → Client | `16 KiB` Binary | `shell_id: u32 BE` + raw ConPTY UTF-8/VT output bytes (priority below video, above bulk) |
| `0x4A` | `ShellEvent` | Host → Client | `1 KiB` JSON | `Opened` \| `Exited` (FIFO behind final output) \| `Error` \| `PolicyChanged` |
| `0x4B` | `FileBrowserResponse` | Host → Client | `128 KiB` JSON | Directory entries, Quick Places/drives, paginated `WalkFolder` manifest, or unsolicited policy broadcast (`requestId: 0`) |

Backward-compatible optional JSON fields on existing `0x2E FileTransferBegin` (limit `4 KiB`) and `0x1F FileTransferEvent`:
- `0x2E`: `relativePath`, `remoteDir`, `resumeKey`, `resumeOffset`, `resumePrefixSha256` (never sent to `<= v0.1.27` hosts).
- `0x1F`: `resumeOffset`, `resumePrefixSha256`.

---

## Phased Execution Plan

Each phase ends with strict verification (`cargo check`, `cargo clippy -D warnings`, `cargo test`) followed by a fresh subagent review using `/review-versyxdesk-pr`, fixing all blockers, warnings, suggestions, and nits until verified clean.

### Phase 1 — Native v2 Protocol Extensions, Path/Resume Helpers & Pure-Rust VT100 Terminal Emulator (`versyxdesk-core`)

#### [MODIFY] [native_proto.rs](../../../crates/versyxdesk-core/src/desktop/native_proto.rs)
- Add tags `0x3B`, `0x3C`, `0x3D`, `0x49`, `0x4A`, `0x4B` and payload structs/enums (`RemoteShellKind`, `ShellControlPayload`, `ShellIoPayload`, `ShellEventPayload`, `FileBrowserOp`, `FileBrowserRequestPayload`, `FileBrowserResponsePayload`, `RemoteBrowseRoot`, `RemoteBrowseEntry`, `RemoteWalkFileEntry`).
- Add capability flags to `ClientAuthPayload` / `AuthResultPayload` and `allow_remote_shell` / `allow_file_browser` to `TokenPermissions` (`true` only on `TokenPermissions::owner()`).
- Add optional resumable/folder fields to `FileTransferBeginPayload` and `FileTransferEventPayload` (`MAX_FILE_TRANSFER_BEGIN_BYTES = 4 KiB`).
- Add `sanitize_native_relative_path`, `sanitize_remote_browse_path`, `validate_opened_regular_file_under_base_dir`, `align_resume_offset`, `compute_upload_resume_key`, `compute_download_resume_key`.
- Avoid `Vec::with_capacity(untrusted.len())` on untrusted network data (CodeQL hygiene).

#### [NEW] [terminal_emu.rs](../../../crates/versyxdesk-core/src/desktop/terminal_emu.rs)
- Pure-Rust VT100/ANSI/CSI/OSC screen buffer with bounded `2,000`-line scrollback ring, alternate screen buffer (`1049h/l`), streaming UTF-8 decoder across chunk boundaries, SGR 16/256/24-bit color attributes, styled row run extraction, copy-text extraction, and `encode_keystroke_to_vt(...)`.

#### [MODIFY] [desktop/mod.rs](../../../crates/versyxdesk-core/src/desktop/mod.rs) & [types.rs](../../../crates/versyxdesk-core/src/types.rs)
- Wire and re-export new protocol and terminal types plus `FileTransferState::Paused` and folder batch / resume progress fields.

---

### Phase 2 — Host Agent ConPTY Shell, Resumable Sync, Recursive Folders & File Browser (`versyxdesk-host`)

#### [MODIFY] [versyxdesk-host/Cargo.toml](../../../crates/versyxdesk-host/Cargo.toml)
- Ensure `Win32_System_Environment` is enabled in `windows` features for `CreateEnvironmentBlock` / `DestroyEnvironmentBlock`.

#### [NEW] [shell.rs](../../../crates/versyxdesk-host/src/shell.rs)
- Windows ConPTY (`CreatePseudoConsole` / `ResizePseudoConsole` / `ClosePseudoConsole`) with allowlisted shells (`PowerShell`, `WindowsPowerShell`, `Cmd`), dedicated `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` Job Object, `WTSQueryUserToken` + `CreateEnvironmentBlock` + `CreateProcessAsUserW` in `SYSTEM` mode (fail-closed if no interactive user is signed in), per-client (`2`) and global (`4`) caps, `0.0%` idle CPU, and clean teardown on close/disconnect/policy disable.

#### [NEW] [file_browser.rs](../../../crates/versyxdesk-host/src/file_browser.rs)
- Host directory roots (drives + active user Quick Places), `ListDir`, paginated `WalkFolder` (`<= 2,000` files, depth `<= 16`, `<= 4 GiB`), `CreateDir`, `Rename`, and protected `Delete`, running strictly under `ActiveUserImpersonationGuard` with reparse/junction/UNC/device-path protection.

#### [MODIFY] [versyxdesk-host/src/main.rs](../../../crates/versyxdesk-host/src/main.rs), [desktop_switch.rs](../../../crates/versyxdesk-host/src/desktop_switch.rs), [ipc.rs](../../../crates/versyxdesk-host/src/ipc.rs), [audit.rs](../../../crates/versyxdesk-host/src/audit.rs), [ui.rs](../../../crates/versyxdesk-host/src/ui.rs)
- Persist `allow_remote_shell` and `allow_file_browser` (both default `false`), CLI flags, IPC `PermissionKind::{RemoteShell, FileBrowser}`, `HostSnapshot` fields, Host Card Settings toggles + `service_lacks_m15_ipc()`, audit logging of shell session starts (zero command/output logging), 6th outbound priority tier `shell_out_tx` below `frame_tx` and above `bulk_tx`, and resumable + recursive-subpath + `remote_dir` upgrades to `start_host_chunked_upload` / `start_host_chunked_download`.

---

### Phase 3 — Core Client Engine: Multiplexed Shell, Resumable Auto-Sync & File Browser (`versyxdesk-core`)

#### [MODIFY] [direct_native.rs](../../../crates/versyxdesk-core/src/desktop/direct_native.rs)
- Negotiate `remote_shell_capable` and `file_browser_capable`, add `ShellControl`/`ShellInput`/`FileBrowserRequest` outbound paths, `ShellOutput`/`ShellEvent`/`FileBrowserResponse` dispatch, and strict legacy-host guards.

#### [MODIFY] [session_manager.rs](../../../crates/versyxdesk-core/src/desktop/session_manager.rs) & [engine_tests.rs](../../../crates/versyxdesk-core/tests/engine_tests.rs)
- Wire Remote Shell session channels, Remote File Browser operations, recursive folder upload/download batches (`upload_folder_from_path`, `start_remote_folder_pull`, `cancel_transfer_batch`), and automatic resumable chunked sync (`.vxd-resume-*.part` retention on disconnect, offset + prefix SHA-256 verification, auto-resume on reconnect up to `5` attempts, manual resume/cancel).
- Add end-to-end tests covering protocol roundtrips, mid-transfer reconnect resume, prefix-hash mismatch recovery, recursive folder sync, and policy enforcement.

---

### Phase 4 — GPUI Desktop Workbench: ConPTY Terminal Drawer, Remote File Browser & Folder/Resume UI (`versyxdesk-app`)

#### [NEW] [shell_drawer.rs](../../../crates/versyxdesk-app/src/shell_drawer.rs)
- Focus-isolated docked bottom ConPTY terminal drawer with PowerShell/CMD tabs, `Geist Mono` ANSI color runs, block cursor, scrollback wheel browsing, copy/paste (`Ctrl+Shift+C` / `Ctrl+Shift+V`), compact/expanded heights, dynamic resize, and opt-in host guidance when disabled.

#### [NEW] [file_browser.rs](../../../crates/versyxdesk-app/src/file_browser.rs)
- Opt-in Remote File Browser modal/overlay with Quick Places + Drive Roots sidebar, breadcrumb navigation, filter bar, directory listing, Pull File / Pull Folder, Upload Files Here / Upload Folder Here, New Folder, Rename, two-click Delete, and Open Shell Here.

#### [MODIFY] [state.rs](../../../crates/versyxdesk-app/src/state.rs), [viewport.rs](../../../crates/versyxdesk-app/src/viewport.rs), [topbar.rs](../../../crates/versyxdesk-app/src/topbar.rs), [controls_tab.rs](../../../crates/versyxdesk-app/src/sidebar/controls_tab.rs), [command_palette.rs](../../../crates/versyxdesk-app/src/command_palette.rs), [main.rs](../../../crates/versyxdesk-app/src/main.rs), [assets.rs](../../../crates/versyxdesk-app/src/assets.rs)
- Integrate Remote Shell TopBar toggle (`Ctrl+\``), Remote File Browser & Send Folder actions in Controls tab, folder drag-and-drop onto viewport, grouped Folder Transfer & Paused/Resuming transfer cards, and Command Palette actions.

---

### Phase 5 — Documentation, Live Verification & Full-Milestone Final Review

- Update `docs/NATIVE-PROTOCOL.md`, `docs/ARCHITECTURE.md`, `docs/ROADMAP.md`, `AGENTS.md`, and `README.md`.
- Run full workspace checks (`cargo check`, `cargo clippy -D warnings`, `cargo test`), isolated live smoke tests (`versyxdesk-host` + `versyxdesk`), security hygiene scans, and a full-milestone fresh subagent review via `/review-versyxdesk-pr`.

---

### Phase 6 — Release `v0.1.28`, PR CI/Merge & `versyx.digital` Site Sync

- Bump version `0.1.27` → `0.1.28`, verify release builds, open PR `develop` → `main`, monitor CI & CodeQL until green, merge, monitor `.github/workflows/release.yml` until published, then sync and push the `versyx.digital` repository.

---

## Verification Plan

### Automated Tests
```powershell
cargo check --locked --workspace
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
```

### Live Windows 11 Smoke Tests (Isolated Temp Data Dir)
1. Start `versyxdesk-host --bind 127.0.0.1 --port 14685 --data-dir $env:TEMP\vxd-m15-host --allow-remote-shell --allow-file-browser` and verify Host Card Settings toggles (`Remote shell`, `Remote file browser`).
2. Connect isolated `versyxdesk` (`VERSYXDESK_DATA_DIR=$env:TEMP\vxd-m15-client`, `VERSYXDESK_PORT=4695`) to `127.0.0.1:14685`, open PowerShell & CMD tabs in the Remote Shell drawer, execute commands, verify zero key leakage to desktop, toggle `Remote shell` off on Host Card and confirm instant Job Object termination.
3. Open Remote File Browser, browse Quick Places / folders, upload & pull recursive folders, disconnect host mid-transfer to verify automatic chunked resume on reconnect, and verify reparse/symlink safety.
