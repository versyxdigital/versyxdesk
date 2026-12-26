//! Opt-in Remote File Browser & Paginated Recursive Folder Walker (`0x3D`/`0x4B`) for `versyxdesk-host`.
//!
//! Security & OS Hygiene Guarantees:
//! - Strictly runs on blocking worker threads under `ActiveUserImpersonationGuard` (never as
//!   `NT AUTHORITY\SYSTEM` when browsing arbitrary directories).
//! - Rejects UNC paths, Windows device namespaces, relative traversals, wildcards, and all
//!   symlinks/NTFS junctions/non-Cloud-Files reparse points across every traversed component.
//! - Protects Windows drive roots, OS system directories (`C:\Windows`, `C:\Program Files*`,
//!   `C:\ProgramData`, `C:\Users`), and the active user's profile root from `Rename` / `Delete`.
//! - `Delete` only removes a single regular non-reparse file or an **empty** directory.
//! - `WalkFolder` with `base_dir: None` walks subfolders inside `VersyxDesk Transfers` whenever
//!   `allow_files` is enabled; all other operations strictly require opt-in `allow_file_browser`
//!   + `allow_files` + Owner scope (never `AiAgent`).

use crate::desktop_switch::{
    ActiveUserImpersonationGuard, resolve_interactive_user_profile_dir,
    resolve_interactive_user_quick_places,
};
use std::fs;
use std::path::{Path, PathBuf};
use versyxdesk_core::desktop::native_proto::{
    FileBrowserOp, FileBrowserRequestPayload, FileBrowserResponsePayload, MAX_BROWSE_ENTRIES,
    MAX_CHUNKED_FILE_BYTES, MAX_RELATIVE_PATH_DEPTH, MAX_WALK_FOLDER_FILES,
    MAX_WALK_FOLDER_PAGE_ENTRIES, MAX_WALK_FOLDER_TOTAL_BYTES, RemoteBrowseEntry,
    RemoteBrowseRoot, RemoteBrowseRootKind, RemoteWalkFileEntry, is_disallowed_reparse_path,
    is_reserved_transfer_temp_name, sanitize_remote_browse_path,
    validate_dir_chain_no_disallowed_reparse, validate_strict_windows_segment,
};

const MAX_BROWSE_SCAN_ENTRIES: usize = 8_192;
const MAX_WALK_DIRS: usize = 4_096;

fn is_reserved_temp_name(name: &str) -> bool {
    is_reserved_transfer_temp_name(name)
}

/// Renames `src` to `dst` within the same parent folder without overwriting an existing target.
/// Uses Win32 `MoveFileExW(..., MOVE_FILE_FLAGS(0))` (without `MOVEFILE_REPLACE_EXISTING`) on
/// Windows so concurrent destination creation fails atomically with `AlreadyExists` for both files
/// and directories.
fn rename_no_replace(src: &Path, dst: &Path) -> std::io::Result<()> {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, ERROR_FILE_EXISTS};
        use windows::Win32::Storage::FileSystem::{MOVE_FILE_FLAGS, MoveFileExW};
        use windows::core::PCWSTR;

        let src_wide: Vec<u16> = src
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let dst_wide: Vec<u16> = dst
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        unsafe {
            match MoveFileExW(
                PCWSTR(src_wide.as_ptr()),
                PCWSTR(dst_wide.as_ptr()),
                MOVE_FILE_FLAGS(0),
            ) {
                Ok(()) => Ok(()),
                Err(e) => {
                    let code = e.code().0 as u32 & 0xFFFF;
                    if code == ERROR_ALREADY_EXISTS.0 || code == ERROR_FILE_EXISTS.0 {
                        Err(std::io::Error::new(
                            std::io::ErrorKind::AlreadyExists,
                            "Destination already exists",
                        ))
                    } else {
                        Err(std::io::Error::other(format!("MoveFileExW failed: {e}")))
                    }
                }
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        if fs::symlink_metadata(dst).is_ok() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                "Destination already exists",
            ));
        }
        fs::rename(src, dst)
    }
}

/// Preflights that an interactive Windows user is signed in without holding thread impersonation
/// across subsequent `WTSQueryUserToken` calls (which require the `SYSTEM` process token).
fn ensure_interactive_user_signed_in() -> Result<(), String> {
    let _guard = ActiveUserImpersonationGuard::enter_for_interactive_user()?;
    Ok(())
}

/// Resolves the canonical lowercase profile root of the active interactive user BEFORE entering
/// thread impersonation so `WTSQueryUserToken` succeeds under `SYSTEM` service mode.
fn resolve_canonical_user_profile_lower() -> Option<String> {
    let raw = resolve_interactive_user_profile_dir()?;
    let resolved = fs::canonicalize(&raw).unwrap_or(raw);
    let norm = strip_verbatim_prefix(&resolved)
        .trim_end_matches('\\')
        .to_lowercase();
    (!norm.is_empty()).then_some(norm)
}

