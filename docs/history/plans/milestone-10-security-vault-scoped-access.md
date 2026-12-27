# Milestone 10 Implementation Plan — Security Vault & Scoped Access

**Target Release:** `v0.1.22` (branch: `develop`)
**Crates Touched:** `versyxdesk-core`, `versyxdesk-host`, `versyxdesk-app`
**Roadmap Reference:** [ROADMAP.md — Milestone 10](../../../docs/ROADMAP.md)

---

## Architecture Overview

Milestone 10 hardens VersyxDesk's three trust boundaries without sacrificing its zero-dependency, pure-Rust Windows experience:

```mermaid
flowchart LR
    subgraph Client["versyxdesk.exe (Client Workbench)"]
        Gate["Startup Vault Gate<br/>(DPAPI · WinHello · Argon2id)"]
        Store["ConfigStore<br/>(vxd-dpapi-v1 / vxd-pass-v1)"]
        Backup[".vxdbackup Engine<br/>(Argon2id + XChaCha20-Poly1305)"]
        Ssh["TransportStream<br/>(Direct TCP or In-Memory russh)"]
        Api["Embedded Axum/MCP<br/>(423 Locked when Vault Locked)"]
        Gate --> Store
        Store --> Backup
        Store --> Api
        Store --> Ssh
    end

    Bastion["Optional SSH Bastion<br/>(direct-tcpip · SHA-256 Pin)"]

    subgraph Host["versyxdesk-host.exe (Standalone or SYSTEM Service)"]
        HostVault["Host DPAPI Store<br/>(host.json · Owner + Scoped Tokens)"]
        Auth["Constant-Time Multi-Token Auth<br/>(TLS 1.3 + Mutual HMAC-SHA256)"]
        Scope["Per-Connection Effective Scope<br/>(Host Flags && Token Mask + Expiry Timer)"]
        AccessUI["Host Card 408×712<br/>(Overview | Access | Activity)"]
        HostVault --> Auth --> Scope
        AccessUI <-->|"Named Pipe IPC / Local"| HostVault
    end

    Ssh -->|"Direct TLS 1.3 / RDP / VNC"| Auth
    Ssh -.->|"Optional SSH Jump"| Bastion -.->|"direct-tcpip"| Auth
```

### Key Approved Design Decisions
1. **Client Vault Modes:** Transparent Windows **DPAPI** encryption ON by default (zero friction on upgrade), plus opt-in **Windows Hello** lock AND opt-in **Master Passphrase** vault (`Argon2id` + `XChaCha20-Poly1305`, with optional Windows Hello quick-unlock).
2. **Host Multi-Token UI:** Third segmented tab **`Overview | Access | Activity`** inside the `408 × 712` Host Card for creating, copying (`versyxdesk://`), monitoring, and revoking scoped/expiring tokens.
3. **SSH Bastion Engine:** Pure-Rust in-process SSH via **`russh`** (`ring` backend — zero OpenSSL/CMake/external binaries) bridged through an in-memory `tokio::io::DuplexStream` (**zero** local TCP listening ports opened).

---

## Workspace Dependencies & Windows Feature Flags

Add strictly pure-Rust dependencies in root [Cargo.toml](../../../Cargo.toml) and crate manifests:

| Crate / Feature | Target | Purpose |
| :--- | :--- | :--- |
| `argon2 = "0.5"` | `versyxdesk-core` | Argon2id key derivation for Master Passphrase Vault & `.vxdbackup` |
| `chacha20poly1305 = "0.10"` | `versyxdesk-core` | Authenticated encryption (`XChaCha20-Poly1305`, 192-bit random nonces) |
| `zeroize = { version = "1", features = ["derive"] }` | `versyxdesk-core`, `versyxdesk-host` | Zeroize decrypted secrets, passphrases, and DEKs in RAM on drop |
| `russh` (`default-features = false, features = ["ring", "flate2"]`) | `versyxdesk-core` | Pure-Rust in-process SSH client (`direct-tcpip`, Ed25519/RSA/ECDSA keys, SHA-256 host-key pinning) |
| `windows`: `Win32_Security_Cryptography`, `Security_Credentials_UI`, `Win32_System_WinRT` | `versyxdesk-core` | `CryptProtectData`/`CryptUnprotectData` (DPAPI) + WinRT `UserConsentVerifier` (`IUserConsentVerifierInterop` HWND-parented Windows Hello prompt) |

