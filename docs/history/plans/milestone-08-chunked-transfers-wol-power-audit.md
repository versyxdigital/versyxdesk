# Milestone 8 Implementation Plan — Power-User Transfers, Power Control & Polish (`v0.1.16`)

This plan covers all four items in **Section 8** of [docs/ROADMAP.md](../../../docs/ROADMAP.md#L95-L109), targeting release **`v0.1.16`** on the `develop` branch across `versyxdesk-core`, `versyxdesk-host`, and `versyxdesk-app`.

> [!IMPORTANT]
> **Mandatory Per-Phase Quality Gate:** Every phase ends with `cargo check --locked --workspace`, `cargo clippy --locked --workspace --all-targets -- -D warnings`, `cargo test --locked --workspace`, and a full read-only `/review-versyxdesk-pr` audit. Every **Blocker**, **Warning**, **Suggestion**, and **Nit** is fixed and re-verified before starting the next phase.

---

## 0. Decisions to Confirm Before Phase 1

1. **Pulled file destination (Host → Client):**
   - **Recommended:** Auto-save into `%USERPROFILE%\Downloads\VersyxDesk\` (with collision-safe naming, atomic `.part` rename, and a 1-click **Open Folder** action on completion) so pulls are 1-click without repetitive Save-As dialogs.
   - **Alternative:** Open a Windows Save-As dialog on every pull.
2. **Host-side permission policy for Remote Power Actions (`Lock` / `Sleep` / `Restart`):**
   - **Recommended:** Dedicated opt-in **`Remote Power Actions`** (`allow_power_actions`, default `false`) toggle in Host Card Settings — matching `allow_remote_update` — covering `Lock`, `Sleep`, and `Restart` (strictly human-triggered, **never** exposed via MCP or AI Co-Pilot). Include optional `Shutdown` too, or stick to `Lock` / `Sleep` / `Restart`?
   - **Alternative:** Allow `Lock` whenever `allow_input` is enabled, gating only `Sleep` / `Restart` behind `allow_power_actions`.
3. **Chunked file transfer size ceiling:**
   - **Recommended:** **`2 GiB`** per file (`256 KiB` chunks, O(1) streaming RAM, SHA-256 integrity verification, max 2 concurrent transfers per connection).

---

## Architecture & Wire Protocol Overview

```mermaid
flowchart LR
  subgraph Client["versyxdesk-app (GPUI)"]
    MC["Mission Control<br/>(WoL Button)"]
    CT["Controls Tab<br/>(Chunked Upload/Pull + Power)"]
    HD["Help / MCP / Diagnostics<br/>Drawer"]
  end

  subgraph Core["versyxdesk-core"]
    WOL["desktop/power.rs<br/>(UDP Magic Packet)"]
    NP["native_proto.rs<br/>(0x1D–0x1F, 0x2D–0x31, 0x40)"]
    SM["session_manager.rs<br/>(Transfer State + REST)"]
    DIAG["diagnostics.rs<br/>(Sanitized Bundle)"]
  end

  subgraph Host["versyxdesk-host"]
    FT["Chunked Transfer Engine<br/>(5th Lowest-Priority Bulk Queue)"]
    PWR["Win32 Power Handler<br/>(Opt-In Lock/Sleep/Restart)"]
    AUD["audit.rs<br/>(50-Session Ring + IPC)"]
    UI["Host Card UI<br/>(Activity Sheet)"]
  end

  MC --> WOL
  CT --> SM --> NP
  HD --> DIAG
  NP <-->|"TLS 1.3 (Bulk Tier < Video)"| FT
  NP <-->|"TLS 1.3 (Control Tier)"| PWR
  FT --> AUD
  PWR --> AUD
  AUD -->|"Named Pipe IPC"| UI
```

### Wire Tag Allocation (`native_proto.rs` — Zero Collisions, Strictly Backwards-Compatible)

All new capabilities are negotiated **post-auth** via `#[serde(default)]` booleans on `ClientAuthPayload` and `AuthResultPayload` so `<= v0.1.15` hosts and clients continue working seamlessly with zero unknown-tag errors:

| Direction | Tag | Message | Cap / Priority |
| :--- | :--- | :--- | :--- |
| Host → Client | `0x1D` | `FileListResponse` | `64 KiB` JSON (max 256 files in `VersyxDesk Transfers`) / Control |
| Host → Client | `0x1E` | `FileChunkData` | `256 KiB` raw payload + 21 B header / **5th Bulk Tier** (lowest) |
| Host → Client | `0x1F` | `FileTransferEvent` | `4 KiB` JSON (`Accepted`/`Progress`/`Completed`/`Cancelled`/`Failed`) / Control |
| Host → Client | `0x40` | `PowerActionResult` | `1 KiB` JSON (`ok`, `action`, `message`/`error`) / Control |
| Client → Host | `0x2D` | `FileListRequest` | `256 B` JSON (`request_id`) / Control |
| Client → Host | `0x2E` | `FileTransferBegin` | `2 KiB` JSON (`transfer_id`, `direction`, `filename`, `total_bytes`, `sha256?`) / Control |
| Client → Host | `0x2F` | `FileChunkUpload` | `256 KiB` raw payload + 21 B header / **Client Bulk Queue** (behind input) |
| Client → Host | `0x30` | `FileTransferCancel` | `512 B` JSON (`transfer_id`, `reason?`) / High-Priority Control |
| Client → Host | `0x31` | `PowerActionRequest` | `256 B` JSON (`action`: `lock` \| `sleep` \| `restart`) / High-Priority Control |

---

## Phase 1: Bidirectional & Chunked File Transfers (`> 25 MiB`)

**Target crates:** `versyxdesk-core`, `versyxdesk-host`, `versyxdesk-app`

### 1.1 Protocol & Priority Queueing (`native_proto.rs`, `direct_native.rs`)
- Add capability flags:
  - `ClientAuthPayload::file_transfer_v2_capable: bool`
  - `AuthResultPayload::file_transfer_v2_supported: bool` + `max_chunked_file_bytes: u64` (default `2 GiB`)
- Add wire framing/validation for `0x1D`, `0x1E`, `0x1F`, `0x2D`, `0x2E`, `0x2F`, `0x30`:
  - Enforce strict chunk ceiling (`MAX_FILE_CHUNK_BYTES = 256 * 1024`), monotonic offset validation (`offset == expected_offset`), total-size ceiling (`<= 2 GiB`), filename sanitization (`sanitize_native_filename`), and zero path traversal.
- **Anti-starvation priority queues:**
  - **Host (`versyxdesk-host/src/main.rs`):** Add a 5th lowest-priority outbound queue `bulk_tx/bulk_rx` (`cap = 2`) in `writer_task` (`disconnect_notice > ctrl > audio > clipboard_img > video > bulk`), ensuring multi-hundred-MB downloads never stall 60 FPS video, Opus audio, or keepalive pongs.
  - **Client (`direct_native.rs`):** Split outbound writes into a high-priority control/input queue and a bounded bulk chunk queue (`cap = 2`) drained via `biased` `tokio::select!`, ensuring large uploads never add mouse/keyboard input lag.
- **Credit / window pacing:** Use bounded async channels plus explicit `FileTransferEvent::Accepted` before streaming upload chunks so neither side buffers unbounded chunks in RAM.

### 1.2 Streaming Host Engine (`crates/versyxdesk-host/src/main.rs`)
- **Remote Transfers Listing (`0x2D` → `0x1D`):**
  - Strictly lists regular non-symlink files directly inside `shared.current_transfers_dir()` (capped at `256` entries, sorted newest-first, zero subdirectory traversal, zero arbitrary filesystem reads). Rejects immediately when `!allow_files`.
- **Chunked Upload Receiver (`0x2E` + `0x2F` → `0x1F`):**
  - Enforces max `2` concurrent transfers per client, rejects `total_bytes > MAX_CHUNKED_FILE_BYTES`, rejects symlinks/reparse points, streams chunks directly to `<transfers_dir>/.vxd-part-<id>.tmp` via `spawn_blocking` / async file I/O with incremental SHA-256 hashing.
  - Re-checks `allow_files` before every chunk; revoking `Files` on the Host Card aborts active transfers cleanly.
  - On `eof`: verifies exact `bytes_written == total_bytes` and optional `sha256`, atomically renames to the sanitized destination filename, emits `FileTransferEvent::Completed`, and logs the filename to the client's audit record.
  - **RAII `PartFileGuard`:** Guarantees `.vxd-part-*.tmp` deletion on cancel, error, or sudden TCP disconnect.
- **Chunked Download Sender (`0x2E` Download → `0x1E` + `0x1F`):**
  - Resolves sanitized filename strictly inside `current_transfers_dir()` (canonical containment + `!is_symlink()` + `is_file()`), spawns a cancellable per-transfer streaming task feeding `256 KiB` chunks into `bulk_tx` with incremental SHA-256 computed on the fly and emitted on completion.
  - Respects `0x30 FileTransferCancel`, `allow_files` revocation, and client disconnect immediately.

### 1.3 Client Core & REST API (`session_manager.rs`, `server/sessions.rs`, `types.rs`)
- Track active & recent transfers in `DesktopSession` (`TransferProgressInfo`: `id`, `direction`, `filename`, `bytes_transferred`, `total_bytes`, `speed_bps`, `status`, `local_path`, `remote_path`, `error`) and broadcast throttled `SessionStreamEvent::FileTransferProgress` (max ~10 Hz + immediate on state transitions).
- Add streaming upload from local `PathBuf` (`upload_file_from_path`, automatically choosing chunked v2 when `file_transfer_v2_supported` and falling back to legacy `0x25` `<= 25 MiB` on `<= v0.1.15` hosts).
- Add `list_remote_files()`, `pull_remote_file(filename, dest_dir)`, and `cancel_transfer(transfer_id)` with atomic `.vxd-part-*.tmp` write + SHA-256 check + collision-safe naming (`name (1).ext`).
- Add REST routes:
  - `GET /api/sessions/{id}/files/remote`
  - `POST /api/sessions/{id}/files/pull`
  - `GET /api/sessions/{id}/transfers`
  - `POST /api/sessions/{id}/transfers/{transferId}/cancel`
- Keep existing `POST /api/sessions/{id}/files/upload` fully backwards-compatible (and document chunked streaming).

### 1.4 GPUI Workbench UI (`controls_tab.rs`, `viewport.rs`, `state.rs`)
- Lift the 25 MiB drag-and-drop & file-picker ceiling when connected to a `v2` host (retaining clear fallback notice on legacy `<= v0.1.15` hosts).
- Render active transfer rows in Controls → **File Transfer** with sleek monochrome progress bars, `MB / MB`, live speed (`MB/s`), `%`, and a 1-click **Cancel (`×`)** button.
- Add a compact **Remote Transfers** sub-list (with Refresh icon & per-file **Pull** button) for Native v2 hosts, plus a 1-click **Open Folder** action on pulled files (using dedicated COM STA / `explorer.exe /select,` pattern without GPUI `RefCell` re-entrancy).

### 1.5 Phase 1 Verification & Review Gate
- Unit & loopback TLS integration tests: multi-chunk upload (>25 MiB simulated / boundary sizes, exact SHA-256 verification), host-to-client pull, mid-transfer cancellation & `.tmp` cleanup, mid-transfer `allow_files = false` revocation, symlink/traversal rejection, legacy `<= v0.1.15` fallback, and mouse/video liveness under active bulk transfer.
- Run `cargo check`, `cargo clippy -- -D warnings`, `cargo test`, and `/review-versyxdesk-pr` — fix all findings before Phase 2.

---

## Phase 2: Wake-on-LAN (WoL) & Safe Confirmed Remote Power Actions

**Target crates:** `versyxdesk-core`, `versyxdesk-host`, `versyxdesk-app`

### 2.1 Wake-on-LAN Engine & Host Config (`desktop/power.rs`, `types.rs`, `store/config.rs`, `server/hosts.rs`)
- Add optional fields to `HostConfig`, `HostPublicConfig`, and `UpsertHostInput` (`#[serde(default)]`):
  - `mac_address: Option<String>` (`macAddress`, canonicalized to `AA:BB:CC:DD:EE:FF`)
  - `wol_broadcast: Option<String>` (`wolBroadcast`, optional IPv4 broadcast override)
- Add `crates/versyxdesk-core/src/desktop/power.rs`:
  - `parse_and_normalize_mac(&str) -> Result<[u8; 6], String>` (accepts `:`, `-`, or 12 hex chars; rejects all-zero `00:00:00:00:00:00` and broadcast `FF:FF:FF:FF:FF:FF`).
  - `build_wol_magic_packet(mac: [u8; 6]) -> [u8; 102]` (`6 × 0xFF` + `16 × MAC`).
  - `send_wol_magic_packet(mac, broadcast_override, host_ip_hint)`:
    - Enumerates local active non-loopback IPv4 adapter addresses on Windows (so multi-homed machines with WSL/Hyper-V/Tailscale virtual NICs still emit the broadcast on real Ethernet/Wi-Fi interfaces!) plus `0.0.0.0` fallback, sending with `SO_BROADCAST` to ports `9` and `7` (directed broadcast if configured + `255.255.255.255`).
- **Post-auth Host MAC Hint:** Add optional `AuthResultPayload::host_mac_address: Option<String>` (never leaked in `ServerHello`!) computed from the primary non-virtual LAN adapter on `versyxdesk-host`, so VersyxDesk can offer a 1-click **"Use detected MAC"** fill when editing a connected host.
- **REST API:** `POST /api/hosts/{id}/wake` (saved hosts with configured MAC only; rate-limited to prevent broadcast spam).

### 2.2 Safe Confirmed Remote Power Actions (`native_proto.rs`, `versyxdesk-host`, `session_manager.rs`, `server/sessions.rs`)
- **Strict Security Boundary:**
  - **NEVER exposed via MCP tools or AI Co-Pilot runner.** Strictly human-initiated via UI or explicit REST (`POST /api/sessions/{id}/power` with `{ "action": "lock"|"sleep"|"restart", "confirm": true }`).
  - Negotiated post-auth via `ClientAuthPayload::power_actions_capable` and `AuthResultPayload::power_actions_supported` + `power_actions_allowed`.
  - Host policy `allow_power_actions` (`AtomicBool` + persisted in `host.json`, CLI `--allow-power-actions`, toggled via Host Card Settings & `PermissionKind::PowerActions` IPC — **default `false`**, opt-in, mirroring `allow_remote_update`).
- **Host Execution (`versyxdesk-host/src/main.rs`):**
  - Rejects cleanly with `0x40 PowerActionResult { ok: false, error }` if `!allow_power_actions` or legacy client.
  - Records the executed power action in the client's audit log entry.
  - **`Lock`:** Calls `LockWorkStation()` directly in interactive standalone mode; in `SYSTEM` Session-1 worker mode, executes `LockWorkStation` under the active console user token (`WTSQueryUserToken` + `ImpersonateLoggedOnUser` / `CreateProcessAsUserW` with `CREATE_NO_WINDOW`) so the real desktop locks cleanly instead of no-oping as `SYSTEM`.
  - **`Sleep`:** Emits `0x40 PowerActionResult { ok: true }` + `0x19 DisconnectNotice { allow_reconnect: false }` first (flushed within 250 ms), acquires `SE_SHUTDOWN_NAME`, and calls Win32 `SetSuspendState(FALSE, FALSE, FALSE)` on a detached blocking task.
  - **`Restart`:** Emits `0x40 PowerActionResult { ok: true }` + `0x19 DisconnectNotice { allow_reconnect: true }` (so the client's auto-reconnect HUD smoothly waits for Windows to reboot back to the Lock Screen!), acquires `SE_SHUTDOWN_NAME`, and calls `InitiateSystemShutdownExW` with a 3-second graceful grace period.

### 2.3 Client UI (`host_modal.rs`, `launcher.rs`, `controls_tab.rs`, `state.rs`)
- **Host Modal:** Add optional **Wake-on-LAN MAC Address** input (and optional Broadcast IP) with live format validation and a **"Fill from live host"** button when editing a host with an active Native session.
- **Mission Control (`launcher.rs`):** Add a subtle **Wake** button on saved host cards that have a MAC address configured (sends Magic Packet off-thread, shows crisp confirmation toast).
- **Controls Tab (`controls_tab.rs`):** Add a compact **Remote Power** row (`Lock` / `Sleep` / `Restart`) on Native sessions when `power_actions_supported` is true:
  - Shows a clear hint if `allow_power_actions` is disabled on the host.
  - Clicking `Lock`, `Sleep`, or `Restart` arms a **two-step inline confirmation bar** (auto-expiring after 6 seconds, naming the exact host and action, with explicit **Confirm** / **Cancel** buttons) so accidental clicks never disrupt a workstation.

### 2.4 Phase 2 Verification & Review Gate
- Unit & integration tests: MAC parser/normalizer edge cases, exact 102-byte Magic Packet payload verification, loopback UDP WoL send test, host-side `allow_power_actions = false` rejection & legacy gating, REST `/api/hosts/{id}/wake` and `/api/sessions/{id}/power` validation (`confirm: true` required), and verify power actions are absent from MCP `tools/list`.
- Run `cargo check`, `cargo clippy -- -D warnings`, `cargo test`, and `/review-versyxdesk-pr` — fix all findings before Phase 3.

---

## Phase 3: Help, About, Shortcuts & MCP Quick-Setup Drawer (`versyxdesk-app` + `versyxdesk-core`)

**Target crates:** `versyxdesk-core`, `versyxdesk-app`

### 3.1 Sanitized Diagnostics Bundle Builder (`crates/versyxdesk-core/src/diagnostics.rs`)
- Pure-Rust generator producing a clean, human-readable Markdown diagnostics bundle (`versyxdesk-diagnostics-YYYYMMDD-HHMMSS.md`) with strict secret redaction:
  - App/core version, OS version, engine bind address/port, whether `VERSYXDESK_API_TOKEN` is set (boolean only — **never** the token value), `VERSYXDESK_ALLOWED_HOSTS` status.
  - Sanitized config summary via `CONFIG_STORE.get_sanitized_config()` (zero passwords, zero API keys, zero OAuth tokens, zero access tokens; optional toggle to mask hostnames/IPs to `host-1`, `host-2` for public GitHub issue filing!).
  - Active sessions summary (protocol, negotiated capabilities, dimensions, monitor count, RTT/FPS/bitrate, reconnect state, guardrail counts — zero clipboard text, zero screenshots, zero secret playbook values).
  - Atomic write to `%USERPROFILE%\Downloads\` (or clipboard copy).

### 3.2 Interactive Help, Shortcuts & MCP Quick-Setup Drawer (`crates/versyxdesk-app/src/help_drawer.rs`, `topbar.rs`, `state.rs`)
- Replace the disabled `"About VersyxDesk · Soon"` item in `topbar.rs` (`?` Help menu) with clickable menu actions opening the drawer straight to the relevant tab:
  - **About & Diagnostics**
  - **Keyboard Shortcuts**
  - **MCP Quick-Setup**
  - *(Existing **Check for Updates...** & **GitHub Releases** rows remain cleanly intact)*
- **Drawer / Modal Layout (GPUI invariants respected):**
  - Clean monochrome Versyx Digital right-anchored slide-over drawer (or centered modal matching `host_modal.rs` / `update_modal.rs`, width `560 px`, max height `82%`, proper `.flex().flex_col().overflow_hidden()` around scroll container, `.occlude()` + stop-propagation, `Escape` closes cleanly when viewport isn't capturing remote keys).
  - **Tab 1 — About:** Cube mark, version, license, live engine status pill (`http://127.0.0.1:<port>`, auth mode, active sessions, saved playbooks), GitHub / Docs / Releases links, Check for Updates trigger.
  - **Tab 2 — Shortcuts:** Scannable two-column keycap table (`Ctrl+Tab` / `Ctrl+Shift+Tab`, `Ctrl+1..9`, `F11`, live configured Grab-All-Keys escape chord e.g. `Ctrl+Alt+G`, `Ctrl+Enter` AI prompt send, `Esc` AI takeover, Viewport zoom/grid/overlays).
  - **Tab 3 — MCP Setup:** Live endpoint summary (`20 tools · Prompts · SSE Resources`), 1-click copyable configs dynamically using the active local port (and safe `<YOUR_VERSYXDESK_API_TOKEN>` placeholder when `VERSYXDESK_API_TOKEN` is set!) for:
    - **Claude Code** CLI command
    - **OpenAI Codex** TOML snippet
    - **Cursor** JSON snippet
    - **Antigravity / Streamable HTTP** JSON snippet
    - Plus a **"Verify Engine"** live health/MCP status pill.
  - **Tab 4 — Diagnostics:** Toggle **"Mask hostnames & IPs (recommended for public issues)"** (checked by default!), preview summary stats, **Copy Sanitized Report**, and **Export `.md` Bundle** (with 1-click **Reveal in Explorer**).

### 3.3 Phase 3 Verification & Review Gate
- Unit tests for `diagnostics.rs` proving zero secret leakage (API keys, OAuth tokens, access tokens, VNC/RDP passwords, bearer token env, secret playbook defaults, masked hostnames/IPs) and MCP config snippet generators (including custom `VERSYXDESK_PORT` and bearer-auth placeholder).
- Run `cargo check`, `cargo clippy -- -D warnings`, `cargo test`, and `/review-versyxdesk-pr` — fix all findings before Phase 4.

---

## Phase 4: Host Card Connection History & Session Audit Log + Docs & Live Windows QA

**Target crates:** `versyxdesk-host`, `docs/`

### 4.1 Persistent Bounded Audit Ring (`crates/versyxdesk-host/src/audit.rs`, `main.rs`, `ipc.rs`)
- Create `crates/versyxdesk-host/src/audit.rs`:
  - `SessionAuditEntry` (`id`, `client_name`, `peer_ip`, `connected_at_iso`, `disconnected_at_iso`, `duration_secs`, `outcome`: `Active | Closed | HostDisconnected | HostShutdown | AuthRejected | Error`, `files_received`, `files_sent`, `extra_files_received`, `extra_files_sent`, `bytes_received`, `bytes_sent`, `power_actions`).
  - Bounded `AuditLog` (`MAX_AUDIT_ENTRIES = 50`, max `16` filenames stored per direction per session + overflow counter, BiDi/control-char sanitization on client names & filenames).
  - Persists atomically to `<data_dir>/audit-history.json` (`atomic_write_bytes` + `restrict_path_to_owner` — works identically in standalone mode `%LOCALAPPDATA%\VersyxDesk-Host` and `SYSTEM` service mode `%ProgramData%\VersyxDesk-Host`!).
  - Hooks cleanly into `handle_client`:
    - Records session start on successful auth.
    - Records received files (`0x25` legacy & `0x2E/0x2F` chunked), sent files (`0x2E/0x1E` pull), and executed power actions (`0x31`) as they occur.
    - Updates duration, end timestamp, and disconnect reason on clean/error/kicked teardown.
    - Records rate-limited / repeated failed auth events (`AuthRejected`) without logging attacker-supplied invalid tokens!
- **IPC (`ipc.rs`):**
  - Add `#[serde(default)] pub recent_sessions: Vec<SessionAuditEntry>` to `HostSnapshot` (capped to latest 25 entries, backwards-compatible with older `<= v0.1.15` services).
  - Add `IpcRequest::ClearAuditHistory` (dispatched in `ipc.rs`, persists cleared log atomically, updates snapshot).

### 4.2 Host Card Activity View (`crates/versyxdesk-host/src/ui.rs`)
- Preserve the compact `408 × 712` monochrome Host Card footprint and zero GPUI `RefCell` re-entrancy:
  - Add a sleek **Activity** button (with subtle recent-session count pill) in the Host Card header/footer (or segmented `Overview | Activity` tab strip inside the card body) that switches cleanly to the scrollable **Recent Connections & Audit Log** view.
  - Each session row renders:
    - Live green dot (for active sessions) / muted dot / rose dot (for auth lockouts or errors)
    - Client name + peer IP + timestamp + formatted duration (`00:12:45`) + outcome badge
    - Compact mono tags for received/sent files (`↓ report.pdf`, `↑ build.zip (+2 more)`) and power actions (`⚡ Restart`)
  - Footer controls inside the Activity view: **Copy Audit Summary** (sanitized plain text) and two-click **Clear History** button (works in both standalone and `SYSTEM` service IPC modes!).
  - Also add the **Remote Power Actions** opt-in toggle to the existing Host Card **Settings (`⚙`)** popover right alongside **Remote self-update** and **LAN discovery**.

### 4.3 Docs, Roadmap & Live Isolated Windows QA
- Update `docs/NATIVE-PROTOCOL.md` (new `0x1D–0x1F`, `0x2D–0x31`, `0x40` tags, 5th bulk tier, WoL MAC hint), `docs/AGENT-API.md` (new file pull/transfer/wake/power REST routes + explicit note that power actions are never exposed to MCP), `docs/ARCHITECTURE.md`, `docs/UI-GUIDE.md`, `docs/ROADMAP.md` (mark Milestone 8 `[x]` `v0.1.16`), `AGENTS.md`, and `README.md`.
- **Live Isolated Windows Smoke QA** (`VERSYXDESK_DATA_DIR=%TEMP%\...`, `--bind 127.0.0.1 --port <free>`):
  - Launch isolated `versyxdesk-host` + `versyxdesk`, connect over loopback TLS 1.3:
    1. Upload a `> 30 MiB` test file and pull it back via Remote Transfers; verify progress bar, SHA-256 bit-for-bit equality, zero mouse/video stutter, and mid-transfer cancellation cleanup.
    2. Test WoL MAC entry + Magic Packet trigger and verified two-step Power Action confirmation (host toggle off → clean denial; Lock verified or mock-verified safely).
    3. Open the Help / Shortcuts / MCP Quick-Setup / Diagnostics drawer; verify all 4 tabs, copy snippets, and exported sanitized diagnostics bundle (zero secrets).
    4. Open the Host Card Activity view; verify live session + completed session duration + received/sent filenames + Clear History across both standalone & IPC paths.
- Run final full-diff `/review-versyxdesk-pr` + `/security-audit-versyxdesk` pass and fix every finding before preparing `/release-versyxdesk` (`v0.1.16`).
