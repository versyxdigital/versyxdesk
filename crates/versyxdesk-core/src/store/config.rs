use crate::desktop::guardrails::{default_host_guardrails, normalize_hotkey_signature};
use crate::desktop::keysyms::{
    default_global_key_deck, sanitize_key_deck_list_strict, sanitize_loaded_key_deck,
};
use crate::playbooks::{
    MAX_PLAYBOOKS, UpsertPlaybookInput, builtin_playbooks, is_builtin_playbook_id,
    is_valid_playbook_id, sanitize_and_validate_loaded_playbook, validate_and_normalize_playbook,
};
use crate::store::vault::{
    CLIENT_DPAPI_ENTROPY, VaultConfig, VaultLockMode, VaultPublicStatus, dpapi_seal_string,
    dpapi_supported, dpapi_unseal_string, generate_random_dek, is_dpapi_sealed, is_pass_sealed,
    pass_seal_string, pass_unseal_string, unwrap_dek_with_dpapi_hello,
    unwrap_dek_with_passphrase, wrap_dek_with_dpapi_hello, wrap_dek_with_passphrase,
};
use crate::types::{
    AgentDefaultsConfig, AnthropicProviderConfig, AppConfig, AutonomyMode,
    COMPANION_DEFAULT_PORT, CompanionBridgeConfig, CompanionDevicePublicInfo,
    CompanionDeviceToken, GeminiProviderConfig, HarnessMode, HarnessPreset, HostConfig,
    HostGuardrails, HostProtocol, HostPublicConfig, KeyDeckEntry, LocalHarnessProviderConfig,
    MAX_COMPANION_DEVICE_LABEL_CHARS, MAX_COMPANION_DEVICES, MonitorPreset, NativeTransportMode,
    OllamaProviderConfig, OpenAICompatProviderConfig, OpenAIOAuthTokens, OpenAISubMode,
    OpenAISubProviderConfig, Playbook, ProviderId, ProvidersConfig, RdpMonitorLayoutPreset,
    RdpSecurity, ResizeMethod, SanitizedAnthropicConfig, SanitizedCompanionBridgeConfig,
    SanitizedConfig, SanitizedGeminiConfig, SanitizedOpenAICompatConfig, SanitizedOpenAISubConfig,
    SanitizedProvidersConfig, SavedRegion, SshTunnelConfig, SshTunnelPublicConfig, UiPreferences,
    UpdatePreferences,
};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::Utc;
use rand::RngCore;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, RwLock};
use url::Url;
use zeroize::Zeroizing;

pub const SANDBOX_HOST_ID: &str = "sandbox-win11";

/// Restricts NTFS/POSIX permissions on a sensitive directory or file (`config.json`, `host.json`,
/// `host-key.der`) so only the owning user (plus `SYSTEM` and `Administrators` on Windows) can read
/// or modify it. Strips inherited ACEs (`BUILTIN\Users`, `Authenticated Users`, sandbox groups).
pub fn restrict_path_to_owner(path: &Path) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        use std::ffi::c_void;
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, HANDLE, HLOCAL, LocalFree};
        use windows::Win32::Security::Authorization::{
            ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
            SDDL_REVISION_1, SE_FILE_OBJECT, SetNamedSecurityInfoW,
        };
        use windows::Win32::Security::{
            ACL, DACL_SECURITY_INFORMATION, GetSecurityDescriptorDacl, GetTokenInformation,
            PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, TOKEN_QUERY, TOKEN_USER,
            TokenUser,
        };
        use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
        use windows::core::{BOOL, PCWSTR, PWSTR};

        let is_dir = path.is_dir();

        // 1. Resolve current process user SID as an SDDL string (e.g. "S-1-5-21-...").
        let user_sid: String = unsafe {
            let mut token = HANDLE::default();
            OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)
                .map_err(|e| format!("OpenProcessToken failed: {e}"))?;

            let sid_res = (|| -> Result<String, String> {
                let mut needed = 0u32;
                let _ = GetTokenInformation(token, TokenUser, None, 0, &mut needed);
                if needed == 0 {
                    return Err("GetTokenInformation returned zero size".into());
                }
                let mut buf = vec![0u8; needed as usize];
                GetTokenInformation(
                    token,
                    TokenUser,
                    Some(buf.as_mut_ptr() as *mut c_void),
                    needed,
                    &mut needed,
                )
                .map_err(|e| format!("GetTokenInformation(TokenUser) failed: {e}"))?;
                let tu = &*(buf.as_ptr() as *const TOKEN_USER);
                let mut sid_pwstr = PWSTR::null();
                ConvertSidToStringSidW(tu.User.Sid, &mut sid_pwstr)
                    .map_err(|e| format!("ConvertSidToStringSidW failed: {e}"))?;
                let sid_str = sid_pwstr
                    .to_string()
                    .map_err(|e| format!("Invalid UTF-16 SID string: {e}"))?;
                let _ = LocalFree(Some(HLOCAL(sid_pwstr.0 as *mut c_void)));
                Ok(sid_str)
            })();
            let _ = CloseHandle(token);
            sid_res?
        };

        // 2. Protected DACL (D:P) strips all inherited ACEs and grants Full Control ONLY to
        //    SYSTEM (SY), Administrators (BA), and the current user SID.
        let sddl = if is_dir {
            format!("D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;FA;;;{user_sid})")
        } else {
            format!("D:P(A;;FA;;;SY)(A;;FA;;;BA)(A;;FA;;;{user_sid})")
        };
        let sddl_wide: Vec<u16> = sddl.encode_utf16().chain(std::iter::once(0)).collect();
        let path_wide: Vec<u16> = path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();

        unsafe {
            let mut sd = PSECURITY_DESCRIPTOR::default();
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR(sddl_wide.as_ptr()),
                SDDL_REVISION_1,
                &mut sd,
                None,
            )
            .map_err(|e| format!("ConvertStringSecurityDescriptorToSecurityDescriptorW failed: {e}"))?;

            let apply_res = (|| -> Result<(), String> {
                let mut dacl_present = BOOL(0);
                let mut dacl_defaulted = BOOL(0);
                let mut dacl_ptr: *mut ACL = std::ptr::null_mut();
                GetSecurityDescriptorDacl(
                    sd,
                    &mut dacl_present,
                    &mut dacl_ptr,
                    &mut dacl_defaulted,
                )
                .map_err(|e| format!("GetSecurityDescriptorDacl failed: {e}"))?;
                if !dacl_present.as_bool() || dacl_ptr.is_null() {
                    return Err("Parsed security descriptor missing DACL".into());
                }

                let err = SetNamedSecurityInfoW(
                    PCWSTR(path_wide.as_ptr()),
                    SE_FILE_OBJECT,
                    DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                    None,
                    None,
                    Some(dacl_ptr),
                    None,
                );
                if err != ERROR_SUCCESS {
                    return Err(format!("SetNamedSecurityInfoW failed: {err:?}"));
                }
                Ok(())
            })();

            let _ = LocalFree(Some(HLOCAL(sd.0)));
            apply_res
        }
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = if path.is_dir() { 0o700 } else { 0o600 };
        fs::set_permissions(path, fs::Permissions::from_mode(mode))
            .map_err(|e| format!("chmod {mode:o} failed: {e}"))
    }

    #[cfg(not(any(target_os = "windows", unix)))]
    {
        let _ = path;
        Ok(())
    }
}

#[cfg(target_os = "windows")]
fn apply_sddl_dacl(path: &Path, sddl: &str) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Foundation::{ERROR_SUCCESS, HLOCAL, LocalFree};
    use windows::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1, SE_FILE_OBJECT,
        SetNamedSecurityInfoW,
    };
    use windows::Win32::Security::{
        ACL, DACL_SECURITY_INFORMATION, GetSecurityDescriptorDacl,
        PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR,
    };
    use windows::core::{BOOL, PCWSTR};

    let sddl_wide: Vec<u16> = sddl.encode_utf16().chain(std::iter::once(0)).collect();
    let path_wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    unsafe {
        let mut sd = PSECURITY_DESCRIPTOR::default();
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            PCWSTR(sddl_wide.as_ptr()),
            SDDL_REVISION_1,
            &mut sd,
            None,
        )
        .map_err(|e| format!("ConvertStringSecurityDescriptorToSecurityDescriptorW failed: {e}"))?;

        let apply_res = (|| -> Result<(), String> {
            let mut dacl_present = BOOL(0);
            let mut dacl_defaulted = BOOL(0);
            let mut dacl_ptr: *mut ACL = std::ptr::null_mut();
            GetSecurityDescriptorDacl(sd, &mut dacl_present, &mut dacl_ptr, &mut dacl_defaulted)
                .map_err(|e| format!("GetSecurityDescriptorDacl failed: {e}"))?;
            if !dacl_present.as_bool() || dacl_ptr.is_null() {
                return Err("Parsed security descriptor missing DACL".into());
            }

            let err = SetNamedSecurityInfoW(
                PCWSTR(path_wide.as_ptr()),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                None,
                None,
                Some(dacl_ptr),
                None,
            );
            if err != ERROR_SUCCESS {
                return Err(format!("SetNamedSecurityInfoW failed: {err:?}"));
            }
            Ok(())
        })();

        let _ = LocalFree(Some(HLOCAL(sd.0)));
        apply_res
    }
}

pub(crate) fn is_path_symlink_or_reparse(meta: &fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return true;
        }
    }
    false
}

/// Locks a file or directory to `NT AUTHORITY\SYSTEM` and `BUILTIN\Administrators` ONLY
/// (Protected DACL stripping inherited ACEs and excluding the interactive user SID so split-token
/// unelevated processes in an admin's session cannot read or tamper with service state).
pub fn restrict_path_to_system_admins(path: &Path) -> Result<(), String> {
    let meta = fs::symlink_metadata(path)
        .map_err(|e| format!("Failed inspecting {} for ACL hardening: {e}", path.display()))?;
    if is_path_symlink_or_reparse(&meta) {
        return Err(format!(
            "Refusing to modify ACL on symlink or reparse point: {}",
            path.display()
        ));
    }

    #[cfg(target_os = "windows")]
    {
        let sddl = if meta.is_dir() {
            "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)"
        } else {
            "D:P(A;;FA;;;SY)(A;;FA;;;BA)"
        };
        apply_sddl_dacl(path, sddl)
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = if meta.is_dir() { 0o700 } else { 0o600 };
        fs::set_permissions(path, fs::Permissions::from_mode(mode))
            .map_err(|e| format!("chmod {mode:o} failed: {e}"))
    }

    #[cfg(not(any(target_os = "windows", unix)))]
    {
        let _ = path;
        Ok(())
    }
}

/// Recursively locks `root` and all regular non-symlink/non-reparse descendants to
/// `SYSTEM` + `Administrators` only, overriding any child Protected DACLs.
pub fn restrict_dir_tree_to_system_admins(root: &Path) -> Result<(), String> {
    restrict_path_to_system_admins(root)?;
    let meta = fs::symlink_metadata(root)
        .map_err(|e| format!("Failed inspecting {}: {e}", root.display()))?;
    if !meta.is_dir() {
        return Ok(());
    }
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let entries = fs::read_dir(&dir)
            .map_err(|e| format!("Failed reading directory {}: {e}", dir.display()))?;
        for entry in entries {
            let entry = entry.map_err(|e| format!("Failed iterating {}: {e}", dir.display()))?;
            let child = entry.path();
            let cmeta = fs::symlink_metadata(&child)
                .map_err(|e| format!("Failed inspecting {}: {e}", child.display()))?;
            if is_path_symlink_or_reparse(&cmeta) {
                return Err(format!(
                    "Refusing to traverse symlink or reparse point in service dir: {}",
                    child.display()
                ));
            }
            restrict_path_to_system_admins(&child)?;
            if cmeta.is_dir() {
                stack.push(child);
            }
        }
    }
    Ok(())
}

/// Atomically writes `bytes` to `path` while keeping parent and target strictly locked to
/// `SYSTEM` + `Administrators` only (never granting `{user_sid}` access even momentarily).
pub fn atomic_write_bytes_system_admins(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        match fs::symlink_metadata(parent) {
            Ok(meta) => {
                if is_path_symlink_or_reparse(&meta) {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::PermissionDenied,
                        format!("Refusing to write into reparse point: {}", parent.display()),
                    ));
                }
                if !meta.is_dir() {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::NotADirectory,
                        format!("Parent path is not a directory: {}", parent.display()),
                    ));
                }
            }
            Err(_) => {
                fs::create_dir_all(parent)?;
            }
        }
        restrict_path_to_system_admins(parent).map_err(std::io::Error::other)?;
    }
    if let Ok(meta) = fs::symlink_metadata(path)
        && is_path_symlink_or_reparse(&meta)
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            format!("Refusing to overwrite reparse point: {}", path.display()),
        ));
    }
    let file_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("service.dat");
    let tmp_path = path.with_file_name(format!("{file_name}.tmp.{}", uuid::Uuid::new_v4()));
    let write_res = (|| -> std::io::Result<()> {
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?;
        restrict_path_to_system_admins(&tmp_path).map_err(std::io::Error::other)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    restrict_path_to_system_admins(path).map_err(std::io::Error::other)?;
    Ok(())
}

pub fn atomic_write_bytes(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        match fs::symlink_metadata(parent) {
            Ok(meta) => {
                if is_path_symlink_or_reparse(&meta) {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::PermissionDenied,
                        format!("Refusing to write into reparse point: {}", parent.display()),
                    ));
                }
                if !meta.is_dir() {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::NotADirectory,
                        format!("Parent path is not a directory: {}", parent.display()),
                    ));
                }
            }
            Err(_) => {
                fs::create_dir_all(parent)?;
                if let Err(err) = restrict_path_to_owner(parent) {
                    tracing::warn!(
                        "Failed restricting parent directory ACL on {}: {err}",
                        parent.display()
                    );
                }
            }
        }
    }
    if let Ok(meta) = fs::symlink_metadata(path)
        && is_path_symlink_or_reparse(&meta)
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            format!("Refusing to overwrite reparse point: {}", path.display()),
        ));
    }
    let file_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("config.json");
    let tmp_path = path.with_file_name(format!("{file_name}.tmp.{}", uuid::Uuid::new_v4()));
    let write_res = (|| -> std::io::Result<()> {
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?;
        if let Err(err) = restrict_path_to_owner(&tmp_path) {
            tracing::warn!(
                "Failed restricting temp file ACL on {}: {err}",
                tmp_path.display()
            );
        }
        f.write_all(bytes)?;
        f.sync_all()?;
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    if let Err(err) = restrict_path_to_owner(path) {
        tracing::warn!(
            "Failed restricting target file ACL on {}: {err}",
            path.display()
        );
    }
    Ok(())
}

/// Copies a `config.json` from `source_dir` into `target_dir` atomically if the target
/// `config.json` does not exist yet. Returns `true` if a copy was performed.
pub fn copy_config_if_missing(source_dir: &Path, target_dir: &Path) -> bool {
    let target_cfg = target_dir.join("config.json");
    let source_cfg = source_dir.join("config.json");
    if target_cfg.exists() || !source_cfg.is_file() {
        return false;
    }
    match fs::read(&source_cfg) {
        Ok(bytes) => {
            if let Err(err) = atomic_write_bytes(&target_cfg, &bytes) {
                tracing::warn!(
                    "Failed copying config from {} to {}: {err}",
                    source_cfg.display(),
                    target_cfg.display()
                );
                false
            } else {
                tracing::info!(
                    "Copied config from {} to {}",
                    source_cfg.display(),
                    target_cfg.display()
                );
                true
            }
        }
        Err(err) => {
            tracing::warn!(
                "Failed reading source config {}: {err}",
                source_cfg.display()
            );
            false
        }
    }
}

pub fn resolve_data_dir() -> PathBuf {
    // 1. Explicit environment override
    if let Ok(explicit) = std::env::var("VERSYXDESK_DATA_DIR") {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }

    if let Ok(exe_path) = std::env::current_exe() {
        // 2. Running from inside a Cargo workspace checkout (target/debug, target/release, target/*/deps)
        for ancestor in exe_path.ancestors().skip(1).take(5) {
            if ancestor.join("Cargo.toml").is_file() && ancestor.join("crates").is_dir() {
                return ancestor.join(".versyxdesk");
            }
        }
    }

    // 3. Proper installed application: store in per-user LocalAppData\VersyxDesk
    #[cfg(target_os = "windows")]
    if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
        let trimmed = local_app_data.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed).join("VersyxDesk");
        }
    }

    #[cfg(not(target_os = "windows"))]
    if let Ok(home) = std::env::var("HOME") {
        let trimmed = home.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed).join(".versyxdesk");
        }
    }

    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    cwd.join(".versyxdesk")
}

pub fn normalize_ollama_base_url(raw: Option<&str>) -> String {
    let input = raw.unwrap_or("").trim();
    if input.is_empty() {
        return "http://127.0.0.1:11434".to_string();
    }
    let with_scheme = if input.starts_with("http://") || input.starts_with("https://") {
        input.to_string()
    } else {
        format!("http://{input}")
    };
    match Url::parse(&with_scheme) {
        Ok(mut parsed) => {
            if let Some(host) = parsed.host_str()
                && matches!(host, "0.0.0.0" | "::" | "[::]" | "*") {
                    let _ = parsed.set_host(Some("127.0.0.1"));
                }
            parsed.to_string().trim_end_matches('/').to_string()
        }
        Err(_) => "http://127.0.0.1:11434".to_string(),
    }
}

fn random_hex4() -> String {
    let mut b = [0u8; 4];
    rand::rng().fill_bytes(&mut b);
    format!("{:02x}{:02x}{:02x}{:02x}", b[0], b[1], b[2], b[3])
}

fn default_sandbox_host(now: String) -> HostConfig {
    HostConfig {
        id: "sandbox-win11".into(),
        name: "Windows 11 Agent Sandbox".into(),
        description: Some(
            "Built-in pure-Rust Windows 11 desktop simulator — zero setup required for testing AI agents & controls."
                .into(),
        ),
        protocol: HostProtocol::Sandbox,
        hostname: "sandbox.local".into(),
        port: 3389,
        username: None,
        password: None,
        domain: None,
        security: None,
        ignore_cert: None,
        pinned_cert_sha256: None,
        mac_address: None,
        wol_broadcast: None,
        width: Some(1280),
        height: Some(720),
        dpi: Some(96),
        resize_method: Some(ResizeMethod::DisplayUpdate),
        monitor_preset: Some(MonitorPreset::Primary),
        enable_wallpaper: Some(true),
        enable_font_smoothing: Some(true),
        enable_desktop_composition: Some(true),
        enable_audio: Some(false),
        color_depth: Some(24),
        saved_regions: Some(vec![]),
        guardrails: Some(default_host_guardrails()),
        key_deck: None,
        ssh_tunnel: None,
        transport_mode: None,
        rdp_monitor_layout: None,
        rdp_drive_redirection: None,
        rdp_shared_dir: None,
        rdp_drive_read_only: None,
        tags: Some(vec!["sandbox".into(), "built-in".into(), "windows-11".into()]),
        created_at: now.clone(),
        updated_at: now,
    }
}

fn default_hosts() -> Vec<HostConfig> {
    let now = Utc::now().to_rfc3339();
    vec![
        default_sandbox_host(now.clone()),
        HostConfig {
            id: "win-workstation-sample".into(),
            name: "Windows PC (RDP Template)".into(),
            description: Some(
                "Configure with your Windows 10/11 PC IP & credentials. Connects natively via pure-Rust Direct RDP or VNC."
                    .into(),
            ),
            protocol: HostProtocol::Rdp,
            hostname: "192.168.1.100".into(),
            port: 3389,
            username: Some("Administrator".into()),
            password: Some(String::new()),
            domain: Some(String::new()),
            security: Some(RdpSecurity::Any),
            ignore_cert: Some(true),
            pinned_cert_sha256: None,
            mac_address: None,
            wol_broadcast: None,
            width: Some(1280),
            height: Some(720),
            dpi: Some(96),
            resize_method: Some(ResizeMethod::DisplayUpdate),
            monitor_preset: Some(MonitorPreset::Primary),
            enable_wallpaper: Some(true),
            enable_font_smoothing: Some(true),
            enable_desktop_composition: Some(true),
            enable_audio: Some(true),
            color_depth: Some(24),
            saved_regions: Some(vec![]),
            guardrails: Some(default_host_guardrails()),
            key_deck: None,
            ssh_tunnel: None,
            transport_mode: None,
            rdp_monitor_layout: Some(RdpMonitorLayoutPreset::Single),
            rdp_drive_redirection: Some(false),
            rdp_shared_dir: None,
            rdp_drive_read_only: Some(false),
            tags: Some(vec!["windows".into(), "rdp".into(), "direct".into()]),
            created_at: now.clone(),
            updated_at: now,
        },
    ]
}

