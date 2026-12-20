# Versyx Native Protocol (v2) & Windows Host Agent

This specification documents the **Versyx Native v2** streaming protocol (`crates/versyxdesk-core/src/desktop/native_proto.rs`) and the standalone Windows streaming host (`crates/versyxdesk-host`).

---

## 1. Design Goals

- **Zero external server dependencies:** Works on Windows 10/11 Home and Pro without installing TightVNC/UltraVNC or requiring Windows Pro RDP.
- **Zero-config MITM resistance:** No manual certificate copying or CA setup, yet an active man-in-the-middle proxy cannot intercept traffic or spoof a host.
- **0.0% idle host CPU:** The host sleeps cleanly in the Windows system tray and activates DXGI screen capture only while at least one client is authenticated.
- **Razor-sharp text + smooth 60 FPS motion:** GPU `MoveRect` scrolling hints plus hybrid lossless LZ4 (small text/UI tiles) and fast JPEG (large motion regions).

---

## 2. Transport, Framing & Resource Limits

| Parameter | Value | Constant (`native_proto.rs`) |
| :--- | :--- | :--- |
| Default TCP port | `4685` | `NATIVE_DEFAULT_PORT` |
| Protocol version | `2` | `NATIVE_PROTOCOL_VERSION` |
| TLS version | **TLS 1.3 only** (strict; no TLS 1.2 or plaintext fallback) | `build_server_tls_config` / `build_client_tls_config` |
| Wire frame header | 4-byte big-endian `u32` payload length + 1-byte message tag + payload | `write_native_message` / `read_native_message_with_limit` |
| Max pre-auth packet | `8 KiB` | `MAX_PREAUTH_PACKET_BYTES` |
| Max post-auth packet | `32 MiB` | `MAX_NATIVE_PACKET_BYTES` |
| Max file upload | `25 MiB` | `MAX_NATIVE_FILE_BYTES` |
| Max clipboard payload | `1 MiB` (UTF-8 text) / `16 MiB` PNG (`64 MiB` decoded RGBA, `7680×4320`) | `MAX_NATIVE_CLIPBOARD_BYTES` / `MAX_NATIVE_CLIPBOARD_IMAGE_BYTES` |
| Max telemetry / notice JSON | `1 KiB` | `MAX_NATIVE_TELEMETRY_BYTES` |
| Max UI tree request / response JSON | `4 KiB` / `512 KiB` (`<= 600` nodes, depth `<= 12`) | `MAX_NATIVE_UI_REQUEST_BYTES` / `MAX_NATIVE_UI_RESPONSE_BYTES` (`desktop/ui_tree.rs`) |
| Max audio frame payload | `16 KiB` (`4,000 B` for Opus) | `MAX_NATIVE_AUDIO_PACKET_BYTES` (`native_proto.rs`) / `MAX_AUDIO_OPUS_PACKET_BYTES` (`desktop/audio.rs`) |
| Max framebuffer size | `7680 × 4320` (8K) | `MAX_NATIVE_FB_WIDTH` / `MAX_NATIVE_FB_HEIGHT` |
| Max frame moves / tiles | `256` moves, `1024` tiles, `128 MiB` decoded bytes/frame | `MAX_NATIVE_*_PER_FRAME` |

### Host Concurrency & Anti-Abuse Limits (`versyxdesk-host/src/main.rs`)

- **Pre-auth concurrency cap:** `16` simultaneous unauthenticated TCP/TLS handshakes (`MAX_PREAUTH_CONCURRENT`).
- **Authenticated clients cap:** `4` concurrent desktop clients (`MAX_AUTHENTICATED_CLIENTS`).
- **Brute-force rate limiting:** `5` failed auth attempts from an IP within `5 minutes` locks that IP out for `60 seconds`.
- **Dead-peer timeout:** `30 seconds` read idle timeout (`CLIENT_READ_IDLE_TIMEOUT`); clients send periodic `Ping` (`0x26`) keepalives and expect `Pong` (`0x14`).

---

## 3. Channel-Bound Mutual Authentication Handshake

