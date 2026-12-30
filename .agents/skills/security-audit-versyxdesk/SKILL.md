---
name: security-audit-versyxdesk
description: >-
  Performs a structured security audit across VersyxDesk's four trust
  boundaries (Versyx Native v2 TLS/HMAC wire protocol, local HTTP/WS/MCP
  control plane & guardrails, Windows SYSTEM service ACLs/IPC/secret hygiene,
  and native iOS/Android mobile clients + UniFFI SDK). Use before releases or
  after editing protocol, server, auth, IPC, guardrails, file-transfer, or
  mobile code.
---

# VersyxDesk Security Audit Checklist

Audit all four trust boundaries whenever preparing a release or modifying networking, authentication, IPC, guardrails, config storage, Windows service, or mobile client code.

## 1. Boundary 1 — Versyx Native v2 Wire, SSH Tunnels & Host (`native_proto.rs`, `direct_native.rs`, `ssh_tunnel.rs`, `discovery.rs`, `versyxdesk-host/src/{main.rs,gamepad.rs,input.rs,ui.rs}`)

Verify every invariant holds:
- **TLS 1.3 strict:** Both server and client configs restrict protocol versions to TLS 1.3 only (no TLS 1.2 or plaintext downgrade).
- **Pre-auth zero disclosure:** `ServerHello` sends only `version` and random 32-byte `nonce`; `host_name`, `monitors`, resolutions, and M25 capability flags (`touchInputSupported`, `gamepadSupported`, `gamepadAllowed`, `gamepadDriverAvailable`, `mobileAbrSupported`) stay omitted/`false` until `AuthResult { ok: true }` succeeds.
- **Pre-auth & resource bounds:** Enforce `MAX_PREAUTH_PACKET_BYTES` (`8 KiB`) before authentication, `MAX_NATIVE_PACKET_BYTES` (`32 MiB`) post-auth, `MAX_NATIVE_FILE_BYTES` (`25 MiB`), `MAX_NATIVE_CLIPBOARD_BYTES` (`1 MiB`), framebuffer cap (`7680x4320`), per-frame move/tile/decoded-byte limits, `0x3F TouchEvent` (`1..=10` unique contacts, `25..=205 B`), `0x3E GamepadEvent` (`17 B BE`, slot `0..=3`, `buttons & 0xF7FF`), and `0x4C GamepadStatus` (`<= 512 B` JSON).
- **Mutual channel-bound HMAC:** Client (`"VDXP-AUTH-V2"`) and server (`"VDXP-SERVER-V2"`) HMAC-SHA256 proofs bind `cert_sha256`, `server_nonce`, and `client_nonce`, use constant-time comparison (`subtle::ConstantTimeEq`), and reject zero `client_nonce` or empty tokens.
- **Abuse limits:** Preserve `MAX_PREAUTH_CONCURRENT` (`16`), `MAX_AUTHENTICATED_CLIENTS` (`4`), IP brute-force lockout (`5` failures in `5m` -> `60s` ban), and `CLIENT_READ_IDLE_TIMEOUT` (`30s`).
- **Host QR pairing (`versyxdesk://pair`):** Verify `format_pairing_uri` / `parse_pairing_uri` reject control/BiDi chars, duplicate keys, embedded credentials, and malformed `fp=` SHA-256 pins; treat `role=` / `exp=` as strictly advisory (server enforces authoritative token scope); verify Host Card QR modal keeps pairing secrets in `Zeroizing<String>`, never logs tokens, clears secrets on modal close / token rotation / tab switch, and cancels stale async QR fetches.
- **Mobile input & opt-in Virtual Gamepad (`0x3E`/`0x3F`/`0x4C`, `allow_gamepad`):**
  - `allow_gamepad` defaults to `false` in `host.json`, is strictly primary `Owner`-only (clamped `false` on non-Owner scoped tokens), and is never exposed on MCP or autonomous AI tools.
  - `0x3F TouchEvent` is strictly human-only (`TokenRole::AiAgent` blocked, zero MCP exposure) and falls back safely to primary-finger mouse injection on Secure Desktop (`Winlogon`) while respecting `allow_input`.
  - `GamepadManager` enforces 3-state slot ownership (`Vacant`/`Plugging`/`Active`), holds `Plugging { cancelled: true }` across cancelled unplugs, re-checks live `SeqCst` `session_alive` / `allow_gamepad` / `allow_input` inside `self.inner.lock()` before plugging or submitting, sends a neutral zeroed report before unplugging on disconnect/disable/shutdown, and `GamepadWorkerHandle::shutdown()` permanently blocks respawn.