/// Strips Windows verbatim `\\?\` prefix from canonicalized paths before placing them in
/// wire payloads (`sanitize_remote_browse_path` intentionally rejects `\\?\` namespaces).
pub fn strip_verbatim_prefix(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('/', "\\");
    let stripped = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    if stripped.len() == 2 && stripped.as_bytes()[1] == b':' {
        format!("{stripped}\\")
    } else if stripped.len() > 3 {
        stripped.trim_end_matches('\\').to_string()
    } else {
        stripped.to_string()
    }
}

/// Computes the parent Windows path (`C:\Users\Demo` -> `Some(C:\Users)`, `C:\Users` -> `Some(C:\)`,
/// `C:\` -> `None`).
pub fn parent_browse_path(normalized: &str) -> Option<String> {
    if normalized.len() <= 3 {
        return None;
    }
    let trimmed = normalized.trim_end_matches('\\');
    let idx = trimmed.rfind('\\')?;
    if idx <= 2 {
        Some(format!("{}\\", &trimmed[..2]))
    } else {
        Some(trimmed[..idx].to_string())
    }
}

/// Returns `true` if `normalized` refers to a drive root, core Windows OS folder, or active
/// user's profile root that must never be deleted or renamed remotely.
#[cfg(test)]
pub fn is_protected_system_path(normalized: &str) -> bool {
    let profile_lower = resolve_canonical_user_profile_lower();
    is_protected_system_path_with_profile(normalized, profile_lower.as_deref())
}

fn is_protected_system_path_with_profile(normalized: &str, profile_lower: Option<&str>) -> bool {
    let lower = normalized.trim_end_matches('\\').to_lowercase();
    if lower.len() <= 2 {
        // Drive root (`C:` / `C:\`)
        return true;
    }
    if lower.len() >= 3 && lower.as_bytes()[1] == b':' && lower.as_bytes()[2] == b'\\' {
        let tail = &lower[3..];
        if matches!(
            tail,
            "windows"
                | "windows\\system32"
                | "windows\\syswow64"
                | "program files"
                | "program files (x86)"
                | "programdata"
                | "users"
                | "users\\public"
                | "programdata\\versyxdesk-host"
        ) || tail.starts_with("programdata\\versyxdesk-host\\")
        {
            return true;
        }
    }
    if let Some(prof_lower) = profile_lower
        && !prof_lower.is_empty()
        && lower == prof_lower
    {
        return true;
    }
    false
}

/// Enumerates local fixed & removable Windows drive roots (`C:\`, `D:\`, ...) without blocking
/// on offline network shares.
fn list_local_drive_roots() -> Vec<RemoteBrowseRoot> {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
        use windows::core::PCWSTR;

        const DRIVE_REMOVABLE: u32 = 2;
        const DRIVE_FIXED: u32 = 3;

        let mask = unsafe { GetLogicalDrives() };
        let mut out = Vec::new();
        for bit in 0..26u32 {
            if (mask & (1u32 << bit)) == 0 {
                continue;
            }
            let letter = (b'A' + bit as u8) as char;
            let root = format!("{letter}:\\");
            let wide: Vec<u16> = root.encode_utf16().chain(std::iter::once(0)).collect();
            let dtype = unsafe { GetDriveTypeW(PCWSTR(wide.as_ptr())) };
            if dtype == DRIVE_FIXED || dtype == DRIVE_REMOVABLE {
                out.push(RemoteBrowseRoot {
                    label: format!("Local Disk ({letter}:)"),
                    path: root,
                    kind: RemoteBrowseRootKind::Drive,
                });
            }
        }
        out
    }
    #[cfg(not(target_os = "windows"))]
    {
        Vec::new()
    }
}