> [!IMPORTANT]
> **CI Hygiene:** Configure `russh` strictly with `ring` (never `aws-lc-rs` or OpenSSL) so `cargo check --locked --workspace` and GitHub Actions `windows-latest` builds require zero CMake, NASM, or external DLLs.

---

## Phase 1 — Security Vault, DPAPI At-Rest Encryption & Startup Lock

### 1.1 Core Vault Engine (`crates/versyxdesk-core/src/store/vault.rs`)
- **Self-describing encrypted field envelopes:**
  - `vxd-dpapi-v1:<base64>` — Windows DPAPI (`CryptProtectData` with `CRYPTPROTECT_UI_FORBIDDEN`, user scope — NEVER `CRYPTPROTECT_LOCAL_MACHINE` — and domain-separated `pOptionalEntropy`: `"VersyxDesk-Client-DPAPI-v1"` for client `config.json`, `"VersyxDesk-Host-DPAPI-v1"` for host `host.json`).
  - `vxd-pass-v1:<base64>` — `XChaCha20-Poly1305` (24-byte random nonce + ciphertext + 16-byte tag) encrypted under an in-memory `Zeroizing<[u8; 32]>` Vault DEK, with AAD bound to the field domain (`"versyxdesk-vault-field-v1"`).
- **Vault metadata persisted in `AppConfig.vault: VaultConfig` ([types.rs](../../../crates/versyxdesk-core/src/types.rs)):**
  - `mode: VaultLockMode` (`DpapiOnly` [default] | `WindowsHello` | `Passphrase`)
  - `allow_windows_hello_unlock: bool` (in `Passphrase` mode, optionally stores a DPAPI-wrapped copy of the Vault DEK gated behind Windows Hello verification)
  - `auto_lock_minutes: Option<u32>` (`None` | `5` | `15` | `30` | `60`)
  - `kdf: Option<VaultKdfParams>` (`m_cost_kib: 65536`, `t_cost: 3`, `p_cost: 1`, `salt_b64`)
  - `wrapped_dek_passphrase: Option<String>` (DEK wrapped by Argon2id KEK with canary validation)
  - `wrapped_dek_hello: Option<String>` (optional DPAPI-sealed DEK copy for Windows Hello convenience unlock)
- **Windows Hello helper (`vault.rs`):**
  - `check_windows_hello_availability()` via `UserConsentVerifier::CheckAvailabilityAsync` (off UI thread).
  - `request_windows_hello_verification(hwnd: Option<isize>, message: &str)` using `IUserConsentVerifierInterop::RequestVerificationForWindowAsync` when an HWND is available (keeps prompt cleanly parented to the GPUI window) with fallback to `UserConsentVerifier::RequestVerificationAsync`.

### 1.2 Client `ConfigStore` Sealing, Lock State & Server Guard ([config.rs](../../../crates/versyxdesk-core/src/store/config.rs), [server/mod.rs](../../../crates/versyxdesk-core/src/server/mod.rs))
- **Sealed secret fields in `config.json`:**
  - `hosts[*].password` (Versyx Native token, RDP password, VNC password)
  - `hosts[*].ssh_tunnel.password` & `hosts[*].ssh_tunnel.key_passphrase`
  - `providers.anthropic.api_key`
  - `providers.openai_sub.api_key`
  - `providers.openai_sub.oauth_tokens.{access_token, refresh_token, id_token}`
- **Transparent migration & cross-PC resilience:**
  - On first load of legacy plaintext `config.json` in `DpapiOnly` mode, plaintext secrets load seamlessly and immediately trigger a one-time atomic re-save sealing every secret to `vxd-dpapi-v1:`.
  - If a DPAPI blob cannot be unsealed (e.g., `config.json` copied from another Windows user/PC), **do not crash or overwrite**; record `vault_unseal_warnings`, preserve raw ciphertext on disk until replaced/restored, and surface a clear recovery notice in the UI.
