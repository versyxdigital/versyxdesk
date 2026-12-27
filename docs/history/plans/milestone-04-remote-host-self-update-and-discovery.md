# Milestone #4 Implementation Plan — 1-Click Remote Host Self-Update & Zero-Typing Discovery (`v0.1.10`)

> [!IMPORTANT]
> **Workflow contract:** Implemented across **4 incremental phases** on branch `develop`, with a mandatory read-only **`review-versyxdesk-pr`** gate after **every phase** (fixing every blocker, warning, suggestion, and nit before advancing), plus a full-diff PR review, 3-boundary **`security-audit-versyxdesk`** audit, and isolated live Windows QA in Phase 4. Do **not** bump `Cargo.toml` to `0.1.10` until `/release-versyxdesk`.

---

## Architecture Overview

```mermaid
flowchart LR
    subgraph Client["VersyxDesk Client (versyxdesk.exe)"]
        HM["Add Windows Target Modal\n• Paste versyxdesk:// URI\n• Nearby LAN (mDNS) + Tailscale Peers"]
        CT["Controls Tab\n• Remote Host Update Card\n• 1-Click Update + Progress"]
        SM["SessionManager + DirectNative\n• pinned_cert_sha256 pre-auth check\n• 0x2A HostUpdateRequest\n• 0x1B HostUpdateStatus\n• Auto-Reconnect after restart"]
    end

    subgraph Discovery["Zero-Typing Discovery (On-Demand)"]
        MDNS["Pure-Rust RFC 6762 mDNS\n224.0.0.251:5353\n_versyxdesk._tcp.local."]
        TS["Tailscale CLI\ntailscale status --json\n(CREATE_NO_WINDOW, 2s timeout)"]
    end

    subgraph Host["VersyxDesk-Host (versyxdesk-host.exe)"]
        HC["Host Card & Settings\n• Copy Pairing Link\n• Remote Update Policy (IPC)\n• LAN Discovery Policy"]
        UPD["Remote Update Orchestrator\n• Pinned GitHub SHA256SUMS.txt\n• Anti-downgrade SemVer\n• Standalone swap OR\n  SYSTEM Breakaway --update-service"]
        SVC["Session-0 Service Supervisor\nJOB_OBJECT_LIMIT_BREAKAWAY_OK\n+ Rollback Health Check"]
    end

    HM --> MDNS
    HM --> TS
    CT --> SM
    SM -- "TLS 1.3 + Mutual HMAC\n(0x2A / 0x1B / 0x19)" --> UPD
    UPD --> SVC
    HC -. "Named Pipe IPC" .-> UPD
    MDNS -. "0% idle recv_from" .-> Host
```

---

## Core Design & Security Invariants

1. **Zero Client-Controlled Update URLs or Digests:**
   - Client sends only `0x2A HostUpdateRequest { target_version: Option<String> }`.
   - The host independently fetches release metadata and `SHA256SUMS.txt` strictly from pinned official GitHub Release HTTPS hosts (`updater::check_for_official_update`), enforces SemVer anti-downgrade (`target > current`, non-prerelease), verifies PE `MZ` magic and constant-time SHA-256 on exact downloaded bytes, and streams progress via `0x1B HostUpdateStatus`.
   - **Never exposed to MCP / AI agents** — remote binary updates are strictly human-initiated via the Controls tab UI or authenticated loopback REST (`POST /api/sessions/{id}/update-host`, guarded by `security_guard_middleware`).