/// Executes a validated `0x3D FileBrowserRequest` synchronously on a blocking worker thread.
pub fn execute_file_browser_request(
    req: FileBrowserRequestPayload,
    transfers_dir: &Path,
    allow_files: bool,
    allow_file_browser: bool,
) -> FileBrowserResponsePayload {
    let request_id = req.request_id;
    let err_resp = |allowed: bool, msg: String| FileBrowserResponsePayload {
        request_id,
        ok: false,
        allowed,
        error: Some(msg),
        ..Default::default()
    };

    if !allow_files {
        return err_resp(false, "File transfers are disabled by the host.".into());
    }

    let requires_full_browser = !matches!(
        req.op,
        FileBrowserOp::WalkFolder { base_dir: None, .. }
    );
    if requires_full_browser && !allow_file_browser {
        return err_resp(
            false,
            "Remote File Browser is disabled on the host. Enable it in Host Card Settings.".into(),
        );
    }

    match req.op {
        FileBrowserOp::ListRoots => {
            // Preflight that an interactive user is signed in, then revert impersonation before
            // calling `resolve_interactive_user_quick_places()` (which invokes `WTSQueryUserToken`).
            if let Err(err) = ensure_interactive_user_signed_in() {
                return err_resp(allow_file_browser, err);
            }
            let mut roots: Vec<RemoteBrowseRoot> = Vec::new();
            let transfers_norm = strip_verbatim_prefix(transfers_dir);
            if let Ok(clean) = sanitize_remote_browse_path(&transfers_norm) {
                roots.push(RemoteBrowseRoot {
                    label: "VersyxDesk Transfers".to_string(),
                    path: clean,
                    kind: RemoteBrowseRootKind::Transfers,
                });
            }
            for (label, path, kind) in resolve_interactive_user_quick_places() {
                let norm = strip_verbatim_prefix(&path);
                if let Ok(clean) = sanitize_remote_browse_path(&norm)
                    && !roots.iter().any(|r| r.path.eq_ignore_ascii_case(&clean))
                {
                    roots.push(RemoteBrowseRoot {
                        label,
                        path: clean,
                        kind,
                    });
                }
            }
            for drive in list_local_drive_roots() {
                if !roots.iter().any(|r| r.path.eq_ignore_ascii_case(&drive.path)) {
                    roots.push(drive);
                }
            }
            FileBrowserResponsePayload {
                request_id,
                ok: true,
                allowed: allow_file_browser,
                roots,
                ..Default::default()
            }
            .sanitized()
        }
        FileBrowserOp::ListDir { path } => {
            let _imp = match ActiveUserImpersonationGuard::enter_for_interactive_user() {
                Ok(g) => g,
                Err(err) => return err_resp(allow_file_browser, err),
            };
            let target = PathBuf::from(&path);
            if let Err(err) = validate_dir_chain_no_disallowed_reparse(&target) {
                return err_resp(allow_file_browser, err);
            }
            let canon = match fs::canonicalize(&target) {
                Ok(c) => c,
                Err(e) => {
                    return err_resp(
                        allow_file_browser,
                        format!("Failed opening directory '{path}': {e}"),
                    );
                }
            };
            let current_clean = match sanitize_remote_browse_path(&strip_verbatim_prefix(&canon)) {
                Ok(c) => c,
                Err(e) => return err_resp(allow_file_browser, e),
            };
            let read_dir = match fs::read_dir(&canon) {
                Ok(rd) => rd,
                Err(e) => {
                    return err_resp(
                        allow_file_browser,
                        format!("Access denied or unreadable directory '{current_clean}': {e}"),
                    );
                }
            };
            let mut entries: Vec<RemoteBrowseEntry> = Vec::new();
            let mut truncated = false;
            let mut scanned: usize = 0;
            for item in read_dir.flatten() {
                scanned += 1;
                if scanned > MAX_BROWSE_SCAN_ENTRIES {
                    truncated = true;
                    break;
                }
                let raw_name = item.file_name().to_string_lossy().to_string();
                if is_reserved_temp_name(&raw_name) {
                    continue;
                }
                let Ok(clean_name) = validate_strict_windows_segment(&raw_name) else {
                    continue;
                };
                let entry_path = item.path();
                let Ok(meta) = fs::symlink_metadata(&entry_path) else {
                    continue;
                };
                let is_reparse = is_disallowed_reparse_path(&entry_path).unwrap_or(true);
                let is_dir = meta.is_dir();
                let size = if is_dir { 0 } else { meta.len() };
                let modified_ms = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_millis().min(i64::MAX as u128) as i64)
                    .unwrap_or(0);
                entries.push(RemoteBrowseEntry {
                    name: clean_name,
                    is_dir,
                    size,
                    modified_ms,
                    readonly: meta.permissions().readonly(),
                    is_reparse,
                });
            }
            entries.sort_by(|a, b| {
                b.is_dir
                    .cmp(&a.is_dir)
                    .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                    .then_with(|| a.name.cmp(&b.name))
            });
            if entries.len() > MAX_BROWSE_ENTRIES {
                entries.truncate(MAX_BROWSE_ENTRIES);
                truncated = true;
            }
            let parent_path = parent_browse_path(&current_clean);
            FileBrowserResponsePayload {
                request_id,
                ok: true,
                allowed: allow_file_browser,
                current_path: Some(current_clean),
                parent_path,
                entries,
                truncated,
                ..Default::default()
            }
            .sanitized()
        }
        FileBrowserOp::WalkFolder {
            base_dir,
            folder_name,
            cursor,
            max_entries,
        } => {
            let (base_path, _imp) = if let Some(ref b) = base_dir {
                match ActiveUserImpersonationGuard::enter_for_interactive_user() {
                    Ok(g) => (PathBuf::from(b), g),
                    Err(err) => return err_resp(allow_file_browser, err),
                }
            } else {
                match ActiveUserImpersonationGuard::enter_for_transfers_dir(transfers_dir) {
                    Ok(g) => (transfers_dir.to_path_buf(), g),
                    Err(err) => return err_resp(allow_file_browser, err),
                }
            };
            match walk_host_folder(&base_path, &folder_name, cursor, max_entries) {
                Ok(walk) => FileBrowserResponsePayload {
                    request_id,
                    ok: true,
                    allowed: allow_file_browser,
                    current_path: Some(walk.base_display),
                    walk_files: walk.files,
                    walk_empty_dirs: walk.empty_dirs,
                    walk_cursor: Some(cursor),
                    next_cursor: walk.next_cursor,
                    total_walk_bytes: walk.total_bytes,
                    truncated: walk.truncated,
                    ..Default::default()
                }
                .sanitized(),
                Err(err) => err_resp(allow_file_browser, err),
            }
        }
        FileBrowserOp::CreateDir { parent_path, name } => {
            if is_reserved_temp_name(&name) {
                return err_resp(
                    allow_file_browser,
                    "Reserved temporary transfer prefix is not permitted.".into(),
                );
            }
            let _imp = match ActiveUserImpersonationGuard::enter_for_interactive_user() {
                Ok(g) => g,
                Err(err) => return err_resp(allow_file_browser, err),
            };
            let parent = PathBuf::from(&parent_path);
            if let Err(err) = validate_dir_chain_no_disallowed_reparse(&parent) {
                return err_resp(allow_file_browser, err);
            }
            let canon_parent = match fs::canonicalize(&parent) {
                Ok(c) => c,
                Err(e) => {
                    return err_resp(
                        allow_file_browser,
                        format!("Parent folder does not exist: {e}"),
                    );
                }
            };
            let target = canon_parent.join(&name);
            if fs::symlink_metadata(&target).is_ok() {
                return err_resp(
                    allow_file_browser,
                    format!("'{name}' already exists in this folder."),
                );
            }
            if let Err(e) = fs::create_dir(&target) {
                return err_resp(
                    allow_file_browser,
                    format!("Failed creating folder '{name}': {e}"),
                );
            }
            FileBrowserResponsePayload {
                request_id,
                ok: true,
                allowed: allow_file_browser,
                current_path: Some(strip_verbatim_prefix(&canon_parent)),
                message: Some(format!("Created folder \"{name}\".")),
                ..Default::default()
            }
            .sanitized()
        }
        FileBrowserOp::Rename { path, new_name } => {
            if is_reserved_temp_name(&new_name) {
                return err_resp(
                    allow_file_browser,
                    "Reserved temporary transfer prefix is not permitted.".into(),
                );
            }
            // Resolve active user profile BEFORE impersonation so WTSQueryUserToken succeeds under SYSTEM.
            let profile_lower = resolve_canonical_user_profile_lower();
            if is_protected_system_path_with_profile(&path, profile_lower.as_deref()) {
                return err_resp(
                    allow_file_browser,
                    "Refusing to rename a protected Windows system or profile directory.".into(),
                );
            }
            let _imp = match ActiveUserImpersonationGuard::enter_for_interactive_user() {
                Ok(g) => g,
                Err(err) => return err_resp(allow_file_browser, err),
            };
            let src = PathBuf::from(&path);
            let Some(parent) = src.parent() else {
                return err_resp(allow_file_browser, "Cannot rename a drive root.".into());
            };
            if let Err(err) = validate_dir_chain_no_disallowed_reparse(parent) {
                return err_resp(allow_file_browser, err);
            }
            let canon_parent = match fs::canonicalize(parent) {
                Ok(c) => c,
                Err(e) => return err_resp(allow_file_browser, format!("Invalid parent folder: {e}")),
            };
            let Some(src_leaf) = src.file_name() else {
                return err_resp(allow_file_browser, "Invalid source path.".into());
            };
            if is_reserved_temp_name(&src_leaf.to_string_lossy()) {
                return err_resp(
                    allow_file_browser,
                    "Reserved temporary transfer file cannot be renamed.".into(),
                );
            }
            let canon_src = canon_parent.join(src_leaf);
            if is_disallowed_reparse_path(&canon_src).unwrap_or(true) {
                return err_resp(
                    allow_file_browser,
                    "Refusing to rename a symlink, NTFS junction, or missing path.".into(),
                );
            }
            // Fail closed if final canonicalization fails so 8.3 short-name canonical protection
            // can never silently degrade on protected Windows system, profile, or staging entries.
            let canonical_src = match fs::canonicalize(&canon_src) {
                Ok(c) => c,
                Err(e) => {
                    return err_resp(
                        allow_file_browser,
                        format!("Failed resolving canonical path for rename: {e}"),
                    );
                }
            };
            if canonical_src
                .file_name()
                .is_some_and(|n| is_reserved_temp_name(&n.to_string_lossy()))
            {
                return err_resp(
                    allow_file_browser,
                    "Reserved temporary transfer file cannot be renamed.".into(),
                );
            }
            let canonical_target_norm = strip_verbatim_prefix(&canonical_src);
            if is_protected_system_path_with_profile(
                &canonical_target_norm,
                profile_lower.as_deref(),
            ) {
                return err_resp(
                    allow_file_browser,
                    "Refusing to rename a protected Windows system or profile directory.".into(),
                );
            }
            let dst = canon_parent.join(&new_name);
            if fs::symlink_metadata(&dst).is_ok() {
                return err_resp(
                    allow_file_browser,
                    format!("Target '{new_name}' already exists."),
                );
            }
            if let Err(e) = rename_no_replace(&canon_src, &dst) {
                if e.kind() == std::io::ErrorKind::AlreadyExists {
                    return err_resp(
                        allow_file_browser,
                        format!("Target '{new_name}' already exists."),
                    );
                }
                return err_resp(allow_file_browser, format!("Rename failed: {e}"));
            }
            FileBrowserResponsePayload {
                request_id,
                ok: true,
                allowed: allow_file_browser,
                current_path: Some(strip_verbatim_prefix(&canon_parent)),
                message: Some(format!("Renamed to \"{new_name}\".")),
                ..Default::default()
            }
            .sanitized()
        }
        FileBrowserOp::Delete { path } => {
            // Resolve active user profile BEFORE impersonation so WTSQueryUserToken succeeds under SYSTEM.
            let profile_lower = resolve_canonical_user_profile_lower();
            if is_protected_system_path_with_profile(&path, profile_lower.as_deref()) {
                return err_resp(
                    allow_file_browser,
                    "Refusing to delete a protected Windows system or profile directory.".into(),
                );
            }
            let _imp = match ActiveUserImpersonationGuard::enter_for_interactive_user() {
                Ok(g) => g,
                Err(err) => return err_resp(allow_file_browser, err),
            };
            let target = PathBuf::from(&path);
            let Some(parent) = target.parent() else {
                return err_resp(allow_file_browser, "Cannot delete a drive root.".into());
            };
            if let Err(err) = validate_dir_chain_no_disallowed_reparse(parent) {
                return err_resp(allow_file_browser, err);
            }
            let canon_parent = match fs::canonicalize(parent) {
                Ok(c) => c,
                Err(e) => return err_resp(allow_file_browser, format!("Invalid parent folder: {e}")),
            };
            let Some(target_leaf) = target.file_name() else {
                return err_resp(allow_file_browser, "Invalid target path.".into());
            };
            if is_reserved_temp_name(&target_leaf.to_string_lossy()) {
                return err_resp(
                    allow_file_browser,
                    "Reserved temporary transfer file cannot be deleted via file browser.".into(),
                );
            }
            let canon_target = canon_parent.join(target_leaf);
            if is_disallowed_reparse_path(&canon_target).unwrap_or(true) {
                return err_resp(
                    allow_file_browser,
                    "Refusing to delete a symlink, NTFS junction, or missing path.".into(),
                );
            }
            // Fail closed if final canonicalization fails so 8.3 short-name canonical protection
            // can never silently degrade on protected Windows system, profile, or staging entries.
            let canonical_target = match fs::canonicalize(&canon_target) {
                Ok(c) => c,
                Err(e) => {
                    return err_resp(
                        allow_file_browser,
                        format!("Failed resolving canonical path for delete: {e}"),
                    );
                }
            };
            if canonical_target
                .file_name()
                .is_some_and(|n| is_reserved_temp_name(&n.to_string_lossy()))
            {
                return err_resp(
                    allow_file_browser,
                    "Reserved temporary transfer file cannot be deleted via file browser.".into(),
                );
            }
            let canonical_target_norm = strip_verbatim_prefix(&canonical_target);
            if is_protected_system_path_with_profile(
                &canonical_target_norm,
                profile_lower.as_deref(),
            ) {
                return err_resp(
                    allow_file_browser,
                    "Refusing to delete a protected Windows system or profile directory.".into(),
                );
            }
            let meta = match fs::symlink_metadata(&canon_target) {
                Ok(m) => m,
                Err(e) => return err_resp(allow_file_browser, format!("Path not found: {e}")),
            };
            let leaf_label = target_leaf.to_string_lossy().to_string();
            if meta.is_file() {
                if let Err(e) = fs::remove_file(&canon_target) {
                    return err_resp(allow_file_browser, format!("Failed deleting file: {e}"));
                }
            } else if meta.is_dir() {
                // Intentionally non-recursive: only deletes empty folders to avoid catastrophic wipes.
                if let Err(e) = fs::remove_dir(&canon_target) {
                    return err_resp(
                        allow_file_browser,
                        format!("Only empty folders can be deleted remotely ({e})."),
                    );
                }
            } else {
                return err_resp(
                    allow_file_browser,
                    "Target is neither a regular file nor an empty folder.".into(),
                );
            }
            FileBrowserResponsePayload {
                request_id,
                ok: true,
                allowed: allow_file_browser,
                current_path: Some(strip_verbatim_prefix(&canon_parent)),
                message: Some(format!("Deleted \"{leaf_label}\".")),
                ..Default::default()
            }
            .sanitized()
        }
    }
}

