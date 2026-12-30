use crate::error::MobileError;
use crate::types::{
    MobileBackupExportRequest, MobileBackupHostEntry, MobileBackupImport, MobileBackupPreview,
    MobileCompanionPairingUri, MobileDiscoveredHost, MobileHostReachability, MobileKeyValueArg,
    MobileLocaleInfo, MobilePairingUri, MobileReachabilityTarget, MobileShortcutButton,
    MobileSshHostKeyProbe, MobileVersyxUri, MobileWolResult,
};
use std::time::Duration;
use versyxdesk_core::desktop::clipboard_image::{
    clipboard_image_sha256, decode_clipboard_png_to_rgba, decode_raw_png_to_clipboard_image,
};
use versyxdesk_core::desktop::discovery::{
    discover_nearby_hosts as core_discover_nearby_hosts, normalize_cert_fingerprint_hex,
    parse_any_pairing_uri as core_parse_versyx_uri,
    parse_companion_pairing_uri as core_parse_companion_pairing_uri,
    parse_pairing_uri as core_parse_pairing_uri,
};
use versyxdesk_core::desktop::keysyms::{
    MAX_KEY_DECK_DESC_CHARS, MAX_KEY_DECK_ID_CHARS, MAX_KEY_DECK_KEYS_PER_CHORD,
    MAX_KEY_DECK_LABEL_CHARS, canonicalize_key_token, default_global_key_deck,
    sanitize_loaded_key_deck,
};
use versyxdesk_core::desktop::power::send_wol_magic_packet;
use versyxdesk_core::desktop::reachability::{
    MAX_REACHABILITY_HOSTS, REACHABILITY_TIMEOUT_MS,
    probe_hosts_reachability_with_timeout as core_probe_hosts_reachability_with_timeout,
};
use versyxdesk_core::desktop::ssh_tunnel::probe_ssh_host_key as core_probe_ssh_host_key;
use versyxdesk_core::i18n::{
    LanguagePreference, Locale, MsgKey, ResolvedLanguage, english_name,
    format_language_picker_label, format_system_default_label, localized_name, native_name, t,
    t_fmt, t_plural,
};
use versyxdesk_core::store::backup::{
    BackupPayloadV1, decrypt_and_preview_backup_stateless, encrypt_backup_payload_stateless,
};
use versyxdesk_core::types::{
    HostConfig, HostProtocol, KeyDeckEntry, SshAuthMethod, SshTunnelConfig, UiPreferences,
};
use zeroize::Zeroizing;

fn parse_locale_or_en(bcp47: &str) -> Locale {
    Locale::parse_bcp47(bcp47).unwrap_or(Locale::En)
}

fn resolved_lang(bcp47: &str) -> ResolvedLanguage {
    ResolvedLanguage {
        locale: parse_locale_or_en(bcp47),
        pseudo: false,
    }
}

// ============================================================================
// Pairing URIs & TLS Pin Normalization
// ============================================================================

/// Parses any `versyxdesk://pair?...` or `versyxdesk://companion?...` QR payload / deep link.
#[uniffi::export]
pub fn parse_versyx_uri(raw: String) -> Result<MobileVersyxUri, MobileError> {
    core_parse_versyx_uri(&raw)
        .map(Into::into)
        .map_err(MobileError::invalid)
}

/// Parses a `versyxdesk://pair?...` (or legacy `versyxdesk://<host>:<port>?...`) Host pairing URI.
#[uniffi::export]
pub fn parse_host_pairing_uri(raw: String) -> Result<MobilePairingUri, MobileError> {
    core_parse_pairing_uri(&raw)
        .map(Into::into)
        .map_err(MobileError::invalid)
}

/// Parses a `versyxdesk://companion?...` Mobile AI Co-Pilot Companion Bridge pairing URI.
#[uniffi::export]
pub fn parse_companion_pairing_uri(
    raw: String,
) -> Result<MobileCompanionPairingUri, MobileError> {
    core_parse_companion_pairing_uri(&raw)
        .map(Into::into)
        .map_err(MobileError::invalid)
}

