# Milestone 16 Implementation Plan — Low-Latency QUIC Transport & Direct RDP Parity (`v0.1.29`)

## Goal Description

Milestone 16 delivers two major transport and protocol upgrades in **VersyxDesk v0.1.29**:

1. **Optional QUIC (UDP + TLS 1.3) Transport** (`versyxdesk-core`, `versyxdesk-host`, `versyxdesk-app`)
   - Adds a pure-Rust QUIC transport powered by `quinn 0.11` (`rustls 0.23` + `ring`, zero C/C++ dependencies) using ALPN `versyxdesk-v2` on the same default port (`4685/udp`) alongside TCP (`4685/tcp`).
   - Preserves Versyx Native v2's exact TLS 1.3 leaf-certificate-bound mutual HMAC-SHA256 authentication (`VDXP-AUTH-V2` / `VDXP-SERVER-V2`), pre-auth zero metadata disclosure, `pinned_cert_sha256` verification, per-IP brute-force lockout, and post-HMAC Attended Knock-to-Connect (`0x41 AuthPending`).
   - Eliminates TCP head-of-line blocking on lossy Wi-Fi, cellular hotspots, and WAN Tailscale routes by separating **Control**, **Interactive Input**, **Video/Tiles Media**, **Unreliable Datagram Opus Audio** (with automatic stream fallback), **ConPTY Shell I/O**, and **Lowest-Priority Bulk File Transfers** onto independent QUIC streams/datagrams.
   - Supports `Auto` (350 ms QUIC head-start staggered transport race with seamless TCP fallback — only the winning transport proceeds to `ClientAuth`), `QUIC (UDP)` (fail-closed), and `TCP Only` per host, plus a live Host Card `QUIC UDP transport` toggle (`--allow-quic` / `--no-quic`).

2. **Direct RDP Parity (`CLIPRDR` Image Clipboard, Sandboxed `RDPDR` Files & Multi-Monitor RDP)** (`versyxdesk-core`, `versyxdesk-app`)
   - **Rich Image Clipboard (`CLIPRDR`)**: Bidirectional PNG, `CF_DIBV5`, and `CF_DIB` (`BI_RGB` 24/32-bit + `BI_BITFIELDS`, top-down/bottom-up) image clipboard sync with strict dimension/memory caps, off-thread `spawn_blocking` encode/decode, and full integration with `ClientClipboardWatcher` and the Controls tab.
   - **Opt-In Sandboxed Drive Redirection (`RDPDR` via `ironrdp-rdpdr 0.9`)**: Mounts a dedicated local sandbox folder (default `Downloads\VersyxDesk RDP Share`, optional custom path + read-only toggle) as `\\tsclient\VersyxDesk` on the remote Windows machine. Runs all disk I/O off Tokio on a dedicated blocking worker flushed via `poll_deferred_messages()`, enforces VersyxDesk's NTFS junction/reparse-point & path-containment guards, and enables drag-and-drop / Controls-tab file transfers on Direct RDP sessions.
   - **Multi-Monitor Direct RDP**: Advertises normalized `gcc::ClientMonitorData` (+ `ClientMonitorExtendedData`) during connection and supports dynamic `MS-RDPEDISP` `DisplayControlMonitorLayout` updates at runtime. Slices the RDP virtual desktop per monitor and translates mouse coordinates so VersyxDesk's existing TopBar Display Switcher, Side-by-Side view, and Pop-Out GPUI Monitor Windows work seamlessly on Direct RDP.

---

## Architecture Overview

```mermaid
flowchart LR
    subgraph Client ["versyxdesk-core / versyxdesk-app"]
        HM["HostConfig\n(transportMode: Auto|Quic|Tcp)"]
        DN["DirectNative\n(QUIC Lanes / TLS-TCP)"]
        RDP["DirectRdp\n(CLIPRDR Img + RDPDR + Multi-Mon)"]
    end

    subgraph QUIC ["QUIC (UDP 4685 · TLS 1.3 · ALPN versyxdesk-v2)"]
        L1["Bidi 0x01: Control + Auth/Knock"]
        L2["Uni 0x02: Input (Prio +20)"]
        L3["Uni 0x03: Video/Tiles (Prio +10)"]
        L4["Datagram / Uni 0x04: Opus Audio"]
        L5["Bidi 0x05: ConPTY Shell (Prio 0)"]
        L6["Bidi 0x06: Bulk Files (Prio -10)"]
    end

    subgraph Host ["versyxdesk-host"]
        EP["quinn::Endpoint + TcpListener\n(Shared Cert + Mutual HMAC)"]
        HC["Shared handle_client Pipeline"]
    end

    HM --> DN
    DN <--> L1 & L2 & L3 & L4 & L5 & L6
    L1 & L2 & L3 & L4 & L5 & L6 <--> EP --> HC
    RDP <-->|"CLIPRDR / RDPDR / DISP / RDPSND"| WinRDP["Windows RDP Server (3389)"]
```

