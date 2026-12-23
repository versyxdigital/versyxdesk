//! Security Vault primitives for VersyxDesk:
//! - Windows DPAPI user-scoped encryption at rest (`vxd-dpapi-v1:<base64>`) with domain-separated
//!   optional entropy (client `config.json` vs host `host.json`, never `CRYPTPROTECT_LOCAL_MACHINE`).
//! - Argon2id + XChaCha20-Poly1305 Master Passphrase encryption (`vxd-pass-v1:<base64>`) with
//!   strict AAD binding, KDF DoS bounds, and `Zeroize` key hygiene.
//! - Windows Hello (`Windows.Security.Credentials.UI.UserConsentVerifier`) availability probing
//!   and verification (always invoked off the GPUI foreground thread).

use argon2::{Algorithm, Argon2, Params, Version};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

pub const DPAPI_PREFIX: &str = "vxd-dpapi-v1:";
pub const PASS_PREFIX: &str = "vxd-pass-v1:";

pub const CLIENT_DPAPI_ENTROPY: &[u8] = b"VersyxDesk-Client-DPAPI-v1";
pub const HOST_DPAPI_ENTROPY: &[u8] = b"VersyxDesk-Host-DPAPI-v1";
pub const CLIENT_HELLO_DEK_ENTROPY: &[u8] = b"VersyxDesk-Client-HelloDEK-v1";

const VAULT_DEK_AAD_PREFIX: &[u8] = b"VersyxDesk-Vault-DEK-v1:";
const VAULT_FIELD_AAD_PREFIX: &[u8] = b"VersyxDesk-Vault-Field-v1:";

pub const DEFAULT_ARGON2_M_COST_KIB: u32 = 65_536; // 64 MiB
pub const DEFAULT_ARGON2_T_COST: u32 = 3;
pub const DEFAULT_ARGON2_P_COST: u32 = 1;

pub const MIN_ARGON2_M_COST_KIB: u32 = 8_192; // 8 MiB floor
pub const MAX_ARGON2_M_COST_KIB: u32 = 262_144; // 256 MiB DoS cap
pub const MAX_ARGON2_T_COST: u32 = 10;
pub const MAX_ARGON2_P_COST: u32 = 4;