- **Fail-closed Locked state:**
  - When `vault.mode != DpapiOnly`, `ConfigStore` boots **Locked**: secrets stay un-decrypted on disk/ciphertext; `unlock_with_hello()` / `unlock_with_passphrase()` verifies credentials, loads/unwraps the DEK, unseals secrets into memory, and wakes UI subscribers.
  - `lock_vault()` wipes decrypted secret copies and DEK from memory (`Zeroize`), optionally disposes/pauses active credentialed operations, and transitions `CONFIG_STORE` back to Locked.
  - **`security_guard_middleware` ([server/mod.rs](../../../crates/versyxdesk-core/src/server/mod.rs)):** While `CONFIG_STORE.is_locked()`, `GET /api/health` returns `200 OK` with `{ ..., "vaultLocked": true }` (zero secrets/hosts), while **every other** `/api/*`, `/mcp`, and `/ws/*` route immediately returns `423 Locked`.
  - **Headless `versyxdesk-server.exe`:** Unseals `DpapiOnly` configs automatically; for `Passphrase` mode, supports `VERSYXDESK_VAULT_PASSPHRASE` env var or fails closed with an actionable error.

### 1.3 Host DPAPI Sealing & `SYSTEM` Service Migration ([main.rs](../../../crates/versyxdesk-host/src/main.rs), [service.rs](../../../crates/versyxdesk-host/src/service.rs))
- Seal `HostAgentConfig.token` and `HostAgentConfig.scoped_tokens[*].token` with `vxd-dpapi-v1:` using domain entropy `"VersyxDesk-Host-DPAPI-v1"`.
- **Critical `SYSTEM` service migration invariant:** In [service.rs](../../../crates/versyxdesk-host/src/service.rs) (`migrate_user_config_if_needed`), when migrating standalone `%LOCALAPPDATA%\VersyxDesk-Host\host.json` to `%ProgramData%\VersyxDesk-Host\host.json` (which is already Protected-DACL locked strictly to `SYSTEM + Administrators`), unseal the interactive user's `vxd-dpapi-v1:` tokens during migration so the `NT AUTHORITY\SYSTEM` service can read them on first boot and **immediately re-seal** them under `SYSTEM`'s own DPAPI master key (`atomic_write_bytes_system_admins`).

### 1.4 Client Vault Lock Screen & Security Settings UI (`crates/versyxdesk-app/src/vault_modal.rs`, [topbar.rs](../../../crates/versyxdesk-app/src/topbar.rs), [main.rs](../../../crates/versyxdesk-app/src/main.rs))
- **Full-window `.occlude()` Vault Gate:** Mounted at the top of `VersyxDeskWorkbench::render` whenever `CONFIG_STORE.is_locked()` — hides Mission Control, active tabs, and sidebar completely until unlocked. Offers **Unlock with Windows Hello** (invoked off-UI thread via background task + HWND) and/or **Master Passphrase** input (`Enter` submits, progressive brief backoff on failed attempts).
- **Security & Vault Modal (2 tabs: `Vault & Lock` | `Backup & Restore`):** Launched from a subtle shield/lock button in TopBar (plus `?` menu & Mission Control shortcut). Lets the user:
  - Inspect active encryption status (`Windows DPAPI Active` + any unseal warnings).
  - Switch between `DPAPI Only`, `Windows Hello`, and `Master Passphrase` (with optional Windows Hello quick-unlock and passphrase rotation).
  - Configure idle auto-lock timeout (`Off` / `5m` / `15m` / `30m` / `60m`) and trigger immediate **Lock Now** (`Ctrl+Shift+L` when not focused on remote viewport).

---

## Phase 2 — Multi-Token Scoped Access & Expiring Guest Links