---

## Security & Engineering Invariants

> [!IMPORTANT]
> Every phase preserves all `AGENTS.md` invariants:
> - **Pure Rust crypto (`ring`)**: `quinn` uses `rustls-ring` only (no `aws-lc-rs`, OpenSSL, or CMake).
> - **Pre-auth zero disclosure & stream gating**: QUIC connections reject ANY extra stream or datagram received before `AuthResult { ok: true }` completes on Control stream `0x01`, enforce `MAX_PREAUTH_PACKET_BYTES` (8 KiB), enforce per-IP `AuthRateLimiter`, and bind `VDXP-AUTH-V2` / `VDXP-SERVER-V2` HMACs to the peer QUIC TLS leaf certificate SHA-256.
> - **Per-lane message allowlist**: Each QUIC lane strictly accepts only its designated packet tags; unexpected tags terminate the session cleanly.
> - **No double Knock / auth race**: `Auto` mode races only the transport/TLS handshake (with a 350 ms QUIC head-start) and drops the losing transport *before* sending `ClientAuth`. SSH Jump Host tunnels always force TCP (or error cleanly if `Quic` is explicitly selected).
> - **Sandboxed RDPDR**: Opt-in per host (default `false`), never exposes drive roots by default, strictly validates every segment and opened handle against NTFS junctions/symlinks/reparse points, enforces `STATUS_MEDIA_WRITE_PROTECTED` when read-only, caps open handles (256) and file size (2 GiB), and executes zero blocking filesystem calls on Tokio worker threads.
> - **MS-RDPEFS Appendix A<1> compatibility**: Registers a muted `rdpsnd` channel when `rdpdr` is enabled even if `enable_audio == false` so Windows RDP servers never silently drop the `rdpdr` channel.
> - **Zero GPUI/Taffy/VRAM regressions**: Strict flex wrappers, `window.paint_image` + `window.drop_image`, `<Input as gpui::Styled>::h`, and dedicated STA shell launching.

---

## Phased Execution Plan

Each phase will be implemented, verified locally (`cargo check`, `cargo clippy -D warnings`, `cargo test`), reviewed by a **fresh subagent using `/review-versyxdesk-pr`**, and iterated until all blockers, warnings, suggestions, and nits are resolved before starting the next phase.

---

### Phase 1 — Core QUIC Transport Layer & Config Types (`versyxdesk-core`)

#### [MODIFY] `Cargo.toml` & `crates/versyxdesk-core/Cargo.toml`
- Add `quinn = { version = "0.11", default-features = false, features = ["runtime-tokio", "rustls-ring", "bloom"] }` to workspace dependencies and `versyxdesk-core`.

#### [NEW] `crates/versyxdesk-core/src/desktop/quic_transport.rs`
- Constants: `QUIC_ALPN = b"versyxdesk-v2"`, `QUIC_APP_ERR_*` codes, stream/datagram limits, lane priority constants.
- `QuicLaneId` (`Control = 0x01`, `Input = 0x02`, `Media = 0x03`, `Audio = 0x04`, `Shell = 0x05`, `Bulk = 0x06`) with 1-byte lane header read/write and strict per-lane `NativeMessage` allowlist validators (`is_allowed_on_client_to_host_lane`, `is_allowed_on_host_to_client_lane`).
- `build_quic_server_config(cert_der, key_der)` & `build_quic_client_config()` (TLS 1.3 strict, `ring` provider, ALPN `versyxdesk-v2`, RFC 9221 datagrams enabled, bounded concurrency & flow-control windows).
- `extract_quic_peer_cert_sha256(conn: &quinn::Connection) -> Result<[u8; 32], String>`.
- Compact QUIC Datagram codec for `NativeAudioFrame` (`encode_audio_datagram` / `decode_audio_datagram`) with MTU check (`max_datagram_size()`).
- `QuicTransportStats` helper reading `conn.stats()` (lost packets, cwnd, path RTT).
- Loopback QUIC unit & integration tests (TLS 1.3 cert binding, datagram audio round-trip, lane validation, pre-auth rejection).