2. **Job Object Breakaway Safety for `SYSTEM` Service Self-Update:**
   - In [service.rs](../../../crates/versyxdesk-host/src/service.rs), add `JOB_OBJECT_LIMIT_BREAKAWAY_OK` alongside `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` on the Session-0 worker Job Object.
   - When the `SYSTEM` session worker finishes verifying `VersyxDesk-Host.exe` into `C:\ProgramData\VersyxDesk-Host\updates\v<ver>\` (already `SYSTEM` + `Administrators` ACL), it broadcasts `0x1B HostUpdateStatus { phase: Restarting }` and `0x19 DisconnectNotice { allow_reconnect: true }` to connected clients, then spawns `VersyxDesk-Host.exe --update-service --target-version <ver> --staged <path> --expected-sha256 <sha>` with `CREATE_BREAKAWAY_FROM_JOB | CREATE_NO_WINDOW | DETACHED_PROCESS`.
   - The detached updater stops `VersyxDeskHost`, atomically swaps `%ProgramFiles%\VersyxDesk\VersyxDesk-Host.exe`, restarts the service, and runs `verify_started_service_health` (auto-rolling back on failure). Clients auto-reconnect seamlessly using Milestone #2's exponential-backoff reconnect loop.
3. **Zero Idle CPU & Zero New External Dependencies:**
   - Uses existing `socket2 = "0.6.5"` (already in `Cargo.lock`) and `url = "2"` (already in `Cargo.toml`).
   - Host mDNS responder blocks on `UdpSocket::recv_from` (`224.0.0.251:5353`, `SO_REUSEADDR`) at **0.0% idle CPU / 0 wakeups/sec**, never runs on loopback binds (`127.0.0.1`), and never advertises access tokens, monitor lists, or sensitive host details.
   - Client discovery (mDNS + `tailscale status --json` with `CREATE_NO_WINDOW`) runs strictly **on demand** when opening **Add Windows Target** or clicking **Refresh** — zero background timers.
4. **Pre-Connect TLS Certificate Pinning via Pairing URIs:**
   - Add optional `pinned_cert_sha256: Option<String>` on `HostConfig` (and `HostPublicConfig` as non-secret hex fingerprint).
   - `versyxdesk://pair?host=<addr>&port=<4685>&name=<enc>&token=<VXD-...>&fp=<64-hex>` populates and validates all fields in one paste; `direct_native.rs` verifies `server_cert_sha256` in constant time **before** sending `ClientAuth`, rejecting mismatched certificates with a clear MITM warning.

---

## Phased Delivery Plan

### Phase 1 — Core Engine, Wire Protocol, Pairing URIs & Discovery (`crates/versyxdesk-core`)
- **Wire Protocol ([native_proto.rs](../../../crates/versyxdesk-core/src/desktop/native_proto.rs), [direct_native.rs](../../../crates/versyxdesk-core/src/desktop/direct_native.rs)):**
  - Add tags `0x1B` (`HostUpdateStatus`, capped at `4 KiB`) and `0x2A` (`HostUpdateRequest`, capped at `512 bytes`).
  - Extend `ClientAuthPayload` with `remote_update_capable: bool` (`#[serde(default)]`) and `AuthResultPayload` with `remote_update_supported: bool`, `remote_update_allowed: bool`, `host_install_mode: Option<String>` (`"service" | "standalone"`).
  - Strict legacy `<= v0.1.9` gating: never send `0x2A` to hosts that did not advertise `remote_update_supported`.
  - Pre-auth constant-time `pinned_cert_sha256` verification in `direct_native.rs` before sending `ClientAuth`.
- **Pairing URIs & Discovery (`crates/versyxdesk-core/src/desktop/discovery.rs` — NEW):**
  - `PairingUri` formatter & strict parser (`versyxdesk://pair?...` and `versyxdesk://host:port?...`) with control-char stripping, port/host/fingerprint validation, and round-trip tests.
  - Pure-Rust RFC 6762 / 6763 DNS wire encoder/decoder for `_versyxdesk._tcp.local.` (`PTR`, `SRV`, `TXT`, `A` records, bounded packet sizes, compression pointer loop guard!).
  - Bounded `discover_lan_mdns_hosts(timeout)` (1.5 s active browse over UDP multicast `224.0.0.251:5353`) + `discover_tailscale_peers(timeout)` (`tailscale status --json` via `CREATE_NO_WINDOW`, filtering Windows peers + bounded concurrent TCP `:4685` reachability check).