/// Normalizes a SHA-256 certificate fingerprint (with optional colons/spaces) into canonical
/// 64-character lowercase hex, failing on invalid length or characters.
#[uniffi::export]
pub fn normalize_cert_fingerprint(raw: String) -> Result<String, MobileError> {
    normalize_cert_fingerprint_hex(&raw)
        .ok_or_else(|| MobileError::invalid("Invalid SHA-256 fingerprint (expected 64 hex chars)."))
}

/// Decodes raw PNG clipboard image bytes (enforcing the 16 MiB compressed / 64 MiB RGBA cap) and
/// returns VersyxDesk's canonical 64-character lowercase hex RGBA SHA-256 echo-suppression digest
/// (`VDXP-CLIP-IMG-V1`), preventing infinite clipboard sync loops across iOS/Android PNG re-encodes.
#[uniffi::export]
pub fn hash_clipboard_image_rgba_sha256(png_bytes: Vec<u8>) -> Result<String, MobileError> {
    let img = decode_raw_png_to_clipboard_image(&png_bytes).map_err(MobileError::invalid)?;
    let (w, h, rgba) = decode_clipboard_png_to_rgba(&img).map_err(MobileError::invalid)?;
    let digest = clipboard_image_sha256(w, h, &rgba);
    let mut hex = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{b:02x}");
    }
    Ok(hex)
}

// ============================================================================
// Discovery, SSH Host Key Probe & Wake-on-LAN
// ============================================================================

/// Scans the local LAN via mDNS (`_versyxdesk._tcp.local.`) for nearby VersyxDesk Native hosts.
#[uniffi::export(async_runtime = "tokio")]
pub async fn discover_nearby_hosts(timeout_ms: u64) -> Vec<MobileDiscoveredHost> {
    let clamped = timeout_ms.clamp(300, 5_000);
    core_discover_nearby_hosts(Duration::from_millis(clamped))
        .await
        .into_iter()
        .map(Into::into)
        .collect()
}

/// Probes an SSH jump host's presented host key (without authenticating) so mobile users can
/// visually inspect and pin its `SHA256:...` fingerprint before saving.
#[uniffi::export(async_runtime = "tokio")]
pub async fn probe_ssh_host_key(
    jump_host: String,
    jump_port: u16,
    timeout_ms: u64,
) -> Result<MobileSshHostKeyProbe, MobileError> {
    versyxdesk_core::ensure_rustls_crypto_provider();
    let host = jump_host.trim();
    if host.is_empty() {
        return Err(MobileError::invalid("SSH jump host cannot be empty."));
    }
    let port = if jump_port == 0 { 22 } else { jump_port };
    let clamped = timeout_ms.clamp(500, 15_000);
    core_probe_ssh_host_key(host, port, Duration::from_millis(clamped))
        .await
        .map(Into::into)
        .map_err(|detail| MobileError::Network { detail })
}

/// Broadcasts Wake-on-LAN Magic Packets for `mac_address` (`AA:BB:CC:DD:EE:FF`).
#[uniffi::export]
pub fn send_wake_on_lan(
    mac_address: String,
    broadcast_override: Option<String>,
) -> Result<MobileWolResult, MobileError> {
    let report = send_wol_magic_packet(&mac_address, broadcast_override.as_deref())
        .map_err(MobileError::invalid)?;
    Ok(MobileWolResult {
        mac_address: report.mac_address,
        broadcast_targets: report.targets,
    })
}

// ============================================================================
// .vxdbackup Decryption & Mobile Keychain/Keystore Import Preview
// ============================================================================