struct WalkFolderPage {
    base_display: String,
    files: Vec<RemoteWalkFileEntry>,
    empty_dirs: Vec<String>,
    next_cursor: Option<u32>,
    total_bytes: u64,
    truncated: bool,
}

fn walk_host_folder(
    base_dir: &Path,
    folder_name: &str,
    cursor: u32,
    max_entries: u16,
) -> Result<WalkFolderPage, String> {
    let clean_folder = validate_strict_windows_segment(folder_name)?;
    if is_reserved_temp_name(&clean_folder) {
        return Err("Reserved temporary transfer folder prefix is not permitted.".into());
    }
    validate_dir_chain_no_disallowed_reparse(base_dir)?;
    let canon_base = fs::canonicalize(base_dir)
        .map_err(|e| format!("Base directory does not exist on host: {e}"))?;
    let root_folder = canon_base.join(&clean_folder);
    if is_disallowed_reparse_path(&root_folder)
        .map_err(|_| format!("Folder '{clean_folder}' was not found."))?
    {
        return Err("Refusing to traverse symlink, junction, or disallowed reparse folder.".into());
    }
    let root_meta = fs::symlink_metadata(&root_folder)
        .map_err(|_| format!("Folder '{clean_folder}' was not found."))?;
    if !root_meta.is_dir() {
        return Err(format!("'{clean_folder}' is not a folder."));
    }
    let canon_root = fs::canonicalize(&root_folder)
        .map_err(|e| format!("Failed resolving canonical folder path: {e}"))?;
    if canon_root
        .file_name()
        .is_some_and(|n| is_reserved_temp_name(&n.to_string_lossy()))
    {
        return Err("Reserved temporary transfer folder prefix is not permitted.".into());
    }

    let mut all_files: Vec<RemoteWalkFileEntry> = Vec::new();
    let mut empty_dirs: Vec<String> = Vec::new();
    let mut total_bytes: u64 = 0;
    let mut truncated = false;

    // Iterative deterministic DFS stack: `(abs_path, rel_segments)`, bounded by `MAX_WALK_DIRS`,
    // `MAX_WALK_FOLDER_FILES`, and `MAX_WALK_FOLDER_TOTAL_BYTES`.
    let mut stack: Vec<(PathBuf, Vec<String>)> = vec![(root_folder, vec![clean_folder])];
    let mut visited_dirs: usize = 0;

    'walk: while let Some((dir_path, rel_segs)) = stack.pop() {
        if visited_dirs >= MAX_WALK_DIRS {
            truncated = true;
            break 'walk;
        }
        visited_dirs += 1;
        let Ok(read_dir) = fs::read_dir(&dir_path) else {
            continue;
        };
        let mut children: Vec<(String, PathBuf, fs::Metadata)> = Vec::new();
        for entry in read_dir.flatten() {
            let raw_name = entry.file_name().to_string_lossy().to_string();
            if is_reserved_temp_name(&raw_name) {
                continue;
            }
            let Ok(clean) = validate_strict_windows_segment(&raw_name) else {
                continue;
            };
            let child_path = entry.path();
            if is_disallowed_reparse_path(&child_path).unwrap_or(true) {
                continue;
            }
            let Ok(meta) = fs::symlink_metadata(&child_path) else {
                continue;
            };
            children.push((clean, child_path, meta));
        }
        // Sort ascending by lowercase name for deterministic pagination across cursors.
        children.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()).then_with(|| a.0.cmp(&b.0)));

        if children.is_empty() {
            if empty_dirs.len() < MAX_WALK_FOLDER_PAGE_ENTRIES {
                empty_dirs.push(rel_segs.join("/"));
            } else {
                truncated = true;
            }
            continue;
        }

        let mut subdirs: Vec<(PathBuf, Vec<String>)> = Vec::new();
        for (name, child_path, meta) in children {
            let mut next_segs = rel_segs.clone();
            next_segs.push(name);
            if next_segs.len() > MAX_RELATIVE_PATH_DEPTH {
                truncated = true;
                continue;
            }
            if meta.is_dir() {
                subdirs.push((child_path, next_segs));
            } else if meta.is_file() {
                let sz = meta.len();
                if sz > MAX_CHUNKED_FILE_BYTES {
                    truncated = true;
                    continue;
                }
                let Some(next_total) = total_bytes.checked_add(sz) else {
                    truncated = true;
                    break 'walk;
                };
                if all_files.len() >= MAX_WALK_FOLDER_FILES || next_total > MAX_WALK_FOLDER_TOTAL_BYTES
                {
                    truncated = true;
                    break 'walk;
                }
                total_bytes = next_total;
                let modified_ms = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_millis().min(i64::MAX as u128) as i64)
                    .unwrap_or(0);
                all_files.push(RemoteWalkFileEntry {
                    relative_path: next_segs.join("/"),
                    size: sz,
                    modified_ms,
                });
            }
        }
        // Push subdirs in reverse so alphabetical order is visited first on pop.
        for sub in subdirs.into_iter().rev() {
            stack.push(sub);
        }
    }

    let page_limit = (max_entries as usize).clamp(1, MAX_WALK_FOLDER_PAGE_ENTRIES);
    let start = (cursor as usize).min(all_files.len());
    let end = start.saturating_add(page_limit).min(all_files.len());
    let files = all_files[start..end].to_vec();
    let next_cursor = if end < all_files.len() {
        Some(end as u32)
    } else {
        None
    };

    // Note: `empty_dirs` are emitted only on page 0 (`cursor == 0`) to avoid duplicating empty
    // directory creation on subsequent pages; if `walk_files` saturates the 128 KiB wire cap on
    // page 0, `FileBrowserResponsePayload::sanitized()` trims `walk_empty_dirs` and sets `truncated = true`.
    Ok(WalkFolderPage {
        base_display: strip_verbatim_prefix(&canon_base),
        files,
        empty_dirs: if cursor == 0 { empty_dirs } else { Vec::new() },
        next_cursor,
        total_bytes,
        truncated,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use versyxdesk_core::desktop::native_proto::RESUME_PART_FILE_PREFIX;

    #[test]
    fn protected_paths_and_parent_navigation_work_cleanly() {
        assert!(is_protected_system_path(r"C:\"));
        assert!(is_protected_system_path(r"C:\Windows"));
        assert!(is_protected_system_path(r"c:\windows\system32"));
        assert!(is_protected_system_path(r"C:\Program Files"));
        assert!(is_protected_system_path(r"C:\ProgramData\VersyxDesk-Host"));
        assert!(is_protected_system_path(
            r"C:\ProgramData\VersyxDesk-Host\host.json"
        ));
        assert!(is_protected_system_path(
            r"c:\programdata\versyxdesk-host\host-key.der"
        ));
        assert!(!is_protected_system_path(r"C:\Users\Demo\Desktop\Report.pdf"));

        assert_eq!(parent_browse_path(r"C:\"), None);
        assert_eq!(parent_browse_path(r"C:\Users"), Some(r"C:\".into()));
        assert_eq!(
            parent_browse_path(r"C:\Users\Demo"),
            Some(r"C:\Users".into())
        );
    }

    #[test]
    fn file_browser_lists_walks_creates_renames_deletes_and_enforces_opt_in_policy() {
        let root = std::env::temp_dir().join(format!(
            "versyxdesk-host-m15-browser-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        let xfer_dir = root.join("Transfers");
        let sub_dir = xfer_dir.join("ProjectA").join("src");
        let empty_sub = xfer_dir.join("ProjectA").join("empty");
        fs::create_dir_all(&sub_dir).unwrap();
        fs::create_dir_all(&empty_sub).unwrap();
        fs::write(sub_dir.join("main.rs"), b"fn main() {}").unwrap();
        fs::write(xfer_dir.join("ProjectA").join("README.md"), b"# Demo").unwrap();
        fs::write(
            xfer_dir.join(format!("{RESUME_PART_FILE_PREFIX}0123456789abcdef0123456789abcdef.part")),
            b"hidden",
        )
        .unwrap();

        let norm_xfer = strip_verbatim_prefix(&fs::canonicalize(&xfer_dir).unwrap());

        // 1. Policy disabled blocks ListRoots / ListDir, but allows WalkFolder inside Transfers!
        let denied_roots = execute_file_browser_request(
            FileBrowserRequestPayload {
                request_id: 1,
                op: FileBrowserOp::ListRoots,
            },
            &xfer_dir,
            true,
            false,
        );
        assert!(!denied_roots.ok);
        assert!(!denied_roots.allowed);

        let walk_transfers = execute_file_browser_request(
            FileBrowserRequestPayload {
                request_id: 2,
                op: FileBrowserOp::WalkFolder {
                    base_dir: None,
                    folder_name: "ProjectA".into(),
                    cursor: 0,
                    max_entries: 1,
                },
            },
            &xfer_dir,
            true,
            false,
        );
        assert!(walk_transfers.ok, "err={:?}", walk_transfers.error);
        assert_eq!(walk_transfers.walk_files.len(), 1);
        assert_eq!(walk_transfers.next_cursor, Some(1));
        assert_eq!(walk_transfers.walk_empty_dirs, vec!["ProjectA/empty"]);

        // Page 2 picks up the second file deterministically
        let walk_page2 = execute_file_browser_request(
            FileBrowserRequestPayload {
                request_id: 3,
                op: FileBrowserOp::WalkFolder {
                    base_dir: None,
                    folder_name: "ProjectA".into(),
                    cursor: 1,
                    max_entries: 10,
                },
            },
            &xfer_dir,
            true,
            false,
        );
        assert!(walk_page2.ok);
        assert_eq!(walk_page2.walk_files.len(), 1);
        assert_eq!(walk_page2.next_cursor, None);

        // 2. Opt-in enabled allows ListDir, CreateDir, Rename, Delete (and hides `.vxd-resume-*`)
        let listed = execute_file_browser_request(
            FileBrowserRequestPayload {
                request_id: 4,
                op: FileBrowserOp::ListDir {
                    path: norm_xfer.clone(),
                },
            },
            &xfer_dir,
            true,
            true,
        );
        assert!(listed.ok, "err={:?}", listed.error);
        assert_eq!(listed.entries.len(), 1);
        assert_eq!(listed.entries[0].name, "ProjectA");
        assert!(listed.entries[0].is_dir);

        let created = execute_file_browser_request(
            FileBrowserRequestPayload {
                request_id: 5,
                op: FileBrowserOp::CreateDir {
                    parent_path: norm_xfer.clone(),
                    name: "NewDir".into(),
                },
            },
            &xfer_dir,
            true,
            true,
        );
        assert!(created.ok, "err={:?}", created.error);
        assert!(xfer_dir.join("NewDir").is_dir());

        let renamed = execute_file_browser_request(
            FileBrowserRequestPayload {
                request_id: 6,
                op: FileBrowserOp::Rename {
                    path: format!("{norm_xfer}\\NewDir"),
                    new_name: "RenamedDir".into(),
                },
            },
            &xfer_dir,
            true,
            true,
        );
        assert!(renamed.ok, "err={:?}", renamed.error);
        assert!(xfer_dir.join("RenamedDir").is_dir());

        // Non-empty directory delete is refused; empty directory delete succeeds
        let del_non_empty = execute_file_browser_request(
            FileBrowserRequestPayload {
                request_id: 7,
                op: FileBrowserOp::Delete {
                    path: format!("{norm_xfer}\\ProjectA"),
                },
            },
            &xfer_dir,
            true,
            true,
        );
        assert!(!del_non_empty.ok);

        let del_empty = execute_file_browser_request(
            FileBrowserRequestPayload {
                request_id: 8,
                op: FileBrowserOp::Delete {
                    path: format!("{norm_xfer}\\RenamedDir"),
                },
            },
            &xfer_dir,
            true,
            true,
        );
        assert!(del_empty.ok, "err={:?}", del_empty.error);
        assert!(!xfer_dir.join("RenamedDir").exists());

        // Reserved `.vxd-part-` and `.vxd-resume-` prefixes are rejected case-insensitively on
        // CreateDir, Rename (both source & destination), and Delete, and hidden in ListDir.
        let bad_dir = execute_file_browser_request(
            FileBrowserRequestPayload {
                request_id: 9,
                op: FileBrowserOp::CreateDir {
                    parent_path: norm_xfer.clone(),
                    name: format!("{RESUME_PART_FILE_PREFIX}fake"),
                },
            },
            &xfer_dir,
            true,
            true,
        );
        assert!(!bad_dir.ok);

        let bad_dir_upper = execute_file_browser_request(
            FileBrowserRequestPayload {
                request_id: 90,
                op: FileBrowserOp::CreateDir {
                    parent_path: norm_xfer.clone(),
                    name: ".VXD-RESUME-FAKE".into(),
                },
            },
            &xfer_dir,
            true,
            true,
        );
        assert!(!bad_dir_upper.ok);

        let bad_rename = execute_file_browser_request(
            FileBrowserRequestPayload {
                request_id: 10,
                op: FileBrowserOp::Rename {
                    path: format!("{norm_xfer}\\ProjectA"),
                    new_name: ".vxd-part-evil".into(),
                },
            },
            &xfer_dir,
            true,
            true,
        );
        assert!(!bad_rename.ok);

        let bad_rename_upper = execute_file_browser_request(
            FileBrowserRequestPayload {
                request_id: 100,
                op: FileBrowserOp::Rename {
                    path: format!("{norm_xfer}\\ProjectA"),
                    new_name: ".VXD-PART-EVIL".into(),
                },
            },
            &xfer_dir,
            true,
            true,
        );
        assert!(!bad_rename_upper.ok);

        let bad_rename_src = execute_file_browser_request(
            FileBrowserRequestPayload {
                request_id: 101,
                op: FileBrowserOp::Rename {
                    path: format!(
                        "{norm_xfer}\\.VXD-RESUME-0123456789ABCDEF0123456789ABCDEF.PART"
                    ),
                    new_name: "stolen.bin".into(),
                },
            },
            &xfer_dir,
            true,
            true,
        );
        assert!(!bad_rename_src.ok);

        let bad_delete_temp = execute_file_browser_request(
            FileBrowserRequestPayload {
                request_id: 102,
                op: FileBrowserOp::Delete {
                    path: format!(
                        "{norm_xfer}\\.VXD-RESUME-0123456789ABCDEF0123456789ABCDEF.PART"
                    ),
                },
            },
            &xfer_dir,
            true,
            true,
        );
        assert!(!bad_delete_temp.ok);

        // Non-replacing Rename works on files and refuses overwriting an existing file.
        fs::write(xfer_dir.join("alpha.txt"), b"alpha").unwrap();
        fs::write(xfer_dir.join("beta.txt"), b"beta").unwrap();
        let rename_collision = execute_file_browser_request(
            FileBrowserRequestPayload {
                request_id: 103,
                op: FileBrowserOp::Rename {
                    path: format!("{norm_xfer}\\alpha.txt"),
                    new_name: "beta.txt".into(),
                },
            },
            &xfer_dir,
            true,
            true,
        );
        assert!(!rename_collision.ok);
        assert_eq!(fs::read(xfer_dir.join("beta.txt")).unwrap(), b"beta");
        let rename_ok = execute_file_browser_request(
            FileBrowserRequestPayload {
                request_id: 104,
                op: FileBrowserOp::Rename {
                    path: format!("{norm_xfer}\\alpha.txt"),
                    new_name: "gamma.txt".into(),
                },
            },
            &xfer_dir,
            true,
            true,
        );
        assert!(rename_ok.ok, "err={:?}", rename_ok.error);
        assert_eq!(fs::read(xfer_dir.join("gamma.txt")).unwrap(), b"alpha");

        // NTFS 8.3 short-name / canonical protected system path blocking on Delete & Rename
        let del_short = execute_file_browser_request(
            FileBrowserRequestPayload {
                request_id: 11,
                op: FileBrowserOp::Delete {
                    path: r"C:\PROGRA~1".into(),
                },
            },
            &xfer_dir,
            true,
            true,
        );
        assert!(!del_short.ok);

        let _ = fs::remove_dir_all(&root);
    }
}