- **Session, Config & REST ([types.rs](../../../crates/versyxdesk-core/src/types.rs), [config.rs](../../../crates/versyxdesk-core/src/store/config.rs), [session_manager.rs](../../../crates/versyxdesk-core/src/desktop/session_manager.rs), [server/](../../../crates/versyxdesk-core/src/server/)):**
  - Add `pinned_cert_sha256` to `HostConfig` / `UpsertHostInput` / `HostPublicConfig`.
  - Add `remote_update_supported`, `remote_update_allowed`, `remote_update: Option<RemoteHostUpdateStatus>` to `SessionInfo` (reset on `reconnect()`).
  - Add `DesktopSession::trigger_remote_host_update(target_version)` + `SessionStreamEvent::HostUpdateStatus`.
  - Add REST endpoints `POST /api/sessions/{id}/update-host` and `GET /api/hosts/discover` (plus `POST /api/hosts/parse-pairing-uri` helper if helpful). Do **not** expose remote update in `mcp/mod.rs`.
- **Tests:** Protocol round-trip, legacy `<= v0.1.9` gating, `pinned_cert_sha256` mismatch rejection, `PairingUri` fuzz/edge cases, RFC 6762 DNS wire parser (including pointer-loop DoS rejection), Tailscale JSON parser, and end-to-end mock remote update + auto-reconnect test in [engine_tests.rs](../../../crates/versyxdesk-core/tests/engine_tests.rs).
- **Gate 1:** `cargo clippy --locked --workspace --all-targets -- -D warnings` + `cargo test --locked --workspace` + independent **`review-versyxdesk-pr`** review (fix all blockers, warnings, suggestions, nits).

### Phase 2 — Host Self-Update Orchestrator, mDNS Responder & Host Card Pairing (`crates/versyxdesk-host`)
- **Service Breakaway & Remote Update Worker ([service.rs](../../../crates/versyxdesk-host/src/service.rs), [main.rs](../../../crates/versyxdesk-host/src/main.rs)):**
  - Add `JOB_OBJECT_LIMIT_BREAKAWAY_OK` to Session-0 worker Job Object.
  - Add `allow_remote_update` & `allow_discovery` config fields in `host.json`, CLI flags (`--allow-remote-update` / `--no-remote-update`, `--no-discovery` / `--allow-discovery`), `SharedHostState` atomics, and single-flight `remote_update_in_progress: AtomicBool` lock (so concurrent requests coalesce/reject cleanly).
  - Implement `handle_remote_host_update(...)`: enforces `client_remote_update_capable` + `allow_remote_update`, checks official GitHub Releases (`check_for_official_update`), streams `0x1B HostUpdateStatus` (`Checking` → `Downloading` → `Verifying` → `Installing` → `Restarting` / `UpToDate` / `Failed`), broadcasts `0x19 DisconnectNotice { allow_reconnect: true }`, and executes either detached `CREATE_BREAKAWAY_FROM_JOB` `--update-service` (in `SYSTEM` mode) or verified standalone `apply_windows_self_update` + relaunch (in writable standalone mode).
- **0%-Idle mDNS Responder (`crates/versyxdesk-host/src/discovery.rs` — NEW):**
  - Dedicated OS thread `versyxdesk-host-mdns` listening on `224.0.0.251:5353` when `allow_discovery` is true and bind address is non-loopback; wakes only on matching `_versyxdesk._tcp.local.` queries, sends bounded response with host name, LAN IP, port, version, and short cert fingerprint prefix (zero token disclosure), and sends goodbye (`TTL=0`) on shutdown.