### 2.1 Protocol Extensions ([native_proto.rs](../../../crates/versyxdesk-core/src/desktop/native_proto.rs))
- **Zero wire regression:** `ClientAuthPayload` stays unchanged, so every existing `v0.1.x` client can authenticate using a scoped or expiring guest token automatically.
- **Shared domain types (`native_proto.rs`):**
  - `TokenRole`: `Owner` | `ViewOnly` | `AiAgent` | `SupportGuest` | `Custom`
  - `TokenPermissions`:
    ```rust
    pub struct TokenPermissions {
        pub allow_input: bool,
        pub allow_clipboard: bool,
        pub allow_files: bool,
        pub allow_audio: bool,
        pub allow_ui_automation: bool,
        pub allow_display_resize: bool,
        pub allow_privacy_curtain: bool,
        pub allow_power_actions: bool,
        pub allow_remote_update: bool,
        pub require_approval: bool, // forces Knock-to-Connect even if global Knock is off
    }
    ```
  - Built-in preset constructors:
    - **`ViewOnly`**: screen + audio only; input, clipboard, files, UIA, display, curtain, power, remote update all `false`.
    - **`SupportGuest`**: input + clipboard + audio (`require_approval: true` optional, files toggleable); destructive/admin policies (`power`, `remote_update`, `curtain`, `display_resize`) strictly `false`.
    - **`AiAgent`**: input + clipboard + files + UIA; human-only policies (`power`, `remote_update`, `curtain`, `display_resize`) strictly `false`.
    - **`Owner`**: all capabilities allowed (still intersected with live host-global toggles).
- **Additive post-auth fields on `AuthResultPayload`** (strictly post-auth, NEVER leaked in `ServerHello` or `0x41 AuthPending`):
  - `token_label: Option<String>`
  - `token_role: Option<TokenRole>`
  - `token_expires_at: Option<String>` (RFC 3339)
  - `input_allowed: Option<bool>`, `clipboard_allowed: Option<bool>`, `files_allowed: Option<bool>` (effective `host_flag && token_flag` at auth time; existing `audio_allowed`, `ui_automation_allowed`, `display_resize_allowed`, `privacy_curtain_allowed`, `power_actions_allowed`, `remote_update_allowed` also report the **intersected** effective value!).

### 2.2 Host Multi-Token Store, Constant-Time Auth & Per-Client Enforcement ([versyxdesk-host/src/main.rs](../../../crates/versyxdesk-host/src/main.rs))
- **Storage (`HostAgentConfig` in `host.json`):**
  - Primary `token: String` remains `"owner"` (backwards compatible).
  - `#[serde(default)] scoped_tokens: Vec<ScopedAccessToken>` (`MAX_SCOPED_TOKENS = 16`): `id` (`tok-<8hex>`), `label` (sanitized, ≤ 48 chars), `token` (80-bit `VXD-...`, DPAPI-sealed on disk), `role: TokenRole`, `permissions: TokenPermissions`, `created_at`, `expires_at: Option<String>`, `max_uses: Option<u32>`, `use_count: u32`, `revoked: bool`.
- **Constant-time authentication:**
  - Snapshot primary Owner token + all active scoped tokens under a single read lock with `token_epoch`.
  - Evaluate `verify_client_auth_hmac(...)` across **all** candidate tokens without short-circuiting on the first match (constant work regardless of token index, ≤ 17 HMACs ≈ 15 µs).
  - Verify `expires_at` (`Utc::now() < exp`) and `max_uses` (`use_count < max_uses`) post-match; increment `use_count` atomically and persist on success.
  - Compute `server_hmac` with the **matched** token so mutual TLS channel binding stays intact.
- **Per-connection scope enforcement (`EffectiveClientScope`):**
  - Store `token_id`, `token_label`, `token_role`, `token_permissions`, and `expires_at` on each client task & `ConnectedClientInfo`.
  - Enforce `host_global_atomic && client_scope_perm` on **every** inbound message handler AND outbound fan-out (`ClipboardUpdate`, `ClipboardImageUpdate`, `AudioFrame` never leak to tokens with `allow_clipboard == false` or `allow_audio == false`).
  - Add `sleep_until(expires_at)` inside `handle_client`'s `tokio::select!`: on expiry, emit `0x19 DisconnectNotice { reason: "Guest access token expired.", allow_reconnect: false }`, log `SessionAuditOutcome::TokenExpired`, and close the stream cleanly.