/// Decrypts and validates an Argon2id + XChaCha20-Poly1305 `.vxdbackup` archive exported from
/// VersyxDesk Desktop entirely in memory (zero temp files or disk I/O), returning sanitized
/// metadata and `hosts_json` for secure mobile Keychain/Keystore import.
#[uniffi::export]
pub fn decrypt_backup_preview(
    raw_bytes: Vec<u8>,
    passphrase: String,
) -> Result<MobileBackupPreview, MobileError> {
    let passphrase = Zeroizing::new(passphrase);
    let decrypted = decrypt_and_preview_backup_stateless(&raw_bytes, passphrase.as_str())
        .map_err(|detail| MobileError::Backup { detail })?;
    let hosts_json =
        serde_json::to_string(&decrypted.payload.hosts).map_err(|e| MobileError::Backup {
            detail: format!("Failed serializing decrypted hosts: {e}"),
        })?;
    Ok(MobileBackupPreview {
        created_at: decrypted.summary.created_at,
        app_version: decrypted.summary.app_version,
        hosts_count: decrypted.summary.hosts_count as u32,
        hosts_with_secrets: decrypted.summary.hosts_with_secrets as u32,
        playbooks_count: decrypted.summary.playbooks_count as u32,
        includes_host_secrets: decrypted.summary.includes_host_secrets,
        host_names: decrypted.summary.host_names,
        hosts_json,
    })
}

/// Decrypts and validates a `.vxdbackup` archive completely in memory (zero temporary files or
/// disk I/O), returning strongly typed host entries (with secrets when included), Custom Key Deck
/// shortcuts, UI language preference, and skipped desktop-only Sandbox host counts.
#[uniffi::export]
pub fn decrypt_backup_archive(
    raw_bytes: Vec<u8>,
    passphrase: String,
) -> Result<MobileBackupImport, MobileError> {
    let passphrase = Zeroizing::new(passphrase);
    let decrypted = decrypt_and_preview_backup_stateless(&raw_bytes, passphrase.as_str())
        .map_err(|detail| MobileError::Backup { detail })?;

    let mut skipped_sandbox = decrypted.summary.skipped_sandbox_hosts;
    let mut hosts = Vec::with_capacity(decrypted.payload.hosts.len());
    for h in decrypted.payload.hosts {
        match MobileBackupHostEntry::from_core(h) {
            Some(entry) => hosts.push(entry),
            None => skipped_sandbox += 1,
        }
    }

    let key_deck: Vec<MobileShortcutButton> = decrypted
        .payload
        .key_deck
        .unwrap_or_default()
        .into_iter()
        .map(Into::into)
        .collect();
    let ui_language = decrypted
        .payload
        .ui
        .map(|ui| ui.language.sanitized_for_portable_storage().as_tag().to_string());

    Ok(MobileBackupImport {
        created_at: decrypted.summary.created_at,
        app_version: decrypted.summary.app_version,
        hosts_count: hosts.len() as u32,
        hosts_with_secrets: decrypted.summary.hosts_with_secrets as u32,
        playbooks_count: decrypted.summary.playbooks_count as u32,
        includes_host_secrets: decrypted.summary.includes_host_secrets,
        skipped_sandbox_hosts: skipped_sandbox as u32,
        hosts,
        key_deck,
        ui_language,
    })
}

/// Encrypts mobile host entries, Custom Key Deck shortcuts, and UI language into a portable
/// `.vxdbackup` (v1 Argon2id + XChaCha20-Poly1305) archive byte buffer completely in memory,
/// 100% wire-compatible with VersyxDesk Desktop.
///
/// Companion Bridge tokens and AI provider credentials are strictly excluded by design.
#[uniffi::export]
pub fn create_encrypted_backup_archive(
    request: MobileBackupExportRequest,
    passphrase: String,
) -> Result<Vec<u8>, MobileError> {
    let passphrase = Zeroizing::new(passphrase);

    let mut core_hosts = Vec::with_capacity(request.hosts.len());
    for entry in &request.hosts {
        core_hosts.push(entry.to_core_host_config()?);
    }

    let clean_key_deck = sanitize_loaded_key_deck(
        request
            .key_deck
            .into_iter()
            .map(KeyDeckEntry::from)
            .collect(),
    );
    let ui = request.ui_language.as_deref().map(|tag| {
        let language = LanguagePreference::parse_strict(tag)
            .map(LanguagePreference::sanitized_for_portable_storage)
            .unwrap_or(LanguagePreference::System);
        UiPreferences {
            language,
            ..UiPreferences::default()
        }
    });
    let include_preferences = !clean_key_deck.is_empty() || ui.is_some();

    let payload = BackupPayloadV1 {
        include_host_secrets: request.include_host_secrets,
        include_ai_providers: false,
        include_playbooks: false,
        include_preferences,
        hosts: core_hosts,
        providers: None,
        playbooks: Vec::new(),
        agent_defaults: None,
        ui,
        updates: None,
        key_deck: (!clean_key_deck.is_empty()).then_some(clean_key_deck),
    };

    encrypt_backup_payload_stateless(payload, passphrase.as_str())
        .map_err(|detail| MobileError::Backup { detail })
}