- **IPC & Host Card UI ([ipc.rs](../../../crates/versyxdesk-host/src/ipc.rs), [update_ui.rs](../../../crates/versyxdesk-host/src/update_ui.rs), [ui.rs](../../../crates/versyxdesk-host/src/ui.rs)):**
  - Extend `PermissionKind` (`RemoteUpdate`, `Discovery` as needed), `HostSnapshot` (`allow_remote_update`, `allow_discovery`), and `service_lacks_remote_update_ipc` (`< v0.1.10`) guard.
  - Add one-click **"Copy pairing link"** button on the Host Card (`CONNECTION` section) and policy toggles according to user's preference below.
- **Tests:** Remote update policy gating, single-flight lock, breakaway arg formatting, mDNS query/response round-trip & loopback suppression, IPC permission toggle & snapshot round-trip.
- **Gate 2:** `cargo clippy` + `cargo test` + independent **`review-versyxdesk-pr`** review (fix all findings).

### Phase 3 — Desktop Client 1-Click Update & Zero-Typing Add Target UX (`crates/versyxdesk-app`)
- **1-Click Remote Host Update Card ([controls_tab.rs](../../../crates/versyxdesk-app/src/sidebar/controls_tab.rs), [state.rs](../../../crates/versyxdesk-app/src/state.rs)):**
  - Upgrade `render_remote_host_update_card`:
    - When `remote_update_supported && remote_update_allowed`: render **Update Host → vX.Y.Z** button, live stage/progress bar (`Checking` / `Downloading X / Y MB` / `Verifying SHA-256` / `Restarting…`), and clear completion toast after auto-reconnect lands on the new `hostVersion`.
    - When `remote_update_supported && !remote_update_allowed`: show disabled notice with instructions to opt in on the remote Host Card.
    - Keep legacy `< v0.1.10` guidance intact for older hosts.
- **Zero-Typing Add Windows Target Modal ([host_modal.rs](../../../crates/versyxdesk-app/src/host_modal.rs), [state.rs](../../../crates/versyxdesk-app/src/state.rs)):**
  - Add a **Quick Pair** bar in Native mode: paste `versyxdesk://...` (or click **Paste Link** from local clipboard!) to auto-fill Name, Hostname/IP, Port, Access Token, and Pinned TLS Fingerprint (with a visible pinned-fingerprint badge + clear button).
  - Add an on-demand **Nearby & Tailscale Hosts** section (`Scan` / `Refresh` button, zero idle polling) listing discovered LAN mDNS hosts (`LAN` badge) and online Windows Tailscale peers (`Tailscale` + `Host ready` badge when `:4685` responds); clicking any row fills Name, Hostname/IP, and Port immediately.
- **Tests:** Controls tab remote update card state machine unit tests, pairing-link auto-fill & cert-pin display tests, discovery merge/deduplication tests.
- **Gate 3:** `cargo clippy` + `cargo test` + independent **`review-versyxdesk-pr`** review (fix all findings).

### Phase 4 — Docs, Full-Diff PR + Security Audit & Live Windows QA
- Update [NATIVE-PROTOCOL.md](../../../docs/NATIVE-PROTOCOL.md), [ARCHITECTURE.md](../../../docs/ARCHITECTURE.md), [AGENT-API.md](../../../docs/AGENT-API.md), [README.md](../../../README.md), [AGENTS.md](../../../AGENTS.md), and mark Milestone #4 `[~]` in [ROADMAP.md](../../../docs/ROADMAP.md).
- Run full-diff **`review-versyxdesk-pr`** + 3-boundary **`security-audit-versyxdesk`** audit (specifically auditing remote update trust boundary, Job Object breakaway, `versyxdesk://` URI parsing, TLS cert pinning, mDNS packet parsing DoS resistance, and `CREATE_NO_WINDOW` Tailscale CLI invocation).
- Run isolated live Windows QA + borderless client-area visual QA screenshots (`host-card` with Copy Pairing Link, `Add Windows Target` modal with Quick Pair + Nearby LAN/Tailscale discovery, and `Controls` tab Remote Host Update card), then commit cleanly on `develop` (no version bump until `/release-versyxdesk`).