On first run, `versyxdesk-host` generates a self-signed Ed25519/ECDSA X.509 certificate (`host-cert.der` / `host-key.der`) and an 80-bit high-entropy readable access token using a 31-character unambiguous alphabet (omitting `0/O/1/I/L`) formatted as `VXD-XXXX-XXXX-XXXX-XXXX`.

```mermaid
sequenceDiagram
    participant C as VersyxDesk Client
    participant H as VersyxDesk-Host (:4685)

    C->>H: TCP connect + TLS 1.3 handshake
    Note over C,H: Client extracts live peer cert_sha256 = SHA256(peer_cert_der)<br/>and verifies/pins via TOFU in config.json
    H->>C: 0x01 ServerHello { version: 2, nonce: server_nonce[32] }
    Note over H: Pre-auth zero disclosure: hostName, hostVersion, monitors,<br/>and resolutions are left empty until auth succeeds
    C->>C: Generate random client_nonce[32]<br/>client_hmac = HMAC-SHA256(token, "VDXP-AUTH-V2" || cert_sha256 || server_nonce || client_nonce)
    C->>H: 0x02 ClientAuth { hmacSha256: client_hmac, clientNonce, clientName, preferredQuality, audioCapable, enableAudio, clipboardImageCapable, telemetryCapable, uiAutomationCapable }
    H->>H: Constant-time verify client_hmac against host cert_sha256
    alt Auth succeeds
        H->>H: server_hmac = HMAC-SHA256(token, "VDXP-SERVER-V2" || cert_sha256 || server_nonce || client_nonce)
        H->>C: 0x03 AuthResult { ok: true, serverHmac, hostName, hostVersion, monitors, activeMonitor, width, height, audioSupported, audioAllowed, clipboardImageSupported, telemetrySupported, uiAutomationSupported, uiAutomationAllowed }
        C->>C: Constant-time verify server_hmac against peer cert_sha256
        Note over C,H: Authenticated! Host wakes DXGI capture loop and streams frames.
    else Auth fails
        H->>H: Record IP failure (rate limiter / lockout)
        H->>C: 0x03 AuthResult { ok: false, message }
        H--xC: Close TLS stream
    end
```

### Why This Defeats Active MITM Relays Without Manual Cert Setup

Even before Trust-On-First-Use (TOFU) certificate pinning is saved on the client, both HMAC proofs bind the shared access token directly to the **exact DER SHA-256 digest of the TLS 1.3 server certificate** observed on the wire (`cert_sha256`):
- If an active proxy terminates TLS with its own certificate, the client computes `client_hmac` using the proxy's `cert_sha256`, which fails constant-time verification on the real host.
- Because the host returns a domain-separated `server_hmac` (`"VDXP-SERVER-V2"`) bound to both nonces and `cert_sha256`, a rogue server cannot impersonate the host without knowing the access token.
- On first successful mutual auth, the client pins `cert_sha256` on the saved host record and alerts the user if a host's certificate ever changes unexpectedly.

---

## 4. Wire Message Tags

Every framed packet starts with `[len: u32 BE][tag: u8][body...]`:

| Tag | Name | Direction | Encoding / Summary |
| :--- | :--- | :--- | :--- |
| `0x01` | `ServerHello` | Host → Client | JSON (`version`, `nonce[32]`; post-auth fields empty) |
| `0x02` | `ClientAuth` | Client → Host | JSON (`hmacSha256`, `clientNonce`, `clientName`, `preferredQuality`, optional `audioCapable`, `enableAudio`, `clipboardImageCapable`, `telemetryCapable`, `uiAutomationCapable`) |
| `0x03` | `AuthResult` | Host → Client | JSON (`ok`, `message`, `serverHmac`, `hostName`, `hostVersion`, `monitors`, `activeMonitor`, `width`, `height`, optional `audioSupported`, `audioAllowed`, `audioSampleRate`, `audioChannels`, `clipboardImageSupported`, `telemetrySupported`, `uiAutomationSupported`, `uiAutomationAllowed`) |
| `0x10` | `FrameUpdate` | Host → Client | Binary (`seq`, `width`, `height`, `monitor_index`, `MoveRect[]`, `DirtyTile[]`) |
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

---

## 5. Hybrid Dirty-Tile Compression

