//! Encrypted `.vxdbackup` Configuration Export & Migration Engine.
//!
//! Produces a portable, self-describing UTF-8 JSON envelope (`versyxdesk-backup` v1) encrypted with
//! `Argon2id` + `XChaCha20-Poly1305` (192-bit random nonce) and strict AAD header binding so any
//! tampering with version, KDF cost parameters, or salt fails authentication immediately.
//!
//! Strictly human-only: NEVER exposed as an MCP tool so autonomous agents cannot export or
//! exfiltrate stored host tokens, RDP/VNC passwords, or AI provider credentials.

use crate::desktop::keysyms::sanitize_loaded_key_deck;
use crate::desktop::native_proto::{
    NATIVE_DEFAULT_PORT, is_disallowed_reparse_path, validate_dir_chain_no_disallowed_reparse,
};
use crate::playbooks::{MAX_PLAYBOOKS, sanitize_and_validate_loaded_playbook};
use crate::store::config::{ConfigStore, SANDBOX_HOST_ID, atomic_write_bytes, is_valid_host_id};
use crate::store::vault::{
    VaultKdfParams, derive_kek_argon2id, is_any_sealed, validate_new_passphrase,
};
use crate::types::{
    AgentDefaultsConfig, AppConfig, HostConfig, HostProtocol, KeyDeckEntry, Playbook,
    ProvidersConfig, UiPreferences, UpdatePreferences,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use rand::Rng as _;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use zeroize::Zeroizing;

pub const BACKUP_FORMAT: &str = "versyxdesk-backup";
pub const BACKUP_VERSION: u32 = 1;
pub const BACKUP_CIPHER: &str = "xchacha20poly1305";
pub const MAX_BACKUP_FILE_BYTES: u64 = 16 * 1024 * 1024; // 16 MiB hard cap
const MAX_BACKUP_HOSTS: usize = 256;
const MAX_BACKUP_REGIONS_PER_HOST: usize = 64;

const BACKUP_AAD_PREFIX: &[u8] = b"versyxdesk-backup-v1:";

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupExportOptions {
    /// Include decrypted host tokens / RDP & VNC passwords inside the encrypted archive.
    /// Unchecking produces a shareable sanitized host/region/guardrail template.
    #[serde(default = "default_true")]
    pub include_host_secrets: bool,
    /// Opt-in: include Anthropic / OpenAI API keys & OAuth tokens (defaults to `false`).
    #[serde(default)]
    pub include_ai_providers: bool,
    /// Include saved Playbooks (secret parameter defaults are always stripped).
    #[serde(default = "default_true")]
    pub include_playbooks: bool,
    /// Include Agent defaults, UI preferences, and update preferences.
    #[serde(default = "default_true")]
    pub include_preferences: bool,
}

impl Default for BackupExportOptions {
    fn default() -> Self {
        Self {
            include_host_secrets: true,
            include_ai_providers: false,
            include_playbooks: true,
            include_preferences: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackupImportMode {
    /// Upsert hosts & playbooks by ID, preserving unrelated local targets and `sandbox-win11`.
    #[default]
    Merge,
    /// Replace saved hosts & playbooks cleanly (always retaining built-in `sandbox-win11`).
    Replace,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EncryptedBackupEnvelope {
    pub format: String,
    pub version: u32,
    pub created_at: String,
    pub app_version: String,
    pub kdf: VaultKdfParams,
    pub cipher: String,
    pub nonce_b64: String,
    pub ciphertext_b64: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupPayloadV1 {
    #[serde(default)]
    pub include_host_secrets: bool,
    #[serde(default)]
    pub include_ai_providers: bool,
    #[serde(default)]
    pub include_playbooks: bool,
    #[serde(default)]
    pub include_preferences: bool,
    #[serde(default)]
    pub hosts: Vec<HostConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub providers: Option<ProvidersConfig>,
    #[serde(default)]
    pub playbooks: Vec<Playbook>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_defaults: Option<AgentDefaultsConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ui: Option<UiPreferences>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updates: Option<UpdatePreferences>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_deck: Option<Vec<KeyDeckEntry>>,
}

/// Non-secret dry-run summary returned by `decrypt_and_preview_backup`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupPreviewSummary {
    pub created_at: String,
    pub app_version: String,
    pub hosts_count: usize,
    pub hosts_with_secrets: usize,
    pub saved_regions_count: usize,
    pub playbooks_count: usize,
    pub includes_host_secrets: bool,
    pub includes_ai_providers: bool,
    pub includes_playbooks: bool,
    pub includes_preferences: bool,
    #[serde(default)]
    pub overlapping_host_ids: Vec<String>,
    #[serde(default)]
    pub host_names: Vec<String>,
    #[serde(default)]
    pub skipped_sandbox_hosts: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupApplyResult {
    pub mode: BackupImportMode,
    pub hosts_imported: usize,
    pub playbooks_imported: usize,
    pub ai_providers_imported: bool,
    pub preferences_imported: bool,
    pub total_hosts_after: usize,
}

pub struct DecryptedBackup {
    pub summary: BackupPreviewSummary,
    pub payload: BackupPayloadV1,
}

fn build_backup_aad(
    version: u32,
    kdf: &VaultKdfParams,
    salt: &[u8],
    created_at: &str,
    app_version: &str,
) -> Vec<u8> {
    let mut aad = Vec::with_capacity(
        BACKUP_AAD_PREFIX.len() + 24 + salt.len() + created_at.len() + app_version.len(),
    );
    aad.extend_from_slice(BACKUP_AAD_PREFIX);
    aad.extend_from_slice(&version.to_be_bytes());
    aad.extend_from_slice(&kdf.m_cost_kib.to_be_bytes());
    aad.extend_from_slice(&kdf.t_cost.to_be_bytes());
    aad.extend_from_slice(&kdf.p_cost.to_be_bytes());
    aad.extend_from_slice(&(salt.len() as u32).to_be_bytes());
    aad.extend_from_slice(salt);
    aad.extend_from_slice(&(created_at.len() as u32).to_be_bytes());
    aad.extend_from_slice(created_at.as_bytes());
    aad.extend_from_slice(&(app_version.len() as u32).to_be_bytes());
    aad.extend_from_slice(app_version.as_bytes());
    aad
}

fn sanitize_backup_text(raw: &str, max_chars: usize) -> String {
    raw.chars()
        .filter(|&c| {
            !c.is_control()
                && !matches!(
                    c,
                    '\u{061C}'
                        | '\u{200E}'
                        | '\u{200F}'
                        | '\u{2028}'
                        | '\u{2029}'
                        | '\u{202A}'..='\u{202E}'
                        | '\u{2066}'..='\u{2069}'
                )
        })
        .take(max_chars)
        .collect::<String>()
        .trim()
        .to_string()
}

fn sanitize_host_for_backup(mut host: HostConfig, include_host_secrets: bool) -> HostConfig {
    crate::store::config::sanitize_host_transport_and_rdp_fields(&mut host);
    if !include_host_secrets {
        host.password = None;
        // Shareable templates (`include_host_secrets == false`) must not leak machine-local user paths.
        host.rdp_shared_dir = None;
        if let Some(ref mut ssh) = host.ssh_tunnel {
            ssh.password = None;
            ssh.key_passphrase = None;
            ssh.private_key_pem = None;
        }
    } else {
        if let Some(ref pw) = host.password
            && (pw.is_empty() || is_any_sealed(pw))
        {
            // Never leak unreadable machine-bound DPAPI/Vault envelopes into a portable backup.
            host.password = None;
        }
        if let Some(ref mut ssh) = host.ssh_tunnel {
            if ssh
                .password
                .as_deref()
                .is_some_and(|p| p.is_empty() || is_any_sealed(p))
            {
                ssh.password = None;
            }
            if ssh
                .key_passphrase
                .as_deref()
                .is_some_and(|p| p.is_empty() || is_any_sealed(p))
            {
                ssh.key_passphrase = None;
            }
            if ssh.private_key_pem.as_deref().is_some_and(|p| {
                p.is_empty()
                    || is_any_sealed(p)
                    || p.len() > crate::desktop::ssh_tunnel::MAX_SSH_PRIVATE_KEY_BYTES as usize
            }) {
                ssh.private_key_pem = None;
            }
        }
    }
    host
}

fn sanitize_providers_for_backup(mut p: ProvidersConfig) -> ProvidersConfig {
    if is_any_sealed(&p.anthropic.api_key) {
        p.anthropic.api_key.clear();
    }
    if is_any_sealed(&p.openai_sub.api_key) {
        p.openai_sub.api_key.clear();
    }
    if is_any_sealed(&p.gemini.api_key) {
        p.gemini.api_key.clear();
    }
    if is_any_sealed(&p.openai_compat.api_key) {
        p.openai_compat.api_key.clear();
    }
    if p.local_harness.harness.is_mcp_only() {
        p.local_harness.mode = crate::types::HarnessMode::Mcp;
    }
    if let Some(ref mut oauth) = p.openai_sub.oauth_tokens {
        if is_any_sealed(&oauth.access_token) {
            oauth.access_token.clear();
        }
        if oauth.refresh_token.as_deref().is_some_and(is_any_sealed) {
            oauth.refresh_token = None;
        }
        if oauth.id_token.as_deref().is_some_and(is_any_sealed) {
            oauth.id_token = None;
        }
    }
    p
}

fn sanitize_playbooks_for_backup(playbooks: Vec<Playbook>) -> Vec<Playbook> {
    let mut out = Vec::new();
    for mut pb in playbooks {
        for param in &mut pb.params {
            if param.secret {
                param.default_value = None;
            }
        }
        if let Ok(clean) = sanitize_and_validate_loaded_playbook(pb) {
            out.push(clean);
        }
        if out.len() >= MAX_PLAYBOOKS {
            break;
        }
    }
    out
}

fn build_backup_payload(cfg: AppConfig, options: &BackupExportOptions) -> BackupPayloadV1 {
    // Security invariant: `cfg.companion_bridge` (paired mobile device tokens, bind/port, and
    // enablement) is intentionally NEVER exported into `.vxdbackup` archives. Companion tokens are
    // bound to a specific desktop PC's TLS 1.3 certificate (`companion-cert.der`) and must never
    // be copied across machines or silently open a network listener upon backup restore.
    let hosts: Vec<HostConfig> = cfg
        .hosts
        .into_iter()
        .filter(|h| h.id != SANDBOX_HOST_ID && is_valid_host_id(&h.id))
        .map(|h| sanitize_host_for_backup(h, options.include_host_secrets))
        .collect();
    let providers = if options.include_ai_providers {
        Some(sanitize_providers_for_backup(cfg.providers))
    } else {
        None
    };
    let playbooks = if options.include_playbooks {
        sanitize_playbooks_for_backup(cfg.playbooks)
    } else {
        Vec::new()
    };
    BackupPayloadV1 {
        include_host_secrets: options.include_host_secrets,
        include_ai_providers: options.include_ai_providers,
        include_playbooks: options.include_playbooks,
        include_preferences: options.include_preferences,
        hosts,
        providers,
        playbooks,
        agent_defaults: options.include_preferences.then_some(cfg.agent),
        ui: options.include_preferences.then(|| {
            let mut ui = cfg.ui;
            ui.language = ui.language.sanitized_for_portable_storage();
            ui
        }),
        updates: options.include_preferences.then_some(cfg.updates),
        key_deck: if options.include_preferences {
            cfg.key_deck.map(sanitize_loaded_key_deck)
        } else {
            None
        },
    }
}

/// Pure in-memory encryption of a [`BackupPayloadV1`] into portable `.vxdbackup` UTF-8 JSON bytes
/// using `Argon2id` + `XChaCha20-Poly1305` (192-bit random nonce + AAD header binding) with zero
/// `ConfigStore` or filesystem I/O. Shared by both desktop `export_backup_bytes` and mobile
/// `versyxdesk-mobile-core` so archives are 100% byte-compatible across Windows, iOS, and Android.
pub fn encrypt_backup_payload_stateless(
    mut payload: BackupPayloadV1,
    passphrase: &str,
) -> Result<Vec<u8>, String> {
    validate_new_passphrase(passphrase)?;

    let now_iso = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let mut seen_host_ids = HashSet::new();
    let mut clean_hosts = Vec::with_capacity(payload.hosts.len().min(MAX_BACKUP_HOSTS));
    for mut h in payload.hosts.drain(..) {
        if h.id == SANDBOX_HOST_ID
            || h.protocol == HostProtocol::Sandbox
            || !is_valid_host_id(&h.id)
        {
            continue;
        }
        if !seen_host_ids.insert(h.id.clone()) {
            continue;
        }
        h.hostname = sanitize_backup_text(&h.hostname, 255);
        if h.hostname.is_empty() {
            continue;
        }
        h.name = sanitize_backup_text(&h.name, 96);
        if h.name.is_empty() {
            h.name = h.hostname.clone();
        }
        h.description = h
            .description
            .as_deref()
            .map(|d| sanitize_backup_text(d, 240))
            .filter(|d| !d.is_empty());
        if h.port == 0 {
            h.port = match h.protocol {
                HostProtocol::Native => NATIVE_DEFAULT_PORT,
                HostProtocol::Rdp => 3389,
                HostProtocol::Vnc => 5900,
                HostProtocol::Sandbox => 0,
            };
        }
        if h.created_at.trim().is_empty() {
            h.created_at = now_iso.clone();
        }
        if h.updated_at.trim().is_empty() {
            h.updated_at = now_iso.clone();
        }
        if let Some(ref mut regions) = h.saved_regions {
            regions.truncate(MAX_BACKUP_REGIONS_PER_HOST);
        }
        if let Some(kd) = h.key_deck.take() {
            let clean = sanitize_loaded_key_deck(kd);
            h.key_deck = (!clean.is_empty()).then_some(clean);
        }
        h.tags = crate::types::sanitize_host_tags(h.tags.take());
        crate::store::config::sanitize_host_transport_and_rdp_fields(&mut h);
        if let Some(ref mut ssh) = h.ssh_tunnel {
            ssh.jump_host = sanitize_backup_text(&ssh.jump_host, 255);
            ssh.username = sanitize_backup_text(&ssh.username, 128);
            if ssh.jump_port == 0 {
                ssh.jump_port = 22;
            }
            ssh.private_key_path = ssh
                .private_key_path
                .as_deref()
                .map(|p| sanitize_backup_text(p, 512))
                .filter(|p| !p.is_empty());
            ssh.pinned_host_key_sha256 = ssh
                .pinned_host_key_sha256
                .as_deref()
                .map(|p| sanitize_backup_text(p, 160))
                .filter(|p| !p.is_empty());
        }
        clean_hosts.push(sanitize_host_for_backup(h, payload.include_host_secrets));
        if clean_hosts.len() >= MAX_BACKUP_HOSTS {
            break;
        }
    }
    payload.hosts = clean_hosts;

    if payload.include_ai_providers {
        payload.providers = payload.providers.take().map(sanitize_providers_for_backup);
    } else {
        payload.providers = None;
    }

    if payload.include_playbooks {
        payload.playbooks = sanitize_playbooks_for_backup(payload.playbooks);
    } else {
        payload.playbooks.clear();
    }

    if payload.include_preferences {
        if let Some(ref mut ui) = payload.ui {
            ui.language = ui.language.sanitized_for_portable_storage();
        }
        if let Some(kd) = payload.key_deck.take() {
            payload.key_deck = Some(sanitize_loaded_key_deck(kd));
        }
    } else {
        payload.agent_defaults = None;
        payload.ui = None;
        payload.updates = None;
        payload.key_deck = None;
    }

    let plaintext = Zeroizing::new(
        serde_json::to_vec(&payload)
            .map_err(|e| format!("Failed serializing backup payload: {e}"))?,
    );
    if plaintext.len() as u64 > MAX_BACKUP_FILE_BYTES.saturating_sub(1024 * 1024) {
        return Err("Configuration backup exceeds maximum supported size (16 MiB).".into());
    }

    let kdf = VaultKdfParams::generate_default();
    let salt = kdf.validate_and_decode_salt()?;
    let kek = derive_kek_argon2id(passphrase, &kdf)?;
    let created_at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let app_version = crate::core_version().to_string();
    let aad = build_backup_aad(BACKUP_VERSION, &kdf, &salt, &created_at, &app_version);

    let nonce_bytes: [u8; 24] = rand::rng().random();
    let cipher = XChaCha20Poly1305::new((&*kek).into());
    let ct = cipher
        .encrypt(
            XNonce::from_slice(&nonce_bytes),
            Payload {
                msg: plaintext.as_slice(),
                aad: &aad,
            },
        )
        .map_err(|_| "Backup AEAD encryption failed.".to_string())?;

    let envelope = EncryptedBackupEnvelope {
        format: BACKUP_FORMAT.to_string(),
        version: BACKUP_VERSION,
        created_at,
        app_version,
        kdf,
        cipher: BACKUP_CIPHER.to_string(),
        nonce_b64: STANDARD.encode(nonce_bytes),
        ciphertext_b64: STANDARD.encode(ct),
    };
    let out = serde_json::to_vec_pretty(&envelope)
        .map_err(|e| format!("Failed serializing encrypted backup envelope: {e}"))?;
    if out.len() as u64 > MAX_BACKUP_FILE_BYTES {
        return Err("Encrypted backup exceeds maximum supported size (16 MiB).".into());
    }
    Ok(out)
}

/// Encrypts an unlocked `ConfigStore` snapshot into portable `.vxdbackup` UTF-8 JSON bytes.
pub fn export_backup_bytes(
    store: &ConfigStore,
    options: &BackupExportOptions,
    passphrase: &str,
) -> Result<Vec<u8>, String> {
    validate_new_passphrase(passphrase)?;
    let cfg = store.snapshot_unlocked_config_for_backup()?;
    let payload = build_backup_payload(cfg, options);
    encrypt_backup_payload_stateless(payload, passphrase)
}

/// Safely reads a `.vxdbackup` file from disk, rejecting symlinks, NTFS junctions/reparse points,
/// non-regular files, and files exceeding [`MAX_BACKUP_FILE_BYTES`] (16 MiB).
pub fn read_backup_file_safe(path: &Path) -> Result<Vec<u8>, String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        validate_dir_chain_no_disallowed_reparse(parent)?;
    }
    let meta = std::fs::symlink_metadata(path)
        .map_err(|e| format!("Could not inspect backup file: {e}"))?;
    if is_disallowed_reparse_path(path).unwrap_or(true) || !meta.is_file() {
        return Err(
            "Refusing to read backup from symlink, junction, or non-regular file.".into(),
        );
    }
    if meta.len() > MAX_BACKUP_FILE_BYTES {
        return Err(format!(
            "Backup file exceeds maximum supported size of {} MiB.",
            MAX_BACKUP_FILE_BYTES / (1024 * 1024)
        ));
    }
    let file = File::open(path).map_err(|e| format!("Could not open backup file: {e}"))?;
    let mut buf = Vec::with_capacity(meta.len().min(MAX_BACKUP_FILE_BYTES) as usize);
    file.take(MAX_BACKUP_FILE_BYTES + 1)
        .read_to_end(&mut buf)
        .map_err(|e| format!("Failed reading backup file: {e}"))?;
    if buf.len() as u64 > MAX_BACKUP_FILE_BYTES {
        return Err(format!(
            "Backup file exceeds maximum supported size of {} MiB.",
            MAX_BACKUP_FILE_BYTES / (1024 * 1024)
        ));
    }
    Ok(buf)
}

/// Safely writes `.vxdbackup` bytes atomically with owner-only NTFS ACLs, rejecting symlinks and
/// NTFS junctions anywhere along the destination path.
pub fn write_backup_file_safe(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if bytes.len() as u64 > MAX_BACKUP_FILE_BYTES {
        return Err(format!(
            "Backup payload exceeds maximum supported size of {} MiB.",
            MAX_BACKUP_FILE_BYTES / (1024 * 1024)
        ));
    }
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        if !parent.exists() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("Failed creating backup directory: {e}"))?;
        }
        validate_dir_chain_no_disallowed_reparse(parent)?;
    }
    if let Ok(meta) = std::fs::symlink_metadata(path)
        && (is_disallowed_reparse_path(path).unwrap_or(true) || meta.is_dir())
    {
        return Err("Refusing to overwrite symlink, junction, or directory.".into());
    }
    atomic_write_bytes(path, bytes).map_err(|e| format!("Failed writing backup file: {e}"))
}

/// Pure in-memory decryption and dry-run validation of a `.vxdbackup` archive byte slice with zero
/// `ConfigStore` / filesystem I/O (suitable for sandboxed mobile targets such as iOS & Android).
/// Leaves `overlapping_host_ids` empty because no local desktop store is consulted.
pub fn decrypt_and_preview_backup_stateless(
    raw_bytes: &[u8],
    passphrase: &str,
) -> Result<DecryptedBackup, String> {
    if raw_bytes.is_empty() {
        return Err("Backup file is empty.".into());
    }
    if raw_bytes.len() as u64 > MAX_BACKUP_FILE_BYTES {
        return Err(format!(
            "Backup archive exceeds maximum supported size of {} MiB.",
            MAX_BACKUP_FILE_BYTES / (1024 * 1024)
        ));
    }
    if passphrase.is_empty() {
        return Err("Enter the backup passphrase to decrypt this archive.".into());
    }

    let envelope: EncryptedBackupEnvelope = serde_json::from_slice(raw_bytes)
        .map_err(|e| format!("Not a valid .vxdbackup file: {e}"))?;
    decrypt_and_preview_envelope_inner(&envelope, passphrase, None)
}

/// Decrypts and validates a `.vxdbackup` archive byte slice (from local file disk read) without
/// mutating `ConfigStore`, returning a structured dry-run preview alongside the validated payload.
pub fn decrypt_and_preview_backup(
    store: &ConfigStore,
    raw_bytes: &[u8],
    passphrase: &str,
) -> Result<DecryptedBackup, String> {
    if store.is_vault_locked() {
        return Err("Unlock the Security Vault before restoring a backup.".into());
    }
    if raw_bytes.is_empty() {
        return Err("Backup file is empty.".into());
    }
    if raw_bytes.len() as u64 > MAX_BACKUP_FILE_BYTES {
        return Err(format!(
            "Backup archive exceeds maximum supported size of {} MiB.",
            MAX_BACKUP_FILE_BYTES / (1024 * 1024)
        ));
    }
    if passphrase.is_empty() {
        return Err("Enter the backup passphrase to decrypt this archive.".into());
    }

    let envelope: EncryptedBackupEnvelope = serde_json::from_slice(raw_bytes)
        .map_err(|e| format!("Not a valid .vxdbackup file: {e}"))?;
    decrypt_and_preview_envelope_inner(&envelope, passphrase, Some(store))
}

/// Decrypts and validates an already-parsed [`EncryptedBackupEnvelope`] without mutating
/// `ConfigStore`, returning a structured dry-run preview alongside the validated payload ready for
/// `apply_backup`.
pub fn decrypt_and_preview_envelope(
    store: &ConfigStore,
    envelope: &EncryptedBackupEnvelope,
    passphrase: &str,
) -> Result<DecryptedBackup, String> {
    if store.is_vault_locked() {
        return Err("Unlock the Security Vault before restoring a backup.".into());
    }
    decrypt_and_preview_envelope_inner(envelope, passphrase, Some(store))
}

fn decrypt_and_preview_envelope_inner(
    envelope: &EncryptedBackupEnvelope,
    passphrase: &str,
    store: Option<&ConfigStore>,
) -> Result<DecryptedBackup, String> {
    if passphrase.is_empty() {
        return Err("Enter the backup passphrase to decrypt this archive.".into());
    }
    if envelope.format != BACKUP_FORMAT {
        return Err(format!(
            "Unsupported backup format \"{}\" (expected \"{BACKUP_FORMAT}\").",
            envelope.format
        ));
    }
    if envelope.version != BACKUP_VERSION {
        return Err(format!(
            "Unsupported backup version {} (this VersyxDesk supports v{BACKUP_VERSION}).",
            envelope.version
        ));
    }
    if envelope.cipher != BACKUP_CIPHER {
        return Err(format!(
            "Unsupported backup cipher \"{}\" (expected \"{BACKUP_CIPHER}\").",
            envelope.cipher
        ));
    }
    if envelope.created_at.len() > 64 || envelope.app_version.len() > 32 {
        return Err("Backup envelope metadata exceeds maximum allowed length.".into());
    }
    if envelope.nonce_b64.trim().len() > 64 {
        return Err("Malformed backup nonce length.".into());
    }
    // 16 MiB raw cap -> ~21.3 MiB base64 upper bound
    if envelope.ciphertext_b64.trim().len() > 22 * 1024 * 1024 {
        return Err(format!(
            "Backup archive exceeds maximum supported size of {} MiB.",
            MAX_BACKUP_FILE_BYTES / (1024 * 1024)
        ));
    }

    let salt = envelope.kdf.validate_and_decode_salt()?;
    let nonce_raw = STANDARD
        .decode(envelope.nonce_b64.trim())
        .map_err(|e| format!("Malformed backup nonce: {e}"))?;
    if nonce_raw.len() != 24 {
        return Err(format!(
            "Invalid backup nonce length {} bytes (expected 24).",
            nonce_raw.len()
        ));
    }
    let ciphertext = STANDARD
        .decode(envelope.ciphertext_b64.trim())
        .map_err(|e| format!("Malformed backup ciphertext: {e}"))?;
    if ciphertext.len() < 16 {
        return Err("Backup ciphertext is truncated or malformed.".into());
    }
    if ciphertext.len() as u64 > MAX_BACKUP_FILE_BYTES {
        return Err(format!(
            "Backup archive exceeds maximum supported size of {} MiB.",
            MAX_BACKUP_FILE_BYTES / (1024 * 1024)
        ));
    }

    let kek = derive_kek_argon2id(passphrase, &envelope.kdf)?;
    let aad = build_backup_aad(
        envelope.version,
        &envelope.kdf,
        &salt,
        &envelope.created_at,
        &envelope.app_version,
    );
    let cipher = XChaCha20Poly1305::new((&*kek).into());
    let plaintext = Zeroizing::new(
        cipher
            .decrypt(
                XNonce::from_slice(&nonce_raw),
                Payload {
                    msg: ciphertext.as_slice(),
                    aad: &aad,
                },
            )
            .map_err(|_| {
                "Decryption failed — incorrect backup passphrase or tampered .vxdbackup file."
                    .to_string()
            })?,
    );

    let mut payload: BackupPayloadV1 = serde_json::from_slice(plaintext.as_slice())
        .map_err(|e| format!("Decrypted backup payload is corrupt: {e}"))?;

    // Validate & sanitize imported hosts (never import/overwrite built-in sandbox-win11, fake
    // Sandbox entries, invalid IDs, empty hostnames, or unbounded region lists).
    let now_iso = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let mut seen_host_ids = HashSet::new();
    let mut skipped_sandbox_hosts = 0usize;
    let mut clean_hosts = Vec::with_capacity(payload.hosts.len().min(MAX_BACKUP_HOSTS));
    for mut h in payload.hosts.drain(..) {
        if h.id == SANDBOX_HOST_ID || h.protocol == HostProtocol::Sandbox {
            skipped_sandbox_hosts += 1;
            continue;
        }
        if !is_valid_host_id(&h.id) {
            continue;
        }
        if !seen_host_ids.insert(h.id.clone()) {
            continue;
        }
        h.hostname = sanitize_backup_text(&h.hostname, 255);
        if h.hostname.is_empty() {
            continue;
        }
        h.name = sanitize_backup_text(&h.name, 96);
        if h.name.is_empty() {
            h.name = h.hostname.clone();
        }
        if h.port == 0 {
            h.port = match h.protocol {
                HostProtocol::Native => NATIVE_DEFAULT_PORT,
                HostProtocol::Rdp => 3389,
                HostProtocol::Vnc => 5900,
                HostProtocol::Sandbox => 0,
            };
        }
        if h.created_at.trim().is_empty() {
            h.created_at = now_iso.clone();
        }
        if h.updated_at.trim().is_empty() {
            h.updated_at = now_iso.clone();
        }
        if let Some(ref mut regions) = h.saved_regions {
            regions.truncate(MAX_BACKUP_REGIONS_PER_HOST);
        }
        if let Some(kd) = h.key_deck.take() {
            let clean = sanitize_loaded_key_deck(kd);
            h.key_deck = (!clean.is_empty()).then_some(clean);
        }
        h.tags = crate::types::sanitize_host_tags(h.tags.take());
        crate::store::config::sanitize_host_transport_and_rdp_fields(&mut h);
        if let Some(ref pw) = h.password
            && (pw.is_empty() || is_any_sealed(pw))
        {
            h.password = None;
        }
        if let Some(ref mut ssh) = h.ssh_tunnel {
            ssh.jump_host = sanitize_backup_text(&ssh.jump_host, 255);
            ssh.username = sanitize_backup_text(&ssh.username, 128);
            if ssh.jump_port == 0 {
                ssh.jump_port = 22;
            }
            ssh.private_key_path = ssh
                .private_key_path
                .as_deref()
                .map(|p| sanitize_backup_text(p, 512))
                .filter(|p| !p.is_empty());
            ssh.pinned_host_key_sha256 = ssh
                .pinned_host_key_sha256
                .as_deref()
                .map(|p| sanitize_backup_text(p, 160))
                .filter(|p| !p.is_empty());
            if ssh
                .password
                .as_deref()
                .is_some_and(|p| p.is_empty() || is_any_sealed(p))
            {
                ssh.password = None;
            }
            if ssh
                .key_passphrase
                .as_deref()
                .is_some_and(|p| p.is_empty() || is_any_sealed(p))
            {
                ssh.key_passphrase = None;
            }
            if ssh.private_key_pem.as_deref().is_some_and(|p| {
                p.is_empty()
                    || is_any_sealed(p)
                    || p.len() > crate::desktop::ssh_tunnel::MAX_SSH_PRIVATE_KEY_BYTES as usize
            }) {
                ssh.private_key_pem = None;
            }
        }
        clean_hosts.push(h);
        if clean_hosts.len() >= MAX_BACKUP_HOSTS {
            break;
        }
    }
    payload.hosts = clean_hosts;

    if let Some(providers) = payload.providers.take() {
        payload.providers = Some(sanitize_providers_for_backup(providers));
    }
    if let Some(kd) = payload.key_deck.take() {
        payload.key_deck = Some(sanitize_loaded_key_deck(kd));
    }
    if let Some(ref mut ui) = payload.ui {
        ui.language = ui.language.sanitized_for_portable_storage();
    }
    payload.playbooks = sanitize_playbooks_for_backup(payload.playbooks);

    let overlapping_host_ids: Vec<String> = match store {
        Some(store) => {
            let existing_ids: HashSet<String> = store
                .list_hosts()
                .into_iter()
                .filter(|h| h.id != SANDBOX_HOST_ID)
                .map(|h| h.id)
                .collect();
            payload
                .hosts
                .iter()
                .filter(|h| existing_ids.contains(&h.id))
                .map(|h| h.id.clone())
                .collect()
        }
        None => Vec::new(),
    };
    let hosts_with_secrets = payload
        .hosts
        .iter()
        .filter(|h| {
            h.password.as_deref().is_some_and(|p| !p.is_empty())
                || h.ssh_tunnel.as_ref().is_some_and(|s| {
                    s.password.as_deref().is_some_and(|p| !p.is_empty())
                        || s.key_passphrase.as_deref().is_some_and(|p| !p.is_empty())
                        || s.private_key_pem.as_deref().is_some_and(|p| !p.is_empty())
                })
        })
        .count();
    let saved_regions_count: usize = payload
        .hosts
        .iter()
        .map(|h| h.saved_regions.as_ref().map_or(0, Vec::len))
        .sum();
    let host_names: Vec<String> = payload
        .hosts
        .iter()
        .take(8)
        .map(|h| h.name.clone())
        .collect();

    let summary = BackupPreviewSummary {
        created_at: envelope.created_at.clone(),
        app_version: envelope.app_version.clone(),
        hosts_count: payload.hosts.len(),
        hosts_with_secrets,
        saved_regions_count,
        playbooks_count: payload.playbooks.len(),
        includes_host_secrets: payload.include_host_secrets,
        includes_ai_providers: payload.include_ai_providers && payload.providers.is_some(),
        includes_playbooks: payload.include_playbooks,
        includes_preferences: payload.include_preferences,
        overlapping_host_ids,
        host_names,
        skipped_sandbox_hosts,
    };

    Ok(DecryptedBackup { summary, payload })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::config::UpsertHostInput;
    use crate::store::vault::{DPAPI_PREFIX, MAX_ARGON2_M_COST_KIB, dpapi_supported};
    use crate::types::{HostProtocol, PlaybookKind, PlaybookParam, ProviderId};

    fn temp_dir(label: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "versyxdesk-backup-test-{label}-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn backup_export_preview_and_merge_replace_roundtrip_reseals_secrets() {
        use crate::playbooks::UpsertPlaybookInput;
        let src_dir = temp_dir("src");
        let dst_dir = temp_dir("dst");

        let src = ConfigStore::new_at(src_dir.clone());
        let h1 = src.upsert_host(UpsertHostInput {
            id: Some("host-studio".into()),
            name: "Studio PC".into(),
            protocol: Some(HostProtocol::Native),
            hostname: "192.0.2.55".into(),
            port: Some(4685),
            password: Some("VXD-DEMO-BACK-UP01-9999".into()),
            ..Default::default()
        });
        assert_eq!(h1.id, "host-studio");

        src.update_provider_config(
            ProviderId::Anthropic,
            serde_json::json!({ "apiKey": "sk-ant-backup-secret-123" }),
        )
        .unwrap();

        src.upsert_playbook(UpsertPlaybookInput {
            id: Some("pb-deploy".into()),
            name: "Deploy Check".into(),
            description: Some("Smoke check".into()),
            host_id: Some("host-studio".into()),
            tags: Vec::new(),
            kind: PlaybookKind::Prompt {
                prompt: "Check {{env}} with {{secret_tok}}".into(),
                autonomy_mode: None,
                max_steps: None,
            },
            params: vec![PlaybookParam {
                name: "secret_tok".into(),
                label: Some("Secret".into()),
                description: None,
                default_value: Some("must-strip-me".into()),
                required: true,
                secret: true,
            }],
        })
        .unwrap();

        // 1. Export with host secrets ON, AI providers OFF (default)
        let bytes = export_backup_bytes(&src, &BackupExportOptions::default(), "migrate-pass-2026")
            .expect("export backup");
        let raw_str = std::str::from_utf8(&bytes).unwrap();
        assert!(raw_str.contains("\"format\": \"versyxdesk-backup\""));
        assert!(!raw_str.contains("VXD-DEMO-BACK-UP01-9999"));
        assert!(!raw_str.contains("sk-ant-backup-secret-123"));
        assert!(!raw_str.contains("must-strip-me"));

        // 2. Tampering with KDF param OR header metadata (`createdAt` / `appVersion`) MUST fail AAD
        let mut tampered_env: EncryptedBackupEnvelope = serde_json::from_slice(&bytes).unwrap();
        tampered_env.kdf.t_cost += 1;
        let tampered_bytes = serde_json::to_vec(&tampered_env).unwrap();
        assert!(decrypt_and_preview_backup(&src, &tampered_bytes, "migrate-pass-2026").is_err());

        let mut tampered_meta: EncryptedBackupEnvelope = serde_json::from_slice(&bytes).unwrap();
        tampered_meta.app_version = "9.9.9".into();
        let tampered_meta_bytes = serde_json::to_vec(&tampered_meta).unwrap();
        assert!(
            decrypt_and_preview_backup(&src, &tampered_meta_bytes, "migrate-pass-2026").is_err()
        );

        // 3. DoS KDF cost > 256 MiB rejected BEFORE running Argon2id
        let mut dos_env: EncryptedBackupEnvelope = serde_json::from_slice(&bytes).unwrap();
        dos_env.kdf.m_cost_kib = MAX_ARGON2_M_COST_KIB + 1;
        let dos_bytes = serde_json::to_vec(&dos_env).unwrap();
        let dos_err = decrypt_and_preview_backup(&src, &dos_bytes, "migrate-pass-2026")
            .err()
            .expect("must reject excessive KDF");
        assert!(dos_err.contains("out of permitted range"));

        // 4. Wrong passphrase fails cleanly
        assert!(decrypt_and_preview_backup(&src, &bytes, "wrong-passphrase").is_err());

        // 5. Merge import into destination store with an existing local host
        let dst = ConfigStore::new_at(dst_dir.clone());
        dst.upsert_host(UpsertHostInput {
            id: Some("host-local-only".into()),
            name: "Local Only".into(),
            protocol: Some(HostProtocol::Native),
            hostname: "198.51.100.7".into(),
            port: Some(4685),
            password: Some("VXD-DEMO-LOCL-0001-0002".into()),
            ..Default::default()
        });

        let dec =
            decrypt_and_preview_backup(&dst, &bytes, "migrate-pass-2026").expect("preview backup");
        assert_eq!(dec.summary.hosts_count, 2); // default win-workstation-sample + host-studio
        assert_eq!(dec.summary.hosts_with_secrets, 1);
        assert_eq!(dec.summary.playbooks_count, 1);
        assert!(!dec.summary.includes_ai_providers);
        assert_eq!(
            dec.summary.overlapping_host_ids,
            vec!["win-workstation-sample".to_string()]
        );

        let merge_res = dst
            .apply_backup(dec.payload, BackupImportMode::Merge)
            .expect("merge apply");
        assert_eq!(merge_res.hosts_imported, 2);
        assert_eq!(merge_res.playbooks_imported, 1);
        assert!(!merge_res.ai_providers_imported);
        assert!(dst.get_host("sandbox-win11").is_some());
        assert!(dst.get_host("host-local-only").is_some());
        assert_eq!(
            dst.get_host("host-studio").unwrap().password.as_deref(),
            Some("VXD-DEMO-BACK-UP01-9999")
        );
        // Secret playbook default was stripped
        let pb = dst.get_playbook("pb-deploy").expect("playbook imported");
        assert!(pb.params[0].default_value.is_none());
        // AI providers were excluded
        assert!(dst.get_config().providers.anthropic.api_key.is_empty());
        // Verify destination disk config.json immediately DPAPI-sealed the imported host secret!
        let dst_disk = std::fs::read_to_string(dst_dir.join("config.json")).unwrap();
        if dpapi_supported() {
            assert!(!dst_disk.contains("VXD-DEMO-BACK-UP01-9999"));
            assert!(dst_disk.contains(DPAPI_PREFIX));
        }

        // 6. Replace import drops host-local-only while ALWAYS retaining sandbox-win11
        let dec2 = decrypt_and_preview_backup(&dst, &bytes, "migrate-pass-2026").unwrap();
        assert!(
            dec2.summary
                .overlapping_host_ids
                .contains(&"host-studio".to_string())
        );
        dst.apply_backup(dec2.payload, BackupImportMode::Replace)
            .expect("replace apply");
        assert!(dst.get_host("sandbox-win11").is_some());
        assert!(dst.get_host("host-studio").is_some());
        assert!(dst.get_host("host-local-only").is_none());

        // 7. Sanitized export (include_host_secrets = false) omits passwords
        let template_bytes = export_backup_bytes(
            &src,
            &BackupExportOptions {
                include_host_secrets: false,
                include_ai_providers: false,
                include_playbooks: false,
                include_preferences: false,
            },
            "template-pass-2026",
        )
        .unwrap();
        let dec_tpl = decrypt_and_preview_backup(&dst, &template_bytes, "template-pass-2026")
            .expect("decrypt template");
        assert_eq!(dec_tpl.summary.hosts_count, 2);
        assert_eq!(dec_tpl.summary.hosts_with_secrets, 0);
        assert!(dec_tpl.payload.hosts.iter().all(|h| h.password.is_none()));

        let _ = std::fs::remove_dir_all(&src_dir);
        let _ = std::fs::remove_dir_all(&dst_dir);
    }

    #[test]
    fn backup_file_io_rejects_oversized_and_ntfs_junction() {
        let dir = temp_dir("file-guard");
        let giant = vec![b'x'; (MAX_BACKUP_FILE_BYTES + 16) as usize];
        let src = ConfigStore::new_at(dir.join("store"));
        assert!(decrypt_and_preview_backup(&src, &giant, "long-enough-pass").is_err());

        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            let real_dir = dir.join("real");
            let junc_dir = dir.join("junc");
            std::fs::create_dir_all(&real_dir).unwrap();
            std::fs::write(real_dir.join("test.vxdbackup"), b"{}").unwrap();
            let status = std::process::Command::new("cmd.exe")
                .creation_flags(CREATE_NO_WINDOW)
                .args(["/C", "mklink", "/J"])
                .arg(&junc_dir)
                .arg(&real_dir)
                .status()
                .expect("mklink /J");
            assert!(status.success());
            assert!(read_backup_file_safe(&junc_dir.join("test.vxdbackup")).is_err());
            assert!(write_backup_file_safe(&junc_dir.join("out.vxdbackup"), b"{}").is_err());
            let _ = std::fs::remove_dir(&junc_dir);
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn backup_preview_sanitizes_dirty_host_tags_before_apply() {
        let dir = temp_dir("preview-tags");
        let store = ConfigStore::new_at(dir.join("store"));
        let passphrase = "preview-dirty-tags-2026";
        let mut dirty_host = store.get_host("win-workstation-sample").unwrap();
        dirty_host.id = "dirty-tag-host".into();
        dirty_host.hostname = "192.0.2.99".into();
        dirty_host.tags = Some(vec![
            "\u{202E}Prod\x07".into(),
            "prod".into(),
            "   ".into(),
            "Lab".into(),
        ]);

        let payload = BackupPayloadV1 {
            include_host_secrets: false,
            include_ai_providers: false,
            include_playbooks: false,
            include_preferences: false,
            hosts: vec![dirty_host],
            providers: None,
            playbooks: Vec::new(),
            agent_defaults: None,
            ui: None,
            updates: None,
            key_deck: None,
        };
        let plaintext = serde_json::to_vec(&payload).unwrap();
        let kdf = VaultKdfParams::generate_default();
        let salt = kdf.validate_and_decode_salt().unwrap();
        let kek = derive_kek_argon2id(passphrase, &kdf).unwrap();
        let created_at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        let app_version = crate::core_version().to_string();
        let aad = build_backup_aad(BACKUP_VERSION, &kdf, &salt, &created_at, &app_version);
        let nonce_bytes: [u8; 24] = rand::rng().random();
        let cipher = XChaCha20Poly1305::new((&*kek).into());
        let ct = cipher
            .encrypt(
                XNonce::from_slice(&nonce_bytes),
                Payload {
                    msg: plaintext.as_slice(),
                    aad: &aad,
                },
            )
            .unwrap();
        let env = EncryptedBackupEnvelope {
            format: BACKUP_FORMAT.into(),
            version: BACKUP_VERSION,
            created_at,
            app_version,
            kdf,
            cipher: BACKUP_CIPHER.into(),
            nonce_b64: STANDARD.encode(nonce_bytes),
            ciphertext_b64: STANDARD.encode(ct),
        };
        let raw = serde_json::to_vec(&env).unwrap();

        let dec = decrypt_and_preview_backup(&store, &raw, passphrase).expect("preview dirty tags");
        assert_eq!(dec.payload.hosts.len(), 1);
        assert_eq!(
            dec.payload.hosts[0].tags,
            Some(vec!["Prod".to_string(), "Lab".to_string()])
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn backup_m16_fields_roundtrip_template_scrub_and_pre_m16_compat() {
        use crate::types::{NativeTransportMode, RdpMonitorLayoutPreset};

        let dir = temp_dir("m16-fields");
        let src = ConfigStore::new_at(dir.join("src"));
        let dst = ConfigStore::new_at(dir.join("dst"));
        let passphrase = "m16-backup-passphrase-2026";

        src.upsert_host(UpsertHostInput {
            id: Some("m16-quic-host".into()),
            name: "QUIC Lab".into(),
            protocol: Some(HostProtocol::Native),
            hostname: "192.0.2.40".into(),
            port: Some(4685),
            password: Some("VXD-DEMO-QUIC-1".into()),
            transport_mode: Some(NativeTransportMode::Quic),
            ..Default::default()
        });
        src.upsert_host(UpsertHostInput {
            id: Some("m16-rdp-host".into()),
            name: "RDP Lab".into(),
            protocol: Some(HostProtocol::Rdp),
            hostname: "192.0.2.41".into(),
            port: Some(3389),
            password: Some("rdp-secret".into()),
            rdp_monitor_layout: Some(RdpMonitorLayoutPreset::Dual1440p),
            rdp_drive_redirection: Some(true),
            rdp_shared_dir: Some(r"C:\Users\Demo\RdpShare".into()),
            rdp_drive_read_only: Some(true),
            ..Default::default()
        });

        // 1. Full export (`include_host_secrets = true`) preserves M16 fields including valid rdp_shared_dir
        let full_bytes = export_backup_bytes(
            &src,
            &BackupExportOptions {
                include_host_secrets: true,
                include_ai_providers: false,
                include_playbooks: false,
                include_preferences: false,
            },
            passphrase,
        )
        .expect("full export");
        let dec_full = decrypt_and_preview_backup(&dst, &full_bytes, passphrase).unwrap();
        let rdp_full = dec_full
            .payload
            .hosts
            .iter()
            .find(|h| h.id == "m16-rdp-host")
            .unwrap();
        assert_eq!(rdp_full.rdp_monitor_layout, Some(RdpMonitorLayoutPreset::Dual1440p));
        assert_eq!(rdp_full.rdp_drive_redirection, Some(true));
        assert_eq!(rdp_full.rdp_drive_read_only, Some(true));
        assert_eq!(rdp_full.rdp_shared_dir.as_deref(), Some(r"C:\Users\Demo\RdpShare"));
        let quic_full = dec_full
            .payload
            .hosts
            .iter()
            .find(|h| h.id == "m16-quic-host")
            .unwrap();
        assert_eq!(quic_full.transport_mode, Some(NativeTransportMode::Quic));

        // 2. Shareable template export (`include_host_secrets = false`) scrubs machine-local rdp_shared_dir
        let tpl_bytes = export_backup_bytes(
            &src,
            &BackupExportOptions {
                include_host_secrets: false,
                include_ai_providers: false,
                include_playbooks: false,
                include_preferences: false,
            },
            passphrase,
        )
        .expect("template export");
        let dec_tpl = decrypt_and_preview_backup(&dst, &tpl_bytes, passphrase).unwrap();
        let rdp_tpl = dec_tpl
            .payload
            .hosts
            .iter()
            .find(|h| h.id == "m16-rdp-host")
            .unwrap();
        assert_eq!(rdp_tpl.rdp_shared_dir, None);
        assert_eq!(rdp_tpl.rdp_drive_redirection, Some(true));

        // 3. Tampered backup with UNC rdp_shared_dir + wrong-protocol fields is scrubbed on preview & apply
        let mut tampered_rdp = rdp_full.clone();
        tampered_rdp.id = "tampered-rdp".into();
        tampered_rdp.transport_mode = Some(NativeTransportMode::Quic);
        tampered_rdp.rdp_shared_dir = Some(r"\/evil\share\dir".into());
        let mut tampered_native = quic_full.clone();
        tampered_native.id = "tampered-native".into();
        tampered_native.rdp_drive_redirection = Some(true);
        tampered_native.rdp_shared_dir = Some(r"C:\Users\Demo\Leak".into());
        let payload = BackupPayloadV1 {
            include_host_secrets: true,
            include_ai_providers: false,
            include_playbooks: false,
            include_preferences: false,
            hosts: vec![tampered_rdp, tampered_native],
            providers: None,
            playbooks: Vec::new(),
            agent_defaults: None,
            ui: None,
            updates: None,
            key_deck: None,
        };
        let plaintext = serde_json::to_vec(&payload).unwrap();
        let kdf = VaultKdfParams::generate_default();
        let salt = kdf.validate_and_decode_salt().unwrap();
        let kek = derive_kek_argon2id(passphrase, &kdf).unwrap();
        let created_at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        let app_version = crate::core_version().to_string();
        let aad = build_backup_aad(BACKUP_VERSION, &kdf, &salt, &created_at, &app_version);
        let nonce_bytes: [u8; 24] = rand::rng().random();
        let cipher = XChaCha20Poly1305::new((&*kek).into());
        let ct = cipher
            .encrypt(
                XNonce::from_slice(&nonce_bytes),
                Payload {
                    msg: plaintext.as_slice(),
                    aad: &aad,
                },
            )
            .unwrap();
        let env = EncryptedBackupEnvelope {
            format: BACKUP_FORMAT.into(),
            version: BACKUP_VERSION,
            created_at,
            app_version,
            kdf,
            cipher: BACKUP_CIPHER.into(),
            nonce_b64: STANDARD.encode(nonce_bytes),
            ciphertext_b64: STANDARD.encode(ct),
        };
        let dec_tampered =
            decrypt_and_preview_backup(&dst, &serde_json::to_vec(&env).unwrap(), passphrase)
                .expect("preview tampered");
        let t_rdp = dec_tampered
            .payload
            .hosts
            .iter()
            .find(|h| h.id == "tampered-rdp")
            .unwrap();
        assert_eq!(t_rdp.transport_mode, None);
        assert_eq!(t_rdp.rdp_shared_dir, None);
        let t_nat = dec_tampered
            .payload
            .hosts
            .iter()
            .find(|h| h.id == "tampered-native")
            .unwrap();
        assert_eq!(t_nat.rdp_drive_redirection, None);
        assert_eq!(t_nat.rdp_shared_dir, None);

        // 3b. Direct apply_backup defense-in-depth (Replace & Merge) scrubs unsanitized payloads
        dst.apply_backup(payload.clone(), BackupImportMode::Replace)
            .expect("apply tampered payload replace");
        let applied_rdp = dst.get_host("tampered-rdp").unwrap();
        assert_eq!(applied_rdp.transport_mode, None);
        assert_eq!(applied_rdp.rdp_shared_dir, None);
        let applied_nat = dst.get_host("tampered-native").unwrap();
        assert_eq!(applied_nat.rdp_drive_redirection, None);
        assert_eq!(applied_nat.rdp_shared_dir, None);

        // Merge mode also scrubs tampered fields AND preserves existing local rdp_shared_dir on template merge
        dst.upsert_host(UpsertHostInput {
            id: Some("m16-rdp-host".into()),
            name: "Local RDP".into(),
            protocol: Some(HostProtocol::Rdp),
            hostname: "192.0.2.41".into(),
            port: Some(3389),
            rdp_drive_redirection: Some(true),
            rdp_shared_dir: Some(r"C:\Users\LocalOwner\KeepMe".into()),
            ..Default::default()
        });
        dst.apply_backup(payload, BackupImportMode::Merge)
            .expect("apply tampered payload merge");
        assert_eq!(dst.get_host("tampered-rdp").unwrap().rdp_shared_dir, None);
        assert_eq!(dst.get_host("tampered-native").unwrap().rdp_shared_dir, None);

        dst.apply_backup(dec_tpl.payload, BackupImportMode::Merge)
            .expect("merge shareable template");
        assert_eq!(
            dst.get_host("m16-rdp-host")
                .unwrap()
                .rdp_shared_dir
                .as_deref(),
            Some(r"C:\Users\LocalOwner\KeepMe")
        );

        // 4. Pre-M16 payload JSON omitting all M16 fields deserializes cleanly
        let pre_m16_json = serde_json::json!({
            "includeHostSecrets": false,
            "includeAiProviders": false,
            "includePlaybooks": false,
            "includePreferences": false,
            "hosts": [{
                "id": "legacy-host",
                "name": "Legacy RDP",
                "protocol": "rdp",
                "hostname": "192.0.2.50",
                "port": 3389,
                "createdAt": "2026-01-01T00:00:00Z",
                "updatedAt": "2026-01-01T00:00:00Z"
            }],
            "playbooks": []
        });
        let legacy_parsed: BackupPayloadV1 =
            serde_json::from_value(pre_m16_json).expect("pre-M16 backup payload compat");
        assert_eq!(legacy_parsed.hosts[0].transport_mode, None);
        assert_eq!(legacy_parsed.hosts[0].rdp_drive_redirection, None);

        // 5. Oversized ssh_tunnel.private_key_pem (> 1 MiB) is dropped in preview AND apply_backup
        let mut oversized_host = quic_full.clone();
        oversized_host.id = "oversized-ssh-pem-host".into();
        oversized_host.ssh_tunnel = Some(crate::types::SshTunnelConfig {
            enabled: true,
            jump_host: "198.51.100.33".into(),
            jump_port: 22,
            username: "ops".into(),
            auth_method: crate::types::SshAuthMethod::PrivateKey,
            private_key_path: None,
            private_key_pem: Some(
                "Z".repeat(crate::desktop::ssh_tunnel::MAX_SSH_PRIVATE_KEY_BYTES as usize + 1),
            ),
            key_passphrase: None,
            password: None,
            pinned_host_key_sha256: None,
            use_known_hosts: false,
        });
        let oversized_payload = BackupPayloadV1 {
            include_host_secrets: true,
            include_ai_providers: false,
            include_playbooks: false,
            include_preferences: false,
            hosts: vec![oversized_host],
            providers: None,
            playbooks: Vec::new(),
            agent_defaults: None,
            ui: None,
            updates: None,
            key_deck: None,
        };
        let oversized_pt = serde_json::to_vec(&oversized_payload).unwrap();
        let kdf2 = VaultKdfParams::generate_default();
        let salt2 = kdf2.validate_and_decode_salt().unwrap();
        let kek2 = derive_kek_argon2id(passphrase, &kdf2).unwrap();
        let created_at2 = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        let app_ver2 = crate::core_version().to_string();
        let aad2 = build_backup_aad(BACKUP_VERSION, &kdf2, &salt2, &created_at2, &app_ver2);
        let nonce2: [u8; 24] = rand::rng().random();
        let ct2 = XChaCha20Poly1305::new((&*kek2).into())
            .encrypt(
                XNonce::from_slice(&nonce2),
                Payload {
                    msg: oversized_pt.as_slice(),
                    aad: &aad2,
                },
            )
            .unwrap();
        let env2 = EncryptedBackupEnvelope {
            format: BACKUP_FORMAT.into(),
            version: BACKUP_VERSION,
            created_at: created_at2,
            app_version: app_ver2,
            kdf: kdf2,
            cipher: BACKUP_CIPHER.into(),
            nonce_b64: STANDARD.encode(nonce2),
            ciphertext_b64: STANDARD.encode(ct2),
        };
        let dec_oversized =
            decrypt_and_preview_backup(&dst, &serde_json::to_vec(&env2).unwrap(), passphrase)
                .expect("preview oversized pem backup");
        assert!(
            dec_oversized.payload.hosts[0]
                .ssh_tunnel
                .as_ref()
                .unwrap()
                .private_key_pem
                .is_none()
        );
        dst.apply_backup(oversized_payload, BackupImportMode::Merge)
            .expect("direct apply_backup strips oversized pem");
        assert!(
            dst.get_host("oversized-ssh-pem-host")
                .unwrap()
                .ssh_tunnel
                .as_ref()
                .unwrap()
                .private_key_pem
                .is_none()
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stateless_encrypt_roundtrips_with_desktop_store_and_strips_sandbox_and_sealed() {
        let dir = std::env::temp_dir().join(format!(
            "versyxdesk-stateless-backup-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let dst = ConfigStore::new_at(dir.clone());
        let now = chrono::Utc::now().to_rfc3339();

        let valid_host = HostConfig {
            id: "mobile-workstation".into(),
            name: "Workstation".into(),
            description: Some("Office PC".into()),
            protocol: HostProtocol::Native,
            hostname: "192.0.2.25".into(),
            port: 4685,
            username: None,
            password: Some("VXD-DEMO-TOKEN-0001".into()),
            domain: None,
            security: None,
            ignore_cert: Some(false),
            pinned_cert_sha256: Some("ab".repeat(32)),
            mac_address: Some("AA:BB:CC:DD:EE:FF".into()),
            wol_broadcast: None,
            width: Some(1920),
            height: Some(1080),
            dpi: Some(96),
            resize_method: None,
            monitor_preset: None,
            enable_wallpaper: Some(true),
            enable_font_smoothing: Some(true),
            enable_desktop_composition: Some(true),
            enable_audio: Some(true),
            color_depth: Some(24),
            saved_regions: None,
            guardrails: None,
            key_deck: None,
            ssh_tunnel: None,
            transport_mode: Some(crate::types::NativeTransportMode::Auto),
            rdp_monitor_layout: None,
            rdp_drive_redirection: None,
            rdp_shared_dir: None,
            rdp_drive_read_only: None,
            tags: Some(vec!["work".into()]),
            created_at: now.clone(),
            updated_at: now.clone(),
        };
        let mut sandbox_host = valid_host.clone();
        sandbox_host.id = SANDBOX_HOST_ID.into();
        sandbox_host.protocol = HostProtocol::Sandbox;

        let payload = BackupPayloadV1 {
            include_host_secrets: true,
            include_ai_providers: false,
            include_playbooks: false,
            include_preferences: true,
            hosts: vec![valid_host, sandbox_host],
            providers: None,
            playbooks: Vec::new(),
            agent_defaults: None,
            ui: Some(UiPreferences {
                language: crate::i18n::LanguagePreference::Pseudo,
                ..UiPreferences::default()
            }),
            updates: None,
            key_deck: Some(vec![KeyDeckEntry {
                id: "k-copy".into(),
                label: "Copy".into(),
                keys: vec!["Ctrl".into(), "c".into()],
                description: None,
            }]),
        };

        let passphrase = "StatelessBackup!2026";
        let bytes = encrypt_backup_payload_stateless(payload, passphrase)
            .expect("stateless encrypt succeeds");
        let dec = decrypt_and_preview_backup(&dst, &bytes, passphrase)
            .expect("desktop decrypts stateless mobile backup");
        assert_eq!(dec.summary.hosts_count, 1);
        assert_eq!(dec.summary.hosts_with_secrets, 1);
        assert_eq!(dec.payload.hosts[0].id, "mobile-workstation");
        assert_eq!(
            dec.payload.hosts[0].password.as_deref(),
            Some("VXD-DEMO-TOKEN-0001")
        );
        // Pseudo-locale must be stripped to System in portable archives
        assert_eq!(
            dec.payload.ui.as_ref().unwrap().language,
            crate::i18n::LanguagePreference::System
        );
        assert_eq!(dec.payload.key_deck.as_ref().unwrap().len(), 1);
        assert_eq!(dec.summary.skipped_sandbox_hosts, 0);

        // Crafted archive containing a Sandbox host accurately increments skipped_sandbox_hosts
        let mut crafted_sandbox = dec.payload.hosts[0].clone();
        crafted_sandbox.id = SANDBOX_HOST_ID.into();
        crafted_sandbox.protocol = HostProtocol::Sandbox;
        let crafted_payload = BackupPayloadV1 {
            include_host_secrets: false,
            include_ai_providers: false,
            include_playbooks: false,
            include_preferences: false,
            hosts: vec![crafted_sandbox],
            providers: None,
            playbooks: Vec::new(),
            agent_defaults: None,
            ui: None,
            updates: None,
            key_deck: None,
        };
        let kdf = VaultKdfParams::generate_default();
        let salt = kdf.validate_and_decode_salt().unwrap();
        let kek = derive_kek_argon2id(passphrase, &kdf).unwrap();
        let created_at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        let app_version = crate::core_version().to_string();
        let aad = build_backup_aad(BACKUP_VERSION, &kdf, &salt, &created_at, &app_version);
        let nonce: [u8; 24] = rand::rng().random();
        let ct = XChaCha20Poly1305::new((&*kek).into())
            .encrypt(
                XNonce::from_slice(&nonce),
                Payload {
                    msg: &serde_json::to_vec(&crafted_payload).unwrap(),
                    aad: &aad,
                },
            )
            .unwrap();
        let env = EncryptedBackupEnvelope {
            format: BACKUP_FORMAT.into(),
            version: BACKUP_VERSION,
            created_at,
            app_version,
            kdf,
            cipher: BACKUP_CIPHER.into(),
            nonce_b64: STANDARD.encode(nonce),
            ciphertext_b64: STANDARD.encode(ct),
        };
        let sandbox_dec =
            decrypt_and_preview_backup_stateless(&serde_json::to_vec(&env).unwrap(), passphrase)
                .expect("stateless decrypt of archive with sandbox entry");
        assert_eq!(sandbox_dec.summary.hosts_count, 0);
        assert_eq!(sandbox_dec.summary.skipped_sandbox_hosts, 1);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