#### [MODIFY] `crates/versyxdesk-core/src/desktop/mod.rs`, `native_proto.rs`, `types.rs`, `store/config.rs`, `store/backup.rs`, `server/mod.rs`, `discovery.rs`, `diagnostics.rs`
- Add `NativeTransportMode` (`Auto`, `Tcp`, `Quic`), `ActiveTransportKind` (`Tcp`, `Quic`, `SshTcp`), `RdpMonitorLayoutPreset` (`Single`, `MatchLocal`, `Dual1080p`, `Dual1440p`), and `RdpDriveConfig` / optional `HostConfig` fields (`transport_mode`, `rdp_drive_redirection`, `rdp_shared_dir`, `rdp_drive_read_only`, `rdp_monitor_preset`) with full sanitization, public config projection, REST API support, and `.vxdbackup` compatibility.
- Extend `SessionTelemetry` (`quic_lost_packets: Option<u64>`, `quic_cwnd_bytes: Option<u64>`) and `SessionInfo` (`active_transport`, `rdp_drive_enabled`, `rdp_drive_read_only`, `rdp_shared_dir`).
- Add `quic_enabled: bool` support to `MdnsServiceRecord` TXT (`quic=1`) and `DiscoveredHost`.

---

### Phase 2 — Host & Client QUIC Multiplexed Streaming (`versyxdesk-host` & `versyxdesk-core`)

#### [MODIFY] `crates/versyxdesk-host/src/main.rs`, `ipc.rs`, `service.rs`, `audit.rs`, `discovery.rs`
- Add `allow_quic: bool` (default `true`) to `HostAgentConfig`, `--allow-quic` / `--no-quic` CLI flags, `SharedHostState`, `PermissionKind::Quic`, `HostSnapshot` (`allow_quic`, `quic_active`), `ConnectedClientDto.transport`, and `SessionAuditEntry.transport`.
- Add dynamic QUIC UDP listener task alongside TCP `listener` (same bind IP & port, rebinds/closes cleanly on `allow_quic` toggle, fails softly to TCP-only if UDP port unavailable).
- Add Windows Firewall UDP rule `VersyxDesk Native Host QUIC (Service)` in `service.rs` (created on install, deleted on uninstall).
- Refactor `handle_client` to accept `ClientTransport::TcpTls(TlsStream)` or `ClientTransport::Quic(quinn::Connection)` sharing 100% of authentication, rate limiting, Knock-to-Connect, scoped tokens, audit logging, DXGI capture, audio, shell, and file transfer pipelines:
  - Outbound `writer_task` routes `ctrl_rx`, `audio_out_rx` (Datagram with Audio Uni fallback), `clip_img_rx`, `frame_rx` (Media Uni), `shell_out_rx` (Shell Bidi), and `bulk_rx` (Bulk Bidi, lowest priority) onto independent QUIC lanes!
  - Inbound QUIC lane acceptor opens strictly AFTER `AuthResult { ok: true }` (pre-auth streams/datagrams close connection immediately) and feeds validated messages into the shared reader pipeline.

#### [MODIFY] `crates/versyxdesk-core/src/desktop/direct_native.rs` & `session_manager.rs`
- Implement `connect_native_transport_with_mode`:
  - `Auto`: starts QUIC immediately, staggers TCP after 350 ms; first completed TLS/QUIC handshake wins and drops the other before `ClientAuth` (forces TCP when `ssh_tunnel.enabled`).
  - `Quic`: strict QUIC only (errors cleanly if SSH tunnel enabled or UDP blocked).
  - `Tcp`: strict TLS-over-TCP only.
- Post-auth QUIC client spawns independent outbound writers (Control, Input Uni, Shell Bidi, Bulk Bidi) and inbound lane readers (Control, Media Uni, Audio Datagram + fallback Audio Uni, Shell Bidi, Bulk Bidi) with per-lane tag allowlists and periodic QUIC stats injection into `SessionTelemetry`.
- Surface `active_transport` in `DirectNativeEvent::Ready` and `DesktopSession` / `SessionInfo`.
- Add end-to-end loopback tests in `engine_tests.rs` & `versyxdesk-host` covering QUIC auth, cert pinning, Knock-to-Connect, audio datagrams, chunked file transfers, `Auto` TCP fallback, and `Quic`-only failure.

---

### Phase 3 — Direct RDP Parity: `CLIPRDR` Image Clipboard, Sandboxed `RDPDR` Drive & Multi-Monitor RDP (`versyxdesk-core`)

#### [MODIFY] `Cargo.toml` & `crates/versyxdesk-core/Cargo.toml`
- Add `ironrdp-rdpdr = "0.9"` (matches workspace `ironrdp-pdu 0.11` & `ironrdp-svc 0.10`).