// ============================================================================
// Bounded Host Reachability Probing (Mission Control Status Dots)
// ============================================================================

/// Locally-administered unicast placeholder MAC passed into core reachability classification
/// when a mobile host has a Wake-on-LAN MAC configured (`has_wol_mac == true`), without exposing
/// the user's real MAC address to the prober.
const WOL_CLASSIFIER_PLACEHOLDER_MAC: &str = "02:00:00:00:00:01";

/// Runs a bounded concurrent TCP reachability probe (`<= 64` targets, `<= 8` concurrent sockets)
/// for Mission Control host status dots (`Online` + latency ms, `Sleeping` for unreachable WoL
/// hosts, or `Offline`), automatically probing the SSH jump host when configured.
#[uniffi::export(async_runtime = "tokio")]
pub async fn probe_hosts_reachability(
    targets: Vec<MobileReachabilityTarget>,
    timeout_ms: Option<u64>,
) -> Vec<MobileHostReachability> {
    let clamped_timeout_ms = timeout_ms
        .unwrap_or(REACHABILITY_TIMEOUT_MS)
        .clamp(100, 3_000);
    let now = chrono::Utc::now().to_rfc3339();
    let core_hosts: Vec<HostConfig> = targets
        .into_iter()
        .take(MAX_REACHABILITY_HOSTS)
        .map(|t| {
            let ssh_tunnel = t
                .ssh_jump_host
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .map(|jump_host| SshTunnelConfig {
                    enabled: true,
                    jump_host,
                    jump_port: t.ssh_jump_port.filter(|&p| p > 0).unwrap_or(22),
                    username: String::new(),
                    auth_method: SshAuthMethod::PrivateKey,
                    private_key_path: None,
                    private_key_pem: None,
                    key_passphrase: None,
                    password: None,
                    pinned_host_key_sha256: None,
                    use_known_hosts: false,
                });
            HostConfig {
                id: t.host_id,
                name: String::new(),
                description: None,
                protocol: HostProtocol::Native,
                hostname: t.hostname,
                port: t.port,
                username: None,
                password: None,
                domain: None,
                security: None,
                ignore_cert: None,
                pinned_cert_sha256: None,
                mac_address: t
                    .has_wol_mac
                    .then(|| WOL_CLASSIFIER_PLACEHOLDER_MAC.to_string()),
                wol_broadcast: None,
                width: None,
                height: None,
                dpi: None,
                resize_method: None,
                monitor_preset: None,
                enable_wallpaper: None,
                enable_font_smoothing: None,
                enable_desktop_composition: None,
                enable_audio: None,
                color_depth: None,
                saved_regions: None,
                guardrails: None,
                key_deck: None,
                ssh_tunnel,
                transport_mode: None,
                rdp_monitor_layout: None,
                rdp_drive_redirection: None,
                rdp_shared_dir: None,
                rdp_drive_read_only: None,
                tags: None,
                created_at: now.clone(),
                updated_at: now.clone(),
            }
        })
        .collect();

    core_probe_hosts_reachability_with_timeout(core_hosts, clamped_timeout_ms)
        .await
        .into_iter()
        .map(Into::into)
        .collect()
}

// ============================================================================
// Mobile Shortcut Bar / Custom Key Deck Defaults & Validation
// ============================================================================