fn default_config() -> AppConfig {
    AppConfig {
        hosts: default_hosts(),
        agent: AgentDefaultsConfig {
            active_provider: ProviderId::Ollama,
            autonomy_mode: AutonomyMode::Autonomous,
            max_steps: 18,
            step_delay_ms: 650,
            grid_overlay_for_vision: true,
            screenshot_max_width: 1280,
            ui_automation_for_agent: true,
            max_agents_per_session: crate::desktop::coop::DEFAULT_MAX_AGENTS_PER_SESSION,
        },
        providers: ProvidersConfig {
            anthropic: AnthropicProviderConfig {
                api_key: std::env::var("ANTHROPIC_API_KEY").unwrap_or_default(),
                base_url: std::env::var("ANTHROPIC_BASE_URL")
                    .ok()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| "https://api.anthropic.com".into()),
                model: "claude-sonnet-4-6".into(),
                max_tokens: 2048,
                thinking_budget: None,
            },
            openai_sub: OpenAISubProviderConfig {
                mode: OpenAISubMode::Subscription,
                model: "gpt-6.2-sol".into(),
                api_key: std::env::var("OPENAI_API_KEY").unwrap_or_default(),
                base_url: std::env::var("OPENAI_BASE_URL")
                    .ok()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| "https://api.openai.com/v1".into()),
                codex_base_url: "https://chatgpt.com/backend-api/codex".into(),
                oauth_tokens: None,
            },
            gemini: GeminiProviderConfig {
                api_key: std::env::var("GEMINI_API_KEY")
                    .or_else(|_| std::env::var("GOOGLE_API_KEY"))
                    .unwrap_or_default(),
                base_url: std::env::var("GEMINI_BASE_URL")
                    .ok()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| "https://generativelanguage.googleapis.com".into()),
                ..Default::default()
            },
            openai_compat: OpenAICompatProviderConfig::default(),
            local_harness: LocalHarnessProviderConfig {
                harness: HarnessPreset::Claude,
                binary_path: String::new(),
                mode: HarnessMode::Mcp,
                model: String::new(),
                extra_args: String::new(),
                custom_command_template: String::new(),
                timeout_ms: 120_000,
            },
            ollama: OllamaProviderConfig {
                base_url: normalize_ollama_base_url(std::env::var("OLLAMA_HOST").ok().as_deref()),
                model: "qwen3.5:9b".into(),
                num_ctx: 16384,
                keep_alive: "10m".into(),
            },
        },
        updates: UpdatePreferences::default(),
        ui: UiPreferences::default(),
        vault: VaultConfig::default(),
        playbooks: Vec::new(),
        key_deck: None,
        companion_bridge: CompanionBridgeConfig::default(),
    }
}

pub fn decode_jwt_payload(token: &str) -> Option<serde_json::Value> {
    let part = token.split('.').nth(1)?;
    let bytes = URL_SAFE_NO_PAD
        .decode(part.trim_end_matches('='))
        .ok()?;
    serde_json::from_slice(&bytes).ok()
}

#[derive(Debug, Clone, Default)]
pub struct OpenAIAccountMeta {
    pub account_id: Option<String>,
    pub email: Option<String>,
    pub plan_type: Option<String>,
    pub expires_at: Option<i64>,
}

pub fn extract_openai_account_meta(access_token: &str, id_token: Option<&str>) -> OpenAIAccountMeta {
    let access_claims = decode_jwt_payload(access_token).unwrap_or(serde_json::Value::Null);
    let id_claims = id_token
        .and_then(decode_jwt_payload)
        .unwrap_or(serde_json::Value::Null);

    let auth_obj = access_claims
        .get("https://api.openai.com/auth")
        .or_else(|| id_claims.get("https://api.openai.com/auth"));
    let profile_obj = access_claims
        .get("https://api.openai.com/profile")
        .or_else(|| id_claims.get("https://api.openai.com/profile"));

    let account_id = auth_obj
        .and_then(|o| o.get("chatgpt_account_id").or_else(|| o.get("chatgpt_account_user_id")))
        .or_else(|| access_claims.get("chatgpt_account_id"))
        .and_then(|v| v.as_str())
        .map(String::from);

    let email = profile_obj
        .and_then(|o| o.get("email"))
        .or_else(|| id_claims.get("email"))
        .or_else(|| access_claims.get("email"))
        .and_then(|v| v.as_str())
        .map(String::from);

    let plan_type = auth_obj
        .and_then(|o| o.get("chatgpt_plan_type"))
        .or_else(|| access_claims.get("chatgpt_plan_type"))
        .and_then(|v| v.as_str())
        .map(String::from);

    let expires_at = access_claims
        .get("exp")
        .and_then(|v| v.as_i64())
        .map(|s| s.saturating_mul(1000));

    OpenAIAccountMeta {
        account_id,
        email,
        plan_type,
        expires_at,
    }
}

#[derive(Debug, Clone)]
pub struct CodexCliDetection {
    pub found: bool,
    pub path: String,
    pub tokens: Option<OpenAIOAuthTokens>,
}

