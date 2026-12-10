---
name: security-audit-versyxdesk
description: >-
  Performs a structured security audit across VersyxDesk's three trust
  boundaries (Versyx Native v2 TLS/HMAC wire protocol, local HTTP/WS/MCP
  control plane & guardrails, and Windows SYSTEM service ACLs, IPC, and secret
  hygiene). Use before releases or after editing protocol, server, auth, IPC,
  guardrails, or file-transfer code.
---

# VersyxDesk Security Audit Checklist

Audit all three trust boundaries whenever preparing a release or modifying networking, authentication, IPC, guardrails, config storage, or Windows service code.

## 1. Boundary 1 — Versyx Native v2 Wire & Host (`native_proto.rs`, `direct_native.rs`, `versyxdesk-host/src/main.rs`)

Verify every invariant holds:
- **TLS 1.3 strict:** Both server and client configs restrict protocol versions to TLS 1.3 only (no TLS 1.2 or plaintext downgrade).
- **Pre-auth zero disclosure:** `ServerHello` sends only `version` and random 32-byte `nonce`; `host_name`, `monitors`, and resolutions stay empty until `AuthResult` succeeds.
- **Pre-auth & resource bounds:** Enforce `MAX_PREAUTH_PACKET_BYTES` (`8 KiB`) before authentication, `MAX_NATIVE_PACKET_BYTES` (`32 MiB`) post-auth, `MAX_NATIVE_FILE_BYTES` (`25 MiB`), `MAX_NATIVE_CLIPBOARD_BYTES` (`1 MiB`), framebuffer cap (`7680x4320`), and per-frame move/tile/decoded-byte limits.
- **Mutual channel-bound HMAC:** Client (`"VDXP-AUTH-V2"`) and server (`"VDXP-SERVER-V2"`) HMAC-SHA256 proofs bind `cert_sha256`, `server_nonce`, and `client_nonce`, use constant-time comparison (`subtle::ConstantTimeEq`), and reject zero `client_nonce` or empty tokens.
- **Abuse limits:** Preserve `MAX_PREAUTH_CONCURRENT` (`16`), `MAX_AUTHENTICATED_CLIENTS` (`4`), IP brute-force lockout (`5` failures in `5m` -> `60s` ban), and `CLIENT_READ_IDLE_TIMEOUT` (`30s`).
- **File transfer safety:** Verify `sanitize_native_filename(...)` strips path separators/drive letters/`..`/control chars, rejects Windows reserved device names (`CON`, `NUL`, `COM1`..`LPT9`), refuses symlinks/directories, and verifies canonical target parent stays inside `transfers_dir`.

## 2. Boundary 2 — Local HTTP / WS / MCP Server & Guardrails (`server/mod.rs`, `mcp/mod.rs`, `guardrails.rs`)

- **`security_guard_middleware`:**
  - Loopback-only `Host` header validation (DNS-rebinding protection), honoring `VERSYXDESK_ALLOWED_HOSTS`.
  - Non-loopback `Origin` rejection on mutating HTTP routes and WebSocket upgrades (CSRF / CSWSH protection).
  - Constant-time `Authorization: Bearer <VERSYXDESK_API_TOKEN>` enforcement on all routes except `/api/health` when configured.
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

## 4. Run Automated Security Tests & Repo Hygiene Scan

```powershell
# 1. Run strict lints and full test suite (includes native v2 MITM, VNC bomb, HTTP DNS-rebinding/CSRF, ACL, and MCP guardrail tests)
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace

# 2. Scan tracked repo files for accidentally staged secrets, real tokens, or local user paths
git grep -n -E '(sk-ant-|sk-proj-|ghp_|C:\\Users\\|C:\\\\Users\\\\)' -- ':!Cargo.lock'
git grep -n -E "VXD-[A-Z0-9]{4}-" -- ':!Cargo.lock' | Select-String -NotMatch "VXD-DEMO-"
git status --ignored -s
```

Confirm:
- Zero clippy warnings and all workspace tests pass.
- No `.versyxdesk/`, real tokens, API keys, private LAN/Tailscale IPs, or personal filesystem paths appear in tracked files, docs, or screenshots (use RFC-5737 `192.0.2.x` / `198.51.100.x` and `VXD-DEMO-...` placeholders).