- **Targeted Disconnect (`DisconnectSignal`):**
  - Replace broadcast `HostDisconnectKind` with `{ target: DisconnectTarget::All | TokenId(String) | ClientId(u64), kind: HostDisconnectKind }` so revoking `tok-1a2b3c4d` drops **only** sessions authenticated with `tok-1a2b3c4d` (emitting `allow_reconnect: false`), leaving Owner and other active sessions undisturbed.
  - Rotating the primary Owner token disconnects only `"owner"` sessions and denies pending `"owner"` knocks.

### 2.3 Audit Log, Named Pipe IPC & Host Card `Access` Tab ([audit.rs](../../../crates/versyxdesk-host/src/audit.rs), [ipc.rs](../../../crates/versyxdesk-host/src/ipc.rs), [ui.rs](../../../crates/versyxdesk-host/src/ui.rs))
- **Audit Log ([audit.rs](../../../crates/versyxdesk-host/src/audit.rs)):** Add optional `token_label` & `token_role` fields on `SessionAuditEntry`, plus `SessionAuditOutcome::{TokenExpired, TokenRevoked}` so Activity clearly distinguishes `Owner` vs `Guest: Alice (View-Only)`.
- **Named Pipe IPC ([ipc.rs](../../../crates/versyxdesk-host/src/ipc.rs)):**
  - Add `scoped_tokens: Vec<ScopedTokenDto>` (non-secret metadata: `id`, `label`, `role`, `permissions`, `token_preview`, `expires_at`, `max_uses`, `use_count`, `active_clients`) to `HostSnapshot`.
  - Add `IpcRequest::{CreateScopedToken { ... }, RevokeScopedToken { token_id }, CopyScopedTokenLink { token_id }, DisconnectClient { client_id }}` and `IpcResponse::PairingLink { uri, token }` so raw scoped token secrets only cross IPC on explicit owner copy/create!
- **Host Card 3-Tab UI ([ui.rs](../../../crates/versyxdesk-host/src/ui.rs)):**
  - Upgrade the segmented control below the `38 px` title bar to **`Overview | Access | Activity`** (fits cleanly inside `408 × 712`).
  - **`Access` tab:**
    - Compact **Primary Owner** row (Copy Link / Rotate).
    - **+ New Scoped Token / Guest Link** inline form: Label input, Preset pills (`View-Only` | `Support` | `AI Agent` | `Custom`), Expiry pills (`15m` | `1h` | `4h` | `24h` | `Never`), optional `Single-use` checkbox, custom permission toggles when `Custom` selected, and **Create & Copy `versyxdesk://` Link** CTA.
    - Scrollable **Active Tokens** list showing label, role pill, live countdown (`42m left` / `Never`), active client badge, **Copy Link**, and **Revoke** button (with two-click confirm or instant revoke for 0-client tokens).
    - Connected clients list on Overview/Access gains per-client token badge and 1-click individual **Kick** button.

### 2.4 Client Scope Awareness ([direct_native.rs](../../../crates/versyxdesk-core/src/desktop/direct_native.rs), [session_manager.rs](../../../crates/versyxdesk-core/src/desktop/session_manager.rs), [topbar.rs](../../../crates/versyxdesk-app/src/topbar.rs))
- Populate `token_label`, `token_role`, `token_expires_at`, `input_allowed`, `clipboard_allowed`, `files_allowed` on `SessionInfo`.
- When connected with a non-owner token, show a concise TopBar badge (e.g. `View-Only` or `Guest · 58m`) and automatically set `ControlMode::Watch` + disable remote input/paste/upload UI affordances when `input_allowed == false` (host still strictly enforces server-side).

---

## Phase 3 — Encrypted Config Backup & Migration (`.vxdbackup`)

### 3.1 Pure-Rust `.vxdbackup` Engine (`crates/versyxdesk-core/src/store/backup.rs`)
- **Format (`versyxdesk-backup` v1):**
  - UTF-8 JSON envelope (`<= 16 MiB` hard cap) with unencrypted header (`format`, `version: 1`, `createdAt`, `appVersion`, `kdf` [Argon2id params + 16-byte random salt], `cipher: "xchacha20poly1305"`, `nonceB64` [24-byte random nonce]) and `ciphertextB64`.
  - **Strict AAD Binding:** Authenticate `"versyxdesk-backup-v1" || version || kdf_params || salt` as XChaCha20-Poly1305 AAD so KDF parameter tampering fails decryption immediately.
  - **DoS & Reparse-Point Defense on Import:** Reject symlinks/reparse points, reject files `> 16 MiB`, enforce Argon2id caps (`m_cost_kib <= 262_144`, `t_cost <= 10`, `p_cost <= 4`), and reject empty/weak passphrases on export (`>= 8` chars minimum).