Inside each `FrameUpdate` (`0x10`), the host sends GPU-reported `MoveRect` blits first (applied in order on the client framebuffer) followed by `DirtyTile` rectangles:

| `TileEncoding` | Tag | When Selected |
| :--- | :--- | :--- |
| `Lz4Rgba` | `1` | Tiles with `width × height ≤ 65,536` pixels (e.g. `256×256` or smaller) — lossless RGBA compressed with `lz4_flex` for razor-sharp IDE/terminal text. |
| `Jpeg` | `2` | Larger motion regions (`> 65,536` pixels) — fast RGB JPEG (decoded via SIMD-accelerated `zune-jpeg`) for smooth 60 FPS video and full-screen scrolling over LAN or Tailscale. |
| `RawRgba` | `3` | Fallback if LZ4 output does not shrink raw RGBA bytes. |

---

## 6. Windows Host Agent (`versyxdesk-host`) Details

### Live Host-Side Permissions

The host companion exposes six atomic flags toggled instantaneously from the GPUI status card (`ui.rs`) without disconnecting active sessions:

- **`allow_input`**: Drops incoming `MouseEvent` / `KeyEvent` packets when disabled.
- **`allow_clipboard`**: Suppresses both incoming `ClipboardSet`/`ClipboardImageSet` writes and outgoing `ClipboardUpdate`/`ClipboardImageUpdate` broadcasts when disabled (and discards changes copied during the disabled or Secure Desktop window so secrets are never retroactively leaked).
- **`allow_files`**: Rejects incoming `FileUpload` packets with a clear `FileTransferAck` error when disabled.
- **`allow_audio`**: Halts WASAPI loopback capture and suppresses outgoing `AudioFrame` packets when disabled, broadcasting `AudioStatus { allowed: false }` to audio-capable clients.
- **`allow_ui_automation`**: Controls on-demand Win32 `IUIAutomation` queries (`0x29`/`0x1A`); when disabled (live via Host Card **"UI inspection"** toggle, `--no-ui-automation`, or `host.json`), incoming `UiTreeRequest` packets are immediately rejected without metadata leakage (0% idle CPU when unused).
- **`pause_screen`**: Freezes outgoing frame streaming and blocks incoming `UiTreeRequest` privacy-shield inspection while keeping the connection alive.

### Incoming File Transfer Safety