/// Returns the curated default mobile shortcut deck combining high-frequency mobile edit chords
/// (`Ctrl+C`, `Ctrl+V`, `Ctrl+Z`, `Ctrl+A`, `Ctrl+S`) with the canonical Windows desktop Key Deck
/// presets (`Win`, `Ctrl+Alt+Del`, `Ctrl+Shift+Esc`, `Win+R`, `Alt+Tab`, `Alt+F4`, `Win+L`, etc.).
#[uniffi::export]
pub fn default_mobile_key_deck() -> Vec<MobileShortcutButton> {
    let mut entries = vec![
        KeyDeckEntry {
            id: "mobile-copy".into(),
            label: "Copy".into(),
            keys: vec!["Ctrl".into(), "c".into()],
            description: Some("Copy selection (Ctrl+C)".into()),
        },
        KeyDeckEntry {
            id: "mobile-paste".into(),
            label: "Paste".into(),
            keys: vec!["Ctrl".into(), "v".into()],
            description: Some("Paste clipboard (Ctrl+V)".into()),
        },
        KeyDeckEntry {
            id: "mobile-undo".into(),
            label: "Undo".into(),
            keys: vec!["Ctrl".into(), "z".into()],
            description: Some("Undo last action (Ctrl+Z)".into()),
        },
        KeyDeckEntry {
            id: "mobile-select-all".into(),
            label: "Select All".into(),
            keys: vec!["Ctrl".into(), "a".into()],
            description: Some("Select all content (Ctrl+A)".into()),
        },
        KeyDeckEntry {
            id: "mobile-save".into(),
            label: "Save".into(),
            keys: vec!["Ctrl".into(), "s".into()],
            description: Some("Save document (Ctrl+S)".into()),
        },
    ];
    entries.extend(default_global_key_deck());
    sanitize_loaded_key_deck(entries)
        .into_iter()
        .map(Into::into)
        .collect()
}

/// Validates and normalizes a user-created mobile shortcut chord using the same key-token, length,
/// and chord-arity rules enforced by VersyxDesk Desktop (`MAX_KEY_DECK_KEYS_PER_CHORD = 6`).
#[uniffi::export]
pub fn validate_key_deck_entry(
    entry: MobileShortcutButton,
) -> Result<MobileShortcutButton, MobileError> {
    let label: String = entry
        .label
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_KEY_DECK_LABEL_CHARS)
        .collect();
    if label.is_empty() {
        return Err(MobileError::invalid("Shortcut label cannot be empty."));
    }
    if entry.keys.is_empty() {
        return Err(MobileError::invalid(
            "Shortcut chord must include at least one key.",
        ));
    }
    if entry.keys.len() > MAX_KEY_DECK_KEYS_PER_CHORD {
        return Err(MobileError::invalid(format!(
            "Shortcut chord cannot exceed {MAX_KEY_DECK_KEYS_PER_CHORD} keys."
        )));
    }

    let mut normalized_keys = Vec::with_capacity(entry.keys.len());
    for raw_key in &entry.keys {
        let Some(canonical) = canonicalize_key_token(raw_key) else {
            return Err(MobileError::invalid(format!(
                "Unsupported shortcut key token: \"{raw_key}\""
            )));
        };
        normalized_keys.push(canonical);
    }

    let mut id: String = entry
        .id
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(MAX_KEY_DECK_ID_CHARS)
        .collect();
    if id.is_empty() {
        let slug: String = label
            .to_ascii_lowercase()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .take(MAX_KEY_DECK_ID_CHARS.saturating_sub(7))
            .collect();
        let trimmed_slug = slug.trim_matches('-');
        id = if trimmed_slug.is_empty() {
            "custom-shortcut".to_string()
        } else {
            format!("custom-{trimmed_slug}")
        };
    }

    let description = entry.description.and_then(|d| {
        let clean: String = d
            .trim()
            .chars()
            .filter(|c| !c.is_control())
            .take(MAX_KEY_DECK_DESC_CHARS)
            .collect();
        (!clean.is_empty()).then_some(clean)
    });

    Ok(MobileShortcutButton {
        id,
        label,
        keys: normalized_keys,
        description,
    })
}