pub fn detect_codex_cli_auth() -> CodexCliDetection {
    let home_dir = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
    let default_path = home_dir.join(".codex").join("auth.json");
    let mut candidates = Vec::new();
    if let Ok(codex_home) = std::env::var("CODEX_HOME") {
        let trimmed = codex_home.trim();
        if !trimmed.is_empty() {
            candidates.push(PathBuf::from(trimmed).join("auth.json"));
        }
    }
    candidates.push(default_path.clone());

    for candidate in candidates {
        if !candidate.exists() {
            continue;
        }
        let Ok(raw_text) = fs::read_to_string(&candidate) else {
            continue;
        };
        let Ok(raw_val) = serde_json::from_str::<serde_json::Value>(&raw_text) else {
            continue;
        };
        let t = raw_val.get("tokens").unwrap_or(&raw_val);
        let access_token = t
            .get("access_token")
            .or_else(|| t.get("accessToken"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if access_token.is_empty() {
            continue;
        }
        let refresh_token = t
            .get("refresh_token")
            .or_else(|| t.get("refreshToken"))
            .and_then(|v| v.as_str())
            .map(String::from);
        let id_token = t
            .get("id_token")
            .or_else(|| t.get("idToken"))
            .and_then(|v| v.as_str())
            .map(String::from);
        let meta = extract_openai_account_meta(&access_token, id_token.as_deref());
        let explicit_account = t
            .get("account_id")
            .or_else(|| t.get("accountId"))
            .and_then(|v| v.as_str())
            .map(String::from);

        return CodexCliDetection {
            found: true,
            path: candidate.to_string_lossy().to_string(),
            tokens: Some(OpenAIOAuthTokens {
                access_token,
                refresh_token,
                id_token,
                account_id: explicit_account.or(meta.account_id),
                email: meta.email,
                plan_type: meta.plan_type,
                expires_at: meta.expires_at,
                source: Some("codex-cli".into()),
            }),
        };
    }

    CodexCliDetection {
        found: false,
        path: default_path.to_string_lossy().to_string(),
        tokens: None,
    }
}

fn is_windows_reserved_device_stem(segment: &str) -> bool {
    let base = segment.split('.').next().unwrap_or(segment).trim_end();
    matches!(
        base.to_ascii_uppercase().as_str(),
        "CON"
            | "CONIN$"
            | "CONOUT$"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "COM\u{00B9}"
            | "COM\u{00B2}"
            | "COM\u{00B3}"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
            | "LPT\u{00B9}"
            | "LPT\u{00B2}"
            | "LPT\u{00B3}"
    )
}

/// Validates and normalizes an optional local folder path for Direct RDP `RDPDR` redirection.
///
/// Rejects empty strings, control/line-separator/BiDi characters, UNC/device/verbatim prefixes
/// (including mixed-slash forms like `\/server\share` or `/\?\C:\Temp`), bare drive roots
/// (including dot/space aliases like `C:\...` or `C:\. \`), relative paths, `.`/`..` components,
/// NTFS alternate data streams (`:`), wildcards, trailing dots/spaces, and Windows reserved DOS
/// device names (`CON`, `CONIN$`, `CONOUT$`, `NUL`, `AUX`, `PRN`, `COM1`–`COM9`, `LPT1`–`LPT9`,
/// and superscript `COM¹..³` / `LPT¹..³`, including space-before-dot forms like `CON .txt`).
pub fn sanitize_optional_rdp_shared_dir(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 512 {
        return None;
    }
    if trimmed.chars().any(|c| {
        c.is_control()
            || matches!(
                c,
                '\u{061C}'
                    | '\u{200E}'
                    | '\u{200F}'
                    | '\u{2028}'
                    | '\u{2029}'
                    | '\u{202A}'..='\u{202E}'
                    | '\u{2066}'..='\u{2069}'
            )
    }) {
        return None;
    }

    // Reject explicit `.` or `..` segments before `Path::components()`, which silently elides
    // interior `Component::CurDir` (`.`).
    if trimmed.split(['\\', '/']).any(|seg| seg == "." || seg == "..") {
        return None;
    }

    let mut comps = Path::new(trimmed).components();
    let drive_letter = match comps.next()? {
        std::path::Component::Prefix(p) => match p.kind() {
            std::path::Prefix::Disk(d) if d.is_ascii_alphabetic() => (d as char).to_ascii_uppercase(),
            _ => return None,
        },
        _ => return None,
    };
    if !matches!(comps.next(), Some(std::path::Component::RootDir)) {
        return None;
    }

    let mut clean_segments: Vec<&str> = Vec::new();
    for comp in comps {
        let std::path::Component::Normal(os) = comp else {
            return None;
        };
        let seg = os.to_str()?;
        if seg.is_empty()
            || seg.starts_with(char::is_whitespace)
            || seg.ends_with(char::is_whitespace)
            || seg.ends_with('.')
            || seg.chars().any(|c| matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'))
            || is_windows_reserved_device_stem(seg)
        {
            return None;
        }
        clean_segments.push(seg);
    }
    if clean_segments.is_empty() {
        return None;
    }
    Some(format!("{drive_letter}:\\{}", clean_segments.join("\\")))
}

/// Sanitizes M16 transport and Direct RDP parity fields on any loaded/imported/migrated host:
/// enforces strict protocol scoping and validates `rdp_shared_dir`.
pub(crate) fn sanitize_host_transport_and_rdp_fields(host: &mut HostConfig) {
    if host.protocol != HostProtocol::Native {
        host.transport_mode = None;
    }
    if host.protocol == HostProtocol::Rdp {
        host.rdp_shared_dir = host
            .rdp_shared_dir
            .as_deref()
            .and_then(sanitize_optional_rdp_shared_dir);
    } else {
        host.rdp_monitor_layout = None;
        host.rdp_drive_redirection = None;
        host.rdp_shared_dir = None;
        host.rdp_drive_read_only = None;
    }
}

#[derive(Debug, Clone, Default)]
pub struct UpsertHostInput {
    pub id: Option<String>,
    pub name: String,
    pub description: Option<String>,
    pub protocol: Option<HostProtocol>,
    pub hostname: String,
    pub port: Option<u16>,
    pub username: Option<String>,
    pub password: Option<String>,
    pub domain: Option<String>,
    pub security: Option<RdpSecurity>,
    pub ignore_cert: Option<bool>,
    pub pinned_cert_sha256: Option<String>,
    pub mac_address: Option<String>,
    pub wol_broadcast: Option<String>,
    pub ssh_tunnel: Option<SshTunnelConfig>,
    pub transport_mode: Option<NativeTransportMode>,
    pub rdp_monitor_layout: Option<RdpMonitorLayoutPreset>,
    pub rdp_drive_redirection: Option<bool>,
    pub rdp_shared_dir: Option<String>,
    pub rdp_drive_read_only: Option<bool>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub dpi: Option<u32>,
    pub resize_method: Option<ResizeMethod>,
    pub monitor_preset: Option<MonitorPreset>,
    pub enable_wallpaper: Option<bool>,
    pub enable_font_smoothing: Option<bool>,
    pub enable_desktop_composition: Option<bool>,
    pub enable_audio: Option<bool>,
    pub color_depth: Option<u8>,
    pub tags: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyDeckStoreError {
    VaultLocked(String),
    NotFound(String),
    Invalid(String),
}

impl std::fmt::Display for KeyDeckStoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::VaultLocked(msg) | Self::NotFound(msg) | Self::Invalid(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for KeyDeckStoreError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlaybookStoreError {
    Conflict(String),
    NotFound(String),
    Invalid(String),
}

impl std::fmt::Display for PlaybookStoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Conflict(msg) | Self::NotFound(msg) | Self::Invalid(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for PlaybookStoreError {}

fn sanitize_loaded_playbooks(raw: Vec<Playbook>, hosts: &[HostConfig]) -> Vec<Playbook> {
    let valid_host_ids: std::collections::HashSet<&str> =
        hosts.iter().map(|h| h.id.as_str()).collect();
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for pb in raw {
        let pb_id = pb.id.clone();
        if !seen.insert(pb_id.clone()) {
            continue;
        }
        let validated = match sanitize_and_validate_loaded_playbook(pb) {
            Ok(v) => v,
            Err(err) => {
                tracing::warn!("Skipping invalid playbook \"{pb_id}\" loaded from config.json: {err}");
                continue;
            }
        };
        if let Some(ref hid) = validated.host_id
            && !valid_host_ids.contains(hid.as_str())
        {
            tracing::warn!(
                "Skipping orphaned playbook \"{}\" scoped to unknown host \"{hid}\" in config.json",
                validated.id
            );
            continue;
        }
        out.push(validated);
        if out.len() >= MAX_PLAYBOOKS {
            break;
        }
    }
    out
}

#[derive(Default)]
struct VaultRuntimeState {
    locked: bool,
    dek: Option<Zeroizing<[u8; 32]>>,
    unseal_warnings: Vec<String>,
    preserved_unreadable: HashMap<String, String>,
}

struct UnsealReport {
    needs_migration_save: bool,
    warnings: Vec<String>,
    preserved_unreadable: HashMap<String, String>,
}

fn strip_secrets_for_locked_ram(cfg: &mut AppConfig) {
    for h in &mut cfg.hosts {
        h.password = None;
        if let Some(ref mut ssh) = h.ssh_tunnel {
            ssh.password = None;
            ssh.key_passphrase = None;
            ssh.private_key_pem = None;
        }
    }
    cfg.providers.anthropic.api_key.clear();
    cfg.providers.openai_sub.api_key.clear();
    cfg.providers.gemini.api_key.clear();
    cfg.providers.openai_compat.api_key.clear();
    if let Some(ref mut oauth) = cfg.providers.openai_sub.oauth_tokens {
        oauth.access_token.clear();
        oauth.refresh_token = None;
        oauth.id_token = None;
    }
    for dev in &mut cfg.companion_bridge.devices {
        dev.token.clear();
    }
}

fn unseal_single_secret(
    raw: &mut String,
    field_key: &str,
    human_label: &str,
    mode: VaultLockMode,
    dek: Option<&[u8; 32]>,
    report: &mut UnsealReport,
) {
    if raw.is_empty() {
        return;
    }
    if is_pass_sealed(raw) {
        if let Some(key) = dek {
            match pass_unseal_string(key, field_key, raw) {
                Ok(plain) => {
                    *raw = plain;
                }
                Err(err) => {
                    tracing::warn!("Failed unsealing passphrase-vault field {field_key}: {err}");
                    report.warnings.push(format!(
                        "{human_label} could not be decrypted with the active vault key."
                    ));
                    report
                        .preserved_unreadable
                        .insert(field_key.to_string(), std::mem::take(raw));
                }
            }
        } else {
            report.warnings.push(format!(
                "{human_label} is encrypted with a passphrase vault key that is not unlocked."
            ));
            report
                .preserved_unreadable
                .insert(field_key.to_string(), std::mem::take(raw));
        }
    } else if is_dpapi_sealed(raw) {
        match dpapi_unseal_string(raw, CLIENT_DPAPI_ENTROPY) {
            Ok(plain) => {
                *raw = plain;
                if mode == VaultLockMode::Passphrase {
                    report.needs_migration_save = true;
                }
            }
            Err(err) => {
                tracing::warn!("Failed DPAPI unsealing {field_key}: {err}");
                report.warnings.push(format!(
                    "{human_label} was encrypted on another Windows account/PC and could not be unlocked — import a .vxdbackup or re-enter it."
                ));
                report
                    .preserved_unreadable
                    .insert(field_key.to_string(), std::mem::take(raw));
            }
        }
    } else if dpapi_supported() || mode == VaultLockMode::Passphrase {
        // Legacy plaintext secret on disk — schedule one-time automatic sealing upgrade.
        report.needs_migration_save = true;
    }
}

fn unseal_config_from_disk(cfg: &mut AppConfig, dek: Option<&[u8; 32]>) -> UnsealReport {
    let mut report = UnsealReport {
        needs_migration_save: false,
        warnings: Vec::new(),
        preserved_unreadable: HashMap::new(),
    };
    let mode = cfg.vault.mode;
    for h in &mut cfg.hosts {
        let key = format!("host:{}:password", h.id);
        let label = format!("Host \"{}\"", h.name);
        if let Some(ref mut pass) = h.password {
            unseal_single_secret(pass, &key, &label, mode, dek, &mut report);
            if pass.is_empty() && report.preserved_unreadable.contains_key(&key) {
                h.password = None;
            }
        }
        if let Some(ref mut ssh) = h.ssh_tunnel {
            let ssh_pw_key = format!("host:{}:ssh_password", h.id);
            let ssh_pw_label = format!("Host \"{}\" SSH password", h.name);
            if let Some(ref mut pass) = ssh.password {
                unseal_single_secret(pass, &ssh_pw_key, &ssh_pw_label, mode, dek, &mut report);
                if pass.is_empty() && report.preserved_unreadable.contains_key(&ssh_pw_key) {
                    ssh.password = None;
                }
            }
            let ssh_kp_key = format!("host:{}:ssh_key_passphrase", h.id);
            let ssh_kp_label = format!("Host \"{}\" SSH key passphrase", h.name);
            if let Some(ref mut kp) = ssh.key_passphrase {
                unseal_single_secret(kp, &ssh_kp_key, &ssh_kp_label, mode, dek, &mut report);
                if kp.is_empty() && report.preserved_unreadable.contains_key(&ssh_kp_key) {
                    ssh.key_passphrase = None;
                }
            }
            let ssh_pem_key = format!("host:{}:ssh_private_key_pem", h.id);
            let ssh_pem_label = format!("Host \"{}\" SSH private key", h.name);
            if let Some(ref mut pem) = ssh.private_key_pem {
                unseal_single_secret(pem, &ssh_pem_key, &ssh_pem_label, mode, dek, &mut report);
                if pem.is_empty() && report.preserved_unreadable.contains_key(&ssh_pem_key) {
                    ssh.private_key_pem = None;
                }
            }
        }
    }
    unseal_single_secret(
        &mut cfg.providers.anthropic.api_key,
        "provider:anthropic:api_key",
        "Anthropic API key",
        mode,
        dek,
        &mut report,
    );
    unseal_single_secret(
        &mut cfg.providers.openai_sub.api_key,
        "provider:openai:api_key",
        "OpenAI API key",
        mode,
        dek,
        &mut report,
    );
    unseal_single_secret(
        &mut cfg.providers.gemini.api_key,
        "provider:gemini:api_key",
        "Google Gemini API key",
        mode,
        dek,
        &mut report,
    );
    unseal_single_secret(
        &mut cfg.providers.openai_compat.api_key,
        "provider:openai-compat:api_key",
        "OpenAI-Compatible API key",
        mode,
        dek,
        &mut report,
    );
    if let Some(ref mut oauth) = cfg.providers.openai_sub.oauth_tokens {
        unseal_single_secret(
            &mut oauth.access_token,
            "provider:openai:oauth_access",
            "ChatGPT OAuth access token",
            mode,
            dek,
            &mut report,
        );
        if let Some(ref mut rt) = oauth.refresh_token {
            unseal_single_secret(
                rt,
                "provider:openai:oauth_refresh",
                "ChatGPT OAuth refresh token",
                mode,
                dek,
                &mut report,
            );
            if rt.is_empty()
                && report
                    .preserved_unreadable
                    .contains_key("provider:openai:oauth_refresh")
            {
                oauth.refresh_token = None;
            }
        }
        if let Some(ref mut it) = oauth.id_token {
            unseal_single_secret(
                it,
                "provider:openai:oauth_id",
                "ChatGPT OAuth ID token",
                mode,
                dek,
                &mut report,
            );
            if it.is_empty()
                && report
                    .preserved_unreadable
                    .contains_key("provider:openai:oauth_id")
            {
                oauth.id_token = None;
            }
        }
    }
    for dev in &mut cfg.companion_bridge.devices {
        let key = format!("companion:device:{}:token", dev.id);
        let label = format!("Mobile Companion device \"{}\"", dev.label);
        unseal_single_secret(&mut dev.token, &key, &label, mode, dek, &mut report);
    }
    report
}

fn seal_single_secret(
    plain: &str,
    field_key: &str,
    mode: VaultLockMode,
    dek: Option<&[u8; 32]>,
    preserved: &mut HashMap<String, String>,
) -> Result<String, String> {
    if plain.is_empty() {
        if let Some(blob) = preserved.get(field_key) {
            return Ok(blob.clone());
        }
        return Ok(String::new());
    }
    // User provided a fresh plaintext secret — clear any stale undecryptable blob for this key.
    preserved.remove(field_key);
    if mode == VaultLockMode::Passphrase {
        let key = dek.ok_or_else(|| {
            "Cannot save passphrase-vault config while vault DEK is unavailable.".to_string()
        })?;
        pass_seal_string(key, field_key, plain)
    } else if dpapi_supported() {
        dpapi_seal_string(plain, CLIENT_DPAPI_ENTROPY)
    } else {
        Ok(plain.to_string())
    }
}

fn seal_config_for_disk(
    cfg: &AppConfig,
    dek: Option<&[u8; 32]>,
    preserved: &mut HashMap<String, String>,
) -> Result<AppConfig, String> {
    let mut disk = cfg.clone();
    let mode = disk.vault.mode;
    let active_host_ids: std::collections::HashSet<&str> =
        disk.hosts.iter().map(|h| h.id.as_str()).collect();
    let hosts_with_ssh: std::collections::HashSet<&str> = disk
        .hosts
        .iter()
        .filter(|h| h.ssh_tunnel.is_some())
        .map(|h| h.id.as_str())
        .collect();
    let active_companion_ids: std::collections::HashSet<&str> = disk
        .companion_bridge
        .devices
        .iter()
        .map(|d| d.id.as_str())
        .collect();
    preserved.retain(|k, _| {
        if let Some(rest) = k.strip_prefix("host:")
            && let Some((hid, field)) = rest.split_once(':')
        {
            if !active_host_ids.contains(hid) {
                return false;
            }
            if matches!(
                field,
                "ssh_password" | "ssh_key_passphrase" | "ssh_private_key_pem"
            ) && !hosts_with_ssh.contains(hid)
            {
                return false;
            }
            return true;
        }
        if let Some(rest) = k.strip_prefix("companion:device:")
            && let Some((did, field)) = rest.split_once(':')
            && field == "token"
        {
            return active_companion_ids.contains(did);
        }
        true
    });

    for h in &mut disk.hosts {
        let key = format!("host:{}:password", h.id);
        let plain = h.password.as_deref().unwrap_or("");
        let sealed = seal_single_secret(plain, &key, mode, dek, preserved)?;
        h.password = if sealed.is_empty() {
            h.password.as_ref().map(|_| String::new())
        } else {
            Some(sealed)
        };
        if let Some(ref mut ssh) = h.ssh_tunnel {
            let ssh_pw_key = format!("host:{}:ssh_password", h.id);
            let ssh_pw_plain = ssh.password.as_deref().unwrap_or("");
            let ssh_pw_sealed =
                seal_single_secret(ssh_pw_plain, &ssh_pw_key, mode, dek, preserved)?;
            ssh.password = if ssh_pw_sealed.is_empty() {
                None
            } else {
                Some(ssh_pw_sealed)
            };

            let ssh_kp_key = format!("host:{}:ssh_key_passphrase", h.id);
            let ssh_kp_plain = ssh.key_passphrase.as_deref().unwrap_or("");
            let ssh_kp_sealed =
                seal_single_secret(ssh_kp_plain, &ssh_kp_key, mode, dek, preserved)?;
            ssh.key_passphrase = if ssh_kp_sealed.is_empty() {
                None
            } else {
                Some(ssh_kp_sealed)
            };

            let ssh_pem_key = format!("host:{}:ssh_private_key_pem", h.id);
            let ssh_pem_plain = ssh.private_key_pem.as_deref().unwrap_or("");
            let ssh_pem_sealed =
                seal_single_secret(ssh_pem_plain, &ssh_pem_key, mode, dek, preserved)?;
            ssh.private_key_pem = if ssh_pem_sealed.is_empty() {
                None
            } else {
                Some(ssh_pem_sealed)
            };
        }
    }
    disk.providers.anthropic.api_key = seal_single_secret(
        &disk.providers.anthropic.api_key,
        "provider:anthropic:api_key",
        mode,
        dek,
        preserved,
    )?;
    disk.providers.openai_sub.api_key = seal_single_secret(
        &disk.providers.openai_sub.api_key,
        "provider:openai:api_key",
        mode,
        dek,
        preserved,
    )?;
    disk.providers.gemini.api_key = seal_single_secret(
        &disk.providers.gemini.api_key,
        "provider:gemini:api_key",
        mode,
        dek,
        preserved,
    )?;
    disk.providers.openai_compat.api_key = seal_single_secret(
        &disk.providers.openai_compat.api_key,
        "provider:openai-compat:api_key",
        mode,
        dek,
        preserved,
    )?;
    if let Some(ref mut oauth) = disk.providers.openai_sub.oauth_tokens {
        oauth.access_token = seal_single_secret(
            &oauth.access_token,
            "provider:openai:oauth_access",
            mode,
            dek,
            preserved,
        )?;
        let rt_sealed = seal_single_secret(
            oauth.refresh_token.as_deref().unwrap_or(""),
            "provider:openai:oauth_refresh",
            mode,
            dek,
            preserved,
        )?;
        if !rt_sealed.is_empty() {
            oauth.refresh_token = Some(rt_sealed);
        }
        let it_sealed = seal_single_secret(
            oauth.id_token.as_deref().unwrap_or(""),
            "provider:openai:oauth_id",
            mode,
            dek,
            preserved,
        )?;
        if !it_sealed.is_empty() {
            oauth.id_token = Some(it_sealed);
        }
    }
    for dev in &mut disk.companion_bridge.devices {
        let key = format!("companion:device:{}:token", dev.id);
        dev.token = seal_single_secret(&dev.token, &key, mode, dek, preserved)?;
    }
    Ok(disk)
}

/// Validates a Companion Bridge bind IP literal (`127.0.0.1`, `0.0.0.0`, `::1`, `::`, or any
/// specific IPv4/IPv6 interface address). Rejects hostnames, ports, control, and BiDi chars.
pub fn sanitize_companion_bind_addr(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 64 {
        return Err("Companion Bridge bind address must be a valid IPv4 or IPv6 address.".into());
    }
    if trimmed.chars().any(|c| {
        c.is_control()
            || matches!(
                c,
                '\u{061C}'
                    | '\u{200E}'
                    | '\u{200F}'
                    | '\u{2028}'
                    | '\u{2029}'
                    | '\u{202A}'..='\u{202E}'
                    | '\u{2066}'..='\u{2069}'
            )
    }) {
        return Err("Companion Bridge bind address contains invalid characters.".into());
    }
    let unbracketed = trimmed
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(trimmed);
    let ip: std::net::IpAddr = unbracketed.parse().map_err(|_| {
        format!("Invalid Companion Bridge bind IP \"{trimmed}\" (expected an IPv4 or IPv6 address).")
    })?;
    Ok(ip.to_string())
}

/// Sanitizes a human-readable Mobile Companion device label (strips control/BiDi chars, trims,
/// caps at `MAX_COMPANION_DEVICE_LABEL_CHARS`, falls back to `"Mobile Device"`).
pub fn sanitize_companion_device_label(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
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
        .take(MAX_COMPANION_DEVICE_LABEL_CHARS)
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        "Mobile Device".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Validates a persisted Companion device ID (`cdev-...`, 1..=64 safe ASCII chars).
pub fn is_valid_companion_device_id(id: &str) -> bool {
    is_valid_host_id(id)
}

/// Generates a fresh 100-bit CSPRNG Companion Bridge device secret (`VXDC-XXXX-XXXX-XXXX-XXXX-XXXX`).
pub fn generate_companion_device_token() -> Zeroizing<String> {
    const ALPHABET: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let mut raw = [0u8; 20];
    rand::rng().fill_bytes(&mut raw);
    let mut out = String::with_capacity(29);
    out.push_str("VXDC");
    for (idx, b) in raw.iter().enumerate() {
        if idx % 4 == 0 {
            out.push('-');
        }
        out.push(ALPHABET[(b & 0x1F) as usize] as char);
    }
    Zeroizing::new(out)
}

/// Masks a Companion Bridge device secret for safe UI / API display (`VXDC-••••-XXXX`).
pub fn mask_companion_token_preview(token: &str) -> String {
    let chars: Vec<char> = token.chars().collect();
    if chars.len() <= 4 || token.starts_with("vxd-") {
        return "VXDC-••••".into();
    }
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("VXDC-••••-{tail}")
}

fn sanitize_loaded_companion_bridge(raw: CompanionBridgeConfig) -> CompanionBridgeConfig {
    let bind = sanitize_companion_bind_addr(&raw.bind).unwrap_or_else(|_| "127.0.0.1".to_string());
    let port = if raw.port >= 1024 {
        raw.port
    } else {
        COMPANION_DEFAULT_PORT
    };
    let mut seen = std::collections::HashSet::new();
    let mut devices = Vec::new();
    for mut dev in raw.devices {
        if !is_valid_companion_device_id(&dev.id) || !seen.insert(dev.id.clone()) {
            continue;
        }
        dev.label = sanitize_companion_device_label(&dev.label);
        if dev.created_at.trim().is_empty() {
            dev.created_at = Utc::now().to_rfc3339();
        }
        devices.push(dev);
        if devices.len() >= MAX_COMPANION_DEVICES {
            break;
        }
    }
    CompanionBridgeConfig {
        enabled: raw.enabled,
        bind,
        port,
        devices,
    }
}

pub struct ConfigStore {
    data_dir: PathBuf,
    config_file: PathBuf,
    inner: RwLock<AppConfig>,
    vault_state: RwLock<VaultRuntimeState>,
    vault_lock_tx: tokio::sync::watch::Sender<bool>,
    hosts_revision: tokio::sync::watch::Sender<u64>,
    config_revision: std::sync::atomic::AtomicU64,
}

/// Validates that a host identifier is strictly safe for storage and filesystem transfer subdirs
/// (no dots, slashes, spaces, or path traversal segments).
pub fn is_valid_host_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    if bytes.is_empty() || bytes.len() > 64 {
        return false;
    }
    if !bytes[0].is_ascii_alphanumeric() {
        return false;
    }
    bytes
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || *b == b'-' || *b == b'_')
}

impl ConfigStore {
    pub fn new_at(data_dir: PathBuf) -> Self {
        Self::ensure_dir(&data_dir);
        if let Ok(meta) = fs::symlink_metadata(&data_dir)
            && meta.is_dir()
            && !is_path_symlink_or_reparse(&meta)
            && let Err(err) = restrict_path_to_owner(&data_dir)
        {
            tracing::warn!(
                "Failed restricting data directory ACL on {}: {err}",
                data_dir.display()
            );
        }
        let config_file = data_dir.join("config.json");
        let mut cfg = Self::load_from(&data_dir, &config_file);
        let starts_locked = cfg.vault.mode != VaultLockMode::DpapiOnly;
        let mut runtime = VaultRuntimeState::default();
        let mut needs_migration_save = false;

        if starts_locked {
            runtime.locked = true;
            strip_secrets_for_locked_ram(&mut cfg);
        } else {
            let report = unseal_config_from_disk(&mut cfg, None);
            runtime.unseal_warnings = report.warnings;
            runtime.preserved_unreadable = report.preserved_unreadable;
            needs_migration_save = report.needs_migration_save;
        }

        let (hosts_revision, _) = tokio::sync::watch::channel(0u64);
        let (vault_lock_tx, _) = tokio::sync::watch::channel(starts_locked);
        let store = Self {
            data_dir,
            config_file,
            inner: RwLock::new(cfg),
            vault_state: RwLock::new(runtime),
            vault_lock_tx,
            hosts_revision,
            config_revision: std::sync::atomic::AtomicU64::new(1),
        };
        if needs_migration_save {
            let guard = store.inner.read().expect("config rwlock");
            store.save_locked(&guard);
        }
        store
    }

    pub fn is_vault_locked(&self) -> bool {
        self.vault_state.read().expect("vault rwlock").locked
    }

    pub fn subscribe_vault_locked(&self) -> tokio::sync::watch::Receiver<bool> {
        self.vault_lock_tx.subscribe()
    }

    pub fn get_vault_status(&self) -> VaultPublicStatus {
        let cfg = self.inner.read().expect("config rwlock");
        let vstate = self.vault_state.read().expect("vault rwlock");
        VaultPublicStatus {
            mode: cfg.vault.mode,
            locked: vstate.locked,
            dpapi_supported: dpapi_supported(),
            allow_windows_hello_unlock: cfg.vault.allow_windows_hello_unlock,
            auto_lock_minutes: cfg.vault.auto_lock_minutes,
            disconnect_sessions_on_lock: cfg.vault.disconnect_sessions_on_lock,
            has_passphrase: cfg.vault.wrapped_dek_passphrase.is_some(),
            unseal_warnings: vstate.unseal_warnings.clone(),
        }
    }

    /// Locks the client vault, wiping decrypted secrets and any DEK from RAM immediately.
    pub fn lock_vault(&self) -> Result<VaultPublicStatus, String> {
        let mut cfg = self.inner.write().expect("config rwlock");
        if cfg.vault.mode == VaultLockMode::DpapiOnly {
            return Err(
                "Enable Windows Hello or Master Passphrase lock before locking the vault.".into(),
            );
        }
        let mut vstate = self.vault_state.write().expect("vault rwlock");
        vstate.dek = None;
        vstate.locked = true;
        vstate.preserved_unreadable.clear();
        strip_secrets_for_locked_ram(&mut cfg);
        drop(vstate);
        drop(cfg);
        #[cfg(feature = "desktop-engine")]
        if std::ptr::eq(self, &*CONFIG_STORE) {
            crate::server::companion::COMPANION_BRIDGE.on_vault_locked();
            crate::desktop::watchers::REGION_WATCHER_MANAGER.clear_all();
            crate::fleet::FLEET_DISPATCHER.cancel_all();
            crate::agent::runner::AGENT_RUNNER.stop_all_runs();
            crate::desktop::session_manager::SESSION_MANAGER.clear_all_coop_boards();
            crate::desktop::session_manager::SESSION_MANAGER.clear_all_support_chats();
            crate::desktop::session_manager::SESSION_MANAGER.clear_all_annotations();
            crate::desktop::session_manager::SESSION_MANAGER.stop_all_video_recordings_async();
        }
        self.vault_lock_tx.send_replace(true);
        Ok(self.get_vault_status())
    }

    /// Completes vault unlock after Windows Hello verification has already succeeded.
    pub fn unlock_vault_after_windows_hello(&self) -> Result<VaultPublicStatus, String> {
        let mut raw = Self::load_from(&self.data_dir, &self.config_file);
        let dek: Option<Zeroizing<[u8; 32]>> = match raw.vault.mode {
            VaultLockMode::DpapiOnly => None,
            VaultLockMode::WindowsHello => None,
            VaultLockMode::Passphrase => {
                if !raw.vault.allow_windows_hello_unlock {
                    return Err("Windows Hello quick-unlock is not enabled for this vault.".into());
                }
                let sealed_dek = raw.vault.wrapped_dek_hello.as_deref().ok_or_else(|| {
                    "Windows Hello unlock key is missing — unlock with your Master Passphrase."
                        .to_string()
                })?;
                Some(unwrap_dek_with_dpapi_hello(sealed_dek)?)
            }
        };

        let report = unseal_config_from_disk(&mut raw, dek.as_deref());
        {
            let mut cfg = self.inner.write().expect("config rwlock");
            let mut vstate = self.vault_state.write().expect("vault rwlock");
            *cfg = raw;
            vstate.dek = dek;
            vstate.locked = false;
            vstate.unseal_warnings = report.warnings;
            vstate.preserved_unreadable = report.preserved_unreadable;
        }
        if report.needs_migration_save {
            let guard = self.inner.read().expect("config rwlock");
            self.save_locked(&guard);
        }
        self.vault_lock_tx.send_replace(false);
        self.bump_hosts_revision();
        Ok(self.get_vault_status())
    }

    /// Unlocks a Passphrase-mode vault using Argon2id + XChaCha20-Poly1305.
    pub fn unlock_vault_with_passphrase(
        &self,
        passphrase: &str,
    ) -> Result<VaultPublicStatus, String> {
        let mut raw = Self::load_from(&self.data_dir, &self.config_file);
        if raw.vault.mode != VaultLockMode::Passphrase {
            return Err("Vault is not configured for Master Passphrase lock.".into());
        }
        let params = raw
            .vault
            .kdf
            .as_ref()
            .ok_or_else(|| "Vault KDF metadata is missing from config.json.".to_string())?;
        let wrapped = raw
            .vault
            .wrapped_dek_passphrase
            .as_deref()
            .ok_or_else(|| "Wrapped vault key is missing from config.json.".to_string())?;

        let dek = unwrap_dek_with_passphrase(wrapped, params, passphrase)?;
        let report = unseal_config_from_disk(&mut raw, Some(&dek));
        {
            let mut cfg = self.inner.write().expect("config rwlock");
            let mut vstate = self.vault_state.write().expect("vault rwlock");
            *cfg = raw;
            vstate.dek = Some(dek);
            vstate.locked = false;
            vstate.unseal_warnings = report.warnings;
            vstate.preserved_unreadable = report.preserved_unreadable;
        }
        if report.needs_migration_save {
            let guard = self.inner.read().expect("config rwlock");
            self.save_locked(&guard);
        }
        self.vault_lock_tx.send_replace(false);
        self.bump_hosts_revision();
        Ok(self.get_vault_status())
    }

    /// Switches an unlocked vault back to transparent DPAPI-only encryption (zero startup prompt).
    pub fn configure_vault_dpapi_only(&self) -> Result<VaultPublicStatus, String> {
        if self.is_vault_locked() {
            return Err("Unlock the vault before changing security settings.".into());
        }
        let mut cfg = self.inner.write().expect("config rwlock");
        cfg.vault = VaultConfig {
            mode: VaultLockMode::DpapiOnly,
            allow_windows_hello_unlock: false,
            auto_lock_minutes: None,
            disconnect_sessions_on_lock: false,
            kdf: None,
            wrapped_dek_passphrase: None,
            wrapped_dek_hello: None,
        };
        {
            let mut vstate = self.vault_state.write().expect("vault rwlock");
            vstate.dek = None;
            vstate.locked = false;
        }
        self.save_locked(&cfg);
        drop(cfg);
        self.vault_lock_tx.send_replace(false);
        Ok(self.get_vault_status())
    }

    /// Configures an unlocked vault for Windows Hello startup unlock (secrets DPAPI-sealed on disk).
    pub fn configure_vault_windows_hello(
        &self,
        auto_lock_minutes: Option<u32>,
        disconnect_sessions_on_lock: bool,
    ) -> Result<VaultPublicStatus, String> {
        if self.is_vault_locked() {
            return Err("Unlock the vault before changing security settings.".into());
        }
        if !dpapi_supported() {
            return Err("Windows Hello vault lock requires Windows.".into());
        }
        let normalized_timeout = auto_lock_minutes.filter(|&m| m > 0).map(|m| m.clamp(1, 480));
        let mut cfg = self.inner.write().expect("config rwlock");
        cfg.vault = VaultConfig {
            mode: VaultLockMode::WindowsHello,
            allow_windows_hello_unlock: true,
            auto_lock_minutes: normalized_timeout,
            disconnect_sessions_on_lock,
            kdf: None,
            wrapped_dek_passphrase: None,
            wrapped_dek_hello: None,
        };
        {
            let mut vstate = self.vault_state.write().expect("vault rwlock");
            vstate.dek = None;
            vstate.locked = false;
        }
        self.save_locked(&cfg);
        drop(cfg);
        Ok(self.get_vault_status())
    }

    /// Configures or rotates a Master Passphrase (Argon2id + XChaCha20-Poly1305) vault.
    pub fn configure_vault_passphrase(
        &self,
        new_passphrase: &str,
        allow_windows_hello_unlock: bool,
        auto_lock_minutes: Option<u32>,
        disconnect_sessions_on_lock: bool,
    ) -> Result<VaultPublicStatus, String> {
        if self.is_vault_locked() {
            return Err("Unlock the vault before changing security settings.".into());
        }
        let dek = generate_random_dek();
        let (kdf, wrapped_pass) = wrap_dek_with_passphrase(&dek, new_passphrase)?;
        let (effective_hello, wrapped_hello) = if allow_windows_hello_unlock && dpapi_supported() {
            (true, Some(wrap_dek_with_dpapi_hello(&dek)?))
        } else {
            (false, None)
        };
        let normalized_timeout = auto_lock_minutes.filter(|&m| m > 0).map(|m| m.clamp(1, 480));

        let mut cfg = self.inner.write().expect("config rwlock");
        cfg.vault = VaultConfig {
            mode: VaultLockMode::Passphrase,
            allow_windows_hello_unlock: effective_hello,
            auto_lock_minutes: normalized_timeout,
            disconnect_sessions_on_lock,
            kdf: Some(kdf),
            wrapped_dek_passphrase: Some(wrapped_pass),
            wrapped_dek_hello: wrapped_hello,
        };
        {
            let mut vstate = self.vault_state.write().expect("vault rwlock");
            vstate.dek = Some(dek);
            vstate.locked = false;
        }
        self.save_locked(&cfg);
        drop(cfg);
        Ok(self.get_vault_status())
    }

    /// Updates auto-lock timeout, disconnect-on-lock, and (in Passphrase mode) Windows Hello
    /// convenience unlock without requiring passphrase re-entry while already unlocked.
    pub fn update_vault_preferences(
        &self,
        auto_lock_minutes: Option<u32>,
        disconnect_sessions_on_lock: bool,
        allow_windows_hello_unlock: Option<bool>,
    ) -> Result<VaultPublicStatus, String> {
        if self.is_vault_locked() {
            return Err("Unlock the vault before updating vault preferences.".into());
        }
        let normalized_timeout = auto_lock_minutes.filter(|&m| m > 0).map(|m| m.clamp(1, 480));
        let mut cfg = self.inner.write().expect("config rwlock");
        cfg.vault.auto_lock_minutes = normalized_timeout;
        cfg.vault.disconnect_sessions_on_lock = disconnect_sessions_on_lock;
        if cfg.vault.mode == VaultLockMode::Passphrase
            && let Some(hello) = allow_windows_hello_unlock
        {
            if hello && dpapi_supported() {
                let vstate = self.vault_state.read().expect("vault rwlock");
                let dek = vstate.dek.as_deref().ok_or_else(|| {
                    "Vault DEK unavailable — unlock with passphrase first.".to_string()
                })?;
                cfg.vault.wrapped_dek_hello = Some(wrap_dek_with_dpapi_hello(dek)?);
                cfg.vault.allow_windows_hello_unlock = true;
            } else {
                cfg.vault.wrapped_dek_hello = None;
                cfg.vault.allow_windows_hello_unlock = false;
            }
        }
        self.save_locked(&cfg);
        drop(cfg);
        Ok(self.get_vault_status())
    }

    /// Returns a cloned snapshot of the decrypted in-memory `AppConfig` strictly for encrypted
    /// `.vxdbackup` export. Fails closed while the Security Vault is locked.
    pub fn snapshot_unlocked_config_for_backup(&self) -> Result<AppConfig, String> {
        if self.is_vault_locked() {
            return Err("Unlock the Security Vault before exporting a backup.".into());
        }
        Ok(self.inner.read().expect("config rwlock").clone())
    }

    /// Applies a decrypted `.vxdbackup` payload (`Merge` or `Replace`), always preserving the
    /// built-in `sandbox-win11` host, and immediately re-sealing every imported secret under the
    /// active Vault (`DPAPI` or `Passphrase` DEK) via atomic write.
    pub fn apply_backup(
        &self,
        payload: crate::store::backup::BackupPayloadV1,
        mode: crate::store::backup::BackupImportMode,
    ) -> Result<crate::store::backup::BackupApplyResult, String> {
        use crate::store::backup::{BackupApplyResult, BackupImportMode};

        if self.is_vault_locked() {
            return Err("Unlock the Security Vault before restoring a backup.".into());
        }

        let mut cfg = self.inner.write().expect("config rwlock");
        let mut vstate = self.vault_state.write().expect("vault rwlock");
        if vstate.locked {
            return Err("Unlock the Security Vault before restoring a backup.".into());
        }

        let hosts_imported = payload.hosts.len();
        match mode {
            BackupImportMode::Replace => {
                let sandbox = cfg
                    .hosts
                    .iter()
                    .find(|h| h.id == SANDBOX_HOST_ID)
                    .cloned()
                    .unwrap_or_else(|| default_sandbox_host(Utc::now().to_rfc3339()));
                let mut next_hosts = Vec::with_capacity(1 + payload.hosts.len());
                next_hosts.push(sandbox);
                for mut h in payload.hosts {
                    if h.id != SANDBOX_HOST_ID && is_valid_host_id(&h.id) {
                        if let Some(kd) = h.key_deck.take() {
                            let clean = sanitize_loaded_key_deck(kd);
                            h.key_deck = (!clean.is_empty()).then_some(clean);
                        }
                        h.tags = crate::types::sanitize_host_tags(h.tags.take());
                        sanitize_host_transport_and_rdp_fields(&mut h);
                        if let Some(ref mut ssh) = h.ssh_tunnel
                            && ssh.private_key_pem.as_deref().is_some_and(|p| {
                                p.is_empty()
                                    || is_dpapi_sealed(p)
                                    || is_pass_sealed(p)
                                    || p.len()
                                        > crate::desktop::ssh_tunnel::MAX_SSH_PRIVATE_KEY_BYTES
                                            as usize
                            })
                        {
                            ssh.private_key_pem = None;
                        }
                        vstate
                            .preserved_unreadable
                            .remove(&format!("host:{}:password", h.id));
                        vstate
                            .preserved_unreadable
                            .remove(&format!("host:{}:ssh_password", h.id));
                        vstate
                            .preserved_unreadable
                            .remove(&format!("host:{}:ssh_key_passphrase", h.id));
                        vstate
                            .preserved_unreadable
                            .remove(&format!("host:{}:ssh_private_key_pem", h.id));
                        next_hosts.push(h);
                    }
                }
                cfg.hosts = next_hosts;
                // Drop stale unreadable entries for hosts removed during Replace
                let live_ids: std::collections::HashSet<&str> =
                    cfg.hosts.iter().map(|h| h.id.as_str()).collect();
                vstate.preserved_unreadable.retain(|k, _| {
                    if let Some(rest) = k.strip_prefix("host:")
                        && let Some(hid) = rest.split(':').next()
                    {
                        live_ids.contains(hid)
                    } else {
                        true
                    }
                });
            }
            BackupImportMode::Merge => {
                for mut incoming in payload.hosts {
                    if incoming.id == SANDBOX_HOST_ID || !is_valid_host_id(&incoming.id) {
                        continue;
                    }
                    if let Some(kd) = incoming.key_deck.take() {
                        let clean = sanitize_loaded_key_deck(kd);
                        incoming.key_deck = (!clean.is_empty()).then_some(clean);
                    }
                    incoming.tags = crate::types::sanitize_host_tags(incoming.tags.take());
                    sanitize_host_transport_and_rdp_fields(&mut incoming);
                    if let Some(ref mut ssh) = incoming.ssh_tunnel
                        && ssh.private_key_pem.as_deref().is_some_and(|p| {
                            p.is_empty()
                                || is_dpapi_sealed(p)
                                || is_pass_sealed(p)
                                || p.len()
                                    > crate::desktop::ssh_tunnel::MAX_SSH_PRIVATE_KEY_BYTES
                                        as usize
                        })
                    {
                        ssh.private_key_pem = None;
                    }
                    if incoming.password.is_some() {
                        vstate
                            .preserved_unreadable
                            .remove(&format!("host:{}:password", incoming.id));
                    }
                    if let Some(ref ssh) = incoming.ssh_tunnel {
                        if ssh.password.is_some() {
                            vstate
                                .preserved_unreadable
                                .remove(&format!("host:{}:ssh_password", incoming.id));
                        }
                        if ssh.key_passphrase.is_some() {
                            vstate
                                .preserved_unreadable
                                .remove(&format!("host:{}:ssh_key_passphrase", incoming.id));
                        }
                        if ssh.private_key_pem.is_some() {
                            vstate
                                .preserved_unreadable
                                .remove(&format!("host:{}:ssh_private_key_pem", incoming.id));
                        }
                    }
                    if let Some(existing) = cfg.hosts.iter_mut().find(|h| h.id == incoming.id) {
                        // In Merge mode, if the backup was exported without host secrets, keep any
                        // existing local password / SSH tunnel secrets on overlapping hosts rather
                        // than wiping them!
                        let keep_pw = if !payload.include_host_secrets && incoming.password.is_none()
                        {
                            existing.password.clone()
                        } else {
                            incoming.password.take()
                        };
                        if !payload.include_host_secrets
                            && let (Some(in_ssh), Some(ex_ssh)) =
                                (incoming.ssh_tunnel.as_mut(), existing.ssh_tunnel.as_ref())
                        {
                            if in_ssh.password.is_none() {
                                in_ssh.password = ex_ssh.password.clone();
                            }
                            if in_ssh.key_passphrase.is_none() {
                                in_ssh.key_passphrase = ex_ssh.key_passphrase.clone();
                            }
                            if in_ssh.private_key_pem.is_none() {
                                in_ssh.private_key_pem = ex_ssh.private_key_pem.clone();
                            }
                        }
                        if !payload.include_host_secrets
                            && incoming.protocol == HostProtocol::Rdp
                            && incoming.rdp_shared_dir.is_none()
                            && existing.protocol == HostProtocol::Rdp
                        {
                            incoming.rdp_shared_dir = existing.rdp_shared_dir.clone();
                        }
                        *existing = incoming;
                        existing.password = keep_pw;
                    } else {
                        cfg.hosts.push(incoming);
                    }
                }
                if !cfg.hosts.iter().any(|h| h.id == SANDBOX_HOST_ID) {
                    cfg.hosts.insert(0, default_sandbox_host(Utc::now().to_rfc3339()));
                }
            }
        }

        let ai_providers_imported = if payload.include_ai_providers
            && let Some(mut providers) = payload.providers
        {
            if providers.local_harness.harness.is_mcp_only() {
                providers.local_harness.mode = HarnessMode::Mcp;
            }
            // Defense-in-depth: validate/normalize imported Gemini & OpenAI-Compat URLs/models/apiVersion
            #[cfg(feature = "desktop-engine")]
            {
                match crate::agent::providers::gemini::normalize_gemini_base_url(
                    &providers.gemini.base_url,
                ) {
                    Ok(u) => providers.gemini.base_url = u,
                    Err(_) => {
                        providers.gemini.base_url =
                            crate::agent::providers::gemini::DEFAULT_GEMINI_BASE_URL.into();
                        providers.gemini.api_key.clear();
                    }
                }
                match crate::agent::providers::gemini::validate_gemini_model_id(
                    &providers.gemini.model,
                ) {
                    Ok(m) => providers.gemini.model = m,
                    Err(_) => {
                        providers.gemini.model =
                            crate::agent::providers::gemini::DEFAULT_GEMINI_MODEL.into();
                    }
                }
                if !providers.openai_compat.base_url.trim().is_empty() {
                    match crate::agent::providers::openai_compat::validate_openai_compat_base_url(
                        &providers.openai_compat.base_url,
                    ) {
                        Ok(u) => providers.openai_compat.base_url = u,
                        Err(_) => {
                            providers.openai_compat.base_url.clear();
                            providers.openai_compat.api_key.clear();
                        }
                    }
                }
            }
            if let Some(ref v) = providers.openai_compat.api_version {
                let t = v.trim();
                if t.is_empty()
                    || t.len() > 64
                    || !t
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_'))
                {
                    providers.openai_compat.api_version = None;
                }
            }
            cfg.providers = providers;
            vstate
                .preserved_unreadable
                .retain(|k, _| !k.starts_with("provider:"));
            true
        } else {
            false
        };

        let mut playbooks_imported = 0usize;
        if payload.include_playbooks {
            match mode {
                BackupImportMode::Replace => {
                    let clean = sanitize_loaded_playbooks(payload.playbooks, &cfg.hosts);
                    playbooks_imported = clean.len();
                    cfg.playbooks = clean;
                }
                BackupImportMode::Merge => {
                    let incoming_clean = sanitize_loaded_playbooks(payload.playbooks, &cfg.hosts);
                    for pb in incoming_clean {
                        if let Some(existing) = cfg.playbooks.iter_mut().find(|p| p.id == pb.id) {
                            *existing = pb;
                            playbooks_imported += 1;
                        } else if cfg.playbooks.len() < MAX_PLAYBOOKS {
                            cfg.playbooks.push(pb);
                            playbooks_imported += 1;
                        }
                    }
                }
            }
        } else if mode == BackupImportMode::Replace {
            // Re-validate existing playbooks against replaced host IDs so no orphaned host refs survive
            let kept = std::mem::take(&mut cfg.playbooks);
            cfg.playbooks = sanitize_loaded_playbooks(kept, &cfg.hosts);
        }

        let mut preferences_imported = false;
        if payload.include_preferences {
            if let Some(mut defaults) = payload.agent_defaults {
                defaults.max_agents_per_session = defaults
                    .max_agents_per_session
                    .clamp(1, crate::desktop::coop::MAX_AGENTS_PER_SESSION_HARD_CAP);
                cfg.agent = defaults;
                preferences_imported = true;
            }
            if let Some(mut ui) = payload.ui {
                ui.audio_volume_percent = ui.audio_volume_percent.min(100);
                ui.relative_mouse_sensitivity_pct = ui.relative_mouse_sensitivity_pct.clamp(
                    crate::types::RELATIVE_MOUSE_SENSITIVITY_MIN_PCT,
                    crate::types::RELATIVE_MOUSE_SENSITIVITY_MAX_PCT,
                );
                ui.language = ui.language.sanitized_for_portable_storage();
                cfg.ui = ui;
                preferences_imported = true;
            }
            if let Some(updates) = payload.updates {
                cfg.updates = updates;
                preferences_imported = true;
            }
            match (mode, payload.key_deck) {
                (_, Some(kd)) => {
                    cfg.key_deck = Some(sanitize_loaded_key_deck(kd));
                    preferences_imported = true;
                }
                (BackupImportMode::Replace, None) => {
                    cfg.key_deck = None;
                    preferences_imported = true;
                }
                (BackupImportMode::Merge, None) => {}
            }
        }

        // Clear unseal warnings whose underlying unreadable keys were just restored
        if vstate.preserved_unreadable.is_empty() {
            vstate.unseal_warnings.clear();
        }
        let total_hosts_after = cfg.hosts.len();
        drop(vstate);
        self.save_locked(&cfg);
        drop(cfg);
        self.bump_hosts_revision();

        Ok(BackupApplyResult {
            mode,
            hosts_imported,
            playbooks_imported,
            ai_providers_imported,
            preferences_imported,
            total_hosts_after,
        })
    }

    /// Subscribes to monotonic revision bumps emitted whenever saved hosts, regions, guardrails,
    /// or sandbox visibility change. Used by MCP resource subscriptions (`versyxdesk://hosts`).
    pub fn subscribe_hosts_revision(&self) -> tokio::sync::watch::Receiver<u64> {
        self.hosts_revision.subscribe()
    }

    pub fn hosts_revision(&self) -> u64 {
        *self.hosts_revision.borrow()
    }

    pub fn config_revision(&self) -> u64 {
        self.config_revision
            .load(std::sync::atomic::Ordering::Acquire)
    }

    fn bump_hosts_revision(&self) {
        self.hosts_revision.send_modify(|rev| *rev = rev.wrapping_add(1));
        self.config_revision
            .fetch_add(1, std::sync::atomic::Ordering::Release);
    }

    fn ensure_dir(dir: &Path) {
        match fs::symlink_metadata(dir) {
            Ok(meta) => {
                if is_path_symlink_or_reparse(&meta) || !meta.is_dir() {
                    tracing::warn!(
                        "Refusing to use non-directory or reparse data directory: {}",
                        dir.display()
                    );
                }
            }
            Err(_) => {
                if fs::create_dir_all(dir).is_ok()
                    && let Err(err) = restrict_path_to_owner(dir)
                {
                    tracing::warn!(
                        "Failed restricting data directory ACL on {}: {err}",
                        dir.display()
                    );
                }
            }
        }
    }

    fn load_from(data_dir: &Path, config_file: &Path) -> AppConfig {
        let defaults = default_config();
        if !config_file.exists() {
            Self::ensure_dir(data_dir);
            if let Ok(json) = serde_json::to_string_pretty(&defaults) {
                let _ = atomic_write_bytes(config_file, json.as_bytes());
            }
            return defaults;
        }
        let Ok(raw_text) = fs::read_to_string(config_file) else {
            return defaults;
        };
        let Ok(mut parsed) = serde_json::from_str::<AppConfig>(&raw_text) else {
            // Attempt partial hydration via Value if missing optional fields
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw_text) {
                return Self::hydrate_partial(val, defaults);
            }
            // Syntactically corrupt JSON: back up original file before falling back to defaults
            let backup = data_dir.join(format!(
                "config.json.corrupt.{}",
                Utc::now().timestamp_millis()
            ));
            if let Err(err) = fs::copy(config_file, &backup) {
                tracing::warn!(
                    "Failed backing up corrupt config {} to {}: {err}",
                    config_file.display(),
                    backup.display()
                );
            } else {
                tracing::warn!(
                    "Backed up corrupt config {} to {}; loading defaults",
                    config_file.display(),
                    backup.display()
                );
            }
            return defaults;
        };
        if parsed.hosts.is_empty() {
            parsed.hosts = defaults.hosts;
        }
        for h in &mut parsed.hosts {
            if h.saved_regions.is_none() {
                h.saved_regions = Some(Vec::new());
            }
            if h.guardrails.is_none() {
                h.guardrails = Some(default_host_guardrails());
            }
            if let Some(kd) = h.key_deck.take() {
                let clean = sanitize_loaded_key_deck(kd);
                h.key_deck = (!clean.is_empty()).then_some(clean);
            }
            h.tags = crate::types::sanitize_host_tags(h.tags.take());
            sanitize_host_transport_and_rdp_fields(h);
        }
        if let Some(kd) = parsed.key_deck.take() {
            parsed.key_deck = Some(sanitize_loaded_key_deck(kd));
        }
        parsed.providers.ollama.base_url =
            normalize_ollama_base_url(Some(&parsed.providers.ollama.base_url));
        if parsed.providers.local_harness.harness.is_mcp_only() {
            parsed.providers.local_harness.mode = HarnessMode::Mcp;
        }
        parsed.agent.max_agents_per_session = parsed
            .agent
            .max_agents_per_session
            .clamp(1, crate::desktop::coop::MAX_AGENTS_PER_SESSION_HARD_CAP);
        parsed.ui.audio_volume_percent = parsed.ui.audio_volume_percent.min(100);
        parsed.ui.relative_mouse_sensitivity_pct = parsed.ui.relative_mouse_sensitivity_pct.clamp(
            crate::types::RELATIVE_MOUSE_SENSITIVITY_MIN_PCT,
            crate::types::RELATIVE_MOUSE_SENSITIVITY_MAX_PCT,
        );
        parsed.ui.language = parsed
            .ui
            .language
            .normalize_for_runtime(crate::i18n::is_pseudo_locale_allowed());
        parsed.playbooks = sanitize_loaded_playbooks(parsed.playbooks, &parsed.hosts);
        parsed.companion_bridge = sanitize_loaded_companion_bridge(parsed.companion_bridge);
        parsed
    }

    fn hydrate_partial(val: serde_json::Value, mut defaults: AppConfig) -> AppConfig {
        if let Some(hosts_v) = val.get("hosts").and_then(|v| v.as_array()) {
            let mut hydrated = Vec::new();
            for hv in hosts_v {
                if let Ok(mut h) = serde_json::from_value::<HostConfig>(hv.clone()) {
                    if h.saved_regions.is_none() {
                        h.saved_regions = Some(Vec::new());
                    }
                    if h.guardrails.is_none() {
                        h.guardrails = Some(default_host_guardrails());
                    }
                    if let Some(kd) = h.key_deck.take() {
                        let clean = sanitize_loaded_key_deck(kd);
                        h.key_deck = (!clean.is_empty()).then_some(clean);
                    }
                    h.tags = crate::types::sanitize_host_tags(h.tags.take());
                    sanitize_host_transport_and_rdp_fields(&mut h);
                    hydrated.push(h);
                }
            }
            if !hydrated.is_empty() {
                defaults.hosts = hydrated;
            }
        }
        if let Some(a) = val.get("agent")
            && let Ok(mut agent) = serde_json::from_value::<AgentDefaultsConfig>(a.clone())
        {
            agent.max_agents_per_session = agent
                .max_agents_per_session
                .clamp(1, crate::desktop::coop::MAX_AGENTS_PER_SESSION_HARD_CAP);
            defaults.agent = agent;
        }
        if let Some(p) = val.get("providers") {
            if let Some(anth) = p.get("anthropic")
                && let Ok(c) = serde_json::from_value(anth.clone()) {
                    defaults.providers.anthropic = c;
                }
            if let Some(oai) = p.get("openai-sub")
                && let Ok(c) = serde_json::from_value(oai.clone()) {
                    defaults.providers.openai_sub = c;
                }
            if let Some(gem) = p.get("gemini")
                && let Ok(c) = serde_json::from_value(gem.clone()) {
                    defaults.providers.gemini = c;
                }
            if let Some(oc) = p.get("openai-compat")
                && let Ok(c) = serde_json::from_value(oc.clone()) {
                    defaults.providers.openai_compat = c;
                }
            if let Some(lh) = p.get("local-harness")
                && let Ok(mut c) = serde_json::from_value::<LocalHarnessProviderConfig>(lh.clone()) {
                    if c.harness.is_mcp_only() {
                        c.mode = HarnessMode::Mcp;
                    }
                    defaults.providers.local_harness = c;
                }
            if let Some(ol) = p.get("ollama")
                && let Ok(mut c) = serde_json::from_value::<OllamaProviderConfig>(ol.clone()) {
                    c.base_url = normalize_ollama_base_url(Some(&c.base_url));
                    defaults.providers.ollama = c;
                }
        }
        if let Some(u) = val.get("updates")
            && let Ok(updates) = serde_json::from_value::<UpdatePreferences>(u.clone()) {
                defaults.updates = updates;
            }
        if let Some(ui) = val.get("ui")
            && let Ok(mut ui_prefs) = serde_json::from_value::<UiPreferences>(ui.clone())
        {
            ui_prefs.audio_volume_percent = ui_prefs.audio_volume_percent.min(100);
            ui_prefs.relative_mouse_sensitivity_pct = ui_prefs
                .relative_mouse_sensitivity_pct
                .clamp(
                    crate::types::RELATIVE_MOUSE_SENSITIVITY_MIN_PCT,
                    crate::types::RELATIVE_MOUSE_SENSITIVITY_MAX_PCT,
                );
            ui_prefs.language = ui_prefs
                .language
                .normalize_for_runtime(crate::i18n::is_pseudo_locale_allowed());
            defaults.ui = ui_prefs;
        }
        if let Some(v) = val.get("vault")
            && let Ok(vault_cfg) = serde_json::from_value::<VaultConfig>(v.clone())
        {
            defaults.vault = vault_cfg;
        }
        if let Some(pbs_v) = val.get("playbooks").and_then(|v| v.as_array()) {
            let mut hydrated = Vec::new();
            for pv in pbs_v {
                if let Ok(pb) = serde_json::from_value::<Playbook>(pv.clone()) {
                    hydrated.push(pb);
                }
            }
            defaults.playbooks = sanitize_loaded_playbooks(hydrated, &defaults.hosts);
        }
        if let Some(kd_v) = val.get("keyDeck").and_then(|v| v.as_array()) {
            let mut hydrated = Vec::new();
            for kv in kd_v {
                if let Ok(entry) = serde_json::from_value::<KeyDeckEntry>(kv.clone()) {
                    hydrated.push(entry);
                }
            }
            defaults.key_deck = Some(sanitize_loaded_key_deck(hydrated));
        }
        if let Some(cb_v) = val.get("companionBridge")
            && let Ok(cb) = serde_json::from_value::<CompanionBridgeConfig>(cb_v.clone())
        {
            defaults.companion_bridge = sanitize_loaded_companion_bridge(cb);
        }
        defaults
    }

    fn save_locked(&self, cfg: &AppConfig) {
        let mut vstate = self.vault_state.write().expect("vault rwlock");
        if vstate.locked {
            tracing::warn!(
                "Refusing to persist config.json while vault is locked (protects sealed secrets on disk)."
            );
            return;
        }
        let VaultRuntimeState {
            dek,
            preserved_unreadable,
            unseal_warnings,
            ..
        } = &mut *vstate;
        let disk_cfg = match seal_config_for_disk(cfg, dek.as_deref(), preserved_unreadable) {
            Ok(sealed) => sealed,
            Err(err) => {
                tracing::error!(
                    "Failed sealing secrets before persisting {}: {err}",
                    self.config_file.display()
                );
                return;
            }
        };
        if preserved_unreadable.is_empty() && !unseal_warnings.is_empty() {
            unseal_warnings.clear();
        }
        drop(vstate);

        self.config_revision
            .fetch_add(1, std::sync::atomic::Ordering::Release);
        Self::ensure_dir(&self.data_dir);
        if let Ok(json) = serde_json::to_string_pretty(&disk_cfg)
            && let Err(err) = atomic_write_bytes(&self.config_file, json.as_bytes())
        {
            tracing::error!(
                "Failed saving config atomically to {}: {err}",
                self.config_file.display()
            );
        }
    }

    pub fn reload(&self) {
        let mut next = Self::load_from(&self.data_dir, &self.config_file);
        let mut vstate = self.vault_state.write().expect("vault rwlock");
        if vstate.locked || (next.vault.mode != VaultLockMode::DpapiOnly && vstate.dek.is_none() && next.vault.mode == VaultLockMode::Passphrase) {
            vstate.locked = true;
            vstate.dek = None;
            strip_secrets_for_locked_ram(&mut next);
        } else {
            let report = unseal_config_from_disk(&mut next, vstate.dek.as_deref());
            vstate.unseal_warnings = report.warnings;
            vstate.preserved_unreadable = report.preserved_unreadable;
        }
        drop(vstate);
        if let Ok(mut guard) = self.inner.write() {
            *guard = next;
        }
        self.bump_hosts_revision();
    }

    pub fn get_config(&self) -> AppConfig {
        self.inner.read().expect("config rwlock").clone()
    }

    pub fn get_data_dir(&self) -> PathBuf {
        Self::ensure_dir(&self.data_dir);
        self.data_dir.clone()
    }

    pub fn get_transfers_dir(&self, host_id: &str) -> PathBuf {
        // Never permit `.` in transfer subdir names so `"."` / `".."` can never traverse to `<data_dir>`!
        let safe_id: String = host_id
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '_' | '-') {
                    c
                } else {
                    '-'
                }
            })
            .collect();
        let trimmed = safe_id.trim_matches('-');
        let final_id = if trimmed.is_empty() || trimmed.len() > 64 {
            "default"
        } else {
            trimmed
        };
        let transfers_root = self.get_data_dir().join("transfers");
        let dir = transfers_root.join(final_id);
        let _ = fs::create_dir_all(&dir);
        dir
    }

    pub fn list_hosts(&self) -> Vec<HostConfig> {
        self.inner.read().expect("config rwlock").hosts.clone()
    }

    pub fn list_public_hosts(&self) -> Vec<HostPublicConfig> {
        self.list_hosts().into_iter().map(|h| Self::to_public_host(&h)).collect()
    }

    pub fn to_public_host(host: &HostConfig) -> HostPublicConfig {
        HostPublicConfig {
            id: host.id.clone(),
            name: host.name.clone(),
            description: host.description.clone(),
            protocol: host.protocol,
            hostname: host.hostname.clone(),
            port: host.port,
            username: host.username.clone(),
            domain: host.domain.clone(),
            security: host.security,
            ignore_cert: host.ignore_cert,
            pinned_cert_sha256: host.pinned_cert_sha256.clone(),
            mac_address: host.mac_address.clone(),
            wol_broadcast: host.wol_broadcast.clone(),
            width: host.width,
            height: host.height,
            dpi: host.dpi,
            resize_method: host.resize_method,
            monitor_preset: host.monitor_preset,
            enable_wallpaper: host.enable_wallpaper,
            enable_font_smoothing: host.enable_font_smoothing,
            enable_desktop_composition: host.enable_desktop_composition,
            enable_audio: host.enable_audio,
            color_depth: host.color_depth,
            saved_regions: host.saved_regions.clone().unwrap_or_default(),
            guardrails: host.guardrails.clone().unwrap_or_else(default_host_guardrails),
            key_deck: host.key_deck.clone().unwrap_or_default(),
            ssh_tunnel: host.ssh_tunnel.as_ref().map(|ssh| SshTunnelPublicConfig {
                enabled: ssh.enabled,
                jump_host: ssh.jump_host.clone(),
                jump_port: if ssh.jump_port == 0 { 22 } else { ssh.jump_port },
                username: ssh.username.clone(),
                auth_method: ssh.auth_method,
                private_key_path: ssh.private_key_path.clone(),
                pinned_host_key_sha256: ssh.pinned_host_key_sha256.clone(),
                use_known_hosts: ssh.use_known_hosts,
                has_password: ssh.password.as_deref().is_some_and(|s| !s.is_empty()),
                has_key_passphrase: ssh
                    .key_passphrase
                    .as_deref()
                    .is_some_and(|s| !s.is_empty()),
                has_private_key_pem: ssh
                    .private_key_pem
                    .as_deref()
                    .is_some_and(|s| !s.is_empty()),
            }),
            transport_mode: host.transport_mode,
            rdp_monitor_layout: host.rdp_monitor_layout,
            rdp_drive_redirection: host.rdp_drive_redirection,
            rdp_shared_dir: host.rdp_shared_dir.clone(),
            rdp_drive_read_only: host.rdp_drive_read_only,
            tags: host.tags.clone(),
            created_at: host.created_at.clone(),
            updated_at: host.updated_at.clone(),
            has_password: host.password.as_ref().map(|p| !p.is_empty()).unwrap_or(false),
        }
    }

    pub fn get_host(&self, id: &str) -> Option<HostConfig> {
        self.inner
            .read()
            .expect("config rwlock")
            .hosts
            .iter()
            .find(|h| h.id == id)
            .cloned()
    }

    pub fn upsert_host(&self, input: UpsertHostInput) -> HostConfig {
        let mut cfg = self.inner.write().expect("config rwlock");
        let now = Utc::now().to_rfc3339();
        let existing_idx = input
            .id
            .as_deref()
            .and_then(|id| cfg.hosts.iter().position(|h| h.id == id));

        if let Some(idx) = existing_idx {
            let existing = cfg.hosts[idx].clone();
            let next_password = match input.password.as_deref() {
                None | Some("__UNCHANGED__") => existing.password.clone(),
                Some("") => None,
                Some(p) => Some(p.to_string()),
            };
            let next_pinned_cert = match input.pinned_cert_sha256.as_deref() {
                None => existing.pinned_cert_sha256.clone(),
                Some(raw) => {
                    let trimmed = raw.trim();
                    if trimmed.is_empty() {
                        None
                    } else {
                        crate::desktop::discovery::normalize_cert_fingerprint_hex(trimmed)
                            .or_else(|| Some(trimmed.to_string()))
                    }
                }
            };
            let effective_proto = input.protocol.unwrap_or(existing.protocol);
            let (next_mac_address, next_wol_broadcast) = if effective_proto == HostProtocol::Sandbox
            {
                (None, None)
            } else {
                let mac = match input.mac_address.as_deref() {
                    None => existing.mac_address.clone(),
                    Some(raw) => {
                        let trimmed = raw.trim();
                        if trimmed.is_empty() {
                            None
                        } else {
                            crate::desktop::power::parse_and_normalize_mac(trimmed)
                                .ok()
                                .map(|(_, canon)| canon)
                        }
                    }
                };
                let bcast = match input.wol_broadcast.as_deref() {
                    None => existing.wol_broadcast.clone(),
                    Some(raw) => {
                        let trimmed = raw.trim();
                        if trimmed.is_empty() {
                            None
                        } else {
                            crate::desktop::power::validate_wol_broadcast(trimmed)
                                .ok()
                                .map(|ip| ip.to_string())
                        }
                    }
                };
                (mac, bcast)
            };
            let mut clear_preserved_ssh_keys: Vec<String> = Vec::new();
            let next_ssh_tunnel = if effective_proto == HostProtocol::Sandbox {
                clear_preserved_ssh_keys.push(format!("host:{}:ssh_password", existing.id));
                clear_preserved_ssh_keys.push(format!("host:{}:ssh_key_passphrase", existing.id));
                clear_preserved_ssh_keys.push(format!("host:{}:ssh_private_key_pem", existing.id));
                None
            } else {
                match input.ssh_tunnel {
                    None => existing.ssh_tunnel.clone(),
                    Some(incoming) => {
                        let prev = existing.ssh_tunnel.as_ref();
                        let jump_host = incoming.jump_host.trim().to_string();
                        let jump_host_changed = prev
                            .map(|p| p.jump_host.trim())
                            .filter(|s| !s.is_empty())
                            .is_some_and(|orig| !orig.eq_ignore_ascii_case(&jump_host));
                        if jump_host_changed {
                            clear_preserved_ssh_keys
                                .push(format!("host:{}:ssh_password", existing.id));
                            clear_preserved_ssh_keys
                                .push(format!("host:{}:ssh_key_passphrase", existing.id));
                            clear_preserved_ssh_keys
                                .push(format!("host:{}:ssh_private_key_pem", existing.id));
                        } else {
                            if incoming.password.as_deref() == Some("") {
                                clear_preserved_ssh_keys
                                    .push(format!("host:{}:ssh_password", existing.id));
                            }
                            if incoming.key_passphrase.as_deref() == Some("") {
                                clear_preserved_ssh_keys
                                    .push(format!("host:{}:ssh_key_passphrase", existing.id));
                            }
                            if incoming.private_key_pem.as_deref() == Some("") {
                                clear_preserved_ssh_keys
                                    .push(format!("host:{}:ssh_private_key_pem", existing.id));
                            }
                        }
                        let next_ssh_pw = match incoming.password.as_deref() {
                            None | Some("__UNCHANGED__") if jump_host_changed => None,
                            None | Some("__UNCHANGED__") => prev.and_then(|p| p.password.clone()),
                            Some("") => None,
                            Some(s) => Some(s.to_string()),
                        };
                        let next_ssh_kp = match incoming.key_passphrase.as_deref() {
                            None | Some("__UNCHANGED__") if jump_host_changed => None,
                            None | Some("__UNCHANGED__") => {
                                prev.and_then(|p| p.key_passphrase.clone())
                            }
                            Some("") => None,
                            Some(s) => Some(s.to_string()),
                        };
                        let max_pem =
                            crate::desktop::ssh_tunnel::MAX_SSH_PRIVATE_KEY_BYTES as usize;
                        let next_ssh_pem = match incoming.private_key_pem.as_deref() {
                            None | Some("__UNCHANGED__") if jump_host_changed => None,
                            None | Some("__UNCHANGED__") => prev
                                .and_then(|p| p.private_key_pem.clone())
                                .filter(|p| p.len() <= max_pem),
                            Some("") => None,
                            Some(s) if s.len() > max_pem => {
                                tracing::warn!(
                                    "Ignoring oversized SSH privateKeyPem ({} bytes > {} byte limit) on host \"{}\"",
                                    s.len(),
                                    max_pem,
                                    existing.id
                                );
                                if jump_host_changed {
                                    None
                                } else {
                                    prev.and_then(|p| p.private_key_pem.clone())
                                        .filter(|p| p.len() <= max_pem)
                                }
                            }
                            Some(s) => Some(s.to_string()),
                        };
                        let next_pin = match incoming.pinned_host_key_sha256.as_deref() {
                            None => None,
                            Some(raw) => {
                                let t = raw.trim();
                                if t.is_empty() {
                                    None
                                } else {
                                    crate::desktop::ssh_tunnel::parse_and_normalize_ssh_host_key_pin(t)
                                        .ok()
                                        .map(|(_, canon)| canon)
                                        .or_else(|| Some(t.to_string()))
                                }
                            }
                        };
                        let username = incoming.username.trim().to_string();
                        let key_path = incoming
                            .private_key_path
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty());
                        if !incoming.enabled && jump_host.is_empty() && username.is_empty() {
                            None
                        } else {
                            Some(SshTunnelConfig {
                                enabled: incoming.enabled,
                                jump_host,
                                jump_port: if incoming.jump_port == 0 {
                                    22
                                } else {
                                    incoming.jump_port
                                },
                                username,
                                auth_method: incoming.auth_method,
                                private_key_path: key_path,
                                private_key_pem: next_ssh_pem,
                                key_passphrase: next_ssh_kp,
                                password: next_ssh_pw,
                                pinned_host_key_sha256: next_pin,
                                use_known_hosts: incoming.use_known_hosts,
                            })
                        }
                    }
                }
            };
            let updated = HostConfig {
                id: existing.id,
                name: input.name,
                description: input.description.or(existing.description),
                protocol: effective_proto,
                hostname: input.hostname,
                port: input.port.unwrap_or(existing.port),
                username: input.username.or(existing.username),
                password: next_password,
                domain: input.domain.or(existing.domain),
                security: input.security.or(existing.security),
                ignore_cert: input.ignore_cert.or(existing.ignore_cert),
                pinned_cert_sha256: next_pinned_cert,
                mac_address: next_mac_address,
                wol_broadcast: next_wol_broadcast,
                width: input.width.or(existing.width),
                height: input.height.or(existing.height),
                dpi: input.dpi.or(existing.dpi),
                resize_method: input.resize_method.or(existing.resize_method),
                monitor_preset: input.monitor_preset.or(existing.monitor_preset),
                enable_wallpaper: input.enable_wallpaper.or(existing.enable_wallpaper),
                enable_font_smoothing: input.enable_font_smoothing.or(existing.enable_font_smoothing),
                enable_desktop_composition: input
                    .enable_desktop_composition
                    .or(existing.enable_desktop_composition),
                enable_audio: input.enable_audio.or(existing.enable_audio),
                color_depth: input.color_depth.or(existing.color_depth),
                saved_regions: existing.saved_regions.or_else(|| Some(vec![])),
                guardrails: existing.guardrails.or_else(|| Some(default_host_guardrails())),
                key_deck: existing.key_deck,
                ssh_tunnel: next_ssh_tunnel,
                transport_mode: if effective_proto == HostProtocol::Native {
                    input.transport_mode.or(existing.transport_mode)
                } else {
                    None
                },
                rdp_monitor_layout: if effective_proto == HostProtocol::Rdp {
                    input.rdp_monitor_layout.or(existing.rdp_monitor_layout)
                } else {
                    None
                },
                rdp_drive_redirection: if effective_proto == HostProtocol::Rdp {
                    input
                        .rdp_drive_redirection
                        .or(existing.rdp_drive_redirection)
                } else {
                    None
                },
                rdp_shared_dir: if effective_proto == HostProtocol::Rdp {
                    match input.rdp_shared_dir {
                        None => existing.rdp_shared_dir,
                        Some(raw) => sanitize_optional_rdp_shared_dir(&raw),
                    }
                } else {
                    None
                },
                rdp_drive_read_only: if effective_proto == HostProtocol::Rdp {
                    input.rdp_drive_read_only.or(existing.rdp_drive_read_only)
                } else {
                    None
                },
                tags: match input.tags {
                    None => existing.tags,
                    Some(raw) => crate::types::sanitize_host_tags(Some(raw)),
                },
                created_at: existing.created_at,
                updated_at: now,
            };
            cfg.hosts[idx] = updated.clone();
            if !clear_preserved_ssh_keys.is_empty() {
                let mut vstate = self.vault_state.write().expect("vault rwlock");
                if !vstate.locked {
                    for key in &clear_preserved_ssh_keys {
                        vstate.preserved_unreadable.remove(key);
                    }
                }
            }
            self.save_locked(&cfg);
            drop(cfg);
            self.bump_hosts_revision();
            return updated;
        }

        let proto = input.protocol.unwrap_or(HostProtocol::Rdp);
        let default_port = match proto {
            HostProtocol::Native => crate::desktop::native_proto::NATIVE_DEFAULT_PORT,
            HostProtocol::Vnc => 5900,
            HostProtocol::Rdp | HostProtocol::Sandbox => 3389,
        };
        let initial_password = match input.password.as_deref() {
            None | Some("__UNCHANGED__") => String::new(),
            Some(p) => p.to_string(),
        };
        let new_id = input
            .id
            .filter(|id| is_valid_host_id(id))
            .unwrap_or_else(|| loop {
                let candidate = format!("host-{}", random_hex4());
                if !cfg.hosts.iter().any(|h| h.id == candidate) {
                    break candidate;
                }
            });
        let initial_pinned_cert = input.pinned_cert_sha256.and_then(|raw| {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                None
            } else {
                crate::desktop::discovery::normalize_cert_fingerprint_hex(trimmed)
                    .or_else(|| Some(trimmed.to_string()))
            }
        });
        let initial_mac_address = if proto == HostProtocol::Sandbox {
            None
        } else {
            input.mac_address.and_then(|raw| {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    None
                } else {
                    crate::desktop::power::parse_and_normalize_mac(trimmed)
                        .ok()
                        .map(|(_, canon)| canon)
                }
            })
        };
        let initial_wol_broadcast = if proto == HostProtocol::Sandbox {
            None
        } else {
            input.wol_broadcast.and_then(|raw| {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    None
                } else {
                    crate::desktop::power::validate_wol_broadcast(trimmed)
                        .ok()
                        .map(|ip| ip.to_string())
                }
            })
        };
        let initial_ssh_tunnel = if proto == HostProtocol::Sandbox {
            None
        } else {
            input.ssh_tunnel.and_then(|incoming| {
                let jump_host = incoming.jump_host.trim().to_string();
                let username = incoming.username.trim().to_string();
                if !incoming.enabled && jump_host.is_empty() && username.is_empty() {
                    return None;
                }
                let next_pw = match incoming.password.as_deref() {
                    None | Some("__UNCHANGED__") | Some("") => None,
                    Some(s) => Some(s.to_string()),
                };
                let next_kp = match incoming.key_passphrase.as_deref() {
                    None | Some("__UNCHANGED__") | Some("") => None,
                    Some(s) => Some(s.to_string()),
                };
                let max_pem = crate::desktop::ssh_tunnel::MAX_SSH_PRIVATE_KEY_BYTES as usize;
                let next_pem = match incoming.private_key_pem.as_deref() {
                    None | Some("__UNCHANGED__") | Some("") => None,
                    Some(s) if s.len() > max_pem => {
                        tracing::warn!(
                            "Ignoring oversized SSH privateKeyPem ({} bytes > {} byte limit) on new host \"{}\"",
                            s.len(),
                            max_pem,
                            new_id
                        );
                        None
                    }
                    Some(s) => Some(s.to_string()),
                };
                let next_pin = incoming.pinned_host_key_sha256.and_then(|raw| {
                    let t = raw.trim();
                    if t.is_empty() {
                        None
                    } else {
                        crate::desktop::ssh_tunnel::parse_and_normalize_ssh_host_key_pin(t)
                            .ok()
                            .map(|(_, canon)| canon)
                            .or_else(|| Some(t.to_string()))
                    }
                });
                Some(SshTunnelConfig {
                    enabled: incoming.enabled,
                    jump_host,
                    jump_port: if incoming.jump_port == 0 {
                        22
                    } else {
                        incoming.jump_port
                    },
                    username,
                    auth_method: incoming.auth_method,
                    private_key_path: incoming
                        .private_key_path
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty()),
                    private_key_pem: next_pem,
                    key_passphrase: next_kp,
                    password: next_pw,
                    pinned_host_key_sha256: next_pin,
                    use_known_hosts: incoming.use_known_hosts,
                })
            })
        };
        let created = HostConfig {
            id: new_id,
            name: input.name,
            description: Some(input.description.unwrap_or_default()),
            protocol: proto,
            hostname: input.hostname,
            port: input.port.filter(|&p| p > 0).unwrap_or(default_port),
            username: Some(input.username.unwrap_or_default()),
            password: Some(initial_password),
            domain: Some(input.domain.unwrap_or_default()),
            security: Some(input.security.unwrap_or(RdpSecurity::Any)),
            ignore_cert: Some(input.ignore_cert.unwrap_or(true)),
            pinned_cert_sha256: initial_pinned_cert,
            mac_address: initial_mac_address,
            wol_broadcast: initial_wol_broadcast,
            width: Some(input.width.filter(|&w| w > 0).unwrap_or(1280)),
            height: Some(input.height.filter(|&h| h > 0).unwrap_or(720)),
            dpi: Some(input.dpi.filter(|&d| d > 0).unwrap_or(96)),
            resize_method: Some(input.resize_method.unwrap_or(ResizeMethod::DisplayUpdate)),
            monitor_preset: Some(input.monitor_preset.unwrap_or(MonitorPreset::Primary)),
            enable_wallpaper: Some(input.enable_wallpaper.unwrap_or(true)),
            enable_font_smoothing: Some(input.enable_font_smoothing.unwrap_or(true)),
            enable_desktop_composition: Some(input.enable_desktop_composition.unwrap_or(true)),
            enable_audio: Some(
                input
                    .enable_audio
                    .unwrap_or(matches!(proto, HostProtocol::Native | HostProtocol::Rdp)),
            ),
            color_depth: Some(input.color_depth.unwrap_or(24)),
            saved_regions: Some(vec![]),
            guardrails: Some(default_host_guardrails()),
            key_deck: None,
            ssh_tunnel: initial_ssh_tunnel,
            transport_mode: if proto == HostProtocol::Native {
                Some(input.transport_mode.unwrap_or_default())
            } else {
                None
            },
            rdp_monitor_layout: if proto == HostProtocol::Rdp {
                Some(input.rdp_monitor_layout.unwrap_or_default())
            } else {
                None
            },
            rdp_drive_redirection: if proto == HostProtocol::Rdp {
                Some(input.rdp_drive_redirection.unwrap_or(false))
            } else {
                None
            },
            rdp_shared_dir: if proto == HostProtocol::Rdp {
                input
                    .rdp_shared_dir
                    .as_deref()
                    .and_then(sanitize_optional_rdp_shared_dir)
            } else {
                None
            },
            rdp_drive_read_only: if proto == HostProtocol::Rdp {
                Some(input.rdp_drive_read_only.unwrap_or(false))
            } else {
                None
            },
            tags: match input.tags {
                Some(raw) => crate::types::sanitize_host_tags(Some(raw)),
                None => Some(match proto {
                    HostProtocol::Native => vec!["windows".into(), "native".into()],
                    HostProtocol::Rdp => vec!["windows".into(), "rdp".into()],
                    HostProtocol::Vnc => vec!["windows".into(), "vnc".into()],
                    HostProtocol::Sandbox => vec!["sandbox".into()],
                }),
            },
            created_at: now.clone(),
            updated_at: now,
        };
        cfg.hosts.push(created.clone());
        self.save_locked(&cfg);
        drop(cfg);
        self.bump_hosts_revision();
        created
    }

    pub fn set_host_monitor_preset(&self, host_id: &str, preset: MonitorPreset) {
        let mut changed = false;
        {
            let mut cfg = self.inner.write().expect("config rwlock");
            if let Some(h) = cfg.hosts.iter_mut().find(|h| h.id == host_id) {
                h.monitor_preset = Some(preset);
                h.updated_at = Utc::now().to_rfc3339();
                self.save_locked(&cfg);
                changed = true;
            }
        }
        if changed {
            self.bump_hosts_revision();
        }
    }

    pub fn upsert_host_region(
        &self,
        host_id: &str,
        region: SavedRegion,
    ) -> Result<Vec<SavedRegion>, String> {
        let mut cfg = self.inner.write().expect("config rwlock");
        let host = cfg
            .hosts
            .iter_mut()
            .find(|h| h.id == host_id)
            .ok_or_else(|| format!("Host not found: {host_id}"))?;
        let clean_name = region.name.trim().to_string();
        if clean_name.is_empty() {
            return Err("Region name is required.".to_string());
        }
        let normalized = SavedRegion {
            name: clean_name.clone(),
            description: region
                .description
                .map(|d| d.trim().to_string())
                .filter(|d| !d.is_empty()),
            x: region.x,
            y: region.y,
            width: region.width.max(1),
            height: region.height.max(1),
        };
        let list = host.saved_regions.get_or_insert_with(Vec::new);
        let clean_lower = clean_name.to_lowercase();
        if let Some(existing) = list
            .iter_mut()
            .find(|r| r.name.to_lowercase() == clean_lower)
        {
            *existing = normalized;
        } else {
            list.push(normalized);
        }
        let out = list.clone();
        host.updated_at = Utc::now().to_rfc3339();
        self.save_locked(&cfg);
        drop(cfg);
        self.bump_hosts_revision();
        Ok(out)
    }

    pub fn delete_host_region(
        &self,
        host_id: &str,
        region_name: &str,
    ) -> Result<Vec<SavedRegion>, String> {
        let mut cfg = self.inner.write().expect("config rwlock");
        let host = cfg
            .hosts
            .iter_mut()
            .find(|h| h.id == host_id)
            .ok_or_else(|| format!("Host not found: {host_id}"))?;
        let target = region_name.trim().to_lowercase();
        let list = host.saved_regions.get_or_insert_with(Vec::new);
        list.retain(|r| r.name.to_lowercase() != target);
        let out = list.clone();
        host.updated_at = Utc::now().to_rfc3339();
        self.save_locked(&cfg);
        drop(cfg);
        self.bump_hosts_revision();
        Ok(out)
    }

    pub fn update_host_guardrails(
        &self,
        host_id: &str,
        blocked_hotkeys: Option<Vec<String>>,
        protected_zones: Option<Vec<crate::types::ProtectedZone>>,
    ) -> Result<HostGuardrails, String> {
        let mut cfg = self.inner.write().expect("config rwlock");
        let host = cfg
            .hosts
            .iter_mut()
            .find(|h| h.id == host_id)
            .ok_or_else(|| format!("Host not found: {host_id}"))?;
        let mut current = host
            .guardrails
            .clone()
            .unwrap_or_else(default_host_guardrails);

        if let Some(raw_keys) = blocked_hotkeys {
            let mut next = Vec::new();
            let mut seen = std::collections::HashSet::new();
            for k in raw_keys {
                let sig = normalize_hotkey_signature(k.as_str());
                if !sig.is_empty() && seen.insert(sig.clone()) {
                    next.push(sig);
                }
            }
            current.blocked_hotkeys = next;
        }

        if let Some(zones) = protected_zones {
            current.protected_zones = zones
                .into_iter()
                .filter_map(|z| {
                    let name = z.name.trim().to_string();
                    if name.is_empty() {
                        return None;
                    }
                    Some(crate::types::ProtectedZone {
                        name,
                        x: z.x.max(0),
                        y: z.y.max(0),
                        width: z.width.max(1),
                        height: z.height.max(1),
                    })
                })
                .collect();
        }

        host.guardrails = Some(current.clone());
        host.updated_at = Utc::now().to_rfc3339();
        self.save_locked(&cfg);
        drop(cfg);
        self.bump_hosts_revision();
        Ok(current)
    }

    pub fn delete_host(&self, id: &str) -> bool {
        let deleted = {
            let mut cfg = self.inner.write().expect("config rwlock");
            let before = cfg.hosts.len();
            cfg.hosts.retain(|h| h.id != id);
            if cfg.hosts.len() != before {
                // Prune playbooks scoped exclusively to the deleted host so no dangling host_ids remain.
                cfg.playbooks.retain(|p| p.host_id.as_deref() != Some(id));
                self.save_locked(&cfg);
                true
            } else {
                false
            }
        };
        if deleted {
            self.bump_hosts_revision();
        }
        deleted
    }

    // ==================== Playbooks & Prompt Library ====================

    /// Lists user-saved playbooks plus built-in starter playbooks.
    /// When `host_id` is `Some(hid)`, returns host-scoped playbooks for `hid` first, followed by
    /// global user playbooks and built-ins. When `None`, returns all playbooks.
    pub fn list_playbooks(&self, host_id: Option<&str>) -> Vec<Playbook> {
        let cfg = self.inner.read().expect("config rwlock");
        let mut host_scoped = Vec::new();
        let mut global_user = Vec::new();
        for pb in &cfg.playbooks {
            match (host_id, pb.host_id.as_deref()) {
                (Some(hid), Some(pb_hid)) if pb_hid == hid => host_scoped.push(pb.clone()),
                (Some(_), Some(_)) => {}
                (Some(_), None) => global_user.push(pb.clone()),
                (None, Some(_)) => host_scoped.push(pb.clone()),
                (None, None) => global_user.push(pb.clone()),
            }
        }
        let mut out = Vec::with_capacity(host_scoped.len() + global_user.len() + 5);
        out.extend(host_scoped);
        out.extend(global_user);
        out.extend(builtin_playbooks());
        out
    }

    pub fn get_playbook(&self, id: &str) -> Option<Playbook> {
        if is_builtin_playbook_id(id) {
            return builtin_playbooks().into_iter().find(|p| p.id == id);
        }
        self.inner
            .read()
            .expect("config rwlock")
            .playbooks
            .iter()
            .find(|p| p.id == id)
            .cloned()
    }

    /// Atomically creates a new playbook under the config write lock, rejecting duplicate explicit
    /// IDs with `PlaybookStoreError::Conflict` (eliminates REST POST TOCTOU races).
    pub fn create_playbook(
        &self,
        input: UpsertPlaybookInput,
    ) -> Result<Playbook, PlaybookStoreError> {
        let mut cfg = self.inner.write().expect("config rwlock");
        let now = Utc::now().to_rfc3339();

        if let Some(ref hid) = input.host_id {
            let trimmed = hid.trim();
            if !trimmed.is_empty() && !cfg.hosts.iter().any(|h| h.id == trimmed) {
                return Err(PlaybookStoreError::Invalid(format!(
                    "Target host not found: {trimmed}"
                )));
            }
        }

        if cfg.playbooks.len() >= MAX_PLAYBOOKS {
            return Err(PlaybookStoreError::Invalid(format!(
                "Maximum number of saved playbooks ({MAX_PLAYBOOKS}) reached."
            )));
        }

        let explicit_id_trimmed = input
            .id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        let resolved_id = match explicit_id_trimmed {
            Some(explicit) => {
                if !is_valid_playbook_id(&explicit) || is_builtin_playbook_id(&explicit) {
                    return Err(PlaybookStoreError::Invalid(
                        "Invalid playbook id: must be 1-64 ASCII alphanumeric, '-' or '_' characters and not start with 'builtin-'."
                            .into(),
                    ));
                }
                if cfg.playbooks.iter().any(|p| p.id == explicit) {
                    return Err(PlaybookStoreError::Conflict(format!(
                        "Playbook already exists with id: {explicit}"
                    )));
                }
                explicit
            }
            None => loop {
                let candidate = format!("pb-{}", random_hex4());
                if !cfg.playbooks.iter().any(|p| p.id == candidate) {
                    break candidate;
                }
            },
        };

        let created = validate_and_normalize_playbook(input, resolved_id, now.clone(), now)
            .map_err(PlaybookStoreError::Invalid)?;
        cfg.playbooks.push(created.clone());
        self.save_locked(&cfg);
        Ok(created)
    }

    /// Atomically updates an existing user playbook under the config write lock, returning
    /// `PlaybookStoreError::NotFound` if it does not exist (never resurrects a deleted playbook).
    pub fn update_playbook(
        &self,
        id: &str,
        input: UpsertPlaybookInput,
    ) -> Result<Playbook, PlaybookStoreError> {
        let trimmed = id.trim();
        if is_builtin_playbook_id(trimmed) {
            return Err(PlaybookStoreError::Invalid(
                "Built-in playbooks are read-only; create a new custom playbook instead.".into(),
            ));
        }
        let mut cfg = self.inner.write().expect("config rwlock");
        let Some(idx) = cfg.playbooks.iter().position(|p| p.id == trimmed) else {
            return Err(PlaybookStoreError::NotFound(format!(
                "Playbook not found: {trimmed}"
            )));
        };
        if let Some(ref hid) = input.host_id {
            let hid_t = hid.trim();
            if !hid_t.is_empty() && !cfg.hosts.iter().any(|h| h.id == hid_t) {
                return Err(PlaybookStoreError::Invalid(format!(
                    "Target host not found: {hid_t}"
                )));
            }
        }
        let existing_created = cfg.playbooks[idx].created_at.clone();
        let now = Utc::now().to_rfc3339();
        let updated = validate_and_normalize_playbook(
            input,
            trimmed.to_string(),
            existing_created,
            now,
        )
        .map_err(PlaybookStoreError::Invalid)?;
        cfg.playbooks[idx] = updated.clone();
        self.save_locked(&cfg);
        Ok(updated)
    }

    pub fn upsert_playbook(&self, input: UpsertPlaybookInput) -> Result<Playbook, String> {
        let mut cfg = self.inner.write().expect("config rwlock");
        let now = Utc::now().to_rfc3339();

        if let Some(ref hid) = input.host_id {
            let trimmed = hid.trim();
            if !trimmed.is_empty() && !cfg.hosts.iter().any(|h| h.id == trimmed) {
                return Err(format!("Target host not found: {trimmed}"));
            }
        }

        let explicit_id_trimmed = input
            .id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        if let Some(ref trimmed) = explicit_id_trimmed {
            if is_builtin_playbook_id(trimmed) {
                return Err(
                    "Built-in playbooks are read-only; duplicate as a custom playbook instead."
                        .into(),
                );
            }
            if let Some(idx) = cfg.playbooks.iter().position(|p| p.id == *trimmed) {
                let existing_created = cfg.playbooks[idx].created_at.clone();
                let updated = validate_and_normalize_playbook(
                    input,
                    trimmed.clone(),
                    existing_created,
                    now,
                )?;
                cfg.playbooks[idx] = updated.clone();
                self.save_locked(&cfg);
                return Ok(updated);
            }
        }

        if cfg.playbooks.len() >= MAX_PLAYBOOKS {
            return Err(format!(
                "Maximum number of saved playbooks ({MAX_PLAYBOOKS}) reached."
            ));
        }

        let resolved_id = match explicit_id_trimmed {
            Some(explicit) => {
                if !is_valid_playbook_id(&explicit) || is_builtin_playbook_id(&explicit) {
                    return Err(
                        "Invalid playbook id: must be 1-64 ASCII alphanumeric, '-' or '_' characters and not start with 'builtin-'."
                            .into(),
                    );
                }
                explicit
            }
            None => loop {
                let candidate = format!("pb-{}", random_hex4());
                if !cfg.playbooks.iter().any(|p| p.id == candidate) {
                    break candidate;
                }
            },
        };

        let created = validate_and_normalize_playbook(input, resolved_id, now.clone(), now)?;
        cfg.playbooks.push(created.clone());
        self.save_locked(&cfg);
        Ok(created)
    }

    pub fn delete_playbook(&self, id: &str) -> Result<bool, String> {
        if is_builtin_playbook_id(id) {
            return Err("Built-in playbooks cannot be deleted.".into());
        }
        let mut cfg = self.inner.write().expect("config rwlock");
        let before = cfg.playbooks.len();
        cfg.playbooks.retain(|p| p.id != id);
        if cfg.playbooks.len() != before {
            self.save_locked(&cfg);
            Ok(true)
        } else {
            Ok(false)
        }
    }

    pub fn update_agent_defaults(&self, patch: serde_json::Value) -> AgentDefaultsConfig {
        let mut cfg = self.inner.write().expect("config rwlock");
        if let Some(p) = patch.get("activeProvider").and_then(|v| serde_json::from_value(v.clone()).ok()) {
            cfg.agent.active_provider = p;
        }
        if let Some(m) = patch.get("autonomyMode").and_then(|v| serde_json::from_value(v.clone()).ok()) {
            cfg.agent.autonomy_mode = m;
        }
        if let Some(n) = patch.get("maxSteps").and_then(|v| v.as_u64()) {
            cfg.agent.max_steps = (n as u32).clamp(1, 50);
        }
        if let Some(n) = patch.get("stepDelayMs").and_then(|v| v.as_u64()) {
            cfg.agent.step_delay_ms = n.clamp(50, 30_000);
        }
        if let Some(b) = patch.get("gridOverlayForVision").and_then(|v| v.as_bool()) {
            cfg.agent.grid_overlay_for_vision = b;
        }
        if let Some(n) = patch.get("screenshotMaxWidth").and_then(|v| v.as_u64()) {
            cfg.agent.screenshot_max_width = (n.clamp(320, 3840)) as u32;
        }
        if let Some(b) = patch.get("uiAutomationForAgent").and_then(|v| v.as_bool()) {
            cfg.agent.ui_automation_for_agent = b;
        }
        if let Some(n) = patch.get("maxAgentsPerSession").and_then(|v| v.as_u64()) {
            cfg.agent.max_agents_per_session = n.clamp(
                1,
                u64::from(crate::desktop::coop::MAX_AGENTS_PER_SESSION_HARD_CAP),
            ) as u32;
        }
        let out = cfg.agent.clone();
        self.save_locked(&cfg);
        out
    }

    pub fn ui_automation_for_agent(&self) -> bool {
        self.inner
            .read()
            .expect("config rwlock")
            .agent
            .ui_automation_for_agent
    }

    pub fn set_ui_automation_for_agent(&self, enabled: bool) -> AgentDefaultsConfig {
        let mut cfg = self.inner.write().expect("config rwlock");
        cfg.agent.ui_automation_for_agent = enabled;
        let out = cfg.agent.clone();
        self.save_locked(&cfg);
        out
    }

    #[cfg(feature = "desktop-engine")]
    pub fn update_provider_config(
        &self,
        provider: ProviderId,
        patch: serde_json::Value,
    ) -> Result<(), String> {
        use crate::types::OpenAICompatAuthStyle;
        if self.is_vault_locked() {
            return Err("Unlock the Security Vault before modifying AI provider settings.".into());
        }
        let mut cfg = self.inner.write().expect("config rwlock");
        match provider {
            ProviderId::Anthropic => {
                let mut next = cfg.providers.anthropic.clone();
                if let Some(k) = patch.get("apiKey").and_then(|v| v.as_str())
                    && k != "__UNCHANGED__"
                {
                    next.api_key = k.to_string();
                }
                if let Some(u) = patch.get("baseUrl").and_then(|v| v.as_str()) {
                    next.base_url = u.to_string();
                }
                if let Some(m) = patch.get("model").and_then(|v| v.as_str()) {
                    next.model = m.to_string();
                }
                if let Some(mt) = patch.get("maxTokens").and_then(|v| v.as_u64()) {
                    next.max_tokens = mt.clamp(64, 32_768) as u32;
                }
                if let Some(tb_val) = patch.get("thinkingBudget") {
                    if tb_val.is_null() {
                        next.thinking_budget = None;
                    } else if let Some(tb) = tb_val.as_u64() {
                        next.thinking_budget = if tb == 0 { None } else { Some(tb as u32) };
                    }
                }
                cfg.providers.anthropic = next;
            }
            ProviderId::OpenAISub => {
                let mut next = cfg.providers.openai_sub.clone();
                if let Some(m) = patch.get("mode").and_then(|v| serde_json::from_value(v.clone()).ok()) {
                    next.mode = m;
                }
                if let Some(m) = patch.get("model").and_then(|v| v.as_str()) {
                    next.model = m.to_string();
                }
                if let Some(k) = patch.get("apiKey").and_then(|v| v.as_str())
                    && k != "__UNCHANGED__"
                {
                    next.api_key = k.to_string();
                }
                if let Some(u) = patch.get("baseUrl").and_then(|v| v.as_str()) {
                    next.base_url = u.to_string();
                }
                if let Some(u) = patch.get("codexBaseUrl").and_then(|v| v.as_str()) {
                    next.codex_base_url = u.to_string();
                }
                if let Some(oauth_val) = patch.get("oauthTokens") {
                    if oauth_val.is_null() {
                        next.oauth_tokens = None;
                    } else if let Ok(tokens) = serde_json::from_value::<OpenAIOAuthTokens>(oauth_val.clone()) {
                        next.oauth_tokens = Some(tokens);
                    }
                }
                if let Some(raw_tok) = patch.get("oauthAccessToken").and_then(|v| v.as_str()) {
                    let trimmed = raw_tok.trim();
                    if !trimmed.is_empty() && trimmed != "__UNCHANGED__" {
                        let meta = extract_openai_account_meta(trimmed, None);
                        next.oauth_tokens = Some(OpenAIOAuthTokens {
                            access_token: trimmed.to_string(),
                            refresh_token: None,
                            id_token: None,
                            account_id: meta.account_id,
                            email: meta.email,
                            plan_type: meta.plan_type,
                            expires_at: meta.expires_at,
                            source: Some("manual-token".to_string()),
                        });
                    }
                }
                cfg.providers.openai_sub = next;
            }
            ProviderId::Gemini => {
                let prev_origin =
                    crate::agent::normalized_url_origin(&cfg.providers.gemini.base_url);
                let mut next = cfg.providers.gemini.clone();
                if let Some(u) = patch.get("baseUrl").and_then(|v| v.as_str()) {
                    next.base_url = crate::agent::providers::gemini::normalize_gemini_base_url(u)?;
                }
                if let Some(m) = patch.get("model").and_then(|v| v.as_str()) {
                    let trimmed = m.trim();
                    if !trimmed.is_empty() {
                        next.model =
                            crate::agent::providers::gemini::validate_gemini_model_id(trimmed)?;
                    }
                }
                let explicit_key = patch
                    .get("apiKey")
                    .and_then(|v| v.as_str())
                    .filter(|k| *k != "__UNCHANGED__");
                let clear_key = patch
                    .get("clearApiKey")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                if clear_key {
                    next.api_key.clear();
                } else if let Some(k) = explicit_key {
                    next.api_key = k.trim().to_string();
                } else {
                    let next_origin = crate::agent::normalized_url_origin(&next.base_url);
                    if prev_origin.is_some() && prev_origin != next_origin {
                        // Never carry an API key across a base URL origin change.
                        next.api_key.clear();
                    }
                }
                if let Some(mt) = patch.get("maxTokens").and_then(|v| v.as_u64()) {
                    next.max_tokens = mt.clamp(256, 65_536) as u32;
                }
                if let Some(tb_val) = patch.get("thinkingBudget") {
                    if tb_val.is_null() {
                        next.thinking_budget = None;
                    } else if let Some(tb) = tb_val.as_u64() {
                        next.thinking_budget = if tb == 0 {
                            None
                        } else {
                            Some(tb.min(32_768) as u32)
                        };
                    }
                }
                cfg.providers.gemini = next;
            }
            ProviderId::OpenAICompat => {
                let prev_origin =
                    crate::agent::normalized_url_origin(&cfg.providers.openai_compat.base_url);
                let mut next = cfg.providers.openai_compat.clone();
                if let Some(p) = patch.get("preset").and_then(|v| v.as_str()) {
                    let clean = p.trim().to_ascii_lowercase();
                    if !clean.is_empty() && clean.len() <= 32 {
                        next.preset = clean;
                    }
                }
                if let Some(u) = patch.get("baseUrl").and_then(|v| v.as_str()) {
                    let trimmed = u.trim();
                    if !trimmed.is_empty() {
                        next.base_url =
                            crate::agent::providers::openai_compat::validate_openai_compat_base_url(
                                trimmed,
                            )?;
                    } else {
                        next.base_url.clear();
                    }
                }
                if let Some(a) = patch
                    .get("authStyle")
                    .and_then(|v| serde_json::from_value::<OpenAICompatAuthStyle>(v.clone()).ok())
                {
                    next.auth_style = a;
                }
                let explicit_key = patch
                    .get("apiKey")
                    .and_then(|v| v.as_str())
                    .filter(|k| *k != "__UNCHANGED__");
                let clear_key = patch
                    .get("clearApiKey")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                if clear_key {
                    next.api_key.clear();
                } else if let Some(k) = explicit_key {
                    next.api_key = k.trim().to_string();
                } else {
                    let next_origin = crate::agent::normalized_url_origin(&next.base_url);
                    if prev_origin.is_some() && prev_origin != next_origin {
                        // Never leak an API key (e.g. OpenRouter) across preset/host origin switches!
                        next.api_key.clear();
                    }
                }
                if let Some(m) = patch.get("model").and_then(|v| v.as_str()) {
                    next.model = m.trim().to_string();
                }
                if let Some(ver_val) = patch.get("apiVersion") {
                    if ver_val.is_null() {
                        next.api_version = None;
                    } else if let Some(v) = ver_val.as_str() {
                        let trimmed = v.trim();
                        if trimmed.is_empty() {
                            next.api_version = None;
                        } else if trimmed.len() <= 64
                            && trimmed
                                .chars()
                                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_'))
                        {
                            next.api_version = Some(trimmed.to_string());
                        } else {
                            return Err(format!("Invalid apiVersion \"{trimmed}\"."));
                        }
                    }
                }
                if let Some(mt) = patch.get("maxTokens").and_then(|v| v.as_u64()) {
                    next.max_tokens = mt.clamp(128, 32_768) as u32;
                }
                if let Some(st) = patch.get("supportsTools").and_then(|v| v.as_bool()) {
                    next.supports_tools = st;
                }
                cfg.providers.openai_compat = next;
            }
            ProviderId::LocalHarness => {
                let mut next = cfg.providers.local_harness.clone();
                if let Some(h) = patch.get("harness").and_then(|v| serde_json::from_value(v.clone()).ok()) {
                    next.harness = h;
                }
                if let Some(b) = patch.get("binaryPath").and_then(|v| v.as_str()) {
                    next.binary_path = b.to_string();
                }
                if let Some(m) = patch.get("mode").and_then(|v| serde_json::from_value(v.clone()).ok()) {
                    next.mode = m;
                }
                // Enforce ToS-compliant MCP-only mode for Antigravity CLI (agy).
                if next.harness.is_mcp_only() {
                    next.mode = HarnessMode::Mcp;
                }
                if let Some(m) = patch.get("model").and_then(|v| v.as_str()) {
                    next.model = m.to_string();
                }
                if let Some(a) = patch.get("extraArgs").and_then(|v| v.as_str()) {
                    next.extra_args = a.to_string();
                }
                if let Some(t) = patch.get("customCommandTemplate").and_then(|v| v.as_str()) {
                    next.custom_command_template = t.to_string();
                }
                if let Some(ms_val) = patch.get("timeoutMs") {
                    if let Some(ms) = ms_val.as_f64() {
                        next.timeout_ms = if ms.is_finite() && ms >= 0.0 {
                            ms.round().min(2_147_000_000.0) as u64
                        } else {
                            120_000
                        };
                    } else {
                        next.timeout_ms = 120_000;
                    }
                }
                cfg.providers.local_harness = next;
            }
            ProviderId::Ollama => {
                let mut next = cfg.providers.ollama.clone();
                if let Some(u) = patch.get("baseUrl").and_then(|v| v.as_str()) {
                    next.base_url = normalize_ollama_base_url(Some(u));
                }
                if let Some(m) = patch.get("model").and_then(|v| v.as_str()) {
                    next.model = m.to_string();
                }
                if let Some(nc) = patch.get("numCtx").and_then(|v| v.as_u64()) {
                    next.num_ctx = nc as u32;
                }
                if let Some(ka) = patch.get("keepAlive").and_then(|v| v.as_str()) {
                    next.keep_alive = ka.to_string();
                }
                cfg.providers.ollama = next;
            }
        }
        self.save_locked(&cfg);
        Ok(())
    }

    pub fn set_openai_oauth_tokens(&self, tokens: Option<OpenAIOAuthTokens>) {
        let mut cfg = self.inner.write().expect("config rwlock");
        if tokens.is_some() {
            cfg.providers.openai_sub.mode = OpenAISubMode::Subscription;
        }
        cfg.providers.openai_sub.oauth_tokens = tokens;
        self.save_locked(&cfg);
    }

    pub fn get_update_preferences(&self) -> UpdatePreferences {
        self.inner.read().expect("config rwlock").updates.clone()
    }

    pub fn set_skipped_update_version(&self, version: Option<String>) -> UpdatePreferences {
        let mut cfg = self.inner.write().expect("config rwlock");
        cfg.updates.skipped_version = version
            .map(|v| v.trim().trim_start_matches(['v', 'V']).to_string())
            .filter(|v| !v.is_empty());
        let out = cfg.updates.clone();
        self.save_locked(&cfg);
        out
    }

    pub fn set_check_updates_on_launch(&self, enabled: bool) -> UpdatePreferences {
        let mut cfg = self.inner.write().expect("config rwlock");
        cfg.updates.check_on_launch = enabled;
        let out = cfg.updates.clone();
        self.save_locked(&cfg);
        out
    }

    pub fn get_ui_preferences(&self) -> UiPreferences {
        self.inner.read().expect("config rwlock").ui.clone()
    }

    pub fn set_show_sandbox(&self, enabled: bool) -> UiPreferences {
        let mut cfg = self.inner.write().expect("config rwlock");
        cfg.ui.show_sandbox = enabled;
        if enabled && !cfg.hosts.iter().any(|h| h.protocol == HostProtocol::Sandbox) {
            let mut sandbox = default_sandbox_host(Utc::now().to_rfc3339());
            if cfg.hosts.iter().any(|h| h.id == sandbox.id) {
                sandbox.id = loop {
                    let candidate = format!("sandbox-{}", random_hex4());
                    if !cfg.hosts.iter().any(|h| h.id == candidate) {
                        break candidate;
                    }
                };
            }
            cfg.hosts.insert(0, sandbox);
        }
        let out = cfg.ui.clone();
        self.save_locked(&cfg);
        drop(cfg);
        self.bump_hosts_revision();
        out
    }

    pub fn set_audio_muted(&self, muted: bool) -> UiPreferences {
        let mut cfg = self.inner.write().expect("config rwlock");
        cfg.ui.audio_muted = muted;
        let out = cfg.ui.clone();
        self.save_locked(&cfg);
        out
    }

    pub fn set_audio_volume_percent(&self, percent: u8) -> UiPreferences {
        let mut cfg = self.inner.write().expect("config rwlock");
        cfg.ui.audio_volume_percent = percent.min(100);
        let out = cfg.ui.clone();
        self.save_locked(&cfg);
        out
    }

    pub fn set_clipboard_auto_sync(&self, enabled: bool) -> UiPreferences {
        let mut cfg = self.inner.write().expect("config rwlock");
        cfg.ui.clipboard_auto_sync = enabled;
        let out = cfg.ui.clone();
        self.save_locked(&cfg);
        out
    }

    pub fn set_show_overlays(&self, enabled: bool) -> UiPreferences {
        let mut cfg = self.inner.write().expect("config rwlock");
        cfg.ui.show_overlays = enabled;
        let out = cfg.ui.clone();
        self.save_locked(&cfg);
        out
    }

    pub fn set_remote_cursor_sync(&self, enabled: bool) -> UiPreferences {
        let mut cfg = self.inner.write().expect("config rwlock");
        cfg.ui.remote_cursor_sync = enabled;
        let out = cfg.ui.clone();
        self.save_locked(&cfg);
        out
    }

    pub fn set_keyboard_grab_escape_chord(
        &self,
        chord: crate::types::KeyboardGrabEscapeChord,
    ) -> UiPreferences {
        let mut cfg = self.inner.write().expect("config rwlock");
        cfg.ui.keyboard_grab_escape_chord = chord;
        let out = cfg.ui.clone();
        self.save_locked(&cfg);
        out
    }

    pub fn set_auto_grab_in_fullscreen(&self, enabled: bool) -> UiPreferences {
        let mut cfg = self.inner.write().expect("config rwlock");
        cfg.ui.auto_grab_in_fullscreen = enabled;
        let out = cfg.ui.clone();
        self.save_locked(&cfg);
        out
    }

    pub fn set_fullscreen_pill_pinned(&self, pinned: bool) -> UiPreferences {
        let mut cfg = self.inner.write().expect("config rwlock");
        cfg.ui.fullscreen_pill_pinned = pinned;
        let out = cfg.ui.clone();
        self.save_locked(&cfg);
        out
    }

    pub fn set_relative_mouse_sensitivity_pct(&self, pct: u16) -> UiPreferences {
        let mut cfg = self.inner.write().expect("config rwlock");
        cfg.ui.relative_mouse_sensitivity_pct = pct.clamp(
            crate::types::RELATIVE_MOUSE_SENSITIVITY_MIN_PCT,
            crate::types::RELATIVE_MOUSE_SENSITIVITY_MAX_PCT,
        );
        let out = cfg.ui.clone();
        self.save_locked(&cfg);
        out
    }

    pub fn set_pinch_gesture_mode(&self, mode: crate::types::PinchGestureMode) -> UiPreferences {
        let mut cfg = self.inner.write().expect("config rwlock");
        cfg.ui.pinch_gesture_mode = mode;
        let out = cfg.ui.clone();
        self.save_locked(&cfg);
        out
    }

    pub fn set_probe_host_reachability(&self, enabled: bool) -> UiPreferences {
        let mut cfg = self.inner.write().expect("config rwlock");
        cfg.ui.probe_host_reachability = enabled;
        let out = cfg.ui.clone();
        self.save_locked(&cfg);
        out
    }

    pub fn set_mission_control_group_by_tag(&self, enabled: bool) -> UiPreferences {
        let mut cfg = self.inner.write().expect("config rwlock");
        cfg.ui.mission_control_group_by_tag = enabled;
        let out = cfg.ui.clone();
        self.save_locked(&cfg);
        out
    }

    pub fn set_language(
        &self,
        language: crate::i18n::LanguagePreference,
    ) -> UiPreferences {
        let normalized = language.normalize_for_runtime(crate::i18n::is_pseudo_locale_allowed());
        let mut cfg = self.inner.write().expect("config rwlock");
        cfg.ui.language = normalized;
        let out = cfg.ui.clone();
        self.save_locked(&cfg);
        out
    }

    pub fn get_global_key_deck(&self) -> Vec<KeyDeckEntry> {
        let cfg = self.inner.read().expect("config rwlock");
        cfg.key_deck.clone().unwrap_or_else(default_global_key_deck)
    }

    pub fn set_global_key_deck(
        &self,
        entries: Vec<KeyDeckEntry>,
    ) -> Result<Vec<KeyDeckEntry>, KeyDeckStoreError> {
        if self.is_vault_locked() {
            return Err(KeyDeckStoreError::VaultLocked(
                "Unlock the Security Vault before modifying Key Deck shortcuts.".into(),
            ));
        }
        let clean = sanitize_key_deck_list_strict(entries).map_err(KeyDeckStoreError::Invalid)?;
        {
            let mut cfg = self.inner.write().expect("config rwlock");
            if self.is_vault_locked() {
                return Err(KeyDeckStoreError::VaultLocked(
                    "Unlock the Security Vault before modifying Key Deck shortcuts.".into(),
                ));
            }
            cfg.key_deck = Some(clean.clone());
            self.save_locked(&cfg);
        }
        self.bump_hosts_revision();
        Ok(clean)
    }

    pub fn reset_global_key_deck(&self) -> Result<Vec<KeyDeckEntry>, KeyDeckStoreError> {
        if self.is_vault_locked() {
            return Err(KeyDeckStoreError::VaultLocked(
                "Unlock the Security Vault before resetting Key Deck shortcuts.".into(),
            ));
        }
        let defaults = default_global_key_deck();
        {
            let mut cfg = self.inner.write().expect("config rwlock");
            if self.is_vault_locked() {
                return Err(KeyDeckStoreError::VaultLocked(
                    "Unlock the Security Vault before resetting Key Deck shortcuts.".into(),
                ));
            }
            cfg.key_deck = None;
            self.save_locked(&cfg);
        }
        self.bump_hosts_revision();
        Ok(defaults)
    }

    pub fn get_host_key_deck(&self, host_id: &str) -> Result<Vec<KeyDeckEntry>, KeyDeckStoreError> {
        let cfg = self.inner.read().expect("config rwlock");
        let host = cfg
            .hosts
            .iter()
            .find(|h| h.id == host_id)
            .ok_or_else(|| KeyDeckStoreError::NotFound(format!("Host not found: {host_id}")))?;
        Ok(host.key_deck.clone().unwrap_or_default())
    }

    pub fn set_host_key_deck(
        &self,
        host_id: &str,
        entries: Vec<KeyDeckEntry>,
    ) -> Result<Vec<KeyDeckEntry>, KeyDeckStoreError> {
        if self.is_vault_locked() {
            return Err(KeyDeckStoreError::VaultLocked(
                "Unlock the Security Vault before modifying host Key Deck shortcuts.".into(),
            ));
        }
        let clean = sanitize_key_deck_list_strict(entries).map_err(KeyDeckStoreError::Invalid)?;
        {
            let mut cfg = self.inner.write().expect("config rwlock");
            if self.is_vault_locked() {
                return Err(KeyDeckStoreError::VaultLocked(
                    "Unlock the Security Vault before modifying host Key Deck shortcuts.".into(),
                ));
            }
            let host = cfg
                .hosts
                .iter_mut()
                .find(|h| h.id == host_id)
                .ok_or_else(|| {
                    KeyDeckStoreError::NotFound(format!("Host not found: {host_id}"))
                })?;
            host.key_deck = (!clean.is_empty()).then_some(clean.clone());
            host.updated_at = Utc::now().to_rfc3339();
            self.save_locked(&cfg);
        }
        self.bump_hosts_revision();
        Ok(clean)
    }

    pub fn get_companion_bridge_config(&self) -> CompanionBridgeConfig {
        self.inner
            .read()
            .expect("config rwlock")
            .companion_bridge
            .clone()
    }

    pub fn get_sanitized_companion_bridge_config(&self) -> SanitizedCompanionBridgeConfig {
        let cb = self.get_companion_bridge_config();
        Self::sanitize_companion_bridge_config(&cb)
    }

    fn sanitize_companion_bridge_config(
        cb: &CompanionBridgeConfig,
    ) -> SanitizedCompanionBridgeConfig {
        let devices: Vec<CompanionDevicePublicInfo> = cb
            .devices
            .iter()
            .map(|d| CompanionDevicePublicInfo {
                id: d.id.clone(),
                label: d.label.clone(),
                token_preview: mask_companion_token_preview(&d.token),
                created_at: d.created_at.clone(),
                last_used_at: d.last_used_at.clone(),
                last_peer_ip: d.last_peer_ip.clone(),
                connected: false,
            })
            .collect();
        SanitizedCompanionBridgeConfig {
            enabled: cb.enabled,
            bind: cb.bind.clone(),
            port: cb.port,
            device_count: devices.len(),
            devices,
        }
    }

    /// Updates Mobile Companion Bridge network/enablement settings (human-only, Vault-gated).
    pub fn set_companion_bridge_settings(
        &self,
        enabled: bool,
        bind: &str,
        port: u16,
    ) -> Result<SanitizedCompanionBridgeConfig, String> {
        if self.is_vault_locked() {
            return Err(
                "Unlock the Security Vault before modifying Mobile Companion Bridge settings."
                    .into(),
            );
        }
        let clean_bind = sanitize_companion_bind_addr(bind)?;
        if port < 1024 {
            return Err("Companion Bridge port must be between 1024 and 65535.".into());
        }
        let mut cfg = self.inner.write().expect("config rwlock");
        if self.is_vault_locked() {
            return Err(
                "Unlock the Security Vault before modifying Mobile Companion Bridge settings."
                    .into(),
            );
        }
        cfg.companion_bridge.enabled = enabled;
        cfg.companion_bridge.bind = clean_bind;
        cfg.companion_bridge.port = port;
        let out = Self::sanitize_companion_bridge_config(&cfg.companion_bridge);
        self.save_locked(&cfg);
        Ok(out)
    }

    /// Mints and seals a new individually revocable Mobile Companion device token (max 16).
    /// Returns the sanitized public metadata plus the one-time plaintext token wrapped in `Zeroizing`.
    pub fn add_companion_device(
        &self,
        label: &str,
    ) -> Result<(CompanionDevicePublicInfo, Zeroizing<String>), String> {
        if self.is_vault_locked() {
            return Err("Unlock the Security Vault before pairing a mobile device.".into());
        }
        let clean_label = sanitize_companion_device_label(label);
        let token = generate_companion_device_token();
        let now = Utc::now().to_rfc3339();

        let mut cfg = self.inner.write().expect("config rwlock");
        if self.is_vault_locked() {
            return Err("Unlock the Security Vault before pairing a mobile device.".into());
        }
        if cfg.companion_bridge.devices.len() >= MAX_COMPANION_DEVICES {
            return Err(format!(
                "Maximum paired mobile devices ({MAX_COMPANION_DEVICES}) reached. Revoke an unused device first."
            ));
        }
        // 32-bit hex device ID with explicit collision check against active devices.
        let mut id = format!("cdev-{}{}", random_hex4(), random_hex4());
        while cfg.companion_bridge.devices.iter().any(|d| d.id == id) {
            id = format!("cdev-{}{}", random_hex4(), random_hex4());
        }
        let entry = CompanionDeviceToken {
            id: id.clone(),
            label: clean_label.clone(),
            token: token.as_str().to_string(),
            created_at: now.clone(),
            last_used_at: None,
            last_peer_ip: None,
        };
        let public = CompanionDevicePublicInfo {
            id,
            label: clean_label,
            token_preview: mask_companion_token_preview(token.as_str()),
            created_at: now,
            last_used_at: None,
            last_peer_ip: None,
            connected: false,
        };
        cfg.companion_bridge.devices.push(entry);
        self.save_locked(&cfg);
        Ok((public, token))
    }

    /// Revokes and deletes a single paired Mobile Companion device token.
    pub fn revoke_companion_device(&self, device_id: &str) -> Result<bool, String> {
        if self.is_vault_locked() {
            return Err("Unlock the Security Vault before revoking a mobile device.".into());
        }
        if !is_valid_companion_device_id(device_id) {
            return Ok(false);
        }
        let mut cfg = self.inner.write().expect("config rwlock");
        if self.is_vault_locked() {
            return Err("Unlock the Security Vault before revoking a mobile device.".into());
        }
        let before = cfg.companion_bridge.devices.len();
        cfg.companion_bridge.devices.retain(|d| d.id != device_id);
        let removed = cfg.companion_bridge.devices.len() != before;
        if removed {
            self.save_locked(&cfg);
        }
        Ok(removed)
    }

    /// Revokes and removes all paired Mobile Companion device tokens.
    pub fn revoke_all_companion_devices(&self) -> Result<usize, String> {
        if self.is_vault_locked() {
            return Err("Unlock the Security Vault before revoking mobile devices.".into());
        }
        let mut cfg = self.inner.write().expect("config rwlock");
        if self.is_vault_locked() {
            return Err("Unlock the Security Vault before revoking mobile devices.".into());
        }
        let count = cfg.companion_bridge.devices.len();
        if count > 0 {
            cfg.companion_bridge.devices.clear();
            self.save_locked(&cfg);
        }
        Ok(count)
    }

    /// Records the latest successful authentication timestamp and peer IP on a paired device.
    pub fn touch_companion_device_usage(&self, device_id: &str, peer_ip: Option<&str>) {
        if self.is_vault_locked() || !is_valid_companion_device_id(device_id) {
            return;
        }
        let mut cfg = self.inner.write().expect("config rwlock");
        if self.is_vault_locked() {
            return;
        }
        if let Some(dev) = cfg
            .companion_bridge
            .devices
            .iter_mut()
            .find(|d| d.id == device_id)
        {
            dev.last_used_at = Some(Utc::now().to_rfc3339());
            if let Some(ip) = peer_ip {
                let clean: String = ip
                    .chars()
                    .filter(|c| c.is_ascii_hexdigit() || matches!(c, '.' | ':'))
                    .take(64)
                    .collect();
                if !clean.is_empty() {
                    dev.last_peer_ip = Some(clean);
                }
            }
            self.save_locked(&cfg);
        }
    }

    /// Returns `(device_id, device_label, plaintext_token)` for all active paired mobile devices.
    /// Fails closed (returns empty `Vec`) whenever the Security Vault is locked.
    pub fn list_active_companion_device_tokens(&self) -> Vec<(String, String, Zeroizing<String>)> {
        if self.is_vault_locked() {
            return Vec::new();
        }
        let cfg = self.inner.read().expect("config rwlock");
        if self.is_vault_locked() {
            return Vec::new();
        }
        cfg.companion_bridge
            .devices
            .iter()
            .filter(|d| !d.token.is_empty() && !crate::store::vault::is_any_sealed(&d.token))
            .map(|d| (d.id.clone(), d.label.clone(), Zeroizing::new(d.token.clone())))
            .collect()
    }

    /// Returns `true` iff the vault is unlocked and `device_id` is still paired and active.
    pub fn is_companion_device_active(&self, device_id: &str) -> bool {
        if self.is_vault_locked() {
            return false;
        }
        let cfg = self.inner.read().expect("config rwlock");
        if self.is_vault_locked() {
            return false;
        }
        cfg.companion_bridge.devices.iter().any(|d| {
            d.id == device_id
                && !d.token.is_empty()
                && !crate::store::vault::is_any_sealed(&d.token)
        })
    }

    pub fn get_sanitized_config(&self) -> SanitizedConfig {
        let c = self.get_config();
        let mask = |s: &str| -> String {
            if s.is_empty() {
                String::new()
            } else if s.chars().count() <= 10 {
                "••••••".into()
            } else {
                let first: String = s.chars().take(6).collect();
                let last: String = s.chars().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect();
                format!("{first}••••{last}")
            }
        };

        let oauth = c.providers.openai_sub.oauth_tokens.as_ref();
        let codex = detect_codex_cli_auth();

        SanitizedConfig {
            agent: c.agent,
            providers: SanitizedProvidersConfig {
                anthropic: SanitizedAnthropicConfig {
                    has_api_key: !c.providers.anthropic.api_key.is_empty(),
                    api_key_preview: mask(&c.providers.anthropic.api_key),
                    base_url: c.providers.anthropic.base_url,
                    model: c.providers.anthropic.model,
                    max_tokens: c.providers.anthropic.max_tokens,
                    thinking_budget: c.providers.anthropic.thinking_budget,
                },
                openai_sub: SanitizedOpenAISubConfig {
                    mode: c.providers.openai_sub.mode,
                    model: c.providers.openai_sub.model,
                    has_api_key: !c.providers.openai_sub.api_key.is_empty(),
                    api_key_preview: mask(&c.providers.openai_sub.api_key),
                    base_url: c.providers.openai_sub.base_url,
                    codex_base_url: c.providers.openai_sub.codex_base_url,
                    oauth_connected: oauth.map(|o| !o.access_token.is_empty()).unwrap_or(false),
                    oauth_account_id: oauth.and_then(|o| o.account_id.clone()),
                    oauth_email: oauth.and_then(|o| o.email.clone()),
                    oauth_plan_type: oauth.and_then(|o| o.plan_type.clone()),
                    oauth_expires_at: oauth.and_then(|o| o.expires_at),
                    oauth_source: oauth.and_then(|o| o.source.clone()),
                    codex_cli_auth_found: codex.found,
                    codex_cli_auth_path: codex.path,
                    codex_cli_email: codex.tokens.as_ref().and_then(|t| t.email.clone()),
                    codex_cli_plan_type: codex.tokens.as_ref().and_then(|t| t.plan_type.clone()),
                },
                gemini: SanitizedGeminiConfig {
                    has_api_key: !c.providers.gemini.api_key.is_empty(),
                    api_key_preview: mask(&c.providers.gemini.api_key),
                    base_url: c.providers.gemini.base_url,
                    model: c.providers.gemini.model,
                    max_tokens: c.providers.gemini.max_tokens,
                    thinking_budget: c.providers.gemini.thinking_budget,
                },
                openai_compat: SanitizedOpenAICompatConfig {
                    preset: c.providers.openai_compat.preset,
                    has_api_key: !c.providers.openai_compat.api_key.is_empty(),
                    api_key_preview: mask(&c.providers.openai_compat.api_key),
                    auth_style: c.providers.openai_compat.auth_style,
                    base_url: c.providers.openai_compat.base_url,
                    model: c.providers.openai_compat.model,
                    api_version: c.providers.openai_compat.api_version,
                    max_tokens: c.providers.openai_compat.max_tokens,
                    supports_tools: c.providers.openai_compat.supports_tools,
                },
                local_harness: c.providers.local_harness,
                ollama: c.providers.ollama,
            },
            updates: c.updates,
            ui: c.ui,
            key_deck: c.key_deck.unwrap_or_else(default_global_key_deck),
            companion_bridge: Self::sanitize_companion_bridge_config(&c.companion_bridge),
        }
    }
}