- **Selective Export (`BackupExportOptions`):**
  - `include_host_secrets: bool` (default `true` — host tokens, RDP/VNC passwords, SSH credentials; unchecking exports a shareable sanitized host/region/guardrail template).
  - `include_ai_providers: bool` (default `false` — opt-in to include Anthropic/OpenAI API keys & OAuth tokens).
  - `include_playbooks: bool` (default `true` — `secret: true` parameter defaults remain stripped).
  - `include_preferences: bool` (default `true` — Agent defaults & UI preferences).
- **Dry-Run Preview & Merge/Replace Import (`BackupImportMode::{Merge, Replace}`):**
  - `preview_backup(bytes, passphrase)` decrypts and validates schema without mutating `ConfigStore`, returning counts (`hosts`, `hosts_with_secrets`, `saved_regions`, `playbooks`, `includes_ai_providers`, `created_at`, `app_version`, `overlapping_host_ids`).
  - `apply_backup(preview, mode)`:
    - **`Merge`** (default): upserts hosts and playbooks by ID, preserving unrelated local hosts and always keeping `sandbox-win11`.
    - **`Replace`**: replaces saved hosts/playbooks/prefs cleanly (always retaining `sandbox-win11`).
  - Re-seals all imported secrets immediately under the destination machine's active Vault (`DPAPI` or `Passphrase`) via atomic write, and bumps `hosts_revision` so Mission Control & MCP subscribers refresh.
- **Strict Human-Only Security Boundary:** Intentionally **excluded from MCP** so autonomous agents can never export or exfiltrate stored credentials. Local REST endpoints (`/api/vault/status`, `/api/backup/export`, `/api/backup/preview`, `/api/backup/import`) remain protected by `security_guard_middleware` + `423 Locked` vault gate.

### 3.2 Client Backup & Restore UI (`crates/versyxdesk-app/src/vault_modal.rs`)
- Inside the **Security & Vault** modal's **`Backup & Restore`** tab:
  - **Export `.vxdbackup` card:** Checkboxes for Host credentials, AI provider keys (default unchecked), Playbooks, Preferences; passphrase + confirm fields; **Export Backup…** opens a native Windows Save dialog on a dedicated COM STA thread (never blocking GPUI `RefCell`!).
  - **Restore `.vxdbackup` card:** **Choose `.vxdbackup` File…** (COM STA Open dialog) → enter passphrase → **Decrypt & Preview** → inspect structured summary counts → choose **Merge (Recommended)** or **Replace** → **Apply Backup** with toast confirmation.

---

## Phase 4 — Pure-Rust In-Process SSH Jump-Host / Bastion Tunneling (`russh`)

### 4.1 Per-Host SSH Config & Sanitization ([types.rs](../../../crates/versyxdesk-core/src/types.rs), [config.rs](../../../crates/versyxdesk-core/src/store/config.rs))
- Add `#[serde(default, skip_serializing_if = "Option::is_none")] pub ssh_tunnel: Option<SshTunnelConfig>` to `HostConfig` (and secret-masked `SshTunnelPublicConfig` on `HostPublicConfig`):
  - `enabled: bool`
  - `jump_host: String`
  - `jump_port: u16` (default `22`)
  - `username: String`
  - `auth_method: SshAuthMethod` (`PrivateKey` | `Password`)
  - `private_key_path: Option<String>` (supports OpenSSH Ed25519 / RSA / ECDSA PEM files, expanding `~`)
  - `key_passphrase: Option<String>` *(Vault/DPAPI sealed, masked in `HostPublicConfig` as `has_key_passphrase`)*
  - `password: Option<String>` *(Vault/DPAPI sealed, masked in `HostPublicConfig` as `has_password`)*
  - `pinned_host_key_sha256: Option<String>` (normalized `SHA256:<base64>` or 64-hex digest, verified in constant time)
  - `use_known_hosts: bool` (default `true`; falls back to `~/.ssh/known_hosts` only when no explicit pin is set)