- **SSH jump-host in-memory PEM keys (`ssh_tunnel.rs`):** Verify `private_key_pem` enforces `MAX_SSH_PRIVATE_KEY_BYTES` (`1 MiB`), wraps secret bytes in `Zeroizing`, redacts `Debug` output, binds zero local listening TCP ports (`DuplexStream` only), and preserves fail-closed constant-time SHA-256 host key pinning / `~/.ssh/known_hosts` verification.
- **File transfer safety:** Verify `sanitize_native_filename(...)` strips path separators/drive letters/`..`/control chars, rejects Windows reserved device names (`CON`, `NUL`, `COM1`..`LPT9`), refuses symlinks/directories, and verifies canonical target parent stays inside `transfers_dir`.

## 2. Boundary 2 — Local HTTP / WS / MCP Server, Guardrails & Opt-In Mobile Companion Bridge (`server/mod.rs`, `server/companion/*`, `companion/*`, `mcp/mod.rs`, `guardrails.rs`)

- **`security_guard_middleware` (`127.0.0.1:4680` untouched):**
  - Loopback-only `Host` header validation (DNS-rebinding protection), honoring `VERSYXDESK_ALLOWED_HOSTS`.
  - Non-loopback `Origin` rejection on mutating HTTP routes, WebSocket upgrades, and `GET /mcp` SSE streams (CSRF / CSWSH protection).
  - Constant-time `Authorization: Bearer <VERSYXDESK_API_TOKEN>` enforcement on all routes except `/api/health` when configured.
- **Opt-In Mobile AI Co-Pilot Companion Bridge (`server/companion/*`, `companion/*`, `store/config.rs`, `vault_modal.rs`):**
  - **Disabled by default:** `enabled: false`, `bind: 127.0.0.1`, `port: 4686` — zero sockets or background tasks when disabled; never weakens `127.0.0.1:4680`.
  - **Strict TLS 1.3 & mandatory pinning:** `build_server_tls_config_with_alpn(..., &[b"http/1.1"])` (TLS 1.3 only, `ring`, `max_early_data_size = 0`, `send_tls13_tickets = 0`); persistent ECDSA P-256 key sealed in `companion-key.sealed` via DPAPI (`CLIENT_COMPANION_KEY_DPAPI_ENTROPY`); clients verify `SHA-256(peer_cert_der) == pinned_fp` before any auth request.
  - **Channel-bound mutual HMAC & anti-abuse:** `/companion/v1/auth/challenge` discloses zero desktop metadata; single-use `challengeId` bound to `(peer_ip, cert_sha256, 30 s)`; `VXDC-AUTH-V1` / `VXDC-SERVER-V1` verified via non-short-circuiting `subtle::ConstantTimeEq` across active devices; browser `Origin` rejected (`403`); per-IP lockout (`5` failures in `5m` → `60s` `429` + `Retry-After`, including malformed verify JSON); `MAX_COMPANION_PREAUTH_CONNS` (`16`) separated from `MAX_COMPANION_CONNS` (`32`); redacted `Debug` on all secret-bearing DTOs.
  - **Client & stream safety:** `CompanionBridgeClient` caps responses during streaming via `http_body_util::Limited` (`8 MiB`), restricts automatic keep-alive reconnect-and-retry to safe methods (`GET`/`HEAD`/`OPTIONS`) on pre-header stale-socket errors only, and aborts background HTTP/1.1 & SSE/WS producer tasks deterministically via `AbortOnDrop` + `ev_tx.closed()`.
  - **Vault lock, secret hygiene & least-privilege `404` isolation:** `devices[].token` sealed via DPAPI / Master Passphrase, masked in `get_sanitized_config()`, wiped in `strip_secrets_for_locked_ram()`, and excluded from `/mcp` and `.vxdbackup`. `ConfigStore::lock_vault()` synchronously calls `COMPANION_BRIDGE.on_vault_locked()`, closing active WS (`4423`) / SSE streams and failing closed to `423 Locked` on all Companion routes. Secret-parameter Playbook runs zeroize `params` via RAII guard, mask `display_goal`, set `skip_thread = true` & `redact_text_telemetry = true`, and disable `spawn_agents`. Confirm `/mcp*`, `/api/vault/*`, `/api/backup/*`, `/api/hosts*`, `/api/providers*`, `/api/config*`, `/api/playbooks/{id}/fleet-run`, Playbook CRUD, and Companion pairing/revocation routes all return `404` on the Companion Bridge listener.
  - **Desktop modal secret lifecycle (`vault_modal.rs`, `state.rs`):** Plaintext `versyxdesk://companion?...` pairing URIs stay in `Zeroizing<String>`, clear immediately on modal close / Vault lock / Done, and guard async QR callbacks with `companion_action_gen` + `vault_modal_open && !vault_status.locked`.