#### [MODIFY] `crates/versyxdesk-core/src/desktop/clipboard_image.rs`
- Add pure-Rust, bounds-hardened `decode_dib_to_clipboard_png(bytes: &[u8]) -> Result<NativeClipboardImage, String>` (supporting `BITMAPINFOHEADER` 40 B, `BITMAPV4HEADER` 108 B, `BITMAPV5HEADER` 124 B, `BI_RGB` 24/32-bit, `BI_BITFIELDS` 32-bit, bottom-up & top-down) and `encode_clipboard_png_to_dib(img: &NativeClipboardImage) -> Result<Vec<u8>, String>` (32-bit bottom-up `BI_RGB` DIB).
- Add `decode_raw_png_to_clipboard_image(png_bytes: &[u8]) -> Result<NativeClipboardImage, String>` (reads IHDR, validates caps, verifies decode via `decode_clipboard_png_to_rgba`).

#### [NEW] `crates/versyxdesk-core/src/desktop/rdp_drive.rs`
- `BoundedRdpdrSvc` wrapper (`max_message_size = 2 MiB`) around `ironrdp_rdpdr::Rdpdr`.
- `VersyxRdpdrBackend` implementing `ironrdp_rdpdr::RdpdrBackend`:
  - Sandboxed single virtual drive `"VersyxDesk"` mapped to a validated local directory (`Downloads\VersyxDesk RDP Share` default or validated custom local path).
  - Non-blocking worker architecture: `handle_drive_io_request` sends IRPs to a dedicated per-session blocking filesystem thread (`versyxdesk-rdp-drive`) and returns `Ok(Vec::new())`; worker pushes encoded `SvcMessage` responses to an mpsc queue + wakes the RDP loop to flush `poll_deferred_messages()`.
  - Implements Create/Open, Close (+ `delete_on_close`), Read (1 MiB/chunk), Write (2 GiB cap, respects `read_only`), Flush, QueryInformation, SetInformation (Rename, Disposition, EndOfFile, Basic), QueryDirectory (Windows wildcard matching `*`/`?` + cursor), QueryVolumeInformation.
  - Strict NTFS reparse-point / junction / symlink / traversal / ADS / reserved-name jail verification on every operation, plus max 256 concurrent open handles.
  - Emits sanitized `RdpDriveActivity` events (file read/written/created/deleted) for Controls-tab visibility.

#### [MODIFY] `crates/versyxdesk-core/src/desktop/direct_rdp.rs` & `session_manager.rs`
- **CLIPRDR Image Clipboard**:
  - Extend `AgentCliprdrBackend` to negotiate & handle `"PNG"` (`0xC100` long format name), `CF_DIBV5` (`17`), and `CF_DIB` (`8`) alongside `CF_UNICODETEXT`/`CF_TEXT`.
  - Run DIB/PNG conversions off Tokio via `spawn_blocking`.
  - Add `DirectRdpEvent::ClipboardImage(NativeClipboardImage)` and `DirectRdpHandle::send_clipboard_image(Arc<NativeClipboardImage>)`, wired into `DesktopSession` (`clipboard_image_supported = true`, `TransportHandle::send_clipboard_image`).
- **RDPDR Integration**:
  - Register `BoundedRdpdrSvc` when `host.rdp_drive_redirection == Some(true)` (ensuring `rdpsnd` is also advertised per MS-RDPEFS Appendix A<1> even when audio playback is disabled).
  - Flush `rdpdr` deferred messages in the main `tokio::select!` loop.
  - Support `DesktopSession::send_file` / drag-drop on RDP sessions by copying files into the active RDP shared folder (off-thread, collision-safe) and emitting HUD/transfer updates!
- **Multi-Monitor Direct RDP**:
  - Add pure-Rust monitor layout builder (`build_rdp_monitor_layout`) computing normalized `gcc::ClientMonitorData` + `ClientMonitorExtendedData` + virtual desktop bounds (`<= 7680 × 4320`, even widths `>= 200`, primary at `(0,0)`, max 4 monitors) from local display enumeration or presets (`Single`, `MatchLocal`, `Dual1080p`, `Dual1440p`).
  - Add `RdpOutbound::SetMonitorLayout(Vec<MonitorInfo>)` calling `DisplayControlClient::encode_monitor_layout` at runtime when server advertises `DISP` capabilities.
  - Emit `monitors: Vec<MonitorInfo>` & `multi_monitor_supported` on `DirectRdpEvent::Ready` / `MonitorsChanged`.
  - Crop virtual desktop frames into per-monitor `RgbaFrame` slices for `select_monitor`, `subscribe_monitors`, and `MonitorFrame`, and translate mouse coordinates (`(x + mon.x, y + mon.y)`) in `send_mouse` / `send_monitor_mouse`!