### 4.2 Zero-Port In-Memory SSH Tunnel Engine (`crates/versyxdesk-core/src/desktop/ssh_tunnel.rs`)
- **Unified `TransportStream` (`AsyncRead + AsyncWrite + Unpin + Send`):**
  ```rust
  pub enum TransportStream {
      Tcp(TcpStream),
      Ssh(SshTunnelStream), // wraps tokio::io::DuplexStream + RAII JoinHandle abort-on-drop
  }
  ```
  - Connects to `(jump_host, jump_port)` via `russh::client::connect`, verifies the bastion server's host key **fail-closed**:
    1. If `pinned_host_key_sha256` is configured, compare `SHA256(host_key_wire_blob)` in constant time (`subtle::ConstantTimeEq`) — mismatch returns `SshTunnelError::HostKeyMismatch` (halts auto-reconnect immediately!).
    2. Else if `use_known_hosts`, validate against `~/.ssh/known_hosts` — mismatch returns `HostKeyMismatch`; unknown host returns `SshTunnelError::UnknownHostKey { fingerprint, key_type }` so the UI can offer a 1-click **"Pin Host Key"** confirmation (never silently auto-trusting unknown bastions!).
  - Authenticates with `PrivateKey` (`russh_keys` / `ssh-key` loader with optional passphrase) or `Password`.
  - Opens `channel_open_direct_tcpip(target_host, target_port, "127.0.0.1", 0)` and pumps bidirectionally across a `tokio::io::duplex(256 * 1024)` pipe — opening **zero local TCP listening ports** and aborting/closing cleanly on `Drop`.
  - Exposes `probe_ssh_host_key(jump_host, jump_port)` for 1-click **"Probe & Pin Host Key"** in the Host Modal.

### 4.3 Transport & Reconnect Integration ([direct_native.rs](../../../crates/versyxdesk-core/src/desktop/direct_native.rs), [direct_rdp.rs](../../../crates/versyxdesk-core/src/desktop/direct_rdp.rs), [direct_vnc.rs](../../../crates/versyxdesk-core/src/desktop/direct_vnc.rs), [session_manager.rs](../../../crates/versyxdesk-core/src/desktop/session_manager.rs), [hosts.rs](../../../crates/versyxdesk-core/src/server/hosts.rs))
- Replace direct `TcpStream::connect(...)` calls in all 3 transports and `POST /api/hosts/{id}/test` with a single shared `connect_host_transport(host, timeout) -> Result<TransportStream, String>`.
  - `direct_native.rs`: `TlsConnector::connect(domain, transport)` (TLS 1.3 still terminates end-to-end on `versyxdesk-host` inside the SSH tunnel!).
  - `direct_rdp.rs`: `TokioFramed::new(transport)` + `ironrdp_tls::upgrade_with_certificate_validation(raw_stream, ...)` (uses `SocketAddr::from(([127, 0, 0, 1], 0))` for `client_addr` on SSH streams).
  - `direct_vnc.rs`: `tokio::io::split(transport)` directly into RFB reader/writer.
- **Reconnect classifier (`session_manager.rs`):** Classify SSH auth failures and SSH host-key mismatches/unknown-key errors as non-recoverable (halt backoff immediately with actionable error message), while transient bastion network drops reconnect transparently.
- **MCP SSRF boundary preserved:** `desktop_connect_host` only connects to already-saved `HostConfig` entries in `ConfigStore` and never accepts ad-hoc SSH jump parameters over MCP.

### 4.4 Client UI ([host_modal.rs](../../../crates/versyxdesk-app/src/host_modal.rs), [launcher.rs](../../../crates/versyxdesk-app/src/launcher.rs), [topbar.rs](../../../crates/versyxdesk-app/src/topbar.rs))
- Add a collapsible **"SSH Jump Host / Bastion"** section inside the Add/Edit Windows Target modal (shown for Versyx Native, Direct RDP, and Direct VNC):
  - Enable toggle, Jump Host + Port (`22`), Username, Auth method (`Private Key` | `Password`), Key Path (`Browse…` via COM STA dialog) + Key Passphrase or Password, Host Key Fingerprint (`SHA256:...`) + **Probe & Pin** button, and inline status/error messaging.