pub const MIN_PASSPHRASE_CHARS: usize = 8;
pub const MAX_PASSPHRASE_BYTES: usize = 1024;
const MAX_SEALED_FIELD_BYTES: usize = 1024 * 1024; // 1 MiB hard cap per sealed secret

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VaultLockMode {
    /// Transparent Windows DPAPI at-rest encryption (zero startup prompt, enabled by default).
    #[default]
    DpapiOnly,
    /// Secrets stay DPAPI-sealed on disk and require Windows Hello verification to unseal on startup.
    WindowsHello,
    /// Secrets are encrypted with a random 256-bit DEK wrapped by Argon2id(passphrase) + XChaCha20-Poly1305.
    /// Optionally also permits Windows Hello quick-unlock via a DPAPI-wrapped copy of the DEK.
    Passphrase,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultKdfParams {
    pub m_cost_kib: u32,
    pub t_cost: u32,
    pub p_cost: u32,
    pub salt_b64: String,
}

impl VaultKdfParams {
    pub fn generate_default() -> Self {
        let mut salt = [0u8; 16];
        rand::rng().fill_bytes(&mut salt);
        Self {
            m_cost_kib: DEFAULT_ARGON2_M_COST_KIB,
            t_cost: DEFAULT_ARGON2_T_COST,
            p_cost: DEFAULT_ARGON2_P_COST,
            salt_b64: STANDARD.encode(salt),
        }
    }

    pub fn validate_and_decode_salt(&self) -> Result<Vec<u8>, String> {
        if self.m_cost_kib < MIN_ARGON2_M_COST_KIB || self.m_cost_kib > MAX_ARGON2_M_COST_KIB {
            return Err(format!(
                "Argon2id memory cost {} KiB out of permitted range ({MIN_ARGON2_M_COST_KIB}..={MAX_ARGON2_M_COST_KIB})",
                self.m_cost_kib
            ));
        }
        if self.t_cost == 0 || self.t_cost > MAX_ARGON2_T_COST {
            return Err(format!(
                "Argon2id iterations {} out of permitted range (1..={MAX_ARGON2_T_COST})",
                self.t_cost
            ));
        }
        if self.p_cost == 0 || self.p_cost > MAX_ARGON2_P_COST {
            return Err(format!(
                "Argon2id parallelism {} out of permitted range (1..={MAX_ARGON2_P_COST})",
                self.p_cost
            ));
        }
        let salt = STANDARD
            .decode(self.salt_b64.trim())
            .map_err(|e| format!("Invalid KDF salt encoding: {e}"))?;
        if salt.len() < 16 || salt.len() > 64 {
            return Err(format!(
                "Invalid KDF salt length {} bytes (expected 16..=64)",
                salt.len()
            ));
        }
        Ok(salt)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultConfig {
    #[serde(default)]
    pub mode: VaultLockMode,
    /// When `mode == Passphrase`, optionally permits unlocking via Windows Hello using a
    /// DPAPI-sealed copy of the Vault DEK gated behind `UserConsentVerifier`.
    #[serde(default)]
    pub allow_windows_hello_unlock: bool,
    /// Optional idle auto-lock timeout in minutes (`None` = disabled).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_lock_minutes: Option<u32>,
    /// Optional policy to disconnect active remote sessions whenever the vault locks (default `false`).
    #[serde(default)]
    pub disconnect_sessions_on_lock: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kdf: Option<VaultKdfParams>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wrapped_dek_passphrase: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wrapped_dek_hello: Option<String>,
}

/// Sanitized Vault status safe to expose in UI & `/api/vault/status` (zero DEKs or KDF salts).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultPublicStatus {
    pub mode: VaultLockMode,
    pub locked: bool,
    pub dpapi_supported: bool,
    pub allow_windows_hello_unlock: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_lock_minutes: Option<u32>,
    pub disconnect_sessions_on_lock: bool,
    pub has_passphrase: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unseal_warnings: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowsHelloAvailability {
    Available,
    DeviceNotPresent,
    NotConfiguredForUser,
    DisabledByPolicy,
    DeviceBusy,
    Unsupported,
}

impl WindowsHelloAvailability {
    pub fn is_available(self) -> bool {
        self == Self::Available
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Available => "Windows Hello available",
            Self::DeviceNotPresent => "No Windows Hello hardware detected",
            Self::NotConfiguredForUser => "Windows Hello PIN/biometrics not set up in Windows Settings",
            Self::DisabledByPolicy => "Windows Hello disabled by system policy",
            Self::DeviceBusy => "Windows Hello device busy",
            Self::Unsupported => "Windows Hello unavailable on this platform",
        }
    }
}

pub fn is_dpapi_sealed(s: &str) -> bool {
    s.starts_with(DPAPI_PREFIX)
}

pub fn is_pass_sealed(s: &str) -> bool {
    s.starts_with(PASS_PREFIX)
}

pub fn is_any_sealed(s: &str) -> bool {
    is_dpapi_sealed(s) || is_pass_sealed(s)
}

pub fn dpapi_supported() -> bool {
    cfg!(target_os = "windows")
}

pub fn validate_new_passphrase(passphrase: &str) -> Result<(), String> {
    let char_count = passphrase.chars().count();
    if char_count < MIN_PASSPHRASE_CHARS {
        return Err(format!(
            "Passphrase must be at least {MIN_PASSPHRASE_CHARS} characters long."
        ));
    }
    if passphrase.len() > MAX_PASSPHRASE_BYTES {
        return Err(format!(
            "Passphrase exceeds maximum length of {MAX_PASSPHRASE_BYTES} bytes."
        ));
    }
    Ok(())
}

pub fn generate_random_dek() -> Zeroizing<[u8; 32]> {
    let mut dek = Zeroizing::new([0u8; 32]);
    rand::rng().fill_bytes(&mut *dek);
    dek
}

/// Derives a 256-bit Key-Encryption Key (KEK) using Argon2id with validated parameters.
pub fn derive_kek_argon2id(
    passphrase: &str,
    params: &VaultKdfParams,
) -> Result<Zeroizing<[u8; 32]>, String> {
    if passphrase.is_empty() || passphrase.len() > MAX_PASSPHRASE_BYTES {
        return Err("Invalid passphrase length.".into());
    }
    let salt = params.validate_and_decode_salt()?;
    let argon_params = Params::new(params.m_cost_kib, params.t_cost, params.p_cost, Some(32))
        .map_err(|e| format!("Invalid Argon2id parameters: {e}"))?;
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, argon_params);
    let mut kek = Zeroizing::new([0u8; 32]);
    argon2
        .hash_password_into(passphrase.as_bytes(), &salt, &mut *kek)
        .map_err(|e| format!("Argon2id key derivation failed: {e}"))?;
    Ok(kek)
}

/// Encrypts `plaintext` with XChaCha20-Poly1305 (24-byte random nonce + ciphertext + 16-byte tag).
pub fn aead_seal(key: &[u8; 32], aad: &[u8], plaintext: &[u8]) -> Result<Vec<u8>, String> {
    let cipher = XChaCha20Poly1305::new(key.into());
    let mut nonce_bytes = [0u8; 24];
    rand::rng().fill_bytes(&mut nonce_bytes);
    let nonce = XNonce::from_slice(&nonce_bytes);
    let ct = cipher
        .encrypt(
            nonce,
            Payload {
                msg: plaintext,
                aad,
            },
        )
        .map_err(|_| "AEAD encryption failed".to_string())?;
    let mut out = Vec::with_capacity(24 + ct.len());
    out.extend_from_slice(&nonce_bytes);
    out.extend_from_slice(&ct);
    Ok(out)
}

/// Decrypts a `[nonce(24) || ciphertext || tag(16)]` XChaCha20-Poly1305 blob with strict AAD check.
pub fn aead_unseal(
    key: &[u8; 32],
    aad: &[u8],
    blob: &[u8],
) -> Result<Zeroizing<Vec<u8>>, String> {
    if blob.len() < 24 + 16 {
        return Err("Encrypted payload is truncated or malformed.".into());
    }
    let cipher = XChaCha20Poly1305::new(key.into());
    let nonce = XNonce::from_slice(&blob[..24]);
    let pt = cipher
        .decrypt(
            nonce,
            Payload {
                msg: &blob[24..],
                aad,
            },
        )
        .map_err(|_| "Decryption failed — incorrect passphrase or tampered data.".to_string())?;
    Ok(Zeroizing::new(pt))
}

fn build_dek_aad(params: &VaultKdfParams, salt: &[u8]) -> Vec<u8> {
    let mut aad = Vec::with_capacity(VAULT_DEK_AAD_PREFIX.len() + 12 + salt.len());
    aad.extend_from_slice(VAULT_DEK_AAD_PREFIX);
    aad.extend_from_slice(&params.m_cost_kib.to_be_bytes());
    aad.extend_from_slice(&params.t_cost.to_be_bytes());
    aad.extend_from_slice(&params.p_cost.to_be_bytes());
    aad.extend_from_slice(salt);
    aad
}

/// Wraps a 32-byte Vault DEK under a fresh Argon2id KEK derived from `passphrase`.
pub fn wrap_dek_with_passphrase(
    dek: &[u8; 32],
    passphrase: &str,
) -> Result<(VaultKdfParams, String), String> {
    validate_new_passphrase(passphrase)?;
    let params = VaultKdfParams::generate_default();
    let salt = params.validate_and_decode_salt()?;
    let kek = derive_kek_argon2id(passphrase, &params)?;
    let aad = build_dek_aad(&params, &salt);
    let sealed = aead_seal(&kek, &aad, dek)?;
    Ok((params, STANDARD.encode(sealed)))
}

/// Unwraps a 32-byte Vault DEK using `passphrase` and persisted `VaultKdfParams`.
pub fn unwrap_dek_with_passphrase(
    wrapped_b64: &str,
    params: &VaultKdfParams,
    passphrase: &str,
) -> Result<Zeroizing<[u8; 32]>, String> {
    let salt = params.validate_and_decode_salt()?;
    let blob = STANDARD
        .decode(wrapped_b64.trim())
        .map_err(|e| format!("Malformed wrapped vault key: {e}"))?;
    let kek = derive_kek_argon2id(passphrase, params)?;
    let aad = build_dek_aad(params, &salt);
    let pt = aead_unseal(&kek, &aad, &blob)?;
    if pt.len() != 32 {
        return Err("Unwrapped vault key has invalid length.".into());
    }
    let mut dek = Zeroizing::new([0u8; 32]);
    dek.copy_from_slice(&pt);
    Ok(dek)
}

/// Seals a UTF-8 secret field string under the Vault DEK (`vxd-pass-v1:<base64>`).
pub fn pass_seal_string(
    dek: &[u8; 32],
    field_domain: &str,
    plaintext: &str,
) -> Result<String, String> {
    if plaintext.is_empty() {
        return Ok(String::new());
    }
    if plaintext.len() > MAX_SEALED_FIELD_BYTES {
        return Err("Secret exceeds maximum supported field size.".into());
    }
    let mut aad = Vec::with_capacity(VAULT_FIELD_AAD_PREFIX.len() + field_domain.len());
    aad.extend_from_slice(VAULT_FIELD_AAD_PREFIX);
    aad.extend_from_slice(field_domain.as_bytes());
    let blob = aead_seal(dek, &aad, plaintext.as_bytes())?;
    Ok(format!("{PASS_PREFIX}{}", STANDARD.encode(blob)))
}

/// Unseals a `vxd-pass-v1:<base64>` field string under the Vault DEK.
pub fn pass_unseal_string(
    dek: &[u8; 32],
    field_domain: &str,
    encoded: &str,
) -> Result<String, String> {
    let Some(b64) = encoded.strip_prefix(PASS_PREFIX) else {
        return Err("Field is not passphrase-vault sealed.".into());
    };
    let blob = STANDARD
        .decode(b64.trim())
        .map_err(|e| format!("Invalid vault ciphertext encoding: {e}"))?;
    if blob.len() > MAX_SEALED_FIELD_BYTES + 64 {
        return Err("Sealed vault field exceeds maximum size.".into());
    }
    let mut aad = Vec::with_capacity(VAULT_FIELD_AAD_PREFIX.len() + field_domain.len());
    aad.extend_from_slice(VAULT_FIELD_AAD_PREFIX);
    aad.extend_from_slice(field_domain.as_bytes());
    let pt = aead_unseal(dek, &aad, &blob)?;
    String::from_utf8(pt.to_vec()).map_err(|e| format!("Decrypted secret is not valid UTF-8: {e}"))
}

/// Wraps a 32-byte Vault DEK with Windows DPAPI (user scope + dedicated Hello-DEK entropy)
/// so Windows Hello can unlock a Passphrase-mode vault without retyping the passphrase.
pub fn wrap_dek_with_dpapi_hello(dek: &[u8; 32]) -> Result<String, String> {
    dpapi_seal_bytes(dek, CLIENT_HELLO_DEK_ENTROPY)
}

/// Unwraps a DPAPI-sealed Vault DEK copy after Windows Hello verification succeeds.
pub fn unwrap_dek_with_dpapi_hello(sealed: &str) -> Result<Zeroizing<[u8; 32]>, String> {
    let pt = dpapi_unseal_bytes(sealed, CLIENT_HELLO_DEK_ENTROPY)?;
    if pt.len() != 32 {
        return Err("Unsealed Hello vault key has invalid length.".into());
    }
    let mut dek = Zeroizing::new([0u8; 32]);
    dek.copy_from_slice(&pt);
    Ok(dek)
}

/// Encrypts raw bytes using Windows DPAPI (`CryptProtectData`, strictly current-user scope,
/// `CRYPTPROTECT_UI_FORBIDDEN`, domain-separated optional entropy).
/// Returns `"vxd-dpapi-v1:<base64>"`.
pub fn dpapi_seal_bytes(plaintext: &[u8], entropy: &[u8]) -> Result<String, String> {
    if plaintext.is_empty() {
        return Ok(String::new());
    }
    if plaintext.len() > MAX_SEALED_FIELD_BYTES {
        return Err("Secret exceeds maximum DPAPI field size.".into());
    }

    #[cfg(target_os = "windows")]
    {
        use std::ffi::c_void;
        use windows::Win32::Foundation::{HLOCAL, LocalFree};
        use windows::Win32::Security::Cryptography::{
            CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData,
        };
        use windows::core::PCWSTR;

        let in_blob = CRYPT_INTEGER_BLOB {
            cbData: u32::try_from(plaintext.len())
                .map_err(|_| "DPAPI plaintext length overflow".to_string())?,
            pbData: plaintext.as_ptr() as *mut u8,
        };
        let entropy_blob = CRYPT_INTEGER_BLOB {
            cbData: u32::try_from(entropy.len())
                .map_err(|_| "DPAPI entropy length overflow".to_string())?,
            pbData: entropy.as_ptr() as *mut u8,
        };
        let mut out_blob = CRYPT_INTEGER_BLOB::default();

        unsafe {
            CryptProtectData(
                &in_blob,
                PCWSTR::null(),
                if entropy.is_empty() {
                    None
                } else {
                    Some(&entropy_blob)
                },
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out_blob,
            )
            .map_err(|e| format!("CryptProtectData failed: {e}"))?;

            if out_blob.pbData.is_null() || out_blob.cbData == 0 {
                return Err("CryptProtectData returned empty ciphertext".into());
            }
            let slice = std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize);
            let encoded = format!("{DPAPI_PREFIX}{}", STANDARD.encode(slice));
            let _ = LocalFree(Some(HLOCAL(out_blob.pbData as *mut c_void)));
            Ok(encoded)
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = (plaintext, entropy);
        Err("Windows DPAPI is only available on Windows.".into())
    }
}

/// Decrypts a `"vxd-dpapi-v1:<base64>"` blob using Windows DPAPI (`CryptUnprotectData`).
/// Zeroizes the Win32 output buffer before `LocalFree`.
pub fn dpapi_unseal_bytes(
    encoded: &str,
    entropy: &[u8],
) -> Result<Zeroizing<Vec<u8>>, String> {
    let Some(b64) = encoded.strip_prefix(DPAPI_PREFIX) else {
        return Err("Value is not DPAPI-sealed.".into());
    };
    let raw = STANDARD
        .decode(b64.trim())
        .map_err(|e| format!("Invalid DPAPI base64 payload: {e}"))?;
    if raw.is_empty() || raw.len() > MAX_SEALED_FIELD_BYTES + 4096 {
        return Err("Invalid DPAPI ciphertext size.".into());
    }

    #[cfg(target_os = "windows")]
    {
        use std::ffi::c_void;
        use windows::Win32::Foundation::{HLOCAL, LocalFree};
        use windows::Win32::Security::Cryptography::{
            CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptUnprotectData,
        };
        use zeroize::Zeroize as _;

        let in_blob = CRYPT_INTEGER_BLOB {
            cbData: u32::try_from(raw.len())
                .map_err(|_| "DPAPI ciphertext length overflow".to_string())?,
            pbData: raw.as_ptr() as *mut u8,
        };
        let entropy_blob = CRYPT_INTEGER_BLOB {
            cbData: u32::try_from(entropy.len())
                .map_err(|_| "DPAPI entropy length overflow".to_string())?,
            pbData: entropy.as_ptr() as *mut u8,
        };
        let mut out_blob = CRYPT_INTEGER_BLOB::default();

        unsafe {
            CryptUnprotectData(
                &in_blob,
                None,
                if entropy.is_empty() {
                    None
                } else {
                    Some(&entropy_blob)
                },
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out_blob,
            )
            .map_err(|e| format!("CryptUnprotectData failed: {e}"))?;

            if out_blob.pbData.is_null() {
                return Err("CryptUnprotectData returned null buffer".into());
            }
            let slice =
                std::slice::from_raw_parts_mut(out_blob.pbData, out_blob.cbData as usize);
            let mut result = Zeroizing::new(Vec::with_capacity(slice.len()));
            result.extend_from_slice(slice);
            slice.zeroize();
            let _ = LocalFree(Some(HLOCAL(out_blob.pbData as *mut c_void)));
            Ok(result)
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = (raw, entropy);
        Err("Windows DPAPI is only available on Windows.".into())
    }
}

/// Seals a UTF-8 secret string with Windows DPAPI. Empty strings remain empty.
pub fn dpapi_seal_string(plaintext: &str, entropy: &[u8]) -> Result<String, String> {
    if plaintext.is_empty() {
        return Ok(String::new());
    }
    dpapi_seal_bytes(plaintext.as_bytes(), entropy)
}

/// Unseals a `"vxd-dpapi-v1:<base64>"` UTF-8 secret string with Windows DPAPI.
pub fn dpapi_unseal_string(encoded: &str, entropy: &[u8]) -> Result<String, String> {
    let bytes = dpapi_unseal_bytes(encoded, entropy)?;
    String::from_utf8(bytes.to_vec())
        .map_err(|e| format!("DPAPI decrypted secret is not valid UTF-8: {e}"))
}

/// Probes whether Windows Hello (`UserConsentVerifier`) is available and configured for the
/// current Windows user. Safe to call on a background blocking thread (never call synchronously
/// inside a GPUI `Window` borrow).
pub fn check_windows_hello_availability() -> WindowsHelloAvailability {
    #[cfg(target_os = "windows")]
    {
        use windows::Security::Credentials::UI::{
            UserConsentVerifier, UserConsentVerifierAvailability,
        };
        use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize};

        let ro_init = unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_ok();
        let res = (|| -> Result<WindowsHelloAvailability, String> {
            let op = UserConsentVerifier::CheckAvailabilityAsync()
                .map_err(|e| format!("CheckAvailabilityAsync failed: {e}"))?;
            let avail = op
                .get()
                .map_err(|e| format!("CheckAvailabilityAsync.get failed: {e}"))?;
            Ok(match avail {
                UserConsentVerifierAvailability::Available => WindowsHelloAvailability::Available,
                UserConsentVerifierAvailability::DeviceNotPresent => {
                    WindowsHelloAvailability::DeviceNotPresent
                }
                UserConsentVerifierAvailability::NotConfiguredForUser => {
                    WindowsHelloAvailability::NotConfiguredForUser
                }
                UserConsentVerifierAvailability::DisabledByPolicy => {
                    WindowsHelloAvailability::DisabledByPolicy
                }
                UserConsentVerifierAvailability::DeviceBusy => WindowsHelloAvailability::DeviceBusy,
                _ => WindowsHelloAvailability::Unsupported,
            })
        })();
        if ro_init {
            unsafe { RoUninitialize() };
        }
        res.unwrap_or(WindowsHelloAvailability::Unsupported)
    }

    #[cfg(not(target_os = "windows"))]
    {
        WindowsHelloAvailability::Unsupported
    }
}

/// Requests interactive Windows Hello verification (PIN / fingerprint / face).
/// MUST ALWAYS run on a background OS thread — never inside a GPUI UI update or `Window` borrow.
pub fn verify_windows_hello(hwnd: Option<isize>, prompt: &str) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        use std::ffi::c_void;
        use windows::Security::Credentials::UI::{
            UserConsentVerificationResult, UserConsentVerifier,
        };
        use windows::Win32::Foundation::HWND;
        use windows::Win32::System::WinRT::{
            IUserConsentVerifierInterop, RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize,
        };
        use windows::core::{HSTRING, factory};

        let message = HSTRING::from(prompt);
        let ro_init = unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_ok();

        let res = (|| -> Result<(), String> {
            let op = if let Some(raw_hwnd) = hwnd
                && raw_hwnd != 0
            {
                match factory::<UserConsentVerifier, IUserConsentVerifierInterop>() {
                    Ok(interop) => unsafe {
                        interop.RequestVerificationForWindowAsync(
                            HWND(raw_hwnd as *mut c_void),
                            &message,
                        )
                    }
                    .or_else(|_| UserConsentVerifier::RequestVerificationAsync(&message)),
                    Err(_) => UserConsentVerifier::RequestVerificationAsync(&message),
                }
            } else {
                UserConsentVerifier::RequestVerificationAsync(&message)
            }
            .map_err(|e| format!("Windows Hello prompt failed to launch: {e}"))?;

            let outcome = op
                .get()
                .map_err(|e| format!("Windows Hello verification failed: {e}"))?;
            match outcome {
                UserConsentVerificationResult::Verified => Ok(()),
                UserConsentVerificationResult::Canceled => {
                    Err("Windows Hello verification was cancelled.".into())
                }
                UserConsentVerificationResult::RetriesExhausted => {
                    Err("Too many failed Windows Hello attempts.".into())
                }
                UserConsentVerificationResult::DeviceNotPresent => {
                    Err("No Windows Hello verification device is present.".into())
                }
                UserConsentVerificationResult::NotConfiguredForUser => {
                    Err("Windows Hello is not configured for this Windows account.".into())
                }
                UserConsentVerificationResult::DisabledByPolicy => {
                    Err("Windows Hello is disabled by system policy.".into())
                }
                UserConsentVerificationResult::DeviceBusy => {
                    Err("Windows Hello device is busy. Try again.".into())
                }
                _ => Err("Windows Hello verification did not succeed.".into()),
            }
        })();

        if ro_init {
            unsafe { RoUninitialize() };
        }
        res
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = (hwnd, prompt);
        Err("Windows Hello is only available on Windows.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpapi_round_trip_and_entropy_isolation() {
        if !dpapi_supported() {
            return;
        }
        let secret = "VXD-DEMO-DPAP-TEST-NPQR";
        let sealed = dpapi_seal_string(secret, CLIENT_DPAPI_ENTROPY).expect("dpapi seal");
        assert!(is_dpapi_sealed(&sealed));
        assert!(!sealed.contains(secret));

        let unsealed = dpapi_unseal_string(&sealed, CLIENT_DPAPI_ENTROPY).expect("dpapi unseal");
        assert_eq!(unsealed, secret);

        // Wrong domain entropy must fail decryption
        assert!(dpapi_unseal_string(&sealed, HOST_DPAPI_ENTROPY).is_err());

        // Empty string stays empty
        assert_eq!(dpapi_seal_string("", CLIENT_DPAPI_ENTROPY).unwrap(), "");
    }

    #[test]
    fn passphrase_dek_and_field_encryption_round_trip() {
        let dek = generate_random_dek();
        let (params, wrapped) =
            wrap_dek_with_passphrase(&dek, "correct-horse-battery").expect("wrap dek");

        let unwrapped = unwrap_dek_with_passphrase(&wrapped, &params, "correct-horse-battery")
            .expect("unwrap dek");
        assert_eq!(&*unwrapped, &*dek);

        // Wrong passphrase must fail
        assert!(unwrap_dek_with_passphrase(&wrapped, &params, "wrong-passphrase").is_err());

        // Tampered KDF param must fail AAD check
        let mut tampered_params = params.clone();
        tampered_params.t_cost += 1;
        assert!(
            unwrap_dek_with_passphrase(&wrapped, &tampered_params, "correct-horse-battery")
                .is_err()
        );

        // Field seal/unseal & domain AAD separation
        let sealed = pass_seal_string(&dek, "host.password", "super-secret-rdp-pass").unwrap();
        assert!(is_pass_sealed(&sealed));
        assert!(!sealed.contains("super-secret"));
        let plain = pass_unseal_string(&dek, "host.password", &sealed).unwrap();
        assert_eq!(plain, "super-secret-rdp-pass");
        assert!(pass_unseal_string(&dek, "anthropic.api_key", &sealed).is_err());
    }

    #[test]
    fn kdf_params_reject_dos_values() {
        let mut p = VaultKdfParams::generate_default();
        p.m_cost_kib = MAX_ARGON2_M_COST_KIB + 1;
        assert!(p.validate_and_decode_salt().is_err());

        let mut p2 = VaultKdfParams::generate_default();
        p2.t_cost = MAX_ARGON2_T_COST + 1;
        assert!(p2.validate_and_decode_salt().is_err());

        let mut p3 = VaultKdfParams::generate_default();
        p3.salt_b64 = STANDARD.encode([1u8; 4]);
        assert!(p3.validate_and_decode_salt().is_err());
    }
}