- Comprehensive unit tests in `clipboard_image.rs`, `rdp_drive.rs`, `direct_rdp.rs`, and `engine_tests.rs`.

---

### Phase 4 — GPUI Client & Host Card UI Integration (`versyxdesk-app` & `versyxdesk-host`)

#### [MODIFY] `crates/versyxdesk-host/src/ui.rs`
- Add `QUIC UDP transport` toggle in Host Card Settings menu (wired for both local and `SYSTEM` service IPC).
- Display `TLS 1.3 · QUIC + TCP` (or `TCP only`) in Overview metadata and compact `QUIC` / `TCP` transport pill next to connected clients & Activity entries.

#### [MODIFY] `crates/versyxdesk-app/src/host_modal.rs`, `state.rs`
- **Versyx Native host form**: Add compact **Transport** segmented toggle (`Auto` | `QUIC` | `TCP`) with inline helper note when SSH Jump Host is enabled.
- **Direct RDP host form**:
  - Add **Display Layout** presets (`Single` | `Match Local` | `Dual 1080p` | `Dual 1440p`).
  - Add **Drive Redirection (`RDPDR`)** opt-in toggle, **Read-Only** toggle, and optional **Shared Folder** input (with Browse Folder button & default placeholder `Downloads\VersyxDesk RDP Share`).

#### [MODIFY] `crates/versyxdesk-app/src/topbar.rs`, `viewport.rs`, `monitor_window.rs`, `sidebar/controls_tab.rs`
- **TopBar**: Render compact `QUIC` / `TCP` / `SSH` transport badge in telemetry strip/popover (with QUIC packet loss & cwnd in the Network Telemetry popover).
- **Direct RDP Multi-Monitor**: Enable TopBar Display Switcher, Side-by-Side Simultaneous View, and Pop-Out Monitor Windows (`monitor_window.rs`) for multi-monitor Direct RDP sessions, plus live runtime layout switch (`Single` ↔ `Multi-Monitor`) via `MS-RDPEDISP`.
- **Controls Tab**:
  - Enable Clipboard Image preview & Copy/Push actions for Direct RDP (`clipboard_image_supported`).
  - Add **RDP Shared Drive (`\\tsclient\VersyxDesk`)** card for Direct RDP sessions showing active/disabled status, Read-Only badge, **Open Shared Folder** button (COM STA shell launch), **Copy File(s) to Shared Drive** button (and drag-drop support), and recent remote read/write activity log.

---

### Phase 5 — Docs, Roadmap, Live Verification, Full-Milestone Review & Release

- Update `docs/NATIVE-PROTOCOL.md`, `docs/ARCHITECTURE.md`, `docs/ROADMAP.md` (mark Milestone 16 `[x]` `v0.1.29`), `README.md`, and `AGENTS.md`.
- Run full local verification (`cargo check --locked --workspace`, `cargo clippy --locked --workspace --all-targets -- -D warnings`, `cargo test --locked --workspace`) plus isolated live smoke testing of QUIC loopback host + GPUI workbench UI.
- Run a **final full-milestone review** via fresh subagent (`/review-versyxdesk-pr` + `security-audit-versyxdesk`) across the entire `main...HEAD` diff and resolve every finding until verified clean.
- Execute `/release-versyxdesk` (`0.1.28` → `0.1.29`), push `develop`, open `develop -> main` PR, monitor CI/CodeQL until green, merge to `main`, monitor Release workflow until `v0.1.29` is published, then run `/versyxdesk-site-sync` in the `versyx.digital` repository, verify, and push to deploy.

---

## Verification Plan

### Automated Tests
```powershell
cargo check --locked --workspace
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
```

### Live Isolated Verification
1. Launch `versyxdesk-host` on isolated loopback port (`14685`) + temp `--data-dir`, verify both TCP and QUIC UDP endpoints bind cleanly, test `Auto` (connects over `QUIC`), `TCP`, `Quic`, and `--no-quic` (`Auto` falls back transparently to `TCP`).
2. Launch `versyxdesk` in isolated `VERSYXDESK_DATA_DIR`, verify Host Modal (Native Transport + RDP Multi-Monitor & RDPDR controls), TopBar telemetry/transport badge, Host Card `QUIC` toggle & client badges, and Sandbox/Multi-Monitor views with zero console/GPUI errors.
