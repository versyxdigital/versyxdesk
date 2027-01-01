# Versyx Native Protocol (v2) & Windows Host Agent

This specification documents the **Versyx Native v2** streaming protocol (`crates/versyxdesk-core/src/desktop/native_proto.rs`) and the standalone Windows streaming host (`crates/versyxdesk-host`).

---

## 1. Design Goals

- **Zero external server dependencies:** Works on Windows 10/11 Home and Pro without installing TightVNC/UltraVNC or requiring Windows Pro RDP.
- **Zero-config MITM resistance:** No manual certificate copying or CA setup, yet an active man-in-the-middle proxy cannot intercept traffic or spoof a host.
- **0.0% idle host CPU:** The host sleeps cleanly in the Windows system tray and activates DXGI screen capture only while at least one client is authenticated.
- **Razor-sharp text + smooth 60 FPS motion:** Adaptive Windows Media Foundation video streaming (`HEVC HW → H.264 HW → H.264 SW`) with ~750 ms lossless LZ4 RGB444 text polish after motion stops, seamlessly falling back to GPU `MoveRect` scrolling hints plus hybrid lossless LZ4 (small text/UI tiles) and fast JPEG (large motion regions).

---

## 2. Transport, Framing & Resource Limits

| Parameter | Value | Constant (`native_proto.rs` / `quic_transport.rs`) |
| :--- | :--- | :--- |
| Default TCP & UDP (QUIC) port | `4685` (TCP always active; optional QUIC UDP on same port, ALPN `versyxdesk-v2`) | `NATIVE_DEFAULT_PORT` / `QUIC_ALPN` |
| Protocol version | `2` | `NATIVE_PROTOCOL_VERSION` |
| TLS version | **TLS 1.3 only** (strict on both TCP and QUIC; no TLS 1.2 or plaintext fallback) | `build_server_tls_config` / `build_client_tls_config` / `build_quic_*_config` |
| Wire frame header | 4-byte big-endian `u32` payload length + 1-byte message tag + payload | `write_native_message` / `read_native_message_with_limit` |
| Max pre-auth packet | `8 KiB` | `MAX_PREAUTH_PACKET_BYTES` |
| Max post-auth packet | `32 MiB` | `MAX_NATIVE_PACKET_BYTES` |
| Max file transfer | `25 MiB` (legacy single-shot `0x25`) / **`2 GiB`** (chunked v2 `0x2E`/`0x2F`/`0x1E`, `256 KiB` chunks, `4 KiB` begin JSON, max `2` concurrent, resumable `.vxd-resume-*.part` + recursive folder batches up to `2,000` files / `4 GiB`) | `MAX_NATIVE_FILE_BYTES` / `MAX_CHUNKED_FILE_BYTES` / `FILE_CHUNK_SIZE` / `MAX_CONCURRENT_FILE_TRANSFERS` / `MAX_FILE_TRANSFER_BEGIN_BYTES` |
| Max remote shell I/O / concurrency | `1 KiB` control/event JSON (`0x3B`/`0x4A`), `16 KiB` binary I/O (`0x3C`/`0x49`), max `2` per client / `4` globally | `MAX_SHELL_CONTROL_BYTES` / `MAX_SHELL_IO_BYTES` / `MAX_CONCURRENT_SHELLS_PER_CLIENT` / `MAX_CONCURRENT_SHELLS_GLOBAL` |
| Max remote file browser JSON | `4 KiB` request (`0x3D`) / `128 KiB` response (`0x4B`) | `MAX_FILE_BROWSER_REQUEST_BYTES` / `MAX_FILE_BROWSER_RESPONSE_BYTES` |
| Max clipboard payload | `1 MiB` (UTF-8 text) / `16 MiB` PNG (`64 MiB` decoded RGBA, `7680×4320`) | `MAX_NATIVE_CLIPBOARD_BYTES` / `MAX_NATIVE_CLIPBOARD_IMAGE_BYTES` |
| Max telemetry / notice JSON | `1 KiB` | `MAX_NATIVE_TELEMETRY_BYTES` |
| Max UI tree request / response JSON | `4 KiB` / `512 KiB` (`<= 600` nodes, depth `<= 12`) | `MAX_NATIVE_UI_REQUEST_BYTES` / `MAX_NATIVE_UI_RESPONSE_BYTES` (`desktop/ui_tree.rs`) |
| Max remote host update request / status JSON | `512 B` / `4 KiB` | `MAX_NATIVE_HOST_UPDATE_REQUEST_BYTES` / `MAX_NATIVE_HOST_UPDATE_STATUS_BYTES` |
| Max audio frame payload | `16 KiB` (`4,000 B` for Opus) | `MAX_NATIVE_AUDIO_PACKET_BYTES` (`native_proto.rs`) / `MAX_AUDIO_OPUS_PACKET_BYTES` (`desktop/audio.rs`) |
| Max cursor shape payload | `128 KiB` wire / `128 × 128` RGBA (`64 KiB` decoded) | `MAX_NATIVE_CURSOR_PACKET_BYTES` / `MAX_NATIVE_CURSOR_DIM` / `MAX_NATIVE_CURSOR_RGBA_BYTES` |
| Max simultaneous subscribed monitors | `4` monitors (`256 B` JSON payload) | `MAX_SUBSCRIBED_MONITORS` / `MAX_SUBSCRIBE_MONITORS_PACKET_BYTES` |
| Max display mode request / response JSON | `512 B` / `8 KiB` (`<= 32` discrete modes, `800×600`..`7680×4320`, 15 s confirm) | `MAX_DISPLAY_MODE_REQUEST_BYTES` / `MAX_DISPLAY_MODE_RESPONSE_BYTES` / `MAX_DISPLAY_MODES_PER_RESPONSE` |
| Max Knock pending / Privacy Curtain JSON | `256 B` (`0x41`, 30 s default) / `128 B` (`0x33`) / `512 B` (`0x43`) | `MAX_AUTH_PENDING_BYTES` / `MAX_PRIVACY_CURTAIN_REQUEST_BYTES` / `MAX_PRIVACY_CURTAIN_STATUS_BYTES` |
| Max video codec config / frame / status | `256 B` (`0x34`, optional cellular ABR bounds) / **`4 MiB`** binary Annex-B (`0x44`) / `512 B` (`0x45`) | `MAX_VIDEO_CODEC_CONFIG_BYTES` / `MAX_VIDEO_FRAME_BYTES` / `MAX_VIDEO_CODEC_STATUS_BYTES` |
| Max native multi-touch / virtual gamepad | `25..=205 B` binary (`0x3F`, `5 B` header + `1..=10 × 20 B` contacts) / `17 B` BE (`0x3E`, slots `0..=3`) / `512 B` JSON (`0x4C`) | `MAX_TOUCH_EVENT_PAYLOAD_BYTES` / `GAMEPAD_EVENT_PAYLOAD_BYTES` / `MAX_GAMEPAD_STATUS_BYTES` |
| Max framebuffer size | `7680 × 4320` (8K) | `MAX_NATIVE_FB_WIDTH` / `MAX_NATIVE_FB_HEIGHT` |
| Max frame moves / tiles | `256` moves, `1024` tiles, `128 MiB` decoded bytes/frame | `MAX_NATIVE_*_PER_FRAME` |

### Host Concurrency & Anti-Abuse Limits (`versyxdesk-host/src/main.rs`)

- **Pre-auth concurrency cap:** `16` simultaneous unauthenticated TCP/QUIC TLS handshakes (`MAX_PREAUTH_CONCURRENT`, shared across both listeners).
- **Authenticated clients cap:** `4` concurrent desktop clients (`MAX_AUTHENTICATED_CLIENTS`, shared across TCP and QUIC).
- **Brute-force rate limiting:** `5` failed auth attempts from an IP within `5 minutes` locks that IP out for `60 seconds` (shared across TCP and QUIC).
- **Dead-peer timeout:** `30 seconds` read idle timeout (`CLIENT_READ_IDLE_TIMEOUT`); clients send periodic `Ping` (`0x26`) keepalives and expect `Pong` (`0x14`).

### 2.1 Optional QUIC (UDP + TLS 1.3) Multiplexed Transport (`quic_transport.rs`)

Versyx Native v2 optionally runs over **QUIC** (`quinn` + `rustls` over `ring`, ALPN `versyxdesk-v2`) on the exact same UDP port as TCP (`4685` by default), reusing the host's existing TLS certificate (`host-cert.der` / `host-key.der`), identical channel-bound mutual HMAC-SHA256 authentication (`ServerHello` → `ClientAuth` → optional `AuthPending` → `AuthResult`), pre-auth `8 KiB` packet cap, and pre-auth zero metadata disclosure:

- **Multiplexed Independent Lanes (eliminates TCP head-of-line blocking):**
  - **Control / Auth (`0x01`, client-initiated bidirectional stream #0):** Carries pre-auth handshake (`0x01`–`0x03`, `0x41`), clipboard, telemetry, `0x1C CursorShapeUpdate`, UI Automation, power/display/curtain/window control, attended support chat, file-transfer metadata/control (`0x2E`/`0x30`/upload & error/progress `0x1F`), remote file browser (`0x3D`/`0x4B`), `0x4C GamepadStatus`, `ShellEvent(PolicyChanged)`, and keepalives. Any extra stream or datagram opened before `AuthResult { ok: true }` is immediately closed with `QUIC_ERR_PREAUTH_VIOLATION`.
  - **Interactive Input (`0x02`, client → host unidirectional stream):** Carries mouse (`0x20`/`0x2C`), keyboard (`0x21`), relative mouse (`0x36`), stylus pen (`0x37`), pinch gestures (`0x38`), laser/annotations (`0x39`), virtual gamepad reports (`0x3E`), and native multi-touch frames (`0x3F`) isolated from bulk transfers and video bursts.
  - **Video / Media (`0x03`, host → client unidirectional stream):** Carries `0x10 FrameUpdate` and `0x44 VideoFrame` independent of control replies, shell I/O, and bulk transfers.
  - **Audio Fallback (`0x04`, host → client unidirectional stream, lazily opened):** Reliable fallback lane for `0x15 AudioFrame` when a packet exceeds `conn.max_datagram_size()` or peer datagrams are unavailable.
  - **Low-Latency Audio Datagrams (unreliable QUIC datagrams, host → client):** 20 ms Opus `AudioFrame` (`0x15`) packets transmit as zero-retransmit QUIC datagrams (`send_datagram`) whenever peer datagram MTU fits, automatically falling back to lane `0x04` otherwise.
  - **Remote Shell (`0x05`, client-initiated bidirectional stream):** Carries `0x3B ShellControl` + `0x3C ShellInput` (client → host) and `0x49 ShellOutput` + `0x4A ShellEvent(Opened/Exited/Error)` (host → client) strictly FIFO without stalling behind video or bulk file transfers.
  - **Bulk File Transfers (`0x06`, client-initiated bidirectional stream):** Carries `0x25 FileUpload` + `0x2F FileChunkUpload` (client → host) and `0x1E FileChunkData` + `0x1F FileTransferEvent(Download, Accepted|Completed)` (host → client) strictly FIFO at lowest priority isolated from interactive input, audio, and video.
- **Strict Lane Allowlisting & Automatic TCP Fallback:** Each lane validates allowed message tags (`QUIC_ERR_DISALLOWED_MESSAGE` on misuse). Clients default to **`Auto (QUIC + TCP)`** (attempting QUIC UDP first with bounded handshake timeout and instant transparent fallback to TCP TLS 1.3 if UDP is firewalled or unavailable, while never downgrading on certificate pin mismatch or invalid Access Token), or can pin **`QUIC Only`** / **`TCP Only`**. SSH jump-host tunnels remain on TCP (`Auto` routes via SSH TCP; `QUIC Only` + SSH is rejected upfront). On the host, QUIC UDP defaults to enabled (`allow_quic: true`, toggled live in Host Card **Settings (`⚙`)** or via `--allow-quic` / `--no-quic`, advertised via mDNS TXT `quic=1`).
- **Mobile Transport Resilience & Loopback Soak Verification (`versyxdesk-mobile-core/tests/soak_tests.rs`):** Native iOS and Android clients share the exact same TLS 1.3 + Happy-Eyeballs QUIC→TCP transport, cellular ABR profile (`300 kbps` floor, `4 s` GOP), 5-error hardware decode step-down (`HEVC → H.264 → Lossless Tiles` via `0x34 VideoCodecConfig`), and `set_network_changed()` Wi-Fi ↔ cellular reconnect wakeup — verified automatically in `.github/workflows/mobile-ci.yml` alongside multi-cycle 600-frame zero-leak soak tests. See [docs/MOBILE-RELEASE.md](MOBILE-RELEASE.md) for mobile CI, signing, and store distribution details.

---

## 3. Channel-Bound Mutual Authentication Handshake

On first run, `versyxdesk-host` generates a self-signed Ed25519/ECDSA X.509 certificate (`host-cert.der` / `host-key.der`) and an 80-bit high-entropy readable access token using a 31-character unambiguous alphabet (omitting `0/O/1/I/L`) formatted as `VXD-XXXX-XXXX-XXXX-XXXX`.

```mermaid
sequenceDiagram
    participant C as VersyxDesk Client
    participant H as VersyxDesk-Host (:4685)

    C->>H: TCP connect + TLS 1.3 handshake
    Note over C,H: Client extracts live peer cert_sha256 = SHA256(peer_cert_der)<br/>and verifies optional pinnedCertSha256 (from pairing URI fp=) before ClientAuth
    H->>C: 0x01 ServerHello { version: 2, nonce: server_nonce[32] }
    Note over H: Pre-auth zero disclosure: hostName, hostVersion, monitors,<br/>and resolutions are left empty until auth succeeds
    C->>C: Generate random client_nonce[32]<br/>client_hmac = HMAC-SHA256(token, "VDXP-AUTH-V2" || cert_sha256 || server_nonce || client_nonce)
    C->>H: 0x02 ClientAuth { hmacSha256: client_hmac, clientNonce, clientName, preferredQuality, audioCapable, enableAudio, clipboardImageCapable, telemetryCapable, uiAutomationCapable, remoteUpdateCapable, cursorShapeCapable, multiMonitorCapable }
    H->>H: Constant-time verify client_hmac against host cert_sha256
    alt Auth succeeds
        opt Host has require_approval_to_connect enabled (Attended "Knock to Connect")
            H->>C: 0x41 AuthPending { timeoutSecs: 30, pendingId }
            Note over H: Strictly ZERO host metadata until owner clicks Approve<br/>(token rotation or timeout immediately denies pending knocks)
        end
        H->>H: server_hmac = HMAC-SHA256(token, "VDXP-SERVER-V2" || cert_sha256 || server_nonce || client_nonce)
        H->>C: 0x03 AuthResult { ok: true, serverHmac, hostName, hostVersion, monitors, activeMonitor, width, height, ...capabilities }
        C->>C: Constant-time verify server_hmac against peer cert_sha256
        Note over C,H: Authenticated! Host wakes DXGI capture loop and streams frames.
    else Auth fails (or Knock denied / timed out)
        H->>H: Record IP failure (rate limiter / lockout on invalid HMAC) or Audit Knock outcome
        H->>C: 0x03 AuthResult { ok: false, message }
        H--xC: Close TLS stream
    end
```

### Why This Defeats Active MITM Relays Without Manual Cert Setup

Even without an explicit certificate pin saved on the client, both HMAC proofs bind the shared access token directly to the **exact DER SHA-256 digest of the TLS 1.3 server certificate** observed on the wire (`cert_sha256`):
- If an active proxy terminates TLS with its own certificate, the client computes `client_hmac` using the proxy's `cert_sha256`, which fails constant-time verification on the real host.
- Because the host returns a domain-separated `server_hmac` (`"VDXP-SERVER-V2"`) bound to both nonces and `cert_sha256`, a rogue server cannot impersonate the host without knowing the access token.
- When a `versyxdesk://` pairing link provides `fp=<64-hex>` (or `pinnedCertSha256` is configured on the saved host record), the client additionally enforces constant-time `SHA-256(peer_cert_der) == pinned_cert_sha256` verification (`subtle::ConstantTimeEq`) **before sending `ClientAuth`** and halts immediately without auto-retrying if the certificate ever mismatches.

---

## 4. Wire Message Tags

Every framed packet starts with `[len: u32 BE][tag: u8][body...]`:

| Tag | Name | Direction | Encoding / Summary |
| :--- | :--- | :--- | :--- |
| `0x01` | `ServerHello` | Host → Client | JSON (`version`, `nonce[32]`; post-auth fields empty) |
| `0x02` | `ClientAuth` | Client → Host | JSON (`hmacSha256`, `clientNonce`, `clientName`, `preferredQuality`, optional `audioCapable`, `enableAudio`, `clipboardImageCapable`, `telemetryCapable`, `uiAutomationCapable`, `remoteUpdateCapable`, `cursorShapeCapable`, `multiMonitorCapable`, `fileTransferV2Capable`, `powerActionsCapable`, `displayModeCapable`, `privacyCurtainCapable`, `authPendingCapable`, `videoH264Capable`, `videoHevcCapable`, `multiMonitorVideoCapable`, `relativeMouseCapable`, `penInputCapable`, `precisionGestureCapable`, `attendedSupportCapable`, `remoteShellCapable`, `fileBrowserCapable`, `touchInputCapable`, `gamepadCapable`, `mobileAbrCapable`) |
| `0x03` | `AuthResult` | Host → Client | JSON (`ok`, `message`, `serverHmac`, `hostName`, `hostVersion`, `monitors`, `activeMonitor`, `width`, `height`, optional `audioSupported`, `audioAllowed`, `audioSampleRate`, `audioChannels`, `clipboardImageSupported`, `telemetrySupported`, `uiAutomationSupported`, `uiAutomationAllowed`, `remoteUpdateSupported`, `remoteUpdateAllowed`, `hostInstallMode`, `cursorShapeSupported`, `multiMonitorSupported`, `fileTransferV2Supported`, `maxChunkedFileBytes`, `powerActionsSupported`, `powerActionsAllowed`, `hostMacAddress` [post-auth LAN MAC hint], `displayResizeSupported`, `displayResizeAllowed`, `headlessDisplay`, `privacyCurtainSupported`, `privacyCurtainAllowed`, `privacyCurtainActive`, `privacyCurtainLocalInputLocked`, `videoH264Supported`, `videoHevcSupported`, `multiMonitorVideoSupported`, `videoEncoderName`, `tokenLabel`, `tokenRole` [`owner` \| `view_only` \| `ai_agent` \| `support_guest` \| `custom`], `tokenExpiresAt`, `inputAllowed`, `clipboardAllowed`, `filesAllowed`, `windowControlSupported`, `relativeMouseSupported`, `penInputSupported`, `precisionGestureSupported`, `annotationsSupported`, `annotationsAllowed`, `supportChatSupported`, `supportChatAllowed`, `remoteShellSupported`, `remoteShellAllowed`, `fileBrowserSupported`, `fileBrowserAllowed`, `touchInputSupported`, `gamepadSupported`, `gamepadAllowed`, `gamepadDriverAvailable`, `mobileAbrSupported` — strictly post-auth when `ok == true`, never sent in `ServerHello` or `0x41 AuthPending`) |
| `0x10` | `FrameUpdate` | Host → Client | Binary (`seq`, `width`, `height`, `monitor_index`, `MoveRect[]`, `DirtyTile[]`) — multiplexed across both primary and subscribed secondary monitors over the single TLS 1.3 connection |
| `0x11` | `MonitorsChanged` | Host → Client | JSON (`monitors`, `activeMonitor`, `width`, `height`) |
| `0x12` | `ClipboardUpdate` | Host → Client | UTF-8 string (up to `1 MiB`) |
| `0x13` | `FileTransferAck` | Host → Client | JSON (`filename`, `ok`, `savedPath`, `error`) |
| `0x14` | `Pong` | Host → Client | `u64 BE` echo of `Ping` monotonic microsecond timestamp (single-use RTT matching) |
| `0x15` | `AudioFrame` | Host → Client | Binary (`seq: u32 BE`, `timestamp_ms: u32 BE`, `sample_rate: u32 BE`, `channels: u8`, `codec: u8` [`1 = Opus`], Opus bytes ≤ `4,000 B`) — sent only when client negotiated `audioCapable: true` |
| `0x16` | `AudioStatus` | Host → Client | JSON (`allowed`, `active`, optional `message`; ≤ `8 KiB`) — sent only when client negotiated `audioCapable: true` |
| `0x17` | `ClipboardImageUpdate` | Host → Client | Binary (`width: u32 BE`, `height: u32 BE`, validated PNG bytes ≤ `16 MiB`, decoded RGBA ≤ `64 MiB`) — sent only when client negotiated `clipboardImageCapable: true` |
| `0x18` | `HostTelemetry` | Host → Client | JSON (`cpuPercent`, `ramUsedMb`, `ramTotalMb`, `ramPercent`; ≤ `1 KiB`, sampled every 2s) — sent only when client negotiated `telemetryCapable: true` and host telemetry is enabled |
| `0x19` | `DisconnectNotice` | Host → Client | JSON (`reason`, `allowReconnect`; ≤ `1 KiB`) — sent only to `v0.1.8+` clients so host-owner kicks (`allowReconnect: false`) halt client auto-reconnect while host restarts (`allowReconnect: true`) reconnect automatically |
| `0x1A` | `UiTreeResponse` | Host → Client | JSON (`requestId`, `ok`, `error`, `desktopName`, `monitorIndex`, `windowTitle`, `processName` [basename only], `processId`, `focusedNodeId`, `truncated`, `elapsedMs`, `nodes[]`; ≤ `512 KiB`) — sent only when client negotiated `uiAutomationCapable: true`; password values and `Winlogon` `edit`/`document`/`custom`/`combobox` values are unconditionally redacted (`value: None`) |
| `0x1B` | `HostUpdateStatus` | Host → Client | JSON (`phase`: `idle` \| `checking` \| `downloading` \| `verifying` \| `installing` \| `restarting` \| `up_to_date` \| `failed`, optional `targetVersion`, `downloadedBytes`, `totalBytes`, `message`, `error`; ≤ `4 KiB`) — sent only when client negotiated `remoteUpdateCapable: true` |
| `0x1C` | `CursorShapeUpdate` | Host → Client | Binary (`shape_id: u64 BE`, `flags: u8` [`0` = hidden, `1` = visible], `standard: u8`, `width: u16 BE`, `height: u16 BE`, `hotspot_x: u16 BE`, `hotspot_y: u16 BE`, `encoding: u8` [`0 = None`, `1 = Lz4Rgba`], optional LZ4-compressed RGBA ≤ `128×128`; total ≤ `128 KiB`) — sent only when client negotiated `cursorShapeCapable: true`; standard OS cursors (`Arrow`, `IBeam`, `PointingHand`, `Crosshair`, `ResizeWe`, `ResizeNs`, `NotAllowed`) transmit as zero-bitmap 19-byte updates |
| `0x1D` | `FileListResponse` | Host → Client | JSON (`requestId`, `ok`, `files[]` [capped at 256 regular files inside `VersyxDesk Transfers`], optional `transfersDir`, `error`; ≤ `64 KiB`) — sent only when client negotiated `fileTransferV2Capable: true` |
| `0x1E` | `FileChunkData` | Host → Client | Binary (`transfer_id: u64 BE`, `seq: u32 BE`, `offset: u64 BE`, `flags: u8` [`bit 0 = eof`], raw bytes ≤ `256 KiB`) — queued on the host's **6th lowest-priority bulk tier** (`disconnect > ctrl > audio > clip_img > video > shell > bulk`) so large pulls never stall interactive frames, audio, shells, or keepalives |
| `0x1F` | `FileTransferEvent` | Host → Client | JSON (`transferId`, `direction`, `phase`: `accepted` \| `progress` \| `completed` \| `cancelled` \| `failed`, `filename`, `bytesTransferred`, `totalBytes`, optional `sha256`, `savedPath`, `error`, optional `resumeOffset`, `resumePrefixSha256`; ≤ `4 KiB`). Download `Completed` events travel on `bulk_tx` strictly FIFO behind the final `eof` chunk while errors/cancels preempt on `ctrl_tx`. |
| `0x20` | `MouseEvent` | Client → Host | Binary (`x: i32`, `y: i32`, `button_mask: u8`, `wheel_delta_y: i16`, `wheel_delta_x: i16`) |
| `0x21` | `KeyEvent` | Client → Host | Binary (`keysym: u32`, `pressed: u8`) |
| `0x22` | `ClipboardSet` | Client → Host | UTF-8 string (up to `1 MiB`) |
| `0x23` | `SelectMonitor` | Client → Host | `u32 BE` monitor index |
| `0x24` | `RequestKeyframe` | Client → Host | Empty body; triggers full-frame refresh |
| `0x25` | `FileUpload` | Client → Host | Binary (`name_len: u16 BE`, UTF-8 filename, raw bytes ≤ `25 MiB`) |
| `0x26` | `Ping` | Client → Host | `u64 BE` keepalive & RTT probe timestamp |
| `0x27` | `SetAudio` | Client → Host | 1-byte bool (`0` = stop streaming audio, `1` = resume) — sent only when host negotiated `audioSupported: true` |
| `0x28` | `ClipboardImageSet` | Client → Host | Binary (`width: u32 BE`, `height: u32 BE`, validated PNG bytes ≤ `16 MiB`, decoded RGBA ≤ `64 MiB`) — sent only when host negotiated `clipboardImageSupported: true` |
| `0x29` | `UiTreeRequest` | Client → Host | JSON (`requestId`, `scope`: `foreground` \| `desktop` \| `point`, `maxDepth` `1..12`, `maxNodes` `1..600`, `includeOffscreen`, optional `pointX`/`pointY`/`region`; ≤ `4 KiB`) — sent only when host negotiated `uiAutomationSupported: true`; strictly serialized (1 in-flight query per client) |
| `0x2A` | `HostUpdateRequest` | Client → Host | JSON (optional `targetVersion`: stable `MAJOR.MINOR.PATCH` SemVer, no prereleases or `+build`; ≤ `512 B`) — sent only when host negotiated `remoteUpdateSupported: true` and `remoteUpdateAllowed: true`; never carries download URLs or hashes (host strictly queries pinned official GitHub Releases HTTPS + `SHA256SUMS.txt` and enforces single-flight locking + anti-downgrade) |
| `0x2B` | `SubscribeMonitors` | Client → Host | JSON (`monitors: u32[]`, deduplicated, `<= 4` entries, ≤ `256 B`) — sent only when host negotiated `multiMonitorSupported: true`; spawns per-monitor secondary capture loops on the host (0% idle CPU when empty or unsubscribed) and auto-resubscribes on reconnect |
| `0x2C` | `MonitorMouseEvent` | Client → Host | Binary (`monitor_index: u32 BE`, `x: i32 BE`, `y: i32 BE`, `button_mask: u8`, `wheel_delta_y: i16 BE`, `wheel_delta_x: i16 BE`; exact 17 bytes) — sent only when host negotiated `multiMonitorSupported: true`; routes pointer & scroll coordinates directly to the specified remote monitor's virtual-desktop rect without switching the primary monitor |
| `0x2D` | `FileListRequest` | Client → Host | JSON (`requestId`; ≤ `256 B`) — sent only when host negotiated `fileTransferV2Supported: true`; lists regular non-symlink files directly inside the host's `VersyxDesk Transfers` folder |
| `0x2E` | `FileTransferBegin` | Client → Host | JSON (`transferId`, `direction`: `upload` \| `download`, `filename`, `totalBytes` ≤ `2 GiB`, optional `sha256`, plus `v0.1.28+` optional `relativePath`, `remoteDir`, `resumeKey`, `resumeOffset`, `resumePrefixSha256` [strictly stripped for `<= v0.1.27` hosts]; ≤ `4 KiB`) — sent only when host negotiated `fileTransferV2Supported: true` (max 2 concurrent transfers per connection) |
| `0x2F` | `FileChunkUpload` | Client → Host | Binary (`transfer_id: u64 BE`, `seq: u32 BE`, `offset: u64 BE`, `flags: u8` [`bit 0 = eof`], raw bytes ≤ `256 KiB`) — drained from the client's bounded lowest-priority bulk queue behind interactive input/control traffic |
| `0x30` | `FileTransferCancel` | Client → Host | JSON (`transferId`, optional `reason`; ≤ `512 B`) — high-priority control abort triggering immediate `.vxd-part-*.tmp` and `.vxd-resume-*.part` deletion |
| `0x31` | `PowerActionRequest` | Client → Host | JSON (`requestId`, `action`: `lock` \| `sleep` \| `restart`; ≤ `256 B`) — sent only when host negotiated `powerActionsSupported: true` and `powerActionsAllowed: true`; strictly human-only (never exposed to MCP/AI) |
| `0x32` | `DisplayModeRequest` | Client → Host | JSON (`requestId`, `op`: `query_modes` \| `apply_mode` \| `confirm_mode` \| `revert_pending` \| `restore_original`, `monitorIndex`, optional `width`/`height`/`refreshHz`/`dpiScalePct` [`100`/`125`/`150`/`175`/`200`]/`autoRestoreOnDisconnect`; ≤ `512 B`) — strictly human-only (never exposed to MCP/AI); `apply_mode` is gated on opt-in host `allow_display_resize` and validated with `CDS_TEST` + non-registry `ChangeDisplaySettingsExW` |
| `0x33` | `PrivacyCurtainRequest` | Client → Host | JSON (`enabled`, `lockLocalInput`; ≤ `128 B`) — sent only when host negotiated `privacyCurtainSupported: true` and `privacyCurtainAllowed: true`; strictly human-only (never exposed to MCP/AI) |
| `0x34` | `VideoCodecConfig` | Client → Host | JSON (`mode`: `auto` \| `tiles` \| `h264` \| `hevc`, `maxBitrateKbps` [`0` = Auto `15 Mbps` desktop / `4 Mbps` cellular; else `1,500..=50,000` desktop or `300..=50,000` cellular], `losslessTextRefinement` [default `true`], `hdrToneMap`: `aces` \| `reinhard` [default `aces`], optional cellular ABR bounds `minBitrateKbps` [`0` = profile default `1,500` / `300`, else `300..=effectiveMax`], `maxFps` [`0` = host default, else `10..=120`], `keyframeIntervalSecs` [`0` = `2 s` desktop / `4 s` cellular, else `2..=10`], `lowBandwidthProfile` [default `false`; omitted when `0`/`false` for byte-identical desktop payloads]; ≤ `256 B`) — sent only when both endpoints support H.264/HEVC video coding |
| `0x35` | `WindowControlRequest` | Client → Host | JSON (`requestId`, `action`: `list` \| `focus` with positive `hwnd`; ≤ `256 B`) — sent only when host negotiated `windowControlSupported: true`; runs off Tokio workers on the dedicated `"versyxdesk-host-uia"` thread (blocks `Winlogon` / `pause_screen`; `focus` requires both host & token `allow_input`) |
| `0x36` | `RelativeMouseEvent` | Client → Host | Binary (`dx: i32 BE`, `dy: i32 BE` clamped to `[-32768..=32768]`, `button_mask: u8` [`0x01=L`, `0x02=M`, `0x04=R`, `0x08=X1`, `0x10=X2`], `wheel_delta_y: i16 BE`, `wheel_delta_x: i16 BE`; exact 13 bytes) — sent only when host negotiated `relativeMouseSupported: true` and strictly human-only (never exposed to MCP/AI); host injects pure relative Win32 `SendInput` `MOUSEEVENTF_MOVE` (no `MOUSEEVENTF_ABSOLUTE`) + 5-button edges + wheels; client pairs with `Grab All Keys` (`WM_INPUT` + `ClipCursor` + unconditional focus-loss & escape-chord auto-release) |
| `0x37` | `PenEvent` | Client → Host | Binary (`monitor_index: u32 BE`, `x: i32 BE`, `y: i32 BE`, `phase: u8` [`0=HoverEnter`, `1=HoverMove`, `2=Down`, `3=Move`, `4=Up`, `5=HoverLeave`, `6=Cancel`], `pen_flags: u8` [`0x01=Barrel`, `0x02=Inverted`, `0x04=Eraser`], `pressure: u16 BE` [`0..=1024`], `tilt_x: i8` [`-90..=90`], `tilt_y: i8` [`-90..=90`], `rotation: u16 BE` [`0..=359`]; exact 20 bytes) — sent only when host negotiated `penInputSupported: true` and strictly human-only; client intercepts `WM_POINTER*` (`PT_PEN` only) over remote canvases via `GetPointerPenInfoHistory` and host injects Windows Ink via lazy `CreateSyntheticPointerDevice(PT_PEN)` + `InjectSyntheticPointerInput` with automatic mouse fallback on Secure Desktop / errors |
| `0x38` | `PinchGestureEvent` | Client → Host | Binary (`monitor_index: u32 BE`, `x: i32 BE`, `y: i32 BE`, `phase: u8` [`0=Start`, `1=Update`, `2=End`, `3=Cancel`], `flags: u8` [`0x01=PreferTouchPinch`], `scale_delta_ppm: i32 BE` [`±500,000` ppm = `±50%`, `0` on non-Update]; exact 18 bytes) — sent only when host negotiated `precisionGestureSupported: true` and strictly human-only; host defaults to smooth `Ctrl + High-Res Wheel` (`PinchWheelAccumulator`, preserving physical `Ctrl`) or optional lazy 2-finger `PT_TOUCH` `InjectSyntheticPointerInput` with automatic `Ctrl+Wheel` fallback on Secure Desktop / errors |
| `0x39` | `AnnotationEvent` | Client → Host | JSON (`kind`: `laser_move` \| `laser_off` \| `stroke_segment` \| `clear_all`; `stroke_segment` carries ≤ `64` clamped `AnnotationPoint`s & thickness `2..=12 px`; ≤ `4 KiB`) — sent only when host negotiated `annotationsSupported: true`; strictly human-only (`TokenRole::AiAgent` blocked) and gated on host `allow_attended_support` |
| `0x3A` | `SupportChatMessage` | Client → Host | JSON (`text` [BiDi/control-sanitized, ≤ `1000` chars & ≤ `3072` UTF-8 bytes, non-empty], optional `clientMsgId`, optional advisory `senderName` [ignored by the host, which always stamps authenticated `ClientAuth.clientName` to prevent spoofing]; ≤ `4 KiB`) — sent only when host negotiated `supportChatSupported: true`; strictly human-only (`TokenRole::AiAgent` blocked), ephemeral RAM-only, and per-client rate-limited (`20` messages / `10 s`) |
| `0x3B` | `ShellControl` | Client → Host | JSON (`op`: `open` `{ shellId, kind: power_shell \| windows_power_shell \| cmd, cols, rows, initialCwd? }` \| `resize` `{ shellId, cols, rows }` \| `close` `{ shellId }`; ≤ `1 KiB`) — sent only when host negotiated `remoteShellSupported: true`; strictly primary `Owner`-only, human-only (zero MCP exposure), and gated on opt-in host `allow_remote_shell` |
| `0x3C` | `ShellInput` | Client → Host | Binary (`shell_id: u32 BE` + raw VT100/UTF-8 stdin bytes ≤ `16 KiB`) — drained on client medium priority below interactive input and above bulk transfers; strictly Owner-only & human-only |
| `0x3D` | `FileBrowserRequest` | Client → Host | JSON (`requestId`, `op`: `list_roots` \| `list_dir` \| `walk_folder` [paginated with monotonic `cursor`] \| `create_dir` \| `rename` \| `delete` [non-recursive]; ≤ `4 KiB`) — sent only when host negotiated `fileBrowserSupported: true`; strictly primary `Owner`-only, human-only (zero MCP exposure), and gated on opt-in host `allow_file_browser` (with `walk_folder` on `VersyxDesk Transfers` permitted for recursive folder pulls) |
| `0x3E` | `GamepadEvent` | Client → Host | Binary (`17 B BE`: `slot: u8` [`0..=3`], `flags: u8` [`bit 0 = connected`], `reserved: u8` [`0`], `buttons: u16 BE` [masked `& 0xF7FF`, `XINPUT_GAMEPAD` layout], `left_trigger: u8`, `right_trigger: u8`, `thumb_lx: i16 BE`, `thumb_ly: i16 BE`, `thumb_rx: i16 BE`, `thumb_ry: i16 BE`, `seq: u16 BE`) — sent only when host negotiated `gamepadSupported: true`; strictly opt-in (`allow_gamepad`, default `false`), primary `Owner`-only, and human-only (zero MCP exposure); `connected == false` neutralizes and unplugs the slot |
| `0x3F` | `TouchEvent` | Client → Host | Binary (`5 B` header: `monitor_index: u32 BE`, `contact_count: u8` [`1..=10`], followed by `contact_count × 20 B` contacts: `contact_id: u32 BE`, `phase: u8` [`0=Down`, `1=Move`, `2=Up`, `3=Cancel`], `flags: u8` [`0x01=Primary`, `0x02=Confidence`], `x: i32 BE`, `y: i32 BE`, `contact_width: u16 BE` [`<= 512`], `contact_height: u16 BE` [`<= 512`], `pressure: u16 BE` [`0..=1024`]; `25..=205 B`, unique `contact_id` per frame) — sent only when host negotiated `touchInputSupported: true`; strictly human-only (`TokenRole::AiAgent` blocked, zero MCP exposure); host injects via lazy Win32 `CreateSyntheticPointerDevice(PT_TOUCH, 10)` + `InjectSyntheticPointerInput` with automatic primary-finger mouse fallback on Secure Desktop (`Winlogon`) or unsupported OS builds (respecting `allow_input`) |
| `0x40` | `PowerActionResult` | Host → Client | JSON (`requestId`, `action`, `ok`, `message`, optional `error`, optional `code`: `policy_disabled` \| `busy` \| `os_failed`; ≤ `1 KiB`, tag `0x40` avoids `0x20 MouseEvent`) — sent only when client negotiated `powerActionsCapable: true`; `Restart` invokes `InitiateSystemShutdownExW` (3s grace) first and only sends `ok: true` + `DisconnectNotice { allowReconnect: true }` on success, while `Sleep` pre-checks privilege & `IsPwrSuspendAllowed` before sending `ok: true` + `DisconnectNotice { allowReconnect: false }` and invoking `SetSuspendState` |
| `0x41` | `AuthPending` | Host → Client | JSON (`timeoutSecs` [`5..=120`, default `30`], `pendingId`; ≤ `256 B`) — emitted strictly *after* constant-time client HMAC-SHA256 verification when host has `require_approval_to_connect` enabled and client negotiated `authPendingCapable: true`; carries zero host metadata until approved |
| `0x42` | `DisplayModeResponse` | Host → Client | JSON (`requestId` [`0` for unsolicited 15s rollback/restore], `ok`, `monitorIndex`, `currentMode`, `currentDpiScalePct`, `supportedModes[]` [≤ `32`], `modified`, `awaitingConfirm`, `confirmTimeoutSecs`, `resizeAllowed`, `headlessStatus`, `message`, `error`, `code`; ≤ `8 KiB`) — sent only when client negotiated `displayModeCapable: true` |
| `0x43` | `PrivacyCurtainStatus` | Host → Client | JSON (`active`, `localInputLocked`, `allowed`, optional `message`/`error`; ≤ `512 B`) — authoritative host curtain status broadcast whenever enabled, disabled (including local `Ctrl+Alt+Esc` / `Ctrl+Alt+Del` / Secure Desktop teardown), or rejected by policy |
| `0x44` | `VideoFrame` | Host → Client | Binary (`26 B` header: `seq: u64 BE`, `monitor_index: u32 BE`, `width: u32 BE`, `height: u32 BE`, `codec: u8` [`1 = H264`, `2 = Hevc`], `flags: u8` [`bit 0 = keyframe`], `bitrate_kbps: u32 BE` + Annex-B bitstream up to `4 MiB`) — decoded off-thread by `VideoDecodeWorker` via bounded per-monitor Windows Media Foundation decoder slots (up to `4` simultaneous displays when `multiMonitorVideoCapable` & `multiMonitorVideoSupported` negotiate `true`; legacy `<= v0.1.25` clients stay on `0x10 FrameUpdate` tiles for secondary displays); client auto-requests a keyframe on decode error #1 and degrades cleanly after 5 consecutive errors |
| `0x45` | `VideoCodecStatus` | Host → Client | JSON (`activeCodec`: `tiles` \| `h264` \| `hevc`, `hardwareAccelerated`, optional `encoderName`, `targetBitrateKbps`, `losslessTextRefinement`, `h264Supported`, `hevcSupported`, `hdrActive`, `hdrToneMap`, `zeroCopyGpu`, `activeVideoMonitors` [`0..=4`], optional cellular telemetry `minBitrateKbps`, `effectiveFps`, `lowBandwidthProfile`, optional `message`; strictly fitted to ≤ `512 B`) — authoritative codec, HDR, zero-copy GPU & ABR status emitted on negotiation, mode changes, or runtime encoder fallback |
| `0x46` | `WindowControlResponse` | Host → Client | JSON (`requestId`, `ok`, `windows[]` [≤ `32` visible uncloaked top-level `RemoteWindowInfo` entries with sanitized titles & process basenames, zero `Winlogon` exposure], optional `focusedHwnd`, optional `error`; ≤ `16 KiB`) |
| `0x47` | `AnnotationStatus` | Host → Client | JSON (`allowed`, `active`, `capturedInVideo` [`false` when `WDA_EXCLUDEFROMCAPTURE` succeeded so client renders 0 ms local vectors, `true` when DXGI captures host overlay directly], optional `message`, optional `error` [each ≤ `160` UTF-8 bytes]; ≤ `512 B`) — sent only to non-`AiAgent` clients that negotiated `attendedSupportCapable: true` |
| `0x48` | `SupportChatEvent` | Host → Client | JSON (`id` [`0` for per-client system error notices], `sender`: `host` \| `client` \| `system`, `senderName`, `text` [≤ `1000` chars & ≤ `3072` UTF-8 bytes], `timestampMs`, optional `clientMsgId`; ≤ `4 KiB`) — broadcast to connected non-`AiAgent` human clients with `attendedSupportCapable: true` (per-client chat policy/rate-limit errors use `sender: system` with `id: 0`) |
| `0x49` | `ShellOutput` | Host → Client | Binary (`shell_id: u32 BE` + raw ConPTY VT100/UTF-8 bytes ≤ `16 KiB`) — queued on the host's dedicated 5th priority tier (below video, above bulk file transfers) and delivered strictly FIFO on a dedicated client broadcast channel bypassing the 4-slot video queue and `/ws/events` |
| `0x4A` | `ShellEvent` | Host → Client | JSON (`kind`: `opened` \| `exited` [queued strictly FIFO behind final `0x49 ShellOutput`] \| `error` \| `policy_changed`; ≤ `1 KiB`) — toggling `allow_remote_shell` off terminates all active ConPTY Job Objects immediately and broadcasts `policy_changed { allowed: false }` |
| `0x4B` | `FileBrowserResponse` | Host → Client | JSON (`requestId` [`0` for unsolicited policy broadcast], `ok`, `allowed`, `roots[]`, `currentPath`, `parentPath`, `entries[]` [with `isReparse` flag], paginated `walkFiles[]`/`walkEmptyDirs[]`/`walkCursor`/`nextCursor`/`totalWalkBytes`/`truncated`, `message`, `error`; ≤ `128 KiB`) |
| `0x4C` | `GamepadStatus` | Host → Client | JSON (`kind`: `policy` \| `slot_state` \| `rumble` \| `error`, `allowed`, `driverState`: `not_installed` \| `ready` \| `error`, optional `slot` [`0..=3`], `connected`, `activeSlotsMask` [`0..=0x0F`], optional `ledNumber` [`0..=3`], `largeMotor`, `smallMotor`, optional `code`: `policy_disabled` \| `driver_missing` \| `slot_busy` \| `io_error`, optional `message`; strictly fitted to ≤ `512 B`) — emitted only to primary `Owner` clients with `gamepadCapable: true`; probes optional ViGEmBus kernel driver (`GUID_DEVINTERFACE_BUSENUM_VIGEM`) via Win32 SetupAPI + IOCTLs with zero hard driver dependency, coalesces rumble at `<= 30 Hz` (never dropping `(0, 0)` motor-stop), throttles error notices to `<= 1 / 2 s`, and neutralizes/unplugs all client slots on disconnect, policy disable, or host shutdown |

---

## 5. Adaptive Media Foundation Video Codec & Hybrid Dirty-Tile Compression

Versyx Native v2 supports two complementary video pipelines over the same TLS 1.3 connection:

### 5.1 Adaptive Hardware Video Stream (`0x34` / `0x44` / `0x45`) + Lossless LZ4 Text Polish

Using built-in Windows Media Foundation (`Win32_Media_MediaFoundation`, zero bundled FFmpeg/DLLs), both host and client lazily probe MFT codecs once via `OnceLock`:
- **Automatic fallback chain:** `HEVC HW → H.264 HW → H.264 SW → Hybrid LZ4/JPEG Tiles`. HEVC is strictly **hardware-only** (never falls back to slow software HEVC), while H.264 supports NVENC / QuickSync / AMF hardware MFTs plus Windows' built-in software H.264 MFT.
- **Zero-copy GPU studio-BT.709 NV12 & HDR→SDR pipeline:** Hardware encoders bind `IMFDXGIDeviceManager` + a 4-slot `ID3D11VideoProcessor` (`B8G8R8A8_UNORM` full-range sRGB → `DXGI_FORMAT_NV12` studio BT.709 with 1:1 odd-dimension edge padding) so both SDR DXGI frames and GPU-tonemapped HDR (`R16G16B16A16_FLOAT` / `R10G10B10A2_UNORM`) frames stream directly from VRAM into NVENC / QuickSync / AMF with zero full-frame CPU staging readback during motion (gracefully falling back to CPU `BGRA → NV12` if an MFT declines D3D11), configuring low-latency `ICodecAPI` (`0` B-frames, dynamic average bitrate, IDR keyframe on demand).
- **Multi-monitor hardware video (`multiMonitorVideoCapable` / `multiMonitorVideoSupported`):** When both peers negotiate multi-monitor video, each subscribed secondary monitor (up to 4 total displays) runs its own zero-copy `HostVideoSession` (with independent fallback `HEVC HW → H.264 HW → H.264 SW → Tiles` if GPU HW encoder session caps are reached), decoded on the client's single lazy `"versyxdesk-mf-video-dec"` thread with isolated per-monitor DPB slots and immediate pruning on unsubscribe or `MonitorsChanged` swap. Legacy `<= v0.1.25` clients never receive secondary-monitor `0x44 VideoFrame` packets and stay on `0x10 FrameUpdate` tiles.
- **Adaptive Bitrate (ABR) & Cellular-Friendly Bounds:** Tracks EWMA encode/flush latency (500 ms window, freshness-gated across idle periods) and bounded queue backpressure (`1.5–50 Mbps`, default Auto ceiling `15 Mbps`) without ever silently dropping H.264/HEVC P-frames. When a mobile client requests `lowBandwidthProfile: true` (or explicit `minBitrateKbps` / `maxFps` / `keyframeIntervalSecs`) via `0x34 VideoCodecConfig` after negotiating `mobileAbrCapable` / `mobileAbrSupported`, the host preserves desktop 4K60 defaults untouched while activating cellular-friendly bounds: `300 kbps` bitrate floor (`VIDEO_CELLULAR_MIN_BITRATE_KBPS`), `4,000 kbps` Auto ceiling (`55%` startup rate), fine `100 kbps` upward steps below `1.5 Mbps`, `+150 kbps` upward-hysteresis capture FPS tiering (`15 / 24 / 30 / ceiling` FPS), `4 s` default GOP (`2..=10 s` configurable), monotonic 100 ns Media Foundation sample timestamps, and symmetric MF rate-control bitrate compensation against the negotiated `fps_ceiling()`.
- **Lossless LZ4 RGB444 Text Refinement:** When `losslessTextRefinement: true` (default), small dirty text edits (`≤ 35%` screen area, 0 moves) stage only the dirty rects via partial `CopySubresourceRegion` as lossless LZ4 RGB444 tiles, and ~`750 ms` after full-screen motion pauses (`1,500 ms` in cellular `lowBandwidthProfile` mode), the host lazily copies its retained VRAM frame once to staging and emits a 100% lossless LZ4 RGBA tile strip pass (`0x10 FrameUpdate`, capped at `18 MiB`) to eliminate YUV 4:2:0 chroma subsampling blur on IDE code and UI text.

### 5.2 Hybrid Dirty-Tile Compression (`0x10 FrameUpdate`)

When operating in `Tiles` mode, streaming secondary multi-monitor displays to legacy `<= v0.1.25` clients, or emitting a lossless text polish pass, each `FrameUpdate` (`0x10`) sends GPU-reported `MoveRect` blits first (applied in order on the client framebuffer) followed by `DirtyTile` rectangles:

| `TileEncoding` | Tag | When Selected |
| :--- | :--- | :--- |
| `Lz4Rgba` | `1` | Tiles with `width × height ≤ 65,536` pixels (e.g. `256×256` or smaller) — lossless RGBA compressed with `lz4_flex` for razor-sharp IDE/terminal text. |
| `Jpeg` | `2` | Larger motion regions (`> 65,536` pixels) — fast RGB JPEG (decoded via SIMD-accelerated `zune-jpeg`) for smooth 60 FPS video and full-screen scrolling over LAN or Tailscale. |
| `RawRgba` | `3` | Fallback if LZ4 output does not shrink raw RGBA bytes. |

---

## 6. Windows Host Agent (`versyxdesk-host`) Details

### Live Host-Side Permissions

The host companion exposes six atomic flags toggled instantaneously from the GPUI status card (`ui.rs`) without disconnecting active sessions:

- **`allow_input`**: Drops incoming `MouseEvent` / `KeyEvent` / `TouchEvent` / `GamepadEvent` packets when disabled, releasing held keys/touches and immediately neutralizing & unplugging any active virtual Xbox 360 gamepads.
- **`allow_clipboard`**: Suppresses both incoming `ClipboardSet`/`ClipboardImageSet` writes and outgoing `ClipboardUpdate`/`ClipboardImageUpdate` broadcasts when disabled (and discards changes copied during the disabled or Secure Desktop window so secrets are never retroactively leaked).
- **`allow_files`**: Rejects incoming legacy `0x25 FileUpload`, `0x2D FileListRequest`, and `0x2E FileTransferBegin` requests when disabled, and immediately aborts any in-flight chunked upload or download mid-stream with `.vxd-part-*.tmp` cleanup.
- **`allow_audio`**: Halts WASAPI loopback capture and suppresses outgoing `AudioFrame` packets when disabled, broadcasting `AudioStatus { allowed: false }` to audio-capable clients.
- **`allow_ui_automation`**: Controls on-demand Win32 `IUIAutomation` queries (`0x29`/`0x1A`); when disabled (live via Host Card **"UI inspection"** toggle, `--no-ui-automation`, or `host.json`), incoming `UiTreeRequest` packets are immediately rejected without metadata leakage (0% idle CPU when unused).
- **`pause_screen`**: Freezes outgoing frame streaming and blocks incoming `UiTreeRequest` privacy-shield inspection while keeping the connection alive.

In addition, eleven persisted host policies live inside the Host Card **Settings (`⚙`)** popover (`host.json`, Named Pipe IPC `PermissionKind::{Quic, RemoteUpdate, Discovery, PowerActions, DisplayResize, PrivacyCurtain, RequireApproval, AttendedSupport, RemoteShell, FileBrowser, Gamepad}`):
- **`allow_quic`** *(default `true`; CLI `--allow-quic` / `--no-quic`)*: Enables the optional QUIC (UDP + TLS 1.3, ALPN `versyxdesk-v2`) listener alongside TCP on the same port (`4685`). Toggling `allow_quic` binds or stops the UDP QUIC endpoint live without interrupting TCP availability; if UDP bind fails, the host continues serving TCP TLS 1.3 cleanly.
- **`allow_attended_support`** *(default `true`; CLI `--allow-attended-support` / `--no-attended-support`)*: Controls whether authenticated human clients (`Owner`, `ViewOnly`, `SupportGuest`, `Custom`; strictly excluded for `AiAgent`) can use live Screen Annotations (`0x39`/`0x47`) and ephemeral Attended Support Chat (`0x3A`/`0x48`).
- **`allow_remote_shell`** *(default `false`, opt-in; CLI `--allow-remote-shell` / `--no-remote-shell`)*: Controls whether authenticated primary **Owner** human clients can launch interactive Windows ConPTY shells (`PowerShell`, `Windows PowerShell`, `CMD`, max `2` per client / `4` globally) via `0x3B`/`0x3C`. Every shell runs inside a dedicated `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` Job Object so closing the tab, disconnecting, or toggling `allow_remote_shell` off terminates the entire child process tree immediately. In `SYSTEM` service mode, launch strictly uses `WTSQueryUserToken` + `CreateEnvironmentBlock` + `CreateProcessAsUserW` and **fails closed** when no interactive user is signed in (never spawning a `NT AUTHORITY\SYSTEM` shell). Session starts log only shell flavor metadata in `audit-history.json` (`>_` pills) — zero command input or output is ever logged.
- **`allow_file_browser`** *(default `false`, opt-in; CLI `--allow-file-browser` / `--no-file-browser`)*: Controls whether authenticated primary **Owner** human clients can browse Quick Places/drives, list directories, create folders, rename entries, delete regular files/empty folders, or upload/pull files directly into arbitrary browsed directories (`0x3D`/`0x4B`). Enforces UNC/device-path blocking, Windows reserved name checks, reparse/junction/symlink rejection (preserving OneDrive Cloud Files), and fail-closed `ActiveUserImpersonationGuard` in `SYSTEM` service mode.
- **`allow_gamepad`** *(default `false`, opt-in; CLI `--allow-gamepad` / `--no-gamepad`)*: Controls whether authenticated primary **Owner** human clients can inject virtual Xbox 360 controllers (`0x3E GamepadEvent` / `0x4C GamepadStatus`, slots `0..=3`). Never granted to non-Owner scoped tokens (`create_scoped_token` & config load unconditionally clamp `allow_gamepad = false`) and never exposed to MCP or autonomous AI. Uses optional runtime ViGEmBus driver detection (`GUID_DEVINTERFACE_BUSENUM_VIGEM` SetupAPI + native IOCTLs, zero hard driver or external C/C++ dependency), returning structured `driver_missing` status cleanly if ViGEmBus is absent, enforcing 3-state atomic slot reservation (`Vacant`/`Plugging`/`Active`) with live `SeqCst` atomic fencing (`session_alive` / `allow_gamepad` / `allow_input`), forwarding coalesced `<= 30 Hz` XInput rumble feedback, and unconditionally sending neutral zeroed reports + unplugging on disconnect, toggle-off, or shutdown.
- **`allow_remote_update`** *(default `false`, opt-in)*: Controls whether authenticated clients can trigger 1-click verified remote host self-updates via `0x2A HostUpdateRequest`. Re-checked right before swapping the binary (anti-TOCTOU).
- **`allow_power_actions`** *(default `false`, opt-in; CLI `--allow-power-actions` / `--no-power-actions`)*: Controls whether authenticated human clients can execute confirmed `Lock`, `Sleep`, or `Restart` requests via `0x31 PowerActionRequest`. Re-checked live right before execution with a single-flight concurrency lock. In `SYSTEM` service mode, `Lock` executes `rundll32.exe user32.dll,LockWorkStation` under the active interactive console user token (`WTSQueryUserToken` + `CreateProcessAsUserW` + `CREATE_NO_WINDOW`).
- **`allow_display_resize`** *(default `false`, opt-in; CLI `--allow-display-resize` / `--no-display-resize`)*: Controls whether authenticated human clients can apply dynamic remote display resolution and DPI changes via `0x32 DisplayModeRequest`. All mode changes dry-run via `CDS_TEST`, apply without writing the permanent Windows registry (so reboot always restores clean defaults), enforce a 15-second Keep/Revert rollback timer, and auto-restore the original resolution & DPI when the last modifying client disconnects. Also detects already-installed Windows Virtual Display Drivers (MikeTheTech VDD, Parsec VDD, IddSampleDriver, generic UMDF IDD) with Host Card quick-setup guidance for headless PCs.
- **`allow_privacy_curtain`** *(default `false`, opt-in; CLI `--allow-privacy-curtain` / `--no-privacy-curtain`)*: Controls whether authenticated human clients can engage Privacy Curtain blackout mode (`0x33 PrivacyCurtainRequest`). Spawns a topmost blackout window across all virtual monitors with `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)` verified **fail-closed** via `GetWindowDisplayAffinity` so DXGI still captures the live desktop cleanly while physical monitors stay black. Optional local physical mouse/keyboard suppression (`WH_KEYBOARD_LL` / `WH_MOUSE_LL`) passes through remote injected `SendInput` (`LLKHF_INJECTED` / `LLMHF_INJECTED`) while preserving unconditional `Ctrl+Alt+Del`, local `Ctrl+Alt+Esc`, Secure Desktop watchdog, and RAII disconnect/policy teardown.
- **`require_approval_to_connect`** *(default `false`, opt-in; CLI `--require-approval` / `--no-require-approval`)*: Enables Attended "Knock to Connect". After constant-time client HMAC-SHA256 verification succeeds, the host queues a bounded pending knock (max 3 globally, max 1 per IP, 30-second timeout), sends zero-metadata `0x41 AuthPending`, and flashes/restores the Host Card with **Approve** / **Deny** controls. Rotating the Access Token immediately denies all pending knocks, and denials/timeouts are logged to `audit-history.json` (`ApprovalDenied` / `ApprovalTimedOut`).
- **`allow_discovery`** *(default `true` on non-loopback IPv4 binds)*: Controls the zero-idle-CPU Tokio IOCP LAN mDNS responder (`_versyxdesk._tcp.local.` on `224.0.0.251:5353`). Never runs on loopback (`127.0.0.1` / `::1`) or IPv6-only binds, emits an RFC 6762 goodbye (`TTL = 0`) when toggled off or shutting down cleanly, and advertises **only** instance name, private RFC 1918 / RFC 3927 LAN IPv4, port, protocol (`proto=2`), host version (`ver=`), and 16-hex certificate fingerprint prefix (`fp=`) — never access tokens or monitor metadata.

### Multi-Token Scoped Access, Expiring Guest Links & DPAPI At-Rest Sealing

In addition to the primary **Owner** Access Token, `versyxdesk-host` supports up to **16 named, individually revocable scoped tokens** stored DPAPI-sealed inside `host.json` (`vxd-dpapi-v1:`, strictly account-scoped — interactive user DPAPI in standalone mode or `NT AUTHORITY\SYSTEM` DPAPI + `SYSTEM`/`Administrators` Protected DACL in Windows Service mode with automatic re-sealing on service migration):
- **Constant-time multi-token evaluation:** On `0x02 ClientAuth`, the host evaluates `verify_client_auth_hmac` across the Owner token and all active (non-revoked, non-expired, non-exhausted) scoped tokens without early exit, preventing timing side channels that leak token count or match position.
- **Per-client capability scopes (`TokenRole` / `TokenPermissions`):**
  - `Owner` (full access governed by live Host Card toggles & opt-in policies)
  - `ViewOnly` (display only — input, clipboard, files, audio, UIA, and all host admin ops blocked; client auto-locks to `Watch` mode)
  - `AiAgent` (input, clipboard, files, UIA allowed; strictly excluded from host-admin capabilities like updates, power, display resize, and privacy curtain)
  - `Guest` (time-limited support preset with optional expiry TTL and single-use / multi-use limits; host-admin ops always disabled)
  - `Custom` (per-token fine-grained toggles for `input`, `clipboard`, `files`, `audio`, `ui_automation`, always intersected with live global Host Card permissions)
- **Live expiry & targeted revocation:** Authenticated sessions spawn an exact `expiry_sleep` deadline timer and subscribe to a targeted `DisconnectSignal` (`All | TokenId(id) | ClientId(id)`), immediately sending `DisconnectNotice { allowReconnect: false }` and recording `TokenRevoked` / `TokenExpired` in `audit-history.json` without disconnecting unrelated Owner or sibling sessions. Managed live from the Host Card **Access** tab (both standalone and `SYSTEM` service Named Pipe IPC).

### Pairing URIs (`versyxdesk://`), Host QR Pairing & Zero-Typing Discovery

The Host Card provides both a **Copy pairing link** button (and tray menu entry) and a 1-click monochrome **Show QR Code** modal on the **Overview** and **Access** (scoped token / expiring guest link) tabs exporting a pairing URI:

```text
versyxdesk://pair?host=192.0.2.10&port=4685&name=STUDIO-PC&token=VXD-DEMO-...&fp=<64-hex-sha256>[&role=support_guest&exp=1767225600]
```

- `fp=` is normalized to lowercase 64-hex SHA-256 and saved as `pinnedCertSha256` on the client host record for pre-auth constant-time TLS certificate verification (`subtle::ConstantTimeEq`).
- `token=` is optional for shareable links (`parse_pairing_uri` accepts canonical `versyxdesk://pair?...` and shorthand `versyxdesk://host:port?...`, rejecting control/BiDi characters, embedded `user@host` credentials, duplicate query keys, and malformed fingerprints). Optional `role=` (`owner` | `view_only` | `support_guest` | `ai_agent` | `custom`) and `exp=` (Unix epoch seconds) query parameters are strictly advisory UI hints for mobile/client onboarding — the host enforces authoritative token permissions and expiry server-side post-auth.
- **Host Card QR Modal:** Encodes the URI via pure-Rust `qrcodegen` (MIT, zero transitive dependencies, `crates/versyxdesk-core/src/desktop/qr.rs`), rendering crisp monochrome rectangles directly with `gpui::canvas` + `window.paint_quad` and a mandatory 4-module white quiet zone. Users can switch between detected LAN / Tailscale IPv4 addresses (`enumerate_host_pairing_addresses`), see loopback warnings, active scope/expiry badges, and a token-exposure warning; plaintext pairing URIs stay in `Zeroizing<String>`, are never written to logs, and clear immediately on modal close or token rotation. (Desktop Mobile AI Co-Pilot pairing uses the distinct `versyxdesk://companion?...` URI documented in [docs/AGENT-API.md](AGENT-API.md).)
- On the client, opening **Add Windows Target** runs a single on-demand discovery pass (`discover_nearby_hosts`, zero background polling) combining LAN mDNS (`_versyxdesk._tcp.local.`) and local Tailscale peers (`tailscale status --json` with `CREATE_NO_WINDOW` + bounded concurrent TCP `:4685` readiness probes).

### Bidirectional File Transfer Safety

All legacy (`0x25`, ≤ `25 MiB`) and chunked v2 (`0x1D..=0x1F`, `0x2D..=0x30`, ≤ `2 GiB` in `256 KiB` chunks) filenames pass through `sanitize_native_filename(...)`:
- Strips directory separators (`/`, `\`), drive prefixes, control characters, Unicode BiDi overrides, and `..` traversal sequences (re-checked after stripping).
- Rejects Windows reserved device names (`CON`, `PRN`, `AUX`, `NUL`, `COM1`–`COM9`, `LPT1`–`LPT9`).
- Validates every existing component of the transfers directory chain against symlinks and NTFS junctions (while permitting Windows 11 OneDrive `IO_REPARSE_TAG_CLOUD*` tags), validates opened download handles via `GetFileInformationByHandleEx(FileAttributeTagInfo)` + `GetFinalPathNameByHandleW` (eliminating stat-then-open TOCTOU), and impersonates the active interactive console user token in `SYSTEM` service mode.
- Streams chunked transfers through temporary `.vxd-part-*.tmp` or resumable `.vxd-resume-<hash>.part` staging files with RAII cleanup guards, exclusive `share_mode(0)` + `FILE_FLAG_OPEN_REPARSE_POINT` handle locking across resume negotiation, `256 KiB` chunk-aligned offset + prefix & full-file SHA-256 integrity verification in both directions, atomic commit (`MoveFileExW` on host; collision-safe `hard_link` / non-replacing `MoveFileExW` into `%USERPROFILE%\Downloads\VersyxDesk\` on client), recursive folder streaming (up to `2,000` files / depth `16` / `4 GiB` with empty-directory preservation), and startup orphan sweeps (>24h).

### CLI Reference (`versyxdesk-host.exe`)

```text
versyxdesk-host [OPTIONS]
  --bind <IP>             Interface to listen on (default: 0.0.0.0; persisted in host.json)
  -p, --port <PORT>       TCP port to listen on (default: 4685)
  --token <SECRET>        Access token / password (alias: --password)
  --reset-token           Generate and save a fresh 80-bit random VXD-... token
  --fps <5..120>          Target capture framerate (default: 60)
  --monitor <INDEX>       Default monitor index (default: 0)
  --data-dir <PATH>       Override config/cert/log directory (default: %LOCALAPPDATA%\VersyxDesk-Host)
  --transfers-dir <PATH>  Override incoming transfers directory
  --minimized, --tray     Start minimized to the Windows system tray
  --no-audio              Start with remote system audio streaming disabled
  --no-telemetry          Disable host CPU/RAM telemetry reporting to remote clients
  --no-ui-automation      Start with remote Windows UI Automation inspection disabled
  --allow-remote-update   Allow authenticated clients to trigger 1-click verified self-updates
  --no-remote-update      Disable remote client-triggered self-updates (default)
  --allow-discovery       Enable LAN mDNS discovery (_versyxdesk._tcp.local., default on non-loopback)
  --no-discovery          Disable LAN mDNS discovery responder
  --allow-power-actions   Allow authenticated human clients to run confirmed Lock/Sleep/Restart
  --no-power-actions      Disable remote power actions (default)
  --allow-display-resize  Allow authenticated human operators to change display resolution & DPI
  --no-display-resize     Block remote display resolution & DPI changes (default)
  --allow-privacy-curtain Allow authenticated human operators to enable Privacy Curtain blackout mode
  --no-privacy-curtain    Block Privacy Curtain blackout mode (default)
  --require-approval      Require local Host Card Approve/Deny (Knock to Connect) after HMAC auth
  --no-require-approval   Allow unattended connections with valid Access Token (default)
  --allow-remote-shell    Allow primary Owner human clients to open ConPTY remote shells
  --no-remote-shell       Block remote ConPTY shells (default)
  --allow-file-browser    Allow primary Owner human clients to browse host directories
  --no-file-browser       Block remote file browser outside VersyxDesk Transfers (default)
  --allow-gamepad         Allow primary Owner human clients to inject virtual Xbox 360 gamepads (ViGEmBus)
  --no-gamepad            Block virtual Xbox 360 gamepad forwarding (default)
  --allow-quic            Enable optional QUIC (UDP + TLS 1.3) multiplexed transport (default)
  --no-quic               Disable QUIC UDP listener and accept TCP TLS 1.3 only
  --headless              Run without the GUI card window or tray icon
  --install-service       Install & start the SYSTEM Windows Service (enables UAC & Lock Screen)
  --uninstall-service     Stop & remove the SYSTEM Windows Service
  --start-service         Start the installed Windows Service
  --stop-service          Stop the installed Windows Service
  --service-status        Print the current Windows Service state
  --check-update          Check GitHub Releases for a newer VersyxDesk-Host version
  --update-service        Download, verify, and atomically update the installed SYSTEM Service
  -V, --version           Print VersyxDesk-Host version
  -h, --help              Print help
```

### Session Connection History & Audit Log (`audit-history.json`)

The host maintains a bounded persistent audit ring (`crates/versyxdesk-host/src/audit.rs`, up to `50` entries persisted atomically to `<data_dir>/audit-history.json` with owner-only ACLs in standalone mode or `SYSTEM + Administrators` Protected DACL in `SYSTEM` service mode):
- Records authenticated session starts, completed legacy (`0x25`) and chunked (`0x2E`/`0x2F`/`0x1E`) received/sent filenames + byte totals (capped at `16` filenames per direction + overflow counters), executed remote power actions (`Lock` / `Sleep` / `Restart`), session durations, and disconnect outcomes (`Active`, `Closed`, `HostDisconnected`, `HostShutdown`, `HostPowerSleep`, `Error`).
- Records rate-limited / failed authentication attempts (`AuthRejected`) and Knock-to-Connect rejections (`ApprovalDenied`, `ApprovalTimedOut`, capped at `10` entries) without ever logging caller-supplied access tokens; repeated auth failures from the same IP within `60 s` coalesce into a single attempt counter, and total `AuthRejected` rows are capped at `10` so brute-force traffic can never evict legitimate session history.
- On startup, any leftover `Active` entry from an unclean host termination is recovered as `HostShutdown`. The latest `25` entries are exposed over Named Pipe IPC (`HostSnapshot.recentSessions`) to the Host Card's **Activity** tab alongside two-click `IpcRequest::ClearAuditHistory` (which preserves any currently live `Active` session).

### Windows `SYSTEM` Service Mode (UAC, Elevated Apps & Lock Screen)

When installed with `--install-service` (or via **Install service →** on the `Privilege` row / the footer **Settings (`⚙`)** menu in the Host Card):

1. **Admin-Only Binary & Data Isolation:** The executable is atomically installed to `%ProgramFiles%\VersyxDesk\VersyxDesk-Host.exe` (resolved via Win32 `SHGetKnownFolderPath`, ignoring spoofable environment variables) so standard users cannot tamper with the `SYSTEM` service binary, and `%ProgramData%\VersyxDesk-Host` is recursively ACL-locked via `SetNamedSecurityInfoW` Protected DACL to `SYSTEM` and `Administrators` only (`host.json`, `host-cert.der`, and `host-key.der` are migrated automatically from `%LOCALAPPDATA%\VersyxDesk-Host` if not already present).
2. **Session-0 Supervisor + Console Session Worker:** The `VersyxDeskHost` Windows Service (`--service`) runs in Session 0 as `NT AUTHORITY\SYSTEM`, monitors `WTSGetActiveConsoleSessionId()`, and spawns `--session-worker` into the active physical console session (`CreateProcessAsUserW` with duplicated `SYSTEM` token + `TokenSessionId`, bound to a `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_BREAKAWAY_OK` Job Object so verified detached `--update-service` helpers survive SCM stop). `--install-service` and `--update-service` also manage companion Private-profile Windows Firewall inbound rules for TCP `:4685` (`VersyxDesk Native Host (Service)`), QUIC UDP `:4685` (`VersyxDesk Native Host QUIC (Service)`), and LAN mDNS UDP `:5353` (`VersyxDesk Native Host mDNS (Service)`).
3. **Seamless Input Desktop Switching:** The capture thread, dedicated Win32 input thread (`versyxdesk-host-input`), and dedicated COM MTA UI Automation thread (`versyxdesk-host-uia`) all track the active input desktop via `OpenInputDesktop` + `SetThreadDesktop`, following transitions between `Default` and `Winlogon` (UAC prompts and Lock/Login screens) without disconnecting. Clipboard polling is suppressed while on `Winlogon`; on `Winlogon`, `versyxdesk-host-uia` allows inspecting non-password UAC/Lock Screen buttons and titles while unconditionally suppressing `value` on all `edit`, `document`, `custom`, `password`, and `combobox` controls.
4. **Secure Attention Sequence (`Ctrl+Alt+Del`):** `--install-service` enables bit 0 of `HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System\SoftwareSASGeneration`, allowing the `SYSTEM` input thread to dispatch real `Ctrl+Alt+Del` via `sas.dll!SendSAS(FALSE)`.
5. **Authenticated Local-Only Named Pipe IPC (`\\.\pipe\VersyxDeskHostControl`):** The `SYSTEM` session worker claims exclusive first-instance pipe ownership (`FILE_FLAG_FIRST_PIPE_INSTANCE`, `FILE_FLAG_OVERLAPPED` with bounded per-request I/O timeouts, `PIPE_REJECT_REMOTE_CLIENTS`, `O:SYD:P(...)` SDDL setting explicit `SYSTEM` ownership and granting `SYSTEM`, `Administrators`, and local Interactive Users), and clients open with `SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION` and verify via `GetSecurityInfo` that the pipe owner SID is `NT AUTHORITY\SYSTEM` or `BUILTIN\Administrators` (supporting both explicit `O:SY` pipes and `LocalSystem`'s default `TokenOwner` / pre-0.1.5 workers while rejecting unprivileged and split-token squatters). Supports live status (`hostVersion`, `headlessDisplay`, `pendingKnocks`, Privacy Curtain state, `allowQuic` / `quicActive`, `allowGamepad` / `gamepadDriverAvailable` / `activeGamepads`, `pairingAddresses`), permission control (`Input`, `Clipboard`, `Files`, `Audio`, `UiAutomation`, `AttendedSupport`, `RemoteUpdate`, `Discovery`, `PowerActions`, `DisplayResize`, `PrivacyCurtain`, `RequireApproval`, `RemoteShell`, `FileBrowser`, `Gamepad`, `Quic`, `PauseScreen`), Knock Approve/Deny (`RespondKnock`), immediate local `DisablePrivacyCurtain`, token rotation, disconnect, session audit log snapshots & `ClearAuditHistory`, and capped read-only `host.log` tail retrieval (`ReadLog`) so the unelevated Host Card can display service logs without weakening `%ProgramData%\VersyxDesk-Host` ACLs. Launching `VersyxDesk-Host.exe` normally detects the running pipe and attaches the GPUI Host Card as a lightweight tray controller without colliding on port `4685`.
6. **Verified Self-Updating (Local Host Card, Headless CLI & Opt-In 1-Click Remote):** The interactive Host Card quietly checks GitHub Releases (`UpdateTarget::Host`) on launch and every 24 hours (with `ETag` caching) and stores user preferences (`check_on_launch`, `skipped_version`) in user-private `%LOCALAPPDATA%\VersyxDesk-Host\ui-prefs.json`. In standalone mode, verified updates stage with owner-only ACLs (`%LOCALAPPDATA%\VersyxDesk-Host\updates`), swap in place, and relaunch cleanly; in `SYSTEM` service mode, verified updates stage under `SYSTEM + Administrators` Protected DACL (`%ProgramData%\VersyxDesk-Host\updates`), and `--update-service` independently re-fetches official pinned GitHub `SHA256SUMS.txt` (ignoring `VERSYXDESK_UPDATE_URL`), copies & verifies `<install_exe>.new` inside `%ProgramFiles%` before stopping the service, performs an atomic move-while-running `.old`/`.new` swap (preserving `%ProgramData%\VersyxDesk-Host` config and TLS cert), verifies post-start service health, and automatically rolls back to the previous binary if startup fails. When the owner enables **Allow remote updates** in the Host Card Settings (`⚙`) menu (opt-in, off by default), authenticated `v0.1.10+` clients can trigger the exact same pinned official GitHub update via `0x2A HostUpdateRequest` (`0x1B HostUpdateStatus` streams live progress; `SYSTEM` workers spawn a detached breakaway `--update-service` child with `CREATE_BREAKAWAY_FROM_JOB | CREATE_NO_WINDOW` and monitor its exit code so pre-stop failures release the single-flight lock and report cleanly). Headless admins can also run `VersyxDesk-Host.exe --update-service` directly from an elevated PowerShell session.

### Other Supported Transports

Alongside Versyx Native (`direct_native.rs`), `versyxdesk-core` also implements:
- **Direct RDP (`direct_rdp.rs` & `rdp_drive.rs`):** Pure-Rust `ironrdp` + `ironrdp-rdpsnd` + `ironrdp-rdpdr` client with CredSSP/NLA, SChannel TLS, `DisplayControl` (`MS-RDPEDISP`) dynamic single- and multi-monitor layout switching (`Single`, `Match Local`, `Dual 1080p`, `Dual 1440p`, Side-by-Side & Pop-Out windows), `Cliprdr` bidirectional text + `CF_DIB`/`CF_DIBV5`/`PNG` image clipboard with strict FIFO response ordering, opt-in sandboxed `RDPDR` Shared Drive (`\\tsclient\VersyxDesk`, optional Read-Only mode, live-HANDLE TOCTOU/reparse defense, `2 GiB` cap, strictly isolated from MCP), and `RDPSND` remote audio playback wired directly into the shared `ClientAudioPlayer`.
- **Direct VNC (`direct_vnc.rs`):** Pure-Rust RFB 3.3/3.7/3.8 client with Tight/ZRLE/Zlib/CopyRect/Hextile/RRE/Raw decoders and ExtendedDesktopSize.
- **Windows 11 Sandbox (`sandbox.rs`):** In-process interactive simulator requiring zero network connections.