- **Agent / MCP safety layers:**
  - Non-human sources (`ActionSource::Agent`, `ActionSource::Mcp`) always pass through blocked-hotkey guardrails (`win+l` default, order/alias-independent) and protected click/drag zones (including drags crossing a zone).
  - `McpApprovalMode` (`auto` / `confirm_submit` / `confirm_all`) gates mutating external MCP calls cleanly.
- **File staging & VNC/RDP parsers:** Check bounded decompression/allocation limits (e.g. VNC zlib trailer limits) and zero `.unwrap()`/`.expect()` on untrusted network or HTTP input.

## 3. Boundary 3 — Windows `SYSTEM` Service, IPC, ACLs & Secret Hygiene (`service.rs`, `ipc.rs`, `desktop_switch.rs`, `store/config.rs`)

- **Admin-only binary & data isolation:** Service runs only from `%ProgramFiles%\VersyxDesk\VersyxDesk-Host.exe`; `%ProgramData%\VersyxDesk-Host`, `host.json`, and `host-key.der` remain locked to `SYSTEM` + `Administrators` only via `restrict_service_data_dir` and `restrict_path_to_owner`.
- **Local-only Named Pipe IPC (`\\.\pipe\VersyxDeskHostControl`):** Verify `PIPE_REJECT_REMOTE_CLIENTS` flag, local SDDL (`SY`, `BA`, `IU`), split bounded frame sizes (`MAX_IPC_REQUEST_BYTES = 16 KiB`, `MAX_IPC_RESPONSE_BYTES = 2 MiB`), and capped `ReadLog` reads (`MAX_LOG_IPC_READ_BYTES = 256 KiB`).
- **Secure Desktop hygiene:** Clipboard polling and remote `ClipboardSet` writes remain suppressed while on `Winlogon`.
- **Secret masking & atomic writes:** Secrets stay masked in `ConfigStore::get_sanitized_config()` and host public views; config writes stay atomic (temp file + rename) with `restrict_path_to_owner(...)`.
- **Process hygiene:** Spawned Windows child processes set `creation_flags(0x0800_0000)` (`CREATE_NO_WINDOW`).

## 4. Boundary 4 — Native Mobile Clients & UniFFI SDK (`mobile/ios/`, `mobile/android/`, `crates/versyxdesk-mobile-core/`)

- **iOS Keychain, Biometrics, Companion, Share Extension & Privacy Veil (`mobile/ios/`):**
  - All saved target secrets (access tokens, RDP/VNC passwords, SSH passwords, SSH `privateKeyPem`, SSH key passphrases) and Mobile Companion Bridge tokens (`"companion.<id>"`) live strictly in iOS Keychain with `kSecAttrAccessibleWhenUnlockedThisDeviceOnly` and `kSecAttrSynchronizable = kCFBooleanFalse` — zero secrets in `catalog.json`, `UserDefaults`, or logs, and Companion tokens are strictly excluded from `.vxdbackup`.
  - `VaultLockOverlayView` and the App Switcher privacy veil mount in the root `ZStack` above active `RemoteSessionView` (never bypassed by `.fullScreenCover`), and locking immediately dismisses & scrubs open `HostEditorSheet`, `VaultAndBackupSheet`, and `QRScannerSheet` state (including passphrases and decrypted backup previews). Companion `423 Locked` / WS `4423` / `4401` responses immediately wipe in-memory Companion threads, runs, approvals, and snapshots from RAM.
  - Companion local notifications (`UNUserNotificationCenter`) redact Lock Screen previews (generic prompts/titles with zero hostnames, user prompts, or secrets); `secret: true` Playbook parameters use masked `SecureField` inputs with autocorrect/autocapitalization disabled and immediate buffer scrubbing after dispatch or dismissal.
  - `VersyxShareExtension` stays lightweight and isolated (zero Keychain, Vault, or Companion Bridge access), copies shared items into the App Group handoff inbox with filename/size bounds, and cleans up staged temporary files on handoff completion or cancellation.
  - Secret-bearing Swift structs redact secrets in `description` / `debugDescription`; `HostEditorSheet` blocks destructive Save when `loadSecrets` fails; Owner-only controls (Remote Power, Remote File Browser, ConPTY Remote Shell) and `ViewOnly` scoped tokens stay fail-closed across UI and dispatch.