- Show a compact `SSH` badge on Mission Control host cards and in the TopBar connection popover when a session is tunneled through a bastion.

---

## Phase 5 — Verification, Security Audit & Documentation

### Automated Tests (`cargo test --locked --workspace`)
- **Vault & DPAPI (`vault.rs` + `engine_tests.rs`):**
  - Windows DPAPI seal/unseal round-trip, wrong-entropy rejection, legacy plaintext auto-migration on `ConfigStore::new_at`, cross-account undecryptable blob preservation (no data loss).
  - Argon2id + XChaCha20-Poly1305 DEK wrap/unwrap, wrong passphrase rejection, AAD tamper rejection, `CONFIG_STORE.lock_vault()` memory zeroization, and HTTP/MCP `423 Locked` integration tests (verifying `/api/health` stays `200` with `vaultLocked: true` while `/api/hosts`, `/mcp`, and `/ws/events` return `423`).
- **Multi-Token Scoped Access (`versyxdesk-host` + `engine_tests.rs`):**
  - Constant-time HMAC auth matching primary Owner vs scoped tokens, expired token rejection, `max_uses` exhaustion, per-token permission intersection (`ViewOnly`, `SupportGuest`, `AiAgent`, `Custom`), outbound clipboard/audio filtering for restricted tokens, targeted revocation leaving Owner connected, exact expiry `DisconnectNotice { allowReconnect: false }`, IPC `CreateScopedToken`/`RevokeScopedToken`/`CopyScopedTokenLink`, and audit log token attribution.
- **`.vxdbackup` (`backup.rs` + `engine_tests.rs`):**
  - Export/import round-trip (with & without host secrets / AI providers), tampered header/AAD rejection, oversized file (`> 16 MiB`) & excessive KDF parameter DoS rejection, Merge vs Replace semantics (preserving `sandbox-win11`), and verifying imported secrets are immediately DPAPI-sealed on disk.
- **SSH Jump-Host (`ssh_tunnel.rs` + `engine_tests.rs`):**
  - Host key SHA-256 fingerprint parsing & constant-time matching, `~/.ssh/known_hosts` parsing, non-recoverable error classification, and an **end-to-end loopback integration test** spinning up an in-process `russh::server` bastion forwarding `direct-tcpip` to a loopback Versyx Native TLS 1.3 handshake!

### Strict CI, Security & Live Visual QA
- `cargo check --locked --workspace`
- `cargo test --locked --workspace`
- `cargo clippy --locked --workspace --all-targets -- -D warnings` (0 warnings)
- Run our `security-audit-versyxdesk` checklist across all three trust boundaries (TLS/HMAC multi-token auth, `423 Locked` control plane, DPAPI & `SYSTEM` service migration ACLs, `.vxdbackup` & SSH fail-closed verification).
- Isolated live smoke test (`$env:VERSYXDESK_DATA_DIR`, `$env:VERSYXDESK_PORT`, loopback `versyxdesk-host`) verifying:
  - Vault Lock screen (Windows Hello & Master Passphrase), auto-lock, and Lock Now button.
  - Host Card `Overview | Access | Activity` layout at `408 × 712` (zero clipping, zero `RefCell` re-entrancy), guest link creation/pairing, View-Only session badge & input blocking, and targeted token revocation.
  - `.vxdbackup` Export → Preview → Merge Restore into a fresh temp data dir.
  - Host Modal SSH Jump Host configuration & Probe/Pin flow.
- Update [docs/ROADMAP.md](../../../docs/ROADMAP.md), [docs/ARCHITECTURE.md](../../../docs/ARCHITECTURE.md), [docs/NATIVE-PROTOCOL.md](../../../docs/NATIVE-PROTOCOL.md), [docs/AGENT-API.md](../../../docs/AGENT-API.md), [docs/UI-GUIDE.md](../../../docs/UI-GUIDE.md), and [README.md](../../../README.md).