pub static CONFIG_STORE: LazyLock<ConfigStore> =
    LazyLock::new(|| ConfigStore::new_at(resolve_data_dir()));

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::vault::{DPAPI_PREFIX, PASS_PREFIX};
    use crate::types::SshAuthMethod;

    #[test]
    fn ssh_private_key_pem_is_vault_sealed_masked_preserved_and_wiped_on_lock() {
        let dir = std::env::temp_dir().join(format!(
            "versyxdesk-ssh-pem-vault-{}-{}",
            std::process::id(),
            Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        let _ = fs::create_dir_all(&dir);
        let store = ConfigStore::new_at(dir.clone());

        let fake_pem = "-----BEGIN OPENSSH PRIVATE KEY-----\nDEMO-SECRET-PEM-BODY\n-----END OPENSSH PRIVATE KEY-----";
        let saved = store.upsert_host(UpsertHostInput {
            id: Some("host-ssh-pem".into()),
            name: "Mobile Bastion Target".into(),
            protocol: Some(HostProtocol::Native),
            hostname: "192.0.2.50".into(),
            port: Some(4685),
            ssh_tunnel: Some(SshTunnelConfig {
                enabled: true,
                jump_host: "198.51.100.10".into(),
                jump_port: 22,
                username: "ops".into(),
                auth_method: SshAuthMethod::PrivateKey,
                private_key_path: None,
                private_key_pem: Some(fake_pem.into()),
                key_passphrase: Some("demo-passphrase".into()),
                password: None,
                pinned_host_key_sha256: None,
                use_known_hosts: false,
            }),
            ..Default::default()
        });

        let raw_disk = fs::read_to_string(dir.join("config.json")).unwrap();
        if dpapi_supported() {
            assert!(!raw_disk.contains("DEMO-SECRET-PEM-BODY"));
            assert!(raw_disk.contains(DPAPI_PREFIX));
        }
        let pub_host = ConfigStore::to_public_host(&saved);
        let pub_ssh = pub_host.ssh_tunnel.as_ref().unwrap();
        assert!(pub_ssh.has_private_key_pem);
        assert!(pub_ssh.has_key_passphrase);
        let pub_json = serde_json::to_string(&pub_host).unwrap();
        assert!(!pub_json.contains("DEMO-SECRET-PEM-BODY"));

        // Preserved across __UNCHANGED__ edit on same jump host
        let edited = store.upsert_host(UpsertHostInput {
            id: Some("host-ssh-pem".into()),
            name: "Mobile Bastion Target Renamed".into(),
            protocol: Some(HostProtocol::Native),
            hostname: "192.0.2.50".into(),
            port: Some(4685),
            ssh_tunnel: Some(SshTunnelConfig {
                enabled: true,
                jump_host: "198.51.100.10".into(),
                jump_port: 22,
                username: "ops".into(),
                auth_method: SshAuthMethod::PrivateKey,
                private_key_path: None,
                private_key_pem: Some("__UNCHANGED__".into()),
                key_passphrase: Some("__UNCHANGED__".into()),
                password: None,
                pinned_host_key_sha256: None,
                use_known_hosts: false,
            }),
            ..Default::default()
        });
        assert_eq!(
            edited
                .ssh_tunnel
                .as_ref()
                .unwrap()
                .private_key_pem
                .as_deref(),
            Some(fake_pem)
        );

        // Master passphrase sealing + lock strips PEM from RAM and restores on unlock
        store
            .configure_vault_passphrase("StrongPassphrase!2026", false, Some(15), false)
            .unwrap();
        let pass_disk = fs::read_to_string(dir.join("config.json")).unwrap();
        assert!(!pass_disk.contains("DEMO-SECRET-PEM-BODY"));
        assert!(pass_disk.contains(PASS_PREFIX));

        store.lock_vault().unwrap();
        let locked_host = store.get_host("host-ssh-pem").unwrap();
        assert!(locked_host.ssh_tunnel.unwrap().private_key_pem.is_none());

        store.unlock_vault_with_passphrase("StrongPassphrase!2026").unwrap();
        let unlocked_host = store.get_host("host-ssh-pem").unwrap();
        assert_eq!(
            unlocked_host
                .ssh_tunnel
                .as_ref()
                .unwrap()
                .private_key_pem
                .as_deref(),
            Some(fake_pem)
        );

        // Changing jump host drops previous PEM secret when __UNCHANGED__ is passed
        let moved = store.upsert_host(UpsertHostInput {
            id: Some("host-ssh-pem".into()),
            name: "Moved Bastion".into(),
            protocol: Some(HostProtocol::Native),
            hostname: "192.0.2.50".into(),
            port: Some(4685),
            ssh_tunnel: Some(SshTunnelConfig {
                enabled: true,
                jump_host: "203.0.113.20".into(),
                jump_port: 22,
                username: "ops".into(),
                auth_method: SshAuthMethod::PrivateKey,
                private_key_path: None,
                private_key_pem: Some("__UNCHANGED__".into()),
                key_passphrase: Some("__UNCHANGED__".into()),
                password: None,
                pinned_host_key_sha256: None,
                use_known_hosts: false,
            }),
            ..Default::default()
        });
        assert!(moved.ssh_tunnel.unwrap().private_key_pem.is_none());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn upsert_host_guards_oversized_ssh_pem_and_clears_stale_preserved_unreadable_ssh_keys() {
        let dir = std::env::temp_dir().join(format!(
            "versyxdesk-ssh-pem-guard-{}-{}",
            std::process::id(),
            rand::random::<u32>()
        ));
        let _ = fs::create_dir_all(&dir);
        let store = ConfigStore::new_at(dir.clone());

        // 1. New host with oversized PEM (> 1 MiB) does not store the PEM and still persists cleanly.
        let oversized = "X".repeat(crate::desktop::ssh_tunnel::MAX_SSH_PRIVATE_KEY_BYTES as usize + 1);
        let created = store.upsert_host(UpsertHostInput {
            id: Some("host-oversized-pem".into()),
            name: "Oversized New Host".into(),
            protocol: Some(HostProtocol::Native),
            hostname: "192.0.2.60".into(),
            port: Some(4685),
            ssh_tunnel: Some(SshTunnelConfig {
                enabled: true,
                jump_host: "198.51.100.20".into(),
                jump_port: 22,
                username: "ops".into(),
                auth_method: SshAuthMethod::PrivateKey,
                private_key_path: None,
                private_key_pem: Some(oversized.clone()),
                key_passphrase: None,
                password: None,
                pinned_host_key_sha256: None,
                use_known_hosts: false,
            }),
            ..Default::default()
        });
        assert!(created.ssh_tunnel.as_ref().unwrap().private_key_pem.is_none());
        let saved_disk = fs::read_to_string(dir.join("config.json")).expect("config.json saved");
        assert!(saved_disk.contains("host-oversized-pem"));

        // 2. Existing host with valid PEM rejects oversized update while keeping valid PEM intact.
        let valid_pem = "-----BEGIN OPENSSH PRIVATE KEY-----\nDEMO-VALID-PEM\n-----END OPENSSH PRIVATE KEY-----";
        let with_valid = store.upsert_host(UpsertHostInput {
            id: Some("host-oversized-pem".into()),
            name: "Valid PEM Host".into(),
            protocol: Some(HostProtocol::Native),
            hostname: "192.0.2.60".into(),
            port: Some(4685),
            ssh_tunnel: Some(SshTunnelConfig {
                enabled: true,
                jump_host: "198.51.100.20".into(),
                jump_port: 22,
                username: "ops".into(),
                auth_method: SshAuthMethod::PrivateKey,
                private_key_path: None,
                private_key_pem: Some(valid_pem.into()),
                key_passphrase: None,
                password: None,
                pinned_host_key_sha256: None,
                use_known_hosts: false,
            }),
            ..Default::default()
        });
        assert_eq!(
            with_valid
                .ssh_tunnel
                .as_ref()
                .unwrap()
                .private_key_pem
                .as_deref(),
            Some(valid_pem)
        );

        let after_bad_update = store.upsert_host(UpsertHostInput {
            id: Some("host-oversized-pem".into()),
            name: "Still Valid PEM Host".into(),
            protocol: Some(HostProtocol::Native),
            hostname: "192.0.2.60".into(),
            port: Some(4685),
            ssh_tunnel: Some(SshTunnelConfig {
                enabled: true,
                jump_host: "198.51.100.20".into(),
                jump_port: 22,
                username: "ops".into(),
                auth_method: SshAuthMethod::PrivateKey,
                private_key_path: None,
                private_key_pem: Some(oversized),
                key_passphrase: None,
                password: None,
                pinned_host_key_sha256: None,
                use_known_hosts: false,
            }),
            ..Default::default()
        });
        assert_eq!(
            after_bad_update
                .ssh_tunnel
                .as_ref()
                .unwrap()
                .private_key_pem
                .as_deref(),
            Some(valid_pem)
        );
        let saved_disk2 = fs::read_to_string(dir.join("config.json")).expect("config.json updated");
        assert!(saved_disk2.contains("Still Valid PEM Host"));

        // 3. Explicit clear (`Some("")`) removes stale preserved_unreadable SSH secret key from disk.
        {
            let mut vstate = store.vault_state.write().unwrap();
            vstate.preserved_unreadable.insert(
                "host:host-oversized-pem:ssh_password".into(),
                "vxd-dpapi-v1:STALE-PW-BLOB".into(),
            );
            vstate.preserved_unreadable.insert(
                "host:host-oversized-pem:ssh_key_passphrase".into(),
                "vxd-dpapi-v1:STALE-KP-BLOB".into(),
            );
            vstate.preserved_unreadable.insert(
                "host:host-oversized-pem:ssh_private_key_pem".into(),
                "vxd-dpapi-v1:STALE-PEM-BLOB".into(),
            );
        }
        store.upsert_host(UpsertHostInput {
            id: Some("host-oversized-pem".into()),
            name: "Clear Explicit Password".into(),
            protocol: Some(HostProtocol::Native),
            hostname: "192.0.2.60".into(),
            port: Some(4685),
            ssh_tunnel: Some(SshTunnelConfig {
                enabled: true,
                jump_host: "198.51.100.20".into(),
                jump_port: 22,
                username: "ops".into(),
                auth_method: SshAuthMethod::PrivateKey,
                private_key_path: None,
                private_key_pem: Some(String::new()),
                key_passphrase: Some("__UNCHANGED__".into()),
                password: Some(String::new()),
                pinned_host_key_sha256: None,
                use_known_hosts: false,
            }),
            ..Default::default()
        });
        let disk_after_clear = fs::read_to_string(dir.join("config.json")).unwrap();
        assert!(!disk_after_clear.contains("STALE-PW-BLOB"));
        assert!(!disk_after_clear.contains("STALE-PEM-BLOB"));
        assert!(
            disk_after_clear.contains("STALE-KP-BLOB"),
            "untouched __UNCHANGED__ unreadable blob should remain preserved on same jump host"
        );

        // 4. Changing jump host removes all remaining stale preserved_unreadable ssh_* blobs.
        store.upsert_host(UpsertHostInput {
            id: Some("host-oversized-pem".into()),
            name: "Moved Jump Host".into(),
            protocol: Some(HostProtocol::Native),
            hostname: "192.0.2.60".into(),
            port: Some(4685),
            ssh_tunnel: Some(SshTunnelConfig {
                enabled: true,
                jump_host: "203.0.113.99".into(),
                jump_port: 22,
                username: "ops".into(),
                auth_method: SshAuthMethod::PrivateKey,
                private_key_path: None,
                private_key_pem: Some("__UNCHANGED__".into()),
                key_passphrase: Some("__UNCHANGED__".into()),
                password: Some("__UNCHANGED__".into()),
                pinned_host_key_sha256: None,
                use_known_hosts: false,
            }),
            ..Default::default()
        });
        let disk_after_move = fs::read_to_string(dir.join("config.json")).unwrap();
        assert!(!disk_after_move.contains("STALE-KP-BLOB"));

        let _ = fs::remove_dir_all(&dir);
    }
}