- **Android Keystore, Biometrics, Companion, Manifest, FileProvider & Oboe JNI (`mobile/android/`):**
  - `AndroidManifest.xml` enforces `android:allowBackup="false"`, `android:fullBackupContent="false"`, `android:dataExtractionRules="@xml/data_extraction_rules"`, and `android:usesCleartextTraffic="false"`; `FileProvider` enforces `android:exported="false"` with `grantUriPermissions="true"` and narrow cache/download path scopes; Gradle dependencies stay strictly Apache-2.0 / MIT / BSD (zero Google Play Services / ML Kit).
  - `AndroidKeystoreCrypto` uses `AndroidKeyStore` AES-256-GCM (StrongBox with TEE fallback) to seal both target secrets and Companion Bridge tokens inside `vault.vxdenc` (strictly excluding Companion tokens from `.vxdbackup`). `BiometricVaultManager` starts fail-closed (`VaultLockState.Initializing`), gates `BiometricPrompt` authenticators by API level (`BIOMETRIC_STRONG | DEVICE_CREDENTIAL` on API 30+, `BIOMETRIC_WEAK | DEVICE_CREDENTIAL` on API 26–29), clears decrypted secrets from RAM on lock, and applies `FLAG_SECURE` + `ModalBottomSheetProperties(securePolicy = SecureFlagPolicy.SecureOn)` across Vault, Companion secret, and `.vxdbackup` sheets.
  - Companion `423`/`4423`/`4401` responses immediately wipe in-memory threads, runs, approvals, and snapshots; local notifications enforce `NotificationCompat.VISIBILITY_PRIVATE` with redacted Lock Screen public versions; `secret: true` Playbook parameters mask text, set `autoCorrectEnabled = false`, and scrub buffers immediately after dispatch or dismissal; SAF keymap JSON imports enforce a `256 KiB` bounded read cap; Owner-only controls (Remote Power, Remote File Browser, ConPTY Remote Shell) and `ViewOnly` tokens stay strictly enforced.
  - `cpp/oboe_audio_engine.cpp` keeps `OboeAudioEngine` alive across Oboe error callbacks via `std::enable_shared_from_this` + JNI `std::shared_ptr` handle ownership, validates `numFrames > 0 && audioData != nullptr`, and loads `readIndex_` (acquire) before `writeIndex_` (acquire) in its lock-free SPSC ring buffer.
- **Shared Mobile FFI Core (`crates/versyxdesk-mobile-core/`):**
  - Enforce `16 MiB` `.vxdbackup` & Annex-B caps, `4096` NAL unit cap, `1 MiB` SSH PEM cap, `256 KiB` keymap JSON / `48`-control / `4..=8` radial-slice / `6`-chord-key / `0xF7FF` XUSB mask validation (`keymap.rs`), `<= 2 GiB` chunked transfer bounds with fail-closed mandatory `ev.sha256` verification, mid-transfer truncation `Conflict` abort, early cancellation during hashing/probing, symlink rejection, and off-executor `.vxdpart` cleanup.
  - Enforce `Zeroizing` passphrases, redacted `Debug` on all secret-bearing records, strict exclusion of `companion_bridge` and `sandbox-win11` from `.vxdbackup`, and `detail: String` (never `message`) on `MobileError` variants so UniFFI `0.29.5` Kotlin `MobileException` builds cleanly.
  - Confirm `mobile/ios/Generated/`, `mobile/ios/Frameworks/*.xcframework/`, `mobile/android/app/src/main/java/uniffi/`, and `mobile/android/app/src/main/jniLibs/` remain gitignored and uncommitted.

## 5. Run Automated Security Tests & Repo Hygiene Scan

```powershell
# 1. Run strict lints and full test suite (includes cross-platform core, native v2 MITM, Companion Bridge TLS/HMAC/Vault-lock, VNC bomb, HTTP DNS-rebinding/CSRF, ACL, and MCP guardrail tests)
cargo check --locked -p versyxdesk-core --no-default-features
cargo clippy --locked -p versyxdesk-core --no-default-features -- -D warnings
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace

# 2. Scan tracked repo files for accidentally staged secrets, real tokens, or local user paths
git grep -n -E '(sk-ant-|sk-proj-|ghp_|C:\\Users\\|C:\\\\Users\\\\)' -- ':!Cargo.lock'
git grep -n -E "VXD-[A-Z0-9]{4}-" -- ':!Cargo.lock' | Select-String -NotMatch "VXD-DEMO-"
git grep -n -E "VXDC-[A-Z0-9]{4}-[A-Z0-9]{4}-" -- ':!Cargo.lock' | Select-String -NotMatch "VXDC-DEMO-"
git status --ignored -s
```

Confirm:
- Zero clippy warnings and all workspace tests pass.
- No `.versyxdesk/`, real tokens, API keys, private LAN/Tailscale IPs, or personal filesystem paths appear in tracked files, docs, or screenshots (use RFC-5737 `192.0.2.x` / `198.51.100.x` and `VXD-DEMO-...` / `VXDC-DEMO-...` placeholders).
