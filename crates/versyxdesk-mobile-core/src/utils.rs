use crate::error::MobileError;
use crate::types::{
    MobileBackupPreview, MobileCompanionPairingUri, MobileDiscoveredHost, MobileKeyValueArg,
    MobileLocaleInfo, MobilePairingUri, MobileSshHostKeyProbe, MobileVersyxUri, MobileWolResult,
};
use std::time::Duration;
use versyxdesk_core::desktop::discovery::{
    discover_nearby_hosts as core_discover_nearby_hosts, normalize_cert_fingerprint_hex,
    parse_any_pairing_uri as core_parse_versyx_uri,
    parse_companion_pairing_uri as core_parse_companion_pairing_uri,
    parse_pairing_uri as core_parse_pairing_uri,
};
use versyxdesk_core::desktop::power::send_wol_magic_packet;
use versyxdesk_core::desktop::ssh_tunnel::probe_ssh_host_key as core_probe_ssh_host_key;
use versyxdesk_core::i18n::{
    Locale, MsgKey, ResolvedLanguage, english_name, format_language_picker_label,
    format_system_default_label, localized_name, native_name, t, t_fmt, t_plural,
};
use versyxdesk_core::store::backup::decrypt_and_preview_backup_stateless;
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
        .map_err(|message| MobileError::Network { message })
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
        .map_err(|message| MobileError::Backup { message })?;
    let hosts_json =
        serde_json::to_string(&decrypted.payload.hosts).map_err(|e| MobileError::Backup {
            message: format!("Failed serializing decrypted hosts: {e}"),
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