// ============================================================================
// Shared 12-Locale i18n Engine (12 x 12 Picker Matrix, t, t_fmt, t_plural)
// ============================================================================

/// Returns all 12 production VersyxDesk locales with `<Native Name> (<Localized Name>)` picker
/// labels rendered in `ui_locale_bcp47`.
#[uniffi::export]
pub fn i18n_supported_locales(ui_locale_bcp47: String) -> Vec<MobileLocaleInfo> {
    let active = parse_locale_or_en(&ui_locale_bcp47);
    Locale::ALL
        .into_iter()
        .map(|loc| MobileLocaleInfo {
            bcp47: loc.bcp47().to_string(),
            native_name: native_name(loc).to_string(),
            english_name: english_name(loc).to_string(),
            localized_name: localized_name(loc, active).to_string(),
            picker_label: format_language_picker_label(loc, active),
        })
        .collect()
}

/// Formats `"System Default (<Detected Language>)"` in `ui_locale_bcp47`.
#[uniffi::export]
pub fn i18n_system_default_label(ui_locale_bcp47: String, detected_os_bcp47: String) -> String {
    let active = resolved_lang(&ui_locale_bcp47);
    let os_loc = Locale::try_from_os_tag(&detected_os_bcp47).unwrap_or(Locale::En);
    format_system_default_label(os_loc, active)
}

/// Resolves an iOS/Android OS locale tag (e.g. `"de-AT"`, `"zh-Hans-CN"`, `"pt_BR"`) to the
/// canonical supported VersyxDesk BCP-47 tag (falling back to `"en"` when unsupported).
#[uniffi::export]
pub fn i18n_resolve_os_locale(os_tag: String) -> String {
    Locale::try_from_os_tag(&os_tag)
        .unwrap_or(Locale::En)
        .bcp47()
        .to_string()
}

/// Looks up a plain localized string in `locale_bcp47` by canonical dot-key (O(1) via `MsgKey::from_key_str`).
#[uniffi::export]
pub fn i18n_t(locale_bcp47: String, key: String) -> Result<String, MobileError> {
    let msg_key = MsgKey::from_key_str(&key)
        .ok_or_else(|| MobileError::invalid(format!("Unknown i18n key: {key}")))?;
    Ok(t(resolved_lang(&locale_bcp47), msg_key).into_owned())
}

/// Looks up and single-pass interpolates a localized template string in `locale_bcp47`.
#[uniffi::export]
pub fn i18n_t_fmt(
    locale_bcp47: String,
    key: String,
    args: Vec<MobileKeyValueArg>,
) -> Result<String, MobileError> {
    let msg_key = MsgKey::from_key_str(&key)
        .ok_or_else(|| MobileError::invalid(format!("Unknown i18n key: {key}")))?;
    let pairs: Vec<(&str, &str)> = args
        .iter()
        .map(|kv| (kv.key.as_str(), kv.value.as_str()))
        .collect();
    Ok(t_fmt(resolved_lang(&locale_bcp47), msg_key, &pairs))
}

/// Looks up a CLDR cardinal pluralized string (supporting 1-form CJK, 2-form Western/pt-BR, and
/// 4-form Slavic `pl`/`ru`/`uk`) and interpolates `{count}` plus any additional named `args`.
#[uniffi::export]
pub fn i18n_t_plural(
    locale_bcp47: String,
    key: String,
    count: u64,
    args: Vec<MobileKeyValueArg>,
) -> Result<String, MobileError> {
    let msg_key = MsgKey::from_key_str(&key)
        .ok_or_else(|| MobileError::invalid(format!("Unknown i18n key: {key}")))?;
    let pairs: Vec<(&str, &str)> = args
        .iter()
        .map(|kv| (kv.key.as_str(), kv.value.as_str()))
        .collect();
    Ok(t_plural(resolved_lang(&locale_bcp47), msg_key, count, &pairs))
}