Incoming `FileUpload` filenames pass through `sanitize_native_filename(...)`:
- Strips directory separators (`/`, `\`), drive prefixes, control characters, and `..` traversal sequences.
- Rejects Windows reserved device names (`CON`, `PRN`, `AUX`, `NUL`, `COM1`–`COM9`, `LPT1`–`LPT9`).
- Saves files into `Desktop\VersyxDesk Transfers` (or `--transfers-dir`), auto-deduplicating colliding filenames (`report (1).pdf`) and capping payload size at `25 MiB`.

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

### Windows `SYSTEM` Service Mode (UAC, Elevated Apps & Lock Screen)

When installed with `--install-service` (or via **Install service →** on the `Privilege` row / the footer **Settings (`⚙`)** menu in the Host Card):

1. **Admin-Only Binary & Data Isolation:** The executable is atomically installed to `%ProgramFiles%\VersyxDesk\VersyxDesk-Host.exe` (resolved via Win32 `SHGetKnownFolderPath`, ignoring spoofable environment variables) so standard users cannot tamper with the `SYSTEM` service binary, and `%ProgramData%\VersyxDesk-Host` is recursively ACL-locked via `SetNamedSecurityInfoW` Protected DACL to `SYSTEM` and `Administrators` only (`host.json`, `host-cert.der`, and `host-key.der` are migrated automatically from `%LOCALAPPDATA%\VersyxDesk-Host` if not already present).
2. **Session-0 Supervisor + Console Session Worker:** The `VersyxDeskHost` Windows Service (`--service`) runs in Session 0 as `NT AUTHORITY\SYSTEM`, monitors `WTSGetActiveConsoleSessionId()`, and spawns `--session-worker` into the active physical console session (`CreateProcessAsUserW` with duplicated `SYSTEM` token + `TokenSessionId`, bound to a `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` Job Object).
3. **Seamless Input Desktop Switching:** The capture thread, dedicated Win32 input thread (`versyxdesk-host-input`), and dedicated COM MTA UI Automation thread (`versyxdesk-host-uia`) all track the active input desktop via `OpenInputDesktop` + `SetThreadDesktop`, following transitions between `Default` and `Winlogon` (UAC prompts and Lock/Login screens) without disconnecting. Clipboard polling is suppressed while on `Winlogon`; on `Winlogon`, `versyxdesk-host-uia` allows inspecting non-password UAC/Lock Screen buttons and titles while unconditionally suppressing `value` on all `edit`, `document`, `custom`, `password`, and `combobox` controls.
4. **Secure Attention Sequence (`Ctrl+Alt+Del`):** `--install-service` enables bit 0 of `HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System\SoftwareSASGeneration`, allowing the `SYSTEM` input thread to dispatch real `Ctrl+Alt+Del` via `sas.dll!SendSAS(FALSE)`.
5. **Authenticated Local-Only Named Pipe IPC (`\\.\pipe\VersyxDeskHostControl`):** The `SYSTEM` session worker claims exclusive first-instance pipe ownership (`FILE_FLAG_FIRST_PIPE_INSTANCE`, `FILE_FLAG_OVERLAPPED` with bounded per-request I/O timeouts, `PIPE_REJECT_REMOTE_CLIENTS`, `O:SYD:P(...)` SDDL setting explicit `SYSTEM` ownership and granting `SYSTEM`, `Administrators`, and local Interactive Users), and clients open with `SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION` and verify via `GetSecurityInfo` that the pipe owner SID is `NT AUTHORITY\SYSTEM` or `BUILTIN\Administrators` (supporting both explicit `O:SY` pipes and `LocalSystem`'s default `TokenOwner` / pre-0.1.5 workers while rejecting unprivileged and split-token squatters). Supports live status (`hostVersion`), permission control, token rotation, disconnect, and capped read-only `host.log` tail retrieval (`ReadLog`) so the unelevated Host Card can display service logs without weakening `%ProgramData%\VersyxDesk-Host` ACLs. Launching `VersyxDesk-Host.exe` normally detects the running pipe and attaches the GPUI Host Card as a lightweight tray controller without colliding on port `4685`.
6. **Verified Self-Updating (Standalone & `SYSTEM` Service Mode):** The interactive Host Card quietly checks GitHub Releases (`UpdateTarget::Host`) on launch and every 24 hours (with `ETag` caching) and stores user preferences (`check_on_launch`, `skipped_version`) in user-private `%LOCALAPPDATA%\VersyxDesk-Host\ui-prefs.json`. In standalone mode, verified updates swap in place and relaunch cleanly; in `SYSTEM` service mode, the Host Card stages and verifies the release unelevated, then elevates `--update-service` via UAC (`ShellExecuteExW("runas")`) which independently re-fetches official pinned GitHub `SHA256SUMS.txt` (ignoring `VERSYXDESK_UPDATE_URL`), copies & verifies `<install_exe>.new` inside `%ProgramFiles%` before stopping the service, performs an atomic move-while-running `.old`/`.new` swap (preserving `%ProgramData%\VersyxDesk-Host` config and TLS cert), verifies post-start service health, and automatically rolls back to the previous binary if startup fails. Headless admins can also run `VersyxDesk-Host.exe --update-service` directly from an elevated PowerShell session.

### Other Supported Transports

Alongside Versyx Native (`direct_native.rs`), `versyxdesk-core` also implements:
- **Direct RDP (`direct_rdp.rs`):** Pure-Rust `ironrdp` client with CredSSP/NLA, SChannel TLS, `DisplayControl` dynamic resize, and `Cliprdr` clipboard channel.
- **Direct VNC (`direct_vnc.rs`):** Pure-Rust RFB 3.3/3.7/3.8 client with Tight/ZRLE/Zlib/CopyRect/Hextile/RRE/Raw decoders and ExtendedDesktopSize.
- **Windows 11 Sandbox (`sandbox.rs`):** In-process interactive simulator requiring zero network connections.
