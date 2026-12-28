use crate::desktop::canvas::{RgbaCanvas, TextAlign};
use crate::desktop::dvr_cache::CachedFrameFile;
use crate::types::{
    ActionSource, DesktopAction, DvrExportFormat, DvrExportOptions, HostProtocol, RecordedAction,
    ScreenRegion, TimelineActionHighlight, TimelineFrame,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use chrono::Utc;
use image::{ImageReader, Limits, imageops::FilterType};
use image_webp::{ColorType as WebpColorType, EncoderParams, WebPEncoder};
use std::collections::{HashMap, HashSet};
use std::fs::OpenOptions;
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const MAX_DVR_EXPORT_FRAMES: usize = 120;
pub const MIN_DVR_EXPORT_WIDTH: u32 = 160;
pub const MAX_DVR_EXPORT_WIDTH: u32 = 1920;
pub const MAX_DVR_EXPORT_HEIGHT: u32 = 1920;
pub const MIN_DVR_FRAME_DELAY_MS: u32 = 150;
pub const MAX_DVR_FRAME_DELAY_MS: u32 = 5_000;
const MAX_THUMBNAIL_DATA_URL_BYTES: usize = 4 * 1024 * 1024;
const MAX_DECODED_IMAGE_WIDTH: u32 = 7680;
const MAX_DECODED_IMAGE_HEIGHT: u32 = 4320;
const MAX_DECODED_FRAME_PIXELS: u64 = 4096 * 4096;
const MAX_DECODED_IMAGE_ALLOC_BYTES: u64 = 64 * 1024 * 1024;
const MAX_MP4_EXPORT_BYTES: u64 = 64 * 1024 * 1024;
const MAX_FFMPEG_STDERR_BYTES: usize = 16 * 1024;
const FFMPEG_TIMEOUT: Duration = Duration::from_secs(90);
const HUD_BAR_HEIGHT_SM: u32 = 24;
const HUD_BAR_HEIGHT_LG: u32 = 38;
const HUD_LARGE_WIDTH_THRESHOLD: u32 = 1100;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Immutable snapshot of a session's DVR timeline and recorded action history used for off-thread
/// export rendering so session locks are never held during encoding.
#[derive(Debug, Clone)]
pub struct DvrExportSnapshot {
    pub session_id: String,
    pub host_name: String,
    pub protocol: HostProtocol,
    pub desktop_width: u32,
    pub desktop_height: u32,
    pub frames: Vec<TimelineFrame>,
    pub actions: Vec<RecordedAction>,
    /// In-process RAII handles to high-resolution cached JPEG frames keyed by `TimelineFrame.id`.
    /// Never serialized over REST/WebSockets. Falls back to `thumbnail_data_url` when absent.
    pub high_res_frames: HashMap<String, Arc<CachedFrameFile>>,
}

/// Output produced by [`export_dvr_replay`].
#[derive(Debug, Clone)]
pub struct DvrExportArtifact {
    pub format: DvrExportFormat,
    pub bytes: Vec<u8>,
    pub frame_count: usize,
    pub width: u32,
    pub height: u32,
    pub suggested_filename: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DvrExportError {
    EmptyTimeline,
    InvalidOptions(String),
    DecodeFailed(String),
    EncodeFailed(String),
    FfmpegUnavailable(String),
}

impl std::fmt::Display for DvrExportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::EmptyTimeline => f.write_str("No DVR frames captured in this session yet."),
            Self::InvalidOptions(m)
            | Self::DecodeFailed(m)
            | Self::EncodeFailed(m)
            | Self::FfmpegUnavailable(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for DvrExportError {}

/// Clamps export options into safe, bounded ranges.
pub fn normalize_export_options(mut opts: DvrExportOptions) -> DvrExportOptions {
    opts.frame_delay_ms = opts
        .frame_delay_ms
        .clamp(MIN_DVR_FRAME_DELAY_MS, MAX_DVR_FRAME_DELAY_MS);
    opts.max_width = opts
        .max_width
        .clamp(MIN_DVR_EXPORT_WIDTH, MAX_DVR_EXPORT_WIDTH);
    opts
}

/// Returns `true` only when `dir` is an absolute local filesystem directory, rejecting relative
/// paths and every Windows UNC/network path form (`\\server\share`, `//server/share`,
/// `/\server\share`, `\\?\UNC\...`) so probing `PATH` can never trigger an SMB lookup or execute a
/// remote binary.
fn is_safe_ffmpeg_search_dir(dir: &Path) -> bool {
    if dir.as_os_str().is_empty() || !dir.is_absolute() {
        return false;
    }
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        matches!(
            dir.components().next(),
            Some(Component::Prefix(p))
                if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
        )
    }
    #[cfg(not(windows))]
    {
        true
    }
}

/// Validates that `candidate` is an existing local-disk file whose target (following local NTFS
/// symlinks such as WinGet's `Links\ffmpeg.exe`) also resides on a local disk — never a remote UNC
/// share. Inspects symlink metadata and link targets *before* following them so a malicious local
/// symlink pointing to `\\attacker\share\ffmpeg.exe` never triggers an outbound SMB lookup, and
/// fails closed if `canonicalize` fails (except for non-symlink Windows App Execution Aliases).
fn is_safe_ffmpeg_executable(candidate: &Path) -> bool {
    const MAX_SYMLINK_HOPS: usize = 8;
    let Some(parent) = candidate.parent() else {
        return false;
    };
    if !is_safe_ffmpeg_search_dir(parent) {
        return false;
    }

    let mut current = candidate.to_path_buf();
    let mut saw_symlink = false;
    let mut leaf_meta = None;
    for _ in 0..=MAX_SYMLINK_HOPS {
        let Ok(meta) = std::fs::symlink_metadata(&current) else {
            return false;
        };
        if !meta.file_type().is_symlink() {
            leaf_meta = Some(meta);
            break;
        }
        saw_symlink = true;
        let Ok(raw_target) = std::fs::read_link(&current) else {
            return false;
        };
        let next = if raw_target.is_absolute() {
            raw_target
        } else {
            let Some(cur_parent) = current.parent() else {
                return false;
            };
            cur_parent.join(raw_target)
        };
        if !is_safe_ffmpeg_search_dir(&next) {
            return false;
        }
        current = next;
    }
    let Some(meta) = leaf_meta else {
        // Exceeded MAX_SYMLINK_HOPS (possible symlink cycle).
        return false;
    };
    if saw_symlink {
        return std::fs::canonicalize(candidate)
            .is_ok_and(|canon| is_safe_ffmpeg_search_dir(&canon) && canon.is_file());
    }

    match std::fs::canonicalize(candidate) {
        Ok(canon) => is_safe_ffmpeg_search_dir(&canon) && canon.is_file(),
        Err(err) => {
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
                const ERROR_CANT_ACCESS_FILE: i32 = 1920;
                !meta.is_dir()
                    && (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0
                    && err.raw_os_error() == Some(ERROR_CANT_ACCESS_FILE)
            }
            #[cfg(not(windows))]
            {
                let _ = err;
                false
            }
        }
    }
}

/// Splits a Windows `PATH`-style string on `;` delimiters outside double quotes (`"..."`),
/// preserving valid quoted directories that themselves contain semicolons.
#[cfg(windows)]
fn split_windows_path_semicolons(raw: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut in_quotes = false;
    let mut start = 0usize;
    for (idx, ch) in raw.char_indices() {
        match ch {
            '"' => in_quotes = !in_quotes,
            ';' if !in_quotes => {
                parts.push(&raw[start..idx]);
                start = idx + 1;
            }
            _ => {}
        }
    }
    parts.push(&raw[start..]);
    parts
}

/// Parses a `PATH`-style string into candidate directories, splitting quote-aware on Windows,
/// trimming surrounding whitespace/quotes, and expanding Windows `%VAR%` placeholders via
/// `expand_env` (re-splitting if an expanded variable contains multiple `;`-separated entries).
fn parse_path_list_entries<F>(raw: &str, mut expand_env: F) -> Vec<PathBuf>
where
    F: FnMut(&str) -> String,
{
    #[cfg(windows)]
    {
        let mut dirs = Vec::new();
        for segment in split_windows_path_semicolons(raw) {
            let trimmed = segment.trim();
            if trimmed.is_empty() {
                continue;
            }
            // Expand `%VAR%` *before* stripping quotes so quoted entries containing `;`
            // (e.g. `"C:\My;Tools\bin"` or `"%LOCALAPPDATA%\My;Tools\bin"`) remain intact
            // while unquoted multi-entry variables still split on `;`.
            let expanded = expand_env(trimmed);
            for sub in split_windows_path_semicolons(&expanded) {
                let unquoted = sub.replace('"', "");
                let clean = unquoted.trim();
                if !clean.is_empty() {
                    dirs.push(PathBuf::from(clean));
                }
            }
        }
        dirs
    }
    #[cfg(not(windows))]
    {
        let _ = &mut expand_env;
        std::env::split_paths(raw)
            .filter(|p| !p.as_os_str().is_empty())
            .collect()
    }
}

#[cfg(windows)]
fn expand_windows_env_vars(raw: &str) -> String {
    use windows::Win32::System::Environment::ExpandEnvironmentStringsW;
    use windows::core::PCWSTR;

    if !raw.contains('%') {
        return raw.to_string();
    }
    const MAX_EXPANDED_CHARS: u32 = 32_768;
    let src: Vec<u16> = raw.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: `src` is a valid NUL-terminated UTF-16 buffer; passing `None` queries the length.
    let needed = unsafe { ExpandEnvironmentStringsW(PCWSTR(src.as_ptr()), None) };
    if needed == 0 || needed > MAX_EXPANDED_CHARS {
        return raw.to_string();
    }
    let mut dst = vec![0u16; needed as usize];
    // SAFETY: `dst` has capacity `needed` UTF-16 code units as reported by the query call.
    let written = unsafe { ExpandEnvironmentStringsW(PCWSTR(src.as_ptr()), Some(&mut dst)) };
    if written == 0 || written > needed {
        return raw.to_string();
    }
    let slice = &dst[..written as usize];
    let nul = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
    String::from_utf16_lossy(&slice[..nul])
}

#[cfg(windows)]
fn read_windows_registry_path(
    root: windows::Win32::System::Registry::HKEY,
    subkey: &str,
) -> Option<String> {
    use windows::Win32::Foundation::{ERROR_MORE_DATA, ERROR_SUCCESS};
    use windows::Win32::System::Registry::{
        RRF_NOEXPAND, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ, RegGetValueW,
    };
    use windows::core::PCWSTR;

    const MAX_REG_PATH_BYTES: u32 = 128 * 1024;
    let subkey_w: Vec<u16> = subkey.encode_utf16().chain(std::iter::once(0)).collect();
    let value_w: Vec<u16> = "Path".encode_utf16().chain(std::iter::once(0)).collect();
    // Pass `RRF_NOEXPAND` so `REG_EXPAND_SZ` values are expanded exactly once by
    // `parse_path_list_entries(..., expand_windows_env_vars)`.
    let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND;

    let mut cb_bytes: u32 = 0;
    // SAFETY: querying value byte size with valid NUL-terminated UTF-16 subkey & value name.
    let status = unsafe {
        RegGetValueW(
            root,
            PCWSTR(subkey_w.as_ptr()),
            PCWSTR(value_w.as_ptr()),
            flags,
            None,
            None,
            Some(&mut cb_bytes),
        )
    };
    if status != ERROR_SUCCESS || !(2..=MAX_REG_PATH_BYTES).contains(&cb_bytes) {
        return None;
    }

    // Retry once on `ERROR_MORE_DATA` in case another installer updates `Path` concurrently.
    for _ in 0..2 {
        if !(2..=MAX_REG_PATH_BYTES).contains(&cb_bytes) {
            return None;
        }
        let mut buf = vec![0u16; (cb_bytes as usize).div_ceil(2) + 1];
        let mut out_bytes = u32::try_from(buf.len() * 2).ok()?;
        // SAFETY: `buf` is writable for `out_bytes` bytes.
        let status = unsafe {
            RegGetValueW(
                root,
                PCWSTR(subkey_w.as_ptr()),
                PCWSTR(value_w.as_ptr()),
                flags,
                None,
                Some(buf.as_mut_ptr().cast()),
                Some(&mut out_bytes),
            )
        };
        if status == ERROR_MORE_DATA {
            cb_bytes = out_bytes;
            continue;
        }
        if status != ERROR_SUCCESS {
            return None;
        }
        let units = ((out_bytes as usize) / 2).min(buf.len());
        let slice = &buf[..units];
        let nul = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
        return Some(String::from_utf16_lossy(&slice[..nul]));
    }
    None
}

/// ASCII case-insensitive natural comparator comparing embedded decimal digit runs numerically
/// (so `ffmpeg-10.0-full_build` sorts newer than `ffmpeg-9.1-full_build`).
fn natural_cmp_ascii_ci(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;

    let ab = a.as_bytes();
    let bb = b.as_bytes();
    let (mut i, mut j) = (0usize, 0usize);

    while i < ab.len() && j < bb.len() {
        if ab[i].is_ascii_digit() && bb[j].is_ascii_digit() {
            let a_start = i;
            while i < ab.len() && ab[i].is_ascii_digit() {
                i += 1;
            }
            let b_start = j;
            while j < bb.len() && bb[j].is_ascii_digit() {
                j += 1;
            }
            let a_run = &ab[a_start..i];
            let b_run = &bb[b_start..j];
            let a_trim = a_run
                .iter()
                .position(|&c| c != b'0')
                .map_or(&b"0"[..], |p| &a_run[p..]);
            let b_trim = b_run
                .iter()
                .position(|&c| c != b'0')
                .map_or(&b"0"[..], |p| &b_run[p..]);
            let ord = a_trim
                .len()
                .cmp(&b_trim.len())
                .then_with(|| a_trim.cmp(b_trim))
                .then_with(|| a_run.len().cmp(&b_run.len()));
            if ord != Ordering::Equal {
                return ord;
            }
        } else {
            let ord = ab[i].to_ascii_lowercase().cmp(&bb[j].to_ascii_lowercase());
            if ord != Ordering::Equal {
                return ord;
            }
            i += 1;
            j += 1;
        }
    }
    ab.len().cmp(&bb.len())
}

fn path_basename_natural_cmp_desc(a: &Path, b: &Path) -> std::cmp::Ordering {
    let na = a
        .file_name()
        .map(|s| s.to_string_lossy())
        .unwrap_or_default();
    let nb = b
        .file_name()
        .map(|s| s.to_string_lossy())
        .unwrap_or_default();
    natural_cmp_ascii_ci(&nb, &na).then_with(|| b.cmp(a))
}

/// Bounded 2-level scan inside `%LOCALAPPDATA%\Microsoft\WinGet\Packages` for WinGet-installed
/// FFmpeg builds (e.g. `Gyan.FFmpeg_...\ffmpeg-9.1-full_build\bin\ffmpeg.exe`), preferring the
/// highest natural-sorted version when multiple builds are present.
fn find_ffmpeg_in_winget_packages(packages_dir: &Path, exe_name: &str) -> Option<PathBuf> {
    if !is_safe_ffmpeg_search_dir(packages_dir) {
        return None;
    }
    let Ok(pkg_rd) = std::fs::read_dir(packages_dir) else {
        return None;
    };
    let mut pkg_dirs: Vec<PathBuf> = Vec::new();
    for entry in pkg_rd.take(2048).flatten() {
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if !name.contains("ffmpeg") {
            continue;
        }
        // Only descend into real directories (never follow directory symlinks, which could point
        // to remote SMB shares).
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            pkg_dirs.push(entry.path());
            if pkg_dirs.len() >= 32 {
                break;
            }
        }
    }
    pkg_dirs.sort_by(|a, b| path_basename_natural_cmp_desc(a, b));

    for pkg in pkg_dirs {
        for direct in [pkg.join(exe_name), pkg.join("bin").join(exe_name)] {
            if is_safe_ffmpeg_executable(&direct) {
                return Some(direct);
            }
        }
        let Ok(sub_rd) = std::fs::read_dir(&pkg) else {
            continue;
        };
        let mut sub_dirs: Vec<PathBuf> = Vec::new();
        for entry in sub_rd.take(64).flatten() {
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                sub_dirs.push(entry.path());
                if sub_dirs.len() >= 32 {
                    break;
                }
            }
        }
        sub_dirs.sort_by(|a, b| path_basename_natural_cmp_desc(a, b));
        for sub in sub_dirs {
            for cand in [sub.join("bin").join(exe_name), sub.join(exe_name)] {
                if is_safe_ffmpeg_executable(&cand) {
                    return Some(cand);
                }
            }
        }
    }
    None
}

fn search_ffmpeg_in_dirs(
    dirs: impl IntoIterator<Item = PathBuf>,
    exe_name: &str,
    seen: &mut HashSet<String>,
) -> Option<PathBuf> {
    for dir in dirs {
        if !is_safe_ffmpeg_search_dir(&dir) {
            continue;
        }
        let key = if cfg!(windows) {
            dir.to_string_lossy()
                .trim_end_matches(['\\', '/'])
                .to_ascii_lowercase()
        } else {
            dir.to_string_lossy().to_string()
        };
        if !seen.insert(key) {
            continue;
        }
        let candidate = dir.join(exe_name);
        if is_safe_ffmpeg_executable(&candidate) {
            return Some(candidate);
        }
    }
    None
}

/// Checks absolute, local-disk `PATH` entries (process environment + live Windows Registry `HKCU` /
/// `HKLM` `Path` + bounded owner-protected user profile WinGet/Scoop locations) for a local
/// `ffmpeg` executable without spawning a shell or triggering Windows SMB/UNC lookups.
pub fn detect_ffmpeg_path() -> Option<PathBuf> {
    let exe_name = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
    let mut seen: HashSet<String> = HashSet::new();

    // 1. Live process PATH (quote-aware, trimmed, `%VAR%`-expanded on Windows)
    if let Some(path_var) = std::env::var_os("PATH") {
        let raw = path_var.to_string_lossy();
        #[cfg(windows)]
        let dirs = parse_path_list_entries(&raw, expand_windows_env_vars);
        #[cfg(not(windows))]
        let dirs = parse_path_list_entries(&raw, |s| s.to_string());
        if let Some(found) = search_ffmpeg_in_dirs(dirs, exe_name, &mut seen) {
            return Some(found);
        }
    }

    // 2. Fresh Windows Registry User + Machine PATH (catches `winget install`, Chocolatey, and
    //    stale inherited PATH after an in-app self-update relaunch without requiring Explorer
    //    restart or reboot).
    #[cfg(windows)]
    {
        use windows::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
        for (root, subkey) in [
            (HKEY_CURRENT_USER, "Environment"),
            (
                HKEY_LOCAL_MACHINE,
                r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment",
            ),
        ] {
            if let Some(reg_path) = read_windows_registry_path(root, subkey) {
                let dirs = parse_path_list_entries(&reg_path, expand_windows_env_vars);
                if let Some(found) = search_ffmpeg_in_dirs(dirs, exe_name, &mut seen) {
                    return Some(found);
                }
            }
        }

        // 3. Owner-protected current-user package-manager locations only (never unconfigured
        //    machine-wide root dirs like `C:\ffmpeg\bin` or `C:\ProgramData\chocolatey\bin`,
        //    which default Windows ACLs allow non-admin users to create — CWE-427).
        if let Some(local_app_data) = dirs::data_local_dir() {
            let winget_links = local_app_data.join("Microsoft").join("WinGet").join("Links");
            if let Some(found) = search_ffmpeg_in_dirs([winget_links], exe_name, &mut seen) {
                return Some(found);
            }
            let winget_packages = local_app_data
                .join("Microsoft")
                .join("WinGet")
                .join("Packages");
            if let Some(found) = find_ffmpeg_in_winget_packages(&winget_packages, exe_name) {
                return Some(found);
            }
        }
        if let Some(home) = dirs::home_dir() {
            let scoop_dirs = [
                home.join("scoop").join("shims"),
                home.join("scoop")
                    .join("apps")
                    .join("ffmpeg")
                    .join("current")
                    .join("bin"),
            ];
            if let Some(found) = search_ffmpeg_in_dirs(scoop_dirs, exe_name, &mut seen) {
                return Some(found);
            }
        }
    }

    None
}

/// Convenience boolean check for UI/REST capability badges.
pub fn is_ffmpeg_available() -> bool {
    detect_ffmpeg_path().is_some()
}

/// Builds a sanitized, filesystem-safe default export filename (no path separators or reserved
/// characters).
pub fn build_dvr_export_filename(host_name: &str, format: DvrExportFormat) -> String {
    let slug = sanitize_filename_slug(host_name);
    let stamp = Utc::now().format("%Y%m%d-%H%M%S");
    format!("versyxdesk-dvr-{slug}-{stamp}.{}", format.extension())
}

/// Derives the paired Markdown audit filename for an animated replay path (e.g., `demo.webp` ->
/// `demo-audit.md`).
pub fn paired_markdown_path(replay_path: &Path) -> PathBuf {
    let stem = replay_path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("versyxdesk-dvr");
    replay_path.with_file_name(format!("{stem}-audit.md"))
}

pub fn sanitize_filename_slug(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
        if out.len() >= 32 {
            break;
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "session".to_string()
    } else {
        trimmed
    }
}

/// Atomically writes export bytes to `dest` via a unique sibling temp file (`create_new`,
/// `sync_all`) + direct atomic `rename` (never deletes `dest` beforehand).
pub fn write_export_bytes_atomic(dest: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let file_name = dest
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty() && *n != "." && *n != "..")
        .ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "Destination path must include a valid file name.",
            )
        })?;
    if dest.is_dir() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::IsADirectory,
            "Destination path points to an existing directory.",
        ));
    }
    if let Some(parent) = dest.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    let tmp_name = format!(".{file_name}.tmp-{}", uuid::Uuid::new_v4().simple());
    let tmp_path = dest.with_file_name(tmp_name);
    let write_res = (|| -> std::io::Result<()> {
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err);
    }
    if let Err(err) = std::fs::rename(&tmp_path, dest) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err);
    }
    Ok(())
}

fn bounded_frames_slice(frames: &[TimelineFrame]) -> &[TimelineFrame] {
    if frames.len() > MAX_DVR_EXPORT_FRAMES {
        &frames[frames.len() - MAX_DVR_EXPORT_FRAMES..]
    } else {
        frames
    }
}

/// Main entry point: exports a session's DVR timeline and recorded actions into Animated WebP,
/// Animated GIF, optional MP4 (via local `ffmpeg`), or a sanitized Markdown audit summary
/// (canonical English).
///
/// Streams one decoded frame at a time into each encoder so peak memory remains O(1) frame even
/// for full 120-frame timelines. Intended to run on a blocking worker thread.
pub fn export_dvr_replay(
    snapshot: &DvrExportSnapshot,
    raw_options: DvrExportOptions,
    replay_embed_filename: Option<&str>,
) -> Result<DvrExportArtifact, DvrExportError> {
    export_dvr_replay_localized(
        snapshot,
        raw_options,
        replay_embed_filename,
        crate::i18n::ResolvedLanguage::ENGLISH,
    )
}

/// Localized variant of [`export_dvr_replay`]: uses `lang` for Markdown audit reports while
/// keeping the embedded 5×7 pixel bitmap HUD in video/WebP/GIF exports strictly ASCII-safe.
pub fn export_dvr_replay_localized(
    snapshot: &DvrExportSnapshot,
    raw_options: DvrExportOptions,
    replay_embed_filename: Option<&str>,
    lang: crate::i18n::ResolvedLanguage,
) -> Result<DvrExportArtifact, DvrExportError> {
    let options = normalize_export_options(raw_options);
    let suggested_filename = build_dvr_export_filename(&snapshot.host_name, options.format);
    let frames_slice = bounded_frames_slice(&snapshot.frames);

    // Validate optional crop region upfront for BOTH Markdown and animated exports so both modes
    // agree on bounds: when frames exist, at least one frame's desktop must intersect `reg`
    // (preventing synthetic portrait+landscape or pre-capture-resize bounding boxes).
    if let Some(reg) = options.region {
        if reg.width == 0 || reg.height == 0 {
            return Err(DvrExportError::InvalidOptions(
                "Export region width and height must be greater than zero.".into(),
            ));
        }
        let any_intersects = if frames_slice.is_empty() {
            reg.x < snapshot.desktop_width.max(1) && reg.y < snapshot.desktop_height.max(1)
        } else {
            frames_slice.iter().any(|f| {
                let dw = f
                    .desktop_width
                    .filter(|&w| w > 0)
                    .unwrap_or(snapshot.desktop_width.max(1));
                let dh = f
                    .desktop_height
                    .filter(|&h| h > 0)
                    .unwrap_or(snapshot.desktop_height.max(1));
                reg.x < dw && reg.y < dh
            })
        };
        if !any_intersects {
            return Err(DvrExportError::InvalidOptions(format!(
                "Export region ({}, {}, {}×{}) lies outside all captured frame bounds.",
                reg.x, reg.y, reg.width, reg.height
            )));
        }
    }

    if options.format == DvrExportFormat::Markdown {
        let md = render_dvr_markdown_audit_localized(snapshot, &options, replay_embed_filename, lang);
        return Ok(DvrExportArtifact {
            format: DvrExportFormat::Markdown,
            bytes: md.into_bytes(),
            frame_count: frames_slice.len(),
            width: snapshot.desktop_width,
            height: snapshot.desktop_height,
            suggested_filename,
        });
    }

    if frames_slice.is_empty() {
        return Err(DvrExportError::EmptyTimeline);
    }

    // Choose a single reference frame upfront to lock the uniform output canvas geometry without
    // holding more than O(1) decoded frame in memory. When cropping or mixing resolutions, prefer
    // the highest-resolution frame intersecting the crop (and prefer a high-res-cached frame) so a
    // smaller early frame or cache-miss frame never downsizes the entire replay.
    let ref_idx = select_reference_frame_index(snapshot, frames_slice, options.region);
    let ref_img = decode_dvr_frame_rgba(snapshot, &frames_slice[ref_idx])?;
    let (ref_src_w, ref_src_h) = if let Some(reg) = options.region {
        let desk_w = frames_slice[ref_idx]
            .desktop_width
            .filter(|&w| w > 0)
            .unwrap_or(snapshot.desktop_width.max(1));
        let desk_h = frames_slice[ref_idx]
            .desktop_height
            .filter(|&h| h > 0)
            .unwrap_or(snapshot.desktop_height.max(1));
        let (_, _, sw, sh, _) =
            resolve_frame_crop_rect(ref_img.width(), ref_img.height(), desk_w, desk_h, reg)?;
        (sw, sh)
    } else {
        (ref_img.width(), ref_img.height())
    };
    let (video_w, video_h) = compute_export_video_dimensions(
        ref_src_w,
        ref_src_h,
        options.max_width,
        MAX_DVR_EXPORT_HEIGHT,
    );
    let (hud_h, hud_text_scale) = if options.include_hud {
        hud_layout_for_width(video_w)
    } else {
        (0, 1)
    };
    let total_h = video_h + hud_h;

    let mut prefetched_slot = Some((ref_idx, ref_img));
    let total_frames = frames_slice.len();
    let render_next = |idx: usize| -> Result<RgbaCanvas, DvrExportError> {
        let img = if prefetched_slot.as_ref().is_some_and(|(ri, _)| *ri == idx) {
            prefetched_slot
                .take()
                .map(|(_, im)| im)
                .ok_or_else(|| DvrExportError::DecodeFailed("Reference frame already consumed.".into()))?
        } else {
            decode_dvr_frame_rgba(snapshot, &frames_slice[idx])?
        };
        Ok(compose_export_frame(
            snapshot,
            &frames_slice[idx],
            img,
            idx,
            total_frames,
            video_w,
            video_h,
            total_h,
            hud_h,
            hud_text_scale,
            &options,
        ))
    };

    let bytes = match options.format {
        DvrExportFormat::Webp => {
            encode_animated_webp_streaming(total_frames, video_w, total_h, options.frame_delay_ms, render_next)?
        }
        DvrExportFormat::Gif => {
            encode_animated_gif_streaming(total_frames, video_w, total_h, options.frame_delay_ms, render_next)?
        }
        DvrExportFormat::Mp4 => {
            encode_mp4_via_ffmpeg_streaming(total_frames, video_w, total_h, options.frame_delay_ms, render_next)?
        }
        DvrExportFormat::Markdown => unreachable!(),
    };

    Ok(DvrExportArtifact {
        format: options.format,
        bytes,
        frame_count: total_frames,
        width: video_w,
        height: total_h,
        suggested_filename,
    })
}

/// Returns `(hud_bar_height_px, bitmap_font_scale)` for the export canvas width. Both heights
/// are even so `video_h + hud_h` stays even for H.264 `yuv420p` encoding.
fn hud_layout_for_width(video_w: u32) -> (u32, i32) {
    if video_w >= HUD_LARGE_WIDTH_THRESHOLD {
        (HUD_BAR_HEIGHT_LG, 2)
    } else {
        (HUD_BAR_HEIGHT_SM, 1)
    }
}

/// Picks the best single frame index to lock the export canvas geometry:
/// - When cropping, prefers frames intersecting `region` (maximizing overlap area, then high-res
///   cache availability and desktop area).
/// - When uncropped, prioritizes high-res cached frames ahead of raw desktop area so an uncached
///   larger frame falling back to a `480px` thumbnail never downsizes an otherwise HD/FHD timeline.
fn select_reference_frame_index(
    snapshot: &DvrExportSnapshot,
    frames: &[TimelineFrame],
    region: Option<ScreenRegion>,
) -> usize {
    let mut best_idx = 0usize;
    let mut best_key: (u8, u64, u64, u64) = (0, 0, 0, 0);
    for (idx, frame) in frames.iter().enumerate() {
        let dw = frame
            .desktop_width
            .filter(|&w| w > 0)
            .unwrap_or(snapshot.desktop_width.max(1));
        let dh = frame
            .desktop_height
            .filter(|&h| h > 0)
            .unwrap_or(snapshot.desktop_height.max(1));
        let desk_area = u64::from(dw) * u64::from(dh);
        let has_hi = u64::from(snapshot.high_res_frames.contains_key(&frame.id));
        let key = match region {
            Some(reg) if reg.x < dw && reg.y < dh => {
                let ow = reg.width.min(dw - reg.x);
                let oh = reg.height.min(dh - reg.y);
                (1u8, u64::from(ow) * u64::from(oh), has_hi, desk_area)
            }
            Some(_) => (0u8, 0u64, has_hi, desk_area),
            None => (1u8, has_hi, desk_area, 0u64),
        };
        if idx == 0 || key > best_key {
            best_key = key;
            best_idx = idx;
        }
    }
    best_idx
}

/// Maps a desktop-coordinate `region` onto source image pixel bounds `(sx, sy, sw, sh)` along with
/// the clamped desktop `ScreenRegion`. Returns `InvalidOptions` when `region` has zero area or
/// does not intersect `(desk_w, desk_h)`.
fn resolve_frame_crop_rect(
    img_w: u32,
    img_h: u32,
    desk_w: u32,
    desk_h: u32,
    region: ScreenRegion,
) -> Result<(u32, u32, u32, u32, ScreenRegion), DvrExportError> {
    if region.width == 0 || region.height == 0 {
        return Err(DvrExportError::InvalidOptions(
            "Export region width and height must be greater than zero.".into(),
        ));
    }
    let dw = desk_w.max(1);
    let dh = desk_h.max(1);
    if region.x >= dw || region.y >= dh {
        return Err(DvrExportError::InvalidOptions(format!(
            "Export region ({}, {}, {}×{}) lies outside desktop bounds ({dw}×{dh}).",
            region.x, region.y, region.width, region.height
        )));
    }
    let rx = region.x;
    let ry = region.y;
    let rw = region.width.min(dw - rx).max(1);
    let rh = region.height.min(dh - ry).max(1);

    let iw = img_w.max(1);
    let ih = img_h.max(1);
    let scale_x = iw as f64 / dw as f64;
    let scale_y = ih as f64 / dh as f64;
    let sx = ((rx as f64 * scale_x).round() as u32).min(iw.saturating_sub(1));
    let sy = ((ry as f64 * scale_y).round() as u32).min(ih.saturating_sub(1));
    let sw = ((rw as f64 * scale_x).round() as u32)
        .max(1)
        .min(iw.saturating_sub(sx).max(1));
    let sh = ((rh as f64 * scale_y).round() as u32)
        .max(1)
        .min(ih.saturating_sub(sy).max(1));

    Ok((
        sx,
        sy,
        sw,
        sh,
        ScreenRegion {
            x: rx,
            y: ry,
            width: rw,
            height: rh,
        },
    ))
}

/// Computes uniform aspect-preserving even dimensions bounded by `(max_w, max_h)`.
fn compute_export_video_dimensions(src_w: u32, src_h: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    let sw = src_w.max(1) as f32;
    let sh = src_h.max(1) as f32;
    let scale = (max_w as f32 / sw).min(max_h as f32 / sh).min(1.0);
    let w = (((sw * scale).round() as u32) & !1).clamp(2, max_w & !1);
    let h = (((sh * scale).round() as u32) & !1).clamp(2, max_h & !1);
    (w, h)
}

/// Generates a clean, sanitized GitHub-Flavored Markdown audit report for QA reports and AI run
/// reviews (canonical English). Never includes raw host IPs/hostnames, access tokens, passwords,
/// or API keys.
pub fn render_dvr_markdown_audit(
    snapshot: &DvrExportSnapshot,
    options: &DvrExportOptions,
    replay_embed_filename: Option<&str>,
) -> String {
    render_dvr_markdown_audit_localized(
        snapshot,
        options,
        replay_embed_filename,
        crate::i18n::ResolvedLanguage::ENGLISH,
    )
}

/// Generates a localized UTF-8 GitHub-Flavored Markdown audit report for `lang`.
///
/// Preserves user-authored host names, action labels, timestamps, session IDs, and technical
/// coordinates verbatim while localizing headings, field labels, table headers, empty states,
/// and redaction notices.
pub fn render_dvr_markdown_audit_localized(
    snapshot: &DvrExportSnapshot,
    options: &DvrExportOptions,
    replay_embed_filename: Option<&str>,
    lang: crate::i18n::ResolvedLanguage,
) -> String {
    use crate::i18n::{self, MsgKey};

    let frames_slice = bounded_frames_slice(&snapshot.frames);
    let mut md = String::with_capacity(4096);
    let host_label = escape_md_cell(&snapshot.host_name);
    let proto_label = match snapshot.protocol {
        HostProtocol::Native => i18n::t(lang, MsgKey::CoreDvrProtoNative),
        HostProtocol::Rdp => i18n::t(lang, MsgKey::CoreDvrProtoRdp),
        HostProtocol::Vnc => i18n::t(lang, MsgKey::CoreDvrProtoVnc),
        HostProtocol::Sandbox => i18n::t(lang, MsgKey::CoreDvrProtoSandbox),
    };

    md.push_str(&format!("# {}\n\n", i18n::t(lang, MsgKey::CoreDvrReportTitle)));
    md.push_str(&format!(
        "| {} | {} |\n",
        escape_md_cell(&i18n::t(lang, MsgKey::CoreDvrColField)),
        escape_md_cell(&i18n::t(lang, MsgKey::CoreDvrColValue)),
    ));
    md.push_str("| :--- | :--- |\n");
    md.push_str(&format!(
        "| **{}** | {host_label} |\n",
        escape_md_cell(&i18n::t(lang, MsgKey::CoreDvrFieldTarget))
    ));
    md.push_str(&format!(
        "| **{}** | {} |\n",
        escape_md_cell(&i18n::t(lang, MsgKey::CoreDvrFieldProtocol)),
        escape_md_cell(&proto_label)
    ));
    md.push_str(&format!(
        "| **{}** | {}×{} |\n",
        escape_md_cell(&i18n::t(lang, MsgKey::CoreDvrFieldResolution)),
        snapshot.desktop_width,
        snapshot.desktop_height
    ));
    md.push_str(&format!(
        "| **{}** | `{}` |\n",
        escape_md_cell(&i18n::t(lang, MsgKey::CoreDvrFieldSessionId)),
        sanitize_md_code_span(&snapshot.session_id)
    ));
    md.push_str(&format!(
        "| **{}** | {} |\n",
        escape_md_cell(&i18n::t(lang, MsgKey::CoreDvrFieldFrames)),
        frames_slice.len()
    ));
    md.push_str(&format!(
        "| **{}** | {} |\n",
        escape_md_cell(&i18n::t(lang, MsgKey::CoreDvrFieldActions)),
        snapshot.actions.len()
    ));
    md.push_str(&format!(
        "| **{}** | `{}` |\n",
        escape_md_cell(&i18n::t(lang, MsgKey::CoreDvrFieldExportedAt)),
        Utc::now().to_rfc3339()
    ));
    if options.redact_text_inputs {
        let redaction_tpl = escape_md_cell(&i18n::t(lang, MsgKey::CoreDvrRedactionEnabled));
        let redaction_val = i18n::interpolate_single_pass(
            &redaction_tpl,
            &[
                ("type_text", "`TypeText`"),
                ("clipboard_set", "`ClipboardSet`"),
            ],
        );
        md.push_str(&format!(
            "| **{}** | {redaction_val} |\n",
            escape_md_cell(&i18n::t(lang, MsgKey::CoreDvrFieldRedaction)),
        ));
    }
    if let Some(reg) = options.region {
        md.push_str(&format!(
            "| **{}** | `x={}, y={}, {}×{}` |\n",
            escape_md_cell(&i18n::t(lang, MsgKey::CoreDvrFieldCroppedRegion)),
            reg.x,
            reg.y,
            reg.width,
            reg.height
        ));
    }
    md.push('\n');

    if let Some(raw_rel) = replay_embed_filename
        .map(str::trim)
        .filter(|s| !s.is_empty())
        && let Some(safe_name) = Path::new(raw_rel)
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| !n.is_empty() && *n != "." && *n != "..")
    {
        let encoded_target = percent_encode_md_href(safe_name);
        if safe_name.to_ascii_lowercase().ends_with(".mp4") {
            // Escape brackets in the localized template outside `{filename}` so pseudo-locale
            // `[...]` wrappers or translated brackets cannot break Markdown link syntax, and
            // always wrap the sanitized filename in a Rust-controlled backtick code span.
            let escaped_tpl = escape_md_inline_brackets(&i18n::t(lang, MsgKey::CoreDvrOpenReplayLink));
            let safe_code_span = format!("`{}`", sanitize_md_code_span_inline(safe_name));
            let link_text = i18n::interpolate_single_pass(
                &escaped_tpl,
                &[("filename", safe_code_span.as_str())],
            );
            md.push_str(&format!(
                "## {}\n\n- [{link_text}](./{encoded_target})\n\n",
                i18n::t(lang, MsgKey::CoreDvrSectionReplayVideo)
            ));
        } else {
            let alt_text = escape_md_inline_brackets(&i18n::t(lang, MsgKey::CoreDvrReplayAlt));
            md.push_str(&format!(
                "## {}\n\n![{alt_text}](./{encoded_target})\n\n",
                i18n::t(lang, MsgKey::CoreDvrSectionReplayPreview),
            ));
        }
    }

    md.push_str(&format!(
        "## {}\n\n",
        i18n::t(lang, MsgKey::CoreDvrSectionTimeline)
    ));
    if frames_slice.is_empty() {
        md.push_str(&format!(
            "_{}_\n\n",
            i18n::t(lang, MsgKey::CoreDvrTimelineEmpty)
        ));
    } else {
        md.push_str(&format!(
            "| # | {} | {} | {} | {} | {} |\n",
            escape_md_cell(&i18n::t(lang, MsgKey::CoreDvrColTimestamp)),
            escape_md_cell(&i18n::t(lang, MsgKey::CoreDvrColSource)),
            escape_md_cell(&i18n::t(lang, MsgKey::CoreDvrColAction)),
            escape_md_cell(&i18n::t(lang, MsgKey::CoreDvrColCoordinates)),
            escape_md_cell(&i18n::t(lang, MsgKey::CoreDvrColDescription)),
        ));
        md.push_str("| ---: | :--- | :--- | :--- | :--- | :--- |\n");
        for (idx, frame) in frames_slice.iter().enumerate() {
            let coords = frame
                .highlight
                .as_ref()
                .map(|h| match (h.from_x, h.from_y) {
                    (Some(fx), Some(fy)) => format!("({fx}, {fy}) → ({}, {})", h.x, h.y),
                    _ => format!("({}, {})", h.x, h.y),
                })
                .unwrap_or_else(|| "—".to_string());
            let label = sanitize_timeline_label_localized(
                &frame.action_type,
                &frame.label,
                options.redact_text_inputs,
                lang,
            );
            md.push_str(&format!(
                "| {} | `{}` | `{}` | `{}` | `{}` | {} |\n",
                idx + 1,
                escape_md_cell(&frame.timestamp),
                sanitize_md_code_span(&format_source_localized(frame.source, lang)),
                escape_md_cell(&frame.action_type),
                escape_md_cell(&coords),
                escape_md_cell(&label),
            ));
        }
        md.push('\n');
    }

    md.push_str(&format!(
        "## {}\n\n",
        i18n::t(lang, MsgKey::CoreDvrSectionActions)
    ));
    if snapshot.actions.is_empty() {
        md.push_str(&format!(
            "_{}_\n",
            i18n::t(lang, MsgKey::CoreDvrActionsEmpty)
        ));
    } else {
        md.push_str(&format!(
            "| # | {} | {} | {} |\n",
            escape_md_cell(&i18n::t(lang, MsgKey::CoreDvrColTimestamp)),
            escape_md_cell(&i18n::t(lang, MsgKey::CoreDvrColSource)),
            escape_md_cell(&i18n::t(lang, MsgKey::CoreDvrColActionDetails)),
        ));
        md.push_str("| ---: | :--- | :--- | :--- |\n");
        for (idx, rec) in snapshot.actions.iter().enumerate() {
            let desc = format_recorded_action_summary(rec, options.redact_text_inputs, lang);
            md.push_str(&format!(
                "| {} | `{}` | `{}` | {} |\n",
                idx + 1,
                escape_md_cell(&rec.timestamp),
                sanitize_md_code_span(&format_source_localized(rec.source, lang)),
                escape_md_cell(&desc),
            ));
        }
    }

    md
}

/// Strictly ASCII source tag used by the 5×7 pixel bitmap HUD (`paint_hud_caption_bar`).
fn format_source(source: ActionSource) -> &'static str {
    match source {
        ActionSource::Human => "HUMAN",
        ActionSource::Agent => "AGENT",
        ActionSource::Mcp => "MCP",
        ActionSource::Api => "API",
    }
}

fn format_source_localized(
    source: ActionSource,
    lang: crate::i18n::ResolvedLanguage,
) -> std::borrow::Cow<'static, str> {
    use crate::i18n::{self, MsgKey};
    match source {
        ActionSource::Human => i18n::t(lang, MsgKey::CoreDvrSourceHuman),
        ActionSource::Agent => i18n::t(lang, MsgKey::CoreDvrSourceAgent),
        ActionSource::Mcp => std::borrow::Cow::Borrowed("MCP"),
        ActionSource::Api => std::borrow::Cow::Borrowed("API"),
    }
}

fn sanitize_timeline_label(action_type: &str, label: &str, redact_text: bool) -> String {
    let norm = action_type.trim().to_ascii_lowercase();
    if redact_text && matches!(norm.as_str(), "type_text" | "clipboard_set" | "paste" | "type") {
        return format!("{norm} ([redacted])");
    }
    truncate_chars(label, 140)
}

fn sanitize_timeline_label_localized(
    action_type: &str,
    label: &str,
    redact_text: bool,
    lang: crate::i18n::ResolvedLanguage,
) -> String {
    let norm = action_type.trim().to_ascii_lowercase();
    if redact_text && matches!(norm.as_str(), "type_text" | "clipboard_set" | "paste" | "type") {
        return crate::i18n::t_fmt(
            lang,
            crate::i18n::MsgKey::CoreDvrRedactedTimeline,
            &[("action", norm.as_str())],
        );
    }
    truncate_chars(label, 140)
}

fn format_recorded_action_summary(
    rec: &RecordedAction,
    redact_text: bool,
    lang: crate::i18n::ResolvedLanguage,
) -> String {
    use crate::i18n::{self, MsgKey};
    if redact_text {
        match &rec.action {
            DesktopAction::TypeText { text, submit, .. } => {
                let len = text.chars().count() as u64;
                let key = if submit.unwrap_or(false) {
                    MsgKey::CoreDvrRedactedTypeTextSubmit
                } else {
                    MsgKey::CoreDvrRedactedTypeText
                };
                return i18n::t_plural(lang, key, len, &[]);
            }
            DesktopAction::ClipboardSet { text } => {
                let len = text.chars().count() as u64;
                return i18n::t_plural(lang, MsgKey::CoreDvrRedactedClipboard, len, &[]);
            }
            _ => {}
        }
    }
    truncate_chars(&rec.label, 160)
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let cleaned: String = s
        .chars()
        .map(|c| {
            if c == '\r' || c == '\n' || c == '\t' {
                ' '
            } else {
                c
            }
        })
        .collect();
    if cleaned.chars().count() <= max_chars {
        cleaned
    } else {
        let mut out: String = cleaned.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

/// Sanitizes text interpolated inside a Markdown backtick code span (`...`) within a GFM table
/// without inserting literal backslash escapes or HTML entities that CommonMark renders verbatim.
fn sanitize_md_code_span(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\r' | '\n' | '\t' => out.push(' '),
            '`' => out.push('\''),
            '|' => out.push_str("\\|"),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// Sanitizes text inside a non-table Markdown inline code span (preserving literal `|` without
/// adding a table-cell backslash).
fn sanitize_md_code_span_inline(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\r' | '\n' | '\t' => out.push(' '),
            '`' => out.push('\''),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// Escapes inline Markdown link/image label delimiters (`\`, `[`, `]`, `<`, `>`, control/newlines)
/// so localized labels (including `+35%` pseudo-locale `[...]` wrappers) never break `[label](url)`
/// or `![alt](url)` syntax.
fn escape_md_inline_brackets(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\r' | '\n' | '\t' => out.push(' '),
            '\\' => out.push_str("\\\\"),
            '[' => out.push_str("\\["),
            ']' => out.push_str("\\]"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// Escapes GFM table cells (`\`, `|`, `[`, `]`, backticks, and raw HTML angle brackets) so
/// untrusted text cannot inject Markdown links, external image trackers, or HTML into tables.
fn escape_md_cell(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\r' | '\n' | '\t' => out.push(' '),
            '\\' => out.push_str("\\\\"),
            '|' => out.push_str("\\|"),
            '[' => out.push_str("\\["),
            ']' => out.push_str("\\]"),
            '`' => out.push('\''),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// Percent-encodes URL/Markdown-special ASCII characters and all non-ASCII UTF-8 bytes (`>= 0x80`)
/// in a relative file name so filenames with spaces, parentheses, or Unicode resolve accurately on
/// disk without double-UTF-8 corruption.
fn percent_encode_md_href(filename: &str) -> String {
    let mut out = String::with_capacity(filename.len());
    for b in filename.bytes() {
        if b.is_ascii_control() {
            continue;
        }
        match b {
            b'%' | b' ' | b'(' | b')' | b'#' | b'?' | b'<' | b'>' | b'"' | b'\\' | b'[' | b']'
            | 0x80..=0xff => {
                out.push_str(&format!("%{b:02X}"));
            }
            _ => out.push(b as char),
        }
    }
    out
}

fn decode_image_bytes_rgba(raw: &[u8]) -> Result<image::RgbaImage, DvrExportError> {
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_DECODED_IMAGE_WIDTH);
    limits.max_image_height = Some(MAX_DECODED_IMAGE_HEIGHT);
    limits.max_alloc = Some(MAX_DECODED_IMAGE_ALLOC_BYTES);

    let mut dim_reader = ImageReader::new(Cursor::new(raw))
        .with_guessed_format()
        .map_err(|e| DvrExportError::DecodeFailed(format!("Unable to detect frame format: {e}")))?;
    dim_reader.limits(limits.clone());
    let (w, h) = dim_reader
        .into_dimensions()
        .map_err(|e| DvrExportError::DecodeFailed(format!("Invalid DVR frame dimensions: {e}")))?;
    if w == 0
        || h == 0
        || w > MAX_DECODED_IMAGE_WIDTH
        || h > MAX_DECODED_IMAGE_HEIGHT
        || u64::from(w) * u64::from(h) > MAX_DECODED_FRAME_PIXELS
    {
        return Err(DvrExportError::DecodeFailed(format!(
            "DVR frame dimensions {w}x{h} outside safe bounds."
        )));
    }

    let mut reader = ImageReader::new(Cursor::new(raw))
        .with_guessed_format()
        .map_err(|e| DvrExportError::DecodeFailed(e.to_string()))?;
    reader.limits(limits);
    let img = reader
        .decode()
        .map_err(|e| DvrExportError::DecodeFailed(format!("Failed decoding DVR frame: {e}")))?;
    Ok(img.to_rgba8())
}

fn decode_thumbnail_rgba(data_url: &str) -> Result<image::RgbaImage, DvrExportError> {
    if data_url.len() > MAX_THUMBNAIL_DATA_URL_BYTES {
        return Err(DvrExportError::DecodeFailed(
            "DVR frame payload exceeds 4 MiB safety cap.".into(),
        ));
    }
    let (_, b64) = data_url
        .split_once(',')
        .ok_or_else(|| DvrExportError::DecodeFailed("Malformed DVR frame data URL.".into()))?;
    let raw = STANDARD
        .decode(b64.trim())
        .map_err(|e| DvrExportError::DecodeFailed(format!("Invalid DVR frame base64: {e}")))?;
    decode_image_bytes_rgba(&raw)
}

/// Decodes the highest-resolution available copy of `frame`: tries the session's ephemeral disk
/// cache first (up to 1920px native JPEG) and gracefully falls back to the in-RAM thumbnail.
fn decode_dvr_frame_rgba(
    snapshot: &DvrExportSnapshot,
    frame: &TimelineFrame,
) -> Result<image::RgbaImage, DvrExportError> {
    if let Some(cached) = snapshot.high_res_frames.get(&frame.id)
        && let Ok(bytes) = cached.read_bytes()
        && let Ok(img) = decode_image_bytes_rgba(&bytes)
    {
        return Ok(img);
    }
    decode_thumbnail_rgba(&frame.thumbnail_data_url)
}

#[allow(clippy::too_many_arguments)]
fn compose_export_frame(
    snapshot: &DvrExportSnapshot,
    frame_meta: &TimelineFrame,
    img: image::RgbaImage,
    idx: usize,
    total_frames: usize,
    video_w: u32,
    video_h: u32,
    total_h: u32,
    hud_h: u32,
    hud_text_scale: i32,
    options: &DvrExportOptions,
) -> RgbaCanvas {
    let mut canvas = RgbaCanvas::new_filled(video_w, total_h, [6, 6, 6, 255]);

    let desk_w = frame_meta
        .desktop_width
        .filter(|&w| w > 0)
        .unwrap_or(snapshot.desktop_width.max(1));
    let desk_h = frame_meta
        .desktop_height
        .filter(|&h| h > 0)
        .unwrap_or(snapshot.desktop_height.max(1));

    // If a mid-session display shrink makes this individual frame fall completely outside the crop
    // region, leave the video canvas cleanly blank rather than stretching a single corner pixel.
    let cropped_opt = if let Some(reg) = options.region {
        match resolve_frame_crop_rect(img.width(), img.height(), desk_w, desk_h, reg) {
            Ok((sx, sy, sw, sh, eff)) => {
                let cropped = image::imageops::crop_imm(&img, sx, sy, sw, sh).to_image();
                Some((cropped, Some(eff)))
            }
            Err(_) => None,
        }
    } else {
        Some((img, None))
    };

    if let Some((source_img, effective_region)) = cropped_opt {
        // Fit decoded (and optionally cropped) image into (video_w, video_h) preserving aspect
        // ratio if resolution changed mid-session. Uses CatmullRom resampling for crisp UI text.
        let (blit_x, blit_y, blit_w, blit_h, resized) =
            if source_img.width() == video_w && source_img.height() == video_h {
                (0i32, 0i32, video_w, video_h, source_img)
            } else {
                let sx = video_w as f32 / source_img.width().max(1) as f32;
                let sy = video_h as f32 / source_img.height().max(1) as f32;
                let s = sx.min(sy);
                let rw = ((source_img.width() as f32 * s).round() as u32).clamp(1, video_w);
                let rh = ((source_img.height() as f32 * s).round() as u32).clamp(1, video_h);
                let ox = ((video_w - rw) / 2) as i32;
                let oy = ((video_h - rh) / 2) as i32;
                let resized = image::imageops::resize(&source_img, rw, rh, FilterType::CatmullRom);
                (ox, oy, rw, rh, resized)
            };

        canvas.draw_image_over(resized.as_raw(), blit_w, blit_h, blit_x, blit_y, true);

        if options.include_highlights
            && let Some(ref hl) = frame_meta.highlight
        {
            paint_action_highlight(
                &mut canvas,
                hl,
                desk_w,
                desk_h,
                effective_region,
                blit_x,
                blit_y,
                blit_w,
                blit_h,
                video_w,
            );
        }
    }

    if options.include_hud && hud_h > 0 {
        paint_hud_caption_bar(
            &mut canvas,
            video_w,
            video_h,
            hud_h,
            hud_text_scale,
            idx,
            total_frames,
            frame_meta,
            options.redact_text_inputs,
        );
    }

    canvas
}

/// Liang-Barsky parametric segment clipping against axis-aligned square `[min..=max] × [min..=max]`.
/// Prevents extreme or out-of-crop drag coordinates from overflowing `i32` or causing millions of
/// off-canvas Bresenham steps in `RgbaCanvas::draw_line`.
fn clip_segment_liang_barsky(
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
    min: f64,
    max: f64,
) -> Option<(f64, f64, f64, f64)> {
    if !x0.is_finite() || !y0.is_finite() || !x1.is_finite() || !y1.is_finite() {
        return None;
    }
    let dx = x1 - x0;
    let dy = y1 - y0;
    let mut t0 = 0.0f64;
    let mut t1 = 1.0f64;

    for (p, q) in [
        (-dx, x0 - min),
        (dx, max - x0),
        (-dy, y0 - min),
        (dy, max - y0),
    ] {
        if p == 0.0 {
            if q < 0.0 {
                return None;
            }
        } else {
            let r = q / p;
            if p < 0.0 {
                if r > t1 {
                    return None;
                }
                if r > t0 {
                    t0 = r;
                }
            } else {
                if r < t0 {
                    return None;
                }
                if r < t1 {
                    t1 = r;
                }
            }
        }
    }
    if t0 > t1 {
        return None;
    }
    Some((x0 + t0 * dx, y0 + t0 * dy, x0 + t1 * dx, y0 + t1 * dy))
}

#[allow(clippy::too_many_arguments)]
fn paint_action_highlight(
    canvas: &mut RgbaCanvas,
    hl: &TimelineActionHighlight,
    desk_w: u32,
    desk_h: u32,
    crop_region: Option<ScreenRegion>,
    blit_x: i32,
    blit_y: i32,
    blit_w: u32,
    blit_h: u32,
    video_w: u32,
) {
    let (origin_x, origin_y, span_w, span_h) = match crop_region {
        Some(r) => (
            i64::from(r.x),
            i64::from(r.y),
            f64::from(r.width.max(1)),
            f64::from(r.height.max(1)),
        ),
        None => (0i64, 0i64, f64::from(desk_w.max(1)), f64::from(desk_h.max(1))),
    };
    let to_norm = |rx: i32, ry: i32| -> (f64, f64) {
        let nx = (i64::from(rx) - origin_x) as f64 / span_w;
        let ny = (i64::from(ry) - origin_y) as f64 / span_h;
        if crop_region.is_some() {
            (nx, ny)
        } else {
            (nx.clamp(0.0, 1.0), ny.clamp(0.0, 1.0))
        }
    };
    let norm_to_px = |nx: f64, ny: f64| -> (i32, i32) {
        let px = blit_x + (nx * f64::from(blit_w.saturating_sub(1))).round() as i32;
        let py = blit_y + (ny * f64::from(blit_h.saturating_sub(1))).round() as i32;
        (px, py)
    };
    let in_view = |nx: f64, ny: f64| -> bool {
        (-0.05..=1.05).contains(&nx) && (-0.05..=1.05).contains(&ny)
    };

    let (enx, eny) = to_norm(hl.x, hl.y);
    let end_visible = crop_region.is_none() || in_view(enx, eny);

    let is_amber = matches!(hl.kind.as_str(), "right_click" | "scroll");
    let ring_col: [u8; 4] = if is_amber {
        [245, 158, 11, 255]
    } else {
        [34, 197, 94, 255]
    };
    let glow_col: [u8; 4] = if is_amber {
        [245, 158, 11, 120]
    } else {
        [34, 197, 94, 120]
    };

    // Scale click markers proportionally so they remain visible on 1280w and 1920w replays.
    let ui_scale = (video_w as f32 / 640.0).clamp(1.0, 2.25);
    let glow_r = 22.0 * ui_scale;
    let ring_r = (12.0 * ui_scale).round() as i32;
    let ring_thick = (2.0 * ui_scale).round().max(2.0) as i32;
    let dbl_r = (17.0 * ui_scale).round() as i32;
    let dbl_thick = if ui_scale >= 1.6 { 2 } else { 1 };
    let center_r = (3.0 * ui_scale).round().max(3.0) as i32;
    let drag_start_r = (4.0 * ui_scale).round().max(4.0) as i32;
    let drag_dot_r = (2.0 * ui_scale).round().max(2.0) as i32;
    let stroke_r = if ui_scale >= 1.6 { 2i32 } else { 1i32 };

    if let (Some(fx), Some(fy)) = (hl.from_x, hl.from_y) {
        let (snx, sny) = to_norm(fx, fy);
        if let Some((cx0, cy0, cx1, cy1)) =
            clip_segment_liang_barsky(snx, sny, enx, eny, -0.02, 1.02)
        {
            let (lsx, lsy) = norm_to_px(cx0, cy0);
            let (lex, ley) = norm_to_px(cx1, cy1);
            for dy in -stroke_r..=stroke_r {
                for dx in -stroke_r..=stroke_r {
                    if dx.abs() + dy.abs() <= stroke_r {
                        canvas.draw_line(
                            lsx + dx,
                            lsy + dy,
                            lex + dx,
                            ley + dy,
                            [236, 236, 236, 220],
                        );
                    }
                }
            }
            if crop_region.is_none() || in_view(snx, sny) {
                let (sx, sy) = norm_to_px(snx, sny);
                draw_filled_circle(canvas, sx, sy, drag_start_r, ring_col);
                draw_filled_circle(canvas, sx, sy, drag_dot_r, [255, 255, 255, 255]);
            }
        }
    }

    if !end_visible {
        return;
    }

    let (cx, cy) = norm_to_px(enx, eny);
    canvas.fill_radial_glow(cx as f32, cy as f32, glow_r, glow_col);
    draw_circle_ring(canvas, cx, cy, ring_r, ring_thick, ring_col);
    if hl.kind == "double_click" {
        draw_circle_ring(canvas, cx, cy, dbl_r, dbl_thick, [242, 242, 242, 220]);
    }
    draw_filled_circle(canvas, cx, cy, center_r, [255, 255, 255, 255]);
}

fn draw_filled_circle(canvas: &mut RgbaCanvas, cx: i32, cy: i32, radius: i32, color: [u8; 4]) {
    let r2 = radius * radius;
    for dy in -radius..=radius {
        for dx in -radius..=radius {
            if dx * dx + dy * dy <= r2 {
                canvas.blend_pixel(cx + dx, cy + dy, color);
            }
        }
    }
}

fn draw_circle_ring(
    canvas: &mut RgbaCanvas,
    cx: i32,
    cy: i32,
    radius: i32,
    thickness: i32,
    color: [u8; 4],
) {
    let outer = radius + thickness / 2;
    let inner = (radius - thickness.max(1) / 2 - 1).max(0);
    let outer2 = outer * outer;
    let inner2 = inner * inner;
    for dy in -outer..=outer {
        for dx in -outer..=outer {
            let d2 = dx * dx + dy * dy;
            if d2 <= outer2 && d2 >= inner2 {
                canvas.blend_pixel(cx + dx, cy + dy, color);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_hud_caption_bar(
    canvas: &mut RgbaCanvas,
    w: u32,
    y_top: u32,
    hud_h: u32,
    text_scale: i32,
    idx: usize,
    total: usize,
    frame: &TimelineFrame,
    redact_text: bool,
) {
    let s = text_scale.max(1);
    let y = y_top as i32;
    let wi = w as i32;
    let hi = hud_h as i32;
    canvas.fill_rect(0, y, wi, hi, [12, 12, 12, 255]);
    canvas.fill_rect(0, y, wi, 1, [38, 38, 38, 255]);

    let pad_x = 8 * s;
    let time_short = extract_hhmmss(&frame.timestamp);
    let right_w = canvas.measure_text_width(&time_short, s) + pad_x + 4 * s;
    let show_time = wi >= right_w + pad_x * 2 + 24;
    let left_clip_w = if show_time {
        (wi - right_w - pad_x).max(1)
    } else {
        (wi - pad_x * 2).max(1)
    };
    let text_y = y + 1 + ((hi - 1) - 7 * s).max(0) / 2;

    let safe_label = to_ascii_hud(&sanitize_timeline_label(
        &frame.action_type,
        &frame.label,
        redact_text,
    ));
    let left_text = format!(
        "#{:02}/{:02} [{}] {}",
        idx + 1,
        total,
        format_source(frame.source),
        safe_label
    );

    canvas.draw_text_clipped(
        &left_text,
        pad_x,
        text_y,
        s,
        [236, 236, 236, 255],
        TextAlign::Left,
        (pad_x, y + 2, left_clip_w, (hi - 4).max(1)),
    );
    if show_time {
        canvas.draw_text(
            &time_short,
            wi - pad_x,
            text_y,
            s,
            [143, 143, 143, 255],
            TextAlign::Right,
        );
    }
}

fn extract_hhmmss(ts: &str) -> String {
    if let Some((_, rest)) = ts.split_once('T') {
        let hhmmss: String = rest.chars().take(8).collect();
        if hhmmss.is_ascii() && hhmmss.len() == 8 {
            return hhmmss;
        }
    }
    to_ascii_hud(&ts.chars().take(8).collect::<String>())
}

fn to_ascii_hud(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii() && !c.is_ascii_control() {
                c
            } else {
                ' '
            }
        })
        .collect()
}

/// Encodes opaque RGBA frames one at a time as a standards-compliant Animated WebP
/// (`RIFF` + `WEBP` + `VP8X` + `ANIM` + N × `ANMF`) using pure-Rust `image-webp` VP8 chunks.
fn encode_animated_webp_streaming<F>(
    frame_count: usize,
    width: u32,
    height: u32,
    frame_delay_ms: u32,
    mut render_frame: F,
) -> Result<Vec<u8>, DvrExportError>
where
    F: FnMut(usize) -> Result<RgbaCanvas, DvrExportError>,
{
    if frame_count == 0 {
        return Err(DvrExportError::EmptyTimeline);
    }
    if width == 0 || height == 0 || width > 16_383 || height > 16_383 {
        return Err(DvrExportError::InvalidOptions(format!(
            "Invalid WebP canvas dimensions {width}x{height}."
        )));
    }

    let mut anmf_chunks: Vec<Vec<u8>> = Vec::with_capacity(frame_count);
    let mut rgb_scratch = vec![0u8; (width as usize) * (height as usize) * 3];
    let mut params = EncoderParams::default();
    params.use_lossy = true;
    params.lossy_quality = 85;

    for idx in 0..frame_count {
        let frame = render_frame(idx)?;
        for (src, dst) in frame
            .data
            .as_chunks::<4>()
            .0
            .iter()
            .zip(rgb_scratch.as_chunks_mut::<3>().0.iter_mut())
        {
            dst[0] = src[0];
            dst[1] = src[1];
            dst[2] = src[2];
        }

        let mut single_webp = Vec::with_capacity(16 * 1024);
        let mut enc = WebPEncoder::new(&mut single_webp);
        enc.set_params(params.clone());
        enc.encode(&rgb_scratch, width, height, WebpColorType::Rgb8)
            .map_err(|e| DvrExportError::EncodeFailed(format!("WebP frame encode failed: {e}")))?;

        // Defensively validate simple RIFF/WEBP container (`RIFF` + size + `WEBP` + single `VP8 `/`VP8L` chunk).
        if single_webp.len() < 20 || &single_webp[0..4] != b"RIFF" || &single_webp[8..12] != b"WEBP"
        {
            return Err(DvrExportError::EncodeFailed(
                "Unexpected WebP single-frame container layout.".into(),
            ));
        }
        let bitstream_chunk = &single_webp[12..];
        let sub_tag = &bitstream_chunk[0..4];
        if sub_tag != b"VP8 " && sub_tag != b"VP8L" {
            return Err(DvrExportError::EncodeFailed(
                "Unexpected WebP sub-chunk tag (expected VP8 or VP8L).".into(),
            ));
        }
        let sub_len = u32::from_le_bytes(
            bitstream_chunk[4..8]
                .try_into()
                .map_err(|_| DvrExportError::EncodeFailed("Truncated WebP chunk header.".into()))?,
        ) as usize;
        let expected_chunk_len = riff_chunk_total_len(sub_len).ok_or_else(|| {
            DvrExportError::EncodeFailed("WebP bitstream chunk length overflow.".into())
        })?;
        if expected_chunk_len != bitstream_chunk.len() {
            return Err(DvrExportError::EncodeFailed(
                "Unexpected WebP bitstream chunk length.".into(),
            ));
        }

        // ANMF payload = 16-byte frame header + validated sub-chunk (`VP8 ` or `VP8L`)
        let mut anmf = Vec::with_capacity(16 + bitstream_chunk.len());
        anmf.extend_from_slice(&[0u8; 6]); // Frame X/2 = 0, Frame Y/2 = 0
        anmf.extend_from_slice(&u24_le(width - 1));
        anmf.extend_from_slice(&u24_le(height - 1));
        anmf.extend_from_slice(&u24_le(frame_delay_ms));
        anmf.push(0x02); // Do not blend (overwrite canvas), do not dispose
        anmf.extend_from_slice(bitstream_chunk);
        anmf_chunks.push(anmf);
    }

    // VP8X (10 bytes): flags=0x02 (Animation), reserved=3 bytes, canvas_w-1 (24b), canvas_h-1 (24b)
    let mut vp8x = Vec::with_capacity(10);
    vp8x.push(0x02);
    vp8x.extend_from_slice(&[0u8; 3]);
    vp8x.extend_from_slice(&u24_le(width - 1));
    vp8x.extend_from_slice(&u24_le(height - 1));

    // ANIM (6 bytes): background BGRA (#060606FF) + loop_count=0 (infinite)
    let anim: [u8; 6] = [0x06, 0x06, 0x06, 0xff, 0x00, 0x00];

    let overflow_err = || {
        DvrExportError::EncodeFailed("Animated WebP exceeds 4 GiB RIFF limit.".into())
    };
    let mut total_chunks_len: usize = 4; // "WEBP"
    total_chunks_len = total_chunks_len
        .checked_add(riff_chunk_total_len(vp8x.len()).ok_or_else(overflow_err)?)
        .ok_or_else(overflow_err)?;
    total_chunks_len = total_chunks_len
        .checked_add(riff_chunk_total_len(anim.len()).ok_or_else(overflow_err)?)
        .ok_or_else(overflow_err)?;
    for anmf in &anmf_chunks {
        let chunk_len = riff_chunk_total_len(anmf.len()).ok_or_else(overflow_err)?;
        total_chunks_len = total_chunks_len
            .checked_add(chunk_len)
            .ok_or_else(overflow_err)?;
    }

    let riff_size = u32::try_from(total_chunks_len).map_err(|_| overflow_err())?;
    let total_file_len = total_chunks_len.checked_add(8).ok_or_else(overflow_err)?;

    let mut out = Vec::with_capacity(total_file_len);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_size.to_le_bytes());
    out.extend_from_slice(b"WEBP");
    write_riff_chunk(&mut out, b"VP8X", &vp8x)?;
    write_riff_chunk(&mut out, b"ANIM", &anim)?;
    for anmf in &anmf_chunks {
        write_riff_chunk(&mut out, b"ANMF", anmf)?;
    }
    Ok(out)
}

#[inline]
fn u24_le(v: u32) -> [u8; 3] {
    [
        (v & 0xff) as u8,
        ((v >> 8) & 0xff) as u8,
        ((v >> 16) & 0xff) as u8,
    ]
}

#[inline]
fn riff_chunk_total_len(payload_len: usize) -> Option<usize> {
    8usize
        .checked_add(payload_len)?
        .checked_add(payload_len & 1)
}

fn write_riff_chunk(
    out: &mut Vec<u8>,
    tag: &[u8; 4],
    payload: &[u8],
) -> Result<(), DvrExportError> {
    let payload_len = u32::try_from(payload.len())
        .map_err(|_| DvrExportError::EncodeFailed("RIFF chunk exceeds 4 GiB limit.".into()))?;
    out.extend_from_slice(tag);
    out.extend_from_slice(&payload_len.to_le_bytes());
    out.extend_from_slice(payload);
    if payload.len() % 2 == 1 {
        out.push(0);
    }
    Ok(())
}

/// Encodes opaque RGBA frames one at a time into an infinitely looping Animated GIF using pure-Rust
/// `gif`.
fn encode_animated_gif_streaming<F>(
    frame_count: usize,
    width: u32,
    height: u32,
    frame_delay_ms: u32,
    mut render_frame: F,
) -> Result<Vec<u8>, DvrExportError>
where
    F: FnMut(usize) -> Result<RgbaCanvas, DvrExportError>,
{
    if frame_count == 0 {
        return Err(DvrExportError::EmptyTimeline);
    }
    let w_u16 = u16::try_from(width)
        .map_err(|_| DvrExportError::InvalidOptions("GIF width exceeds u16.".into()))?;
    let h_u16 = u16::try_from(height)
        .map_err(|_| DvrExportError::InvalidOptions("GIF height exceeds u16.".into()))?;
    let delay_cs = ((frame_delay_ms + 5) / 10).clamp(1, u16::MAX as u32) as u16;

    let mut out = Vec::with_capacity(64 * 1024);
    {
        let mut encoder = gif::Encoder::new(&mut out, w_u16, h_u16, &[])
            .map_err(|e| DvrExportError::EncodeFailed(format!("GIF init failed: {e}")))?;
        encoder
            .set_repeat(gif::Repeat::Infinite)
            .map_err(|e| DvrExportError::EncodeFailed(format!("GIF loop setup failed: {e}")))?;

        let mut rgb_scratch = vec![0u8; (width as usize) * (height as usize) * 3];
        for idx in 0..frame_count {
            let frame = render_frame(idx)?;
            for (src, dst) in frame
                .data
                .as_chunks::<4>()
                .0
                .iter()
                .zip(rgb_scratch.as_chunks_mut::<3>().0.iter_mut())
            {
                dst[0] = src[0];
                dst[1] = src[1];
                dst[2] = src[2];
            }
            let mut gif_frame = gif::Frame::from_rgb_speed(w_u16, h_u16, &rgb_scratch, 12);
            gif_frame.delay = delay_cs;
            gif_frame.dispose = gif::DisposalMethod::Keep;
            encoder
                .write_frame(&gif_frame)
                .map_err(|e| DvrExportError::EncodeFailed(format!("GIF frame encode failed: {e}")))?;
        }
    }
    Ok(out)
}

struct TempFileGuard(PathBuf);

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Optional MP4 (H.264 `yuv420p` + `faststart` at 15 fps CFR output for smooth player scrubbing)
/// encoder backed by a local `ffmpeg` binary on `PATH`.
///
/// Streams rendered RGBA frames on a dedicated writer thread while the coordinator enforces
/// `FFMPEG_TIMEOUT` from process spawn (preventing stdin pipe deadlocks and semaphore starvation).
fn encode_mp4_via_ffmpeg_streaming<F>(
    frame_count: usize,
    width: u32,
    height: u32,
    frame_delay_ms: u32,
    mut render_frame: F,
) -> Result<Vec<u8>, DvrExportError>
where
    F: FnMut(usize) -> Result<RgbaCanvas, DvrExportError> + Send,
{
    if frame_count == 0 {
        return Err(DvrExportError::EmptyTimeline);
    }
    let ffmpeg_bin = detect_ffmpeg_path().ok_or_else(|| {
        DvrExportError::FfmpegUnavailable(
            "MP4 export requires local `ffmpeg` on PATH. Use Animated WebP or GIF, or install ffmpeg."
                .into(),
        )
    })?;

    let tmp_path = std::env::temp_dir().join(format!(
        "versyxdesk-dvr-{}.mp4",
        uuid::Uuid::new_v4().simple()
    ));
    let _guard = TempFileGuard(tmp_path.clone());

    let size_arg = format!("{width}x{height}");
    let fps_arg = format!("1000/{frame_delay_ms}");

    let mut cmd = Command::new(&ffmpeg_bin);
    cmd.args([
        "-hide_banner",
        "-loglevel",
        "error",
        "-y",
        "-f",
        "rawvideo",
        "-pix_fmt",
        "rgba",
        "-s",
        &size_arg,
        "-framerate",
        &fps_arg,
        "-i",
        "pipe:0",
        "-c:v",
        "libx264",
        "-r",
        "15",
        "-pix_fmt",
        "yuv420p",
        "-preset",
        "fast",
        "-crf",
        "23",
        "-movflags",
        "+faststart",
        "-f",
        "mp4",
    ])
    .arg(&tmp_path)
    .stdin(Stdio::piped())
    .stdout(Stdio::null())
    .stderr(Stdio::piped());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let mut child = cmd.spawn().map_err(|e| {
        DvrExportError::FfmpegUnavailable(format!("Failed launching local ffmpeg: {e}"))
    })?;
    // Arm the overall timeout immediately after spawn so even a stalled stdin write is bounded.
    let deadline = Instant::now() + FFMPEG_TIMEOUT;

    let stdin_pipe = child.stdin.take();
    let stderr_pipe = child.stderr.take();

    let (status_res, stdin_res, stderr_text) = std::thread::scope(|scope| {
        let stderr_handle = scope.spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut err_pipe) = stderr_pipe {
                let mut chunk = [0u8; 1024];
                loop {
                    match err_pipe.read(&mut chunk) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            let rem = MAX_FFMPEG_STDERR_BYTES.saturating_sub(buf.len());
                            if rem > 0 {
                                buf.extend_from_slice(&chunk[..n.min(rem)]);
                            }
                        }
                    }
                }
            }
            String::from_utf8_lossy(&buf).trim().to_string()
        });

        let stdin_handle = scope.spawn(move || -> Result<(), DvrExportError> {
            let mut stdin = stdin_pipe.ok_or_else(|| {
                DvrExportError::EncodeFailed("ffmpeg stdin pipe unavailable.".into())
            })?;
            for idx in 0..frame_count {
                let frame = render_frame(idx)?;
                stdin.write_all(&frame.data).map_err(|e| {
                    DvrExportError::EncodeFailed(format!(
                        "Failed writing frame {}/{frame_count} to ffmpeg stdin: {e}",
                        idx + 1
                    ))
                })?;
            }
            stdin.flush().map_err(|e| {
                DvrExportError::EncodeFailed(format!("Failed flushing ffmpeg stdin: {e}"))
            })?;
            // Drop stdin cleanly so ffmpeg receives EOF and writes the final MP4 moov atom.
            Ok(())
        });

        let wait_res = loop {
            match child.try_wait() {
                Ok(Some(st)) => break Ok(st),
                Ok(None) => {
                    if Instant::now() >= deadline {
                        let _ = child.kill();
                        let _ = child.wait();
                        break Err(DvrExportError::EncodeFailed(
                            "Local ffmpeg timed out while encoding MP4 replay.".into(),
                        ));
                    }
                    std::thread::sleep(Duration::from_millis(25));
                }
                Err(e) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break Err(DvrExportError::EncodeFailed(format!(
                        "Failed waiting for ffmpeg: {e}"
                    )));
                }
            }
        };

        // Once child has exited (or been killed on timeout), both pipes close and threads unblock.
        let stdin_res = stdin_handle
            .join()
            .unwrap_or_else(|_| Err(DvrExportError::EncodeFailed("ffmpeg stdin worker panicked.".into())));
        let stderr_text = stderr_handle.join().unwrap_or_default();
        (wait_res, stdin_res, stderr_text)
    });

    let status = status_res?;
    if !status.success() {
        let detail = if stderr_text.is_empty() {
            format!("exit status {status}")
        } else {
            stderr_text
        };
        return Err(DvrExportError::EncodeFailed(format!(
            "ffmpeg MP4 export failed: {detail}"
        )));
    }
    // Never accept a truncated MP4 even if ffmpeg exited 0 after an early pipe/render error.
    stdin_res?;

    let meta = std::fs::metadata(&tmp_path).map_err(|e| {
        DvrExportError::EncodeFailed(format!("Failed reading encoded MP4 metadata: {e}"))
    })?;
    if meta.len() == 0 || meta.len() > MAX_MP4_EXPORT_BYTES {
        return Err(DvrExportError::EncodeFailed(format!(
            "Encoded MP4 size ({} bytes) outside allowed bounds.",
            meta.len()
        )));
    }
    let bytes = std::fs::read(&tmp_path).map_err(|e| {
        DvrExportError::EncodeFailed(format!("Failed reading encoded MP4 output: {e}"))
    })?;
    if bytes.len() < 12 || &bytes[4..8] != b"ftyp" {
        return Err(DvrExportError::EncodeFailed(
            "ffmpeg produced an invalid MP4 container.".into(),
        ));
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::framebuffer::encode_rgba_as_jpeg_thumbnail;
    use crate::types::RgbaFrame;
    use image_webp::{LoopCount, WebPDecoder};

    fn make_solid_frame_data_url(w: u32, h: u32, rgba: [u8; 4]) -> String {
        let mut data = vec![0u8; (w * h * 4) as usize];
        for px in data.as_chunks_mut::<4>().0 {
            px.copy_from_slice(&rgba);
        }
        let frame = RgbaFrame {
            width: w,
            height: h,
            data: std::sync::Arc::new(data),
            seq: 1,
        };
        let jpeg = encode_rgba_as_jpeg_thumbnail(&frame, w, 85).expect("jpeg encode");
        format!("data:image/jpeg;base64,{}", STANDARD.encode(jpeg))
    }

    fn sample_snapshot() -> DvrExportSnapshot {
        DvrExportSnapshot {
            session_id: "sess-demo-01".into(),
            host_name: "Studio PC".into(),
            protocol: HostProtocol::Sandbox,
            desktop_width: 1280,
            desktop_height: 720,
            frames: vec![
                TimelineFrame {
                    id: "dvr-0001".into(),
                    timestamp: "2026-12-20T19:10:01Z".into(),
                    source: ActionSource::Agent,
                    action_type: "click".into(),
                    label: "Click (640, 360)".into(),
                    thumbnail_data_url: make_solid_frame_data_url(320, 180, [24, 32, 48, 255]),
                    desktop_width: Some(1280),
                    desktop_height: Some(720),
                    highlight: Some(TimelineActionHighlight {
                        kind: "click".into(),
                        x: 640,
                        y: 360,
                        from_x: None,
                        from_y: None,
                    }),
                },
                TimelineFrame {
                    id: "dvr-0002".into(),
                    timestamp: "2026-12-20T19:10:03Z".into(),
                    source: ActionSource::Mcp,
                    action_type: "drag".into(),
                    label: "Drag (160, 120) -> (960, 540)".into(),
                    thumbnail_data_url: make_solid_frame_data_url(320, 180, [32, 40, 52, 255]),
                    desktop_width: Some(1280),
                    desktop_height: Some(720),
                    highlight: Some(TimelineActionHighlight {
                        kind: "drag".into(),
                        x: 960,
                        y: 540,
                        from_x: Some(160),
                        from_y: Some(120),
                    }),
                },
                TimelineFrame {
                    id: "dvr-0003".into(),
                    timestamp: "2026-12-20T19:10:05Z".into(),
                    source: ActionSource::Agent,
                    action_type: "type_text".into(),
                    label: "Type \"super-secret-value\"".into(),
                    thumbnail_data_url: make_solid_frame_data_url(320, 180, [18, 24, 30, 255]),
                    desktop_width: Some(1280),
                    desktop_height: Some(720),
                    highlight: None,
                },
            ],
            actions: vec![
                RecordedAction {
                    id: "act-1".into(),
                    timestamp: "2026-12-20T19:10:01Z".into(),
                    source: ActionSource::Agent,
                    action: DesktopAction::Click {
                        x: 640,
                        y: 360,
                        button: None,
                    },
                    label: "Click (640, 360)".into(),
                },
                RecordedAction {
                    id: "act-2".into(),
                    timestamp: "2026-12-20T19:10:05Z".into(),
                    source: ActionSource::Agent,
                    action: DesktopAction::TypeText {
                        text: "super-secret-value".into(),
                        submit: Some(true),
                        newline_mode: None,
                        method: None,
                        restore_clipboard: None,
                    },
                    label: "Type \"super-secret-value\" + Enter".into(),
                },
                RecordedAction {
                    id: "act-3".into(),
                    timestamp: "2026-12-20T19:10:06Z".into(),
                    source: ActionSource::Mcp,
                    action: DesktopAction::ClipboardSet {
                        text: "clipboard-secret-token".into(),
                    },
                    label: "Set clipboard".into(),
                },
            ],
            high_res_frames: HashMap::new(),
        }
    }

    #[test]
    fn animated_webp_roundtrips_through_image_webp_decoder_with_highlights_and_hud() {
        let snap = sample_snapshot();
        let art = export_dvr_replay(
            &snap,
            DvrExportOptions {
                format: DvrExportFormat::Webp,
                frame_delay_ms: 750,
                include_highlights: true,
                include_hud: true,
                redact_text_inputs: false,
                max_width: 320,
                region: None,
            },
            None,
        )
        .expect("webp export");

        assert_eq!(art.format, DvrExportFormat::Webp);
        assert_eq!(art.frame_count, 3);
        assert_eq!(art.width, 320);
        assert_eq!(art.height, 180 + HUD_BAR_HEIGHT_SM);
        assert_eq!(&art.bytes[0..4], b"RIFF");
        assert_eq!(&art.bytes[8..12], b"WEBP");

        let mut decoder = WebPDecoder::new(Cursor::new(&art.bytes)).expect("decode animated webp");
        assert!(decoder.is_animated());
        assert_eq!(decoder.num_frames(), 3);
        assert_eq!(decoder.dimensions(), (320, 180 + HUD_BAR_HEIGHT_SM));
        assert_eq!(decoder.loop_count(), LoopCount::Forever);

        let buf_len = decoder.output_buffer_size().expect("buf len");
        let mut buf = vec![0u8; buf_len];
        for _ in 0..3 {
            let delay = decoder.read_frame(&mut buf).expect("read webp frame");
            assert_eq!(delay, 750);
        }
    }

    #[test]
    fn animated_gif_encodes_valid_header_and_all_frames() {
        let snap = sample_snapshot();
        let art = export_dvr_replay(
            &snap,
            DvrExportOptions {
                format: DvrExportFormat::Gif,
                frame_delay_ms: 850,
                include_highlights: true,
                include_hud: true,
                redact_text_inputs: false,
                max_width: 320,
                region: None,
            },
            None,
        )
        .expect("gif export");

        assert_eq!(art.frame_count, 3);
        assert!(art.bytes.starts_with(b"GIF89a"));

        let mut dec_opts = gif::DecodeOptions::new();
        dec_opts.set_color_output(gif::ColorOutput::RGBA);
        let mut decoder = dec_opts.read_info(Cursor::new(&art.bytes)).expect("decode gif");
        let mut count = 0usize;
        while let Some(fr) = decoder.read_next_frame().expect("read gif frame") {
            assert_eq!(fr.delay, 85);
            count += 1;
        }
        assert_eq!(count, 3);
    }

    #[test]
    fn click_highlight_and_hud_redaction_render_cleanly_on_canvas() {
        let snap = sample_snapshot();
        let img = decode_thumbnail_rgba(&snap.frames[0].thumbnail_data_url).unwrap();
        let opts_on = DvrExportOptions {
            format: DvrExportFormat::Webp,
            frame_delay_ms: 500,
            include_highlights: true,
            include_hud: false,
            redact_text_inputs: false,
            max_width: 320,
            region: None,
        };
        let opts_off = DvrExportOptions {
            include_highlights: false,
            ..opts_on.clone()
        };
        let c_on = compose_export_frame(
            &snap,
            &snap.frames[0],
            img.clone(),
            0,
            1,
            320,
            180,
            180,
            0,
            1,
            &opts_on,
        );
        let c_off = compose_export_frame(
            &snap,
            &snap.frames[0],
            img,
            0,
            1,
            320,
            180,
            180,
            0,
            1,
            &opts_off,
        );

        let idx = ((90 * 320 + 160) * 4) as usize;
        assert_eq!(&c_on.data[idx..idx + 4], &[255, 255, 255, 255]);
        assert_ne!(&c_on.data[idx..idx + 4], &c_off.data[idx..idx + 4]);

        // Case-insensitive redaction on ClipboardSet and TypeText labels (used by both MD and HUD)
        assert_eq!(
            sanitize_timeline_label("CLIPBOARD_SET", "Clipboard secret", true),
            "clipboard_set ([redacted])"
        );
        assert_eq!(
            sanitize_timeline_label("TYPE_TEXT", "Type my-pass", true),
            "type_text ([redacted])"
        );
    }

    #[test]
    fn markdown_audit_redacts_text_and_clipboard_escapes_cells_and_percent_encodes_links() {
        let mut snap = sample_snapshot();
        snap.host_name = "Studio \\| <script>\nPC ![px](https://evil.example/t) [go](https://phish.example)".into();
        let opts = DvrExportOptions {
            format: DvrExportFormat::Markdown,
            redact_text_inputs: true,
            ..Default::default()
        };
        let art = export_dvr_replay(&snap, opts.clone(), Some("My QA Run (1).webp")).expect("md export");
        let md = String::from_utf8(art.bytes).expect("utf8 md");

        assert!(md.contains("![Session DVR Replay](./My%20QA%20Run%20%281%29.webp)"));
        assert!(md.contains("Studio \\\\\\| &lt;script&gt; PC !\\[px\\](https://evil.example/t) \\[go\\](https://phish.example)"));
        assert!(!md.contains("![px](https://evil.example/t)"));
        assert!(!md.contains("[go](https://phish.example)"));
        assert!(!md.contains("super-secret-value"));
        assert!(!md.contains("clipboard-secret-token"));
        assert!(md.contains(r"\[redacted, 18 chars\] + Enter"));
        assert!(md.contains(r"\[redacted, 22 chars\]"));
        // Drag coordinates inside code spans must use Unicode arrow `→`, never raw `-&gt;`
        assert!(md.contains("`(160, 120) → (960, 540)`"));
        assert!(!md.contains("`(160, 120) -&gt; (960, 540)`"));

        // Non-ASCII UTF-8 filenames must percent-encode raw UTF-8 bytes (no Latin-1 corruption)
        let md_utf8 = render_dvr_markdown_audit(&snap, &opts, Some("Über QA (1).webp"));
        assert!(md_utf8.contains("![Session DVR Replay](./%C3%9Cber%20QA%20%281%29.webp)"));

        // Invalid path-like replay embed names (`..`, `.`) must be omitted, never emitted raw
        let md_bad_ref = render_dvr_markdown_audit(&snap, &opts, Some(".."));
        assert!(!md_bad_ref.contains("Replay Preview"));
        assert!(!md_bad_ref.contains("./.."));

        // Case-insensitive .MP4 link detection (and brackets in code-span label render without `\`)
        let md_mp4 = render_dvr_markdown_audit(&snap, &opts, Some("Demo [QA].MP4"));
        assert!(md_mp4.contains("[Open Session DVR Replay (`Demo [QA].MP4`)](./Demo%20%5BQA%5D.MP4)"));
    }

    #[test]
    fn ffmpeg_search_dir_rejects_relative_and_all_windows_unc_forms() {
        assert!(!is_safe_ffmpeg_search_dir(Path::new("")));
        assert!(!is_safe_ffmpeg_search_dir(Path::new("ffmpeg/bin")));
        assert!(!is_safe_ffmpeg_search_dir(Path::new("./bin")));
        #[cfg(windows)]
        {
            assert!(!is_safe_ffmpeg_search_dir(Path::new(r"\\attacker\share")));
            assert!(!is_safe_ffmpeg_search_dir(Path::new("//attacker/share")));
            assert!(!is_safe_ffmpeg_search_dir(Path::new(r"/\attacker\share")));
            assert!(!is_safe_ffmpeg_search_dir(Path::new(
                r"\\?\UNC\attacker\share"
            )));
            assert!(!is_safe_ffmpeg_search_dir(Path::new(r"\Windows\System32")));
            assert!(is_safe_ffmpeg_search_dir(Path::new(r"C:\ffmpeg\bin")));
            assert!(is_safe_ffmpeg_search_dir(Path::new(r"C:\ffmpeg\bin\")));
            assert!(is_safe_ffmpeg_search_dir(Path::new(r"\\?\C:\ffmpeg\bin")));
        }
    }

    #[test]
    fn path_parsing_trims_quotes_whitespace_expands_vars_and_finds_winget_package() {
        #[cfg(windows)]
        {
            // Quote-aware `;` splitting + quoted `%VAR%` + multi-entry `%VAR%` re-splitting
            let parsed = parse_path_list_entries(
                r#" ; "C:\My;Tools\ffmpeg\bin\" ; "%LOCALAPPDATA%\My;Dir\bin" ;  %MULTI_TOOLS%  ; \\evil\share "#,
                |s| {
                    s.replace("%LOCALAPPDATA%", r"C:\Users\Demo\AppData\Local")
                        .replace(
                            "%MULTI_TOOLS%",
                            r"C:\Users\Demo\AppData\Local\Microsoft\WinGet\Links;C:\Users\Demo\bin",
                        )
                },
            );
            assert_eq!(
                parsed,
                vec![
                    PathBuf::from(r"C:\My;Tools\ffmpeg\bin\"),
                    PathBuf::from(r"C:\Users\Demo\AppData\Local\My;Dir\bin"),
                    PathBuf::from(r"C:\Users\Demo\AppData\Local\Microsoft\WinGet\Links"),
                    PathBuf::from(r"C:\Users\Demo\bin"),
                    PathBuf::from(r"\\evil\share"),
                ]
            );
            assert!(is_safe_ffmpeg_search_dir(&parsed[0]));
            assert!(is_safe_ffmpeg_search_dir(&parsed[1]));
            assert!(is_safe_ffmpeg_search_dir(&parsed[2]));
            assert!(is_safe_ffmpeg_search_dir(&parsed[3]));
            assert!(!is_safe_ffmpeg_search_dir(&parsed[4]));

            // Direct Win32 ExpandEnvironmentStringsW and RegGetValueW smoke checks
            let expanded = expand_windows_env_vars(r"%SystemRoot%\System32");
            assert!(
                !expanded.contains('%') && is_safe_ffmpeg_search_dir(Path::new(&expanded)),
                "expanded SystemRoot should be an absolute local disk path: {expanded}"
            );
            let hklm_path = read_windows_registry_path(
                windows::Win32::System::Registry::HKEY_LOCAL_MACHINE,
                r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment",
            );
            assert!(
                hklm_path.as_deref().is_some_and(|p| !p.trim().is_empty()),
                "HKLM machine Path should be readable via RegGetValueW"
            );
        }

        // Simulate WinGet's nested Gyan.FFmpeg package directory layout including 9.1 vs 10.0
        let tmp = std::env::temp_dir().join(format!(
            "versyxdesk-winget-ffmpeg-{}",
            uuid::Uuid::new_v4()
        ));
        let v91_bin = tmp
            .join("Gyan.FFmpeg_Microsoft.Winget.Source_8wekyb3d8bbwe")
            .join("ffmpeg-9.1-full_build")
            .join("bin");
        let v910_bin = tmp
            .join("Gyan.FFmpeg_Microsoft.Winget.Source_8wekyb3d8bbwe")
            .join("ffmpeg-9.10-full_build")
            .join("bin");
        let v100_bin = tmp
            .join("Gyan.FFmpeg_Microsoft.Winget.Source_8wekyb3d8bbwe")
            .join("ffmpeg-10.0-full_build")
            .join("bin");
        std::fs::create_dir_all(&v91_bin).unwrap();
        std::fs::create_dir_all(&v910_bin).unwrap();
        std::fs::create_dir_all(&v100_bin).unwrap();
        let exe_name = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
        std::fs::write(v91_bin.join(exe_name), b"stub-9.1").unwrap();
        std::fs::write(v910_bin.join(exe_name), b"stub-9.10").unwrap();
        std::fs::write(v100_bin.join(exe_name), b"stub-10.0").unwrap();

        // Natural numeric version sort must prefer ffmpeg-10.0 over ffmpeg-9.10 and ffmpeg-9.1
        let found =
            find_ffmpeg_in_winget_packages(&tmp, exe_name).expect("should find winget ffmpeg");
        assert_eq!(found, v100_bin.join(exe_name));

        // Direct is_safe_ffmpeg_executable validation checks
        assert!(is_safe_ffmpeg_executable(&v100_bin.join(exe_name)));
        assert!(!is_safe_ffmpeg_executable(&v100_bin)); // directory rejected
        assert!(!is_safe_ffmpeg_executable(&v100_bin.join("missing.exe")));
        assert!(!is_safe_ffmpeg_executable(Path::new("relative/ffmpeg.exe")));
        #[cfg(windows)]
        assert!(!is_safe_ffmpeg_executable(Path::new(
            r"\\attacker\share\ffmpeg.exe"
        )));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn single_frame_mixed_resolutions_truncation_and_malformed_inputs_handled_safely() {
        let mut snap = sample_snapshot();

        // 1. Oversized / malformed data URLs rejected cleanly
        assert!(matches!(
            decode_thumbnail_rgba("not-a-data-url"),
            Err(DvrExportError::DecodeFailed(_))
        ));
        let giant = format!("data:image/jpeg;base64,{}", "A".repeat(MAX_THUMBNAIL_DATA_URL_BYTES + 16));
        assert!(matches!(
            decode_thumbnail_rgba(&giant),
            Err(DvrExportError::DecodeFailed(_))
        ));

        // 2. Output height bounded for extreme portrait aspect ratios
        let (tw, th) = compute_export_video_dimensions(320, 4000, 640, MAX_DVR_EXPORT_HEIGHT);
        assert!(tw >= 2 && tw % 2 == 0);
        assert!(th <= MAX_DVR_EXPORT_HEIGHT && th % 2 == 0);

        // 3. Single-frame animated WebP succeeds cleanly
        snap.frames.truncate(1);
        let one_art = export_dvr_replay(&snap, DvrExportOptions::default(), None).expect("1-frame webp");
        assert_eq!(one_art.frame_count, 1);

        // 4. Mid-session resolution change letterboxes onto uniform canvas cleanly
        let wide_frame = snap.frames[0].clone();
        let mut tall_frame = snap.frames[0].clone();
        tall_frame.id = "dvr-tall".into();
        tall_frame.thumbnail_data_url = make_solid_frame_data_url(180, 240, [48, 24, 32, 255]);
        snap.frames = vec![wide_frame, tall_frame];
        let mixed = export_dvr_replay(&snap, DvrExportOptions::default(), None).expect("mixed-res webp");
        assert_eq!(mixed.frame_count, 2);

        // 5. >120 frames are consistently truncated to MAX_DVR_EXPORT_FRAMES in both WebP & Markdown
        let base_frame = snap.frames[0].clone();
        snap.frames = (0..125)
            .map(|i| {
                let mut f = base_frame.clone();
                f.id = format!("dvr-{i}");
                f
            })
            .collect();
        let md_trunc = export_dvr_replay(
            &snap,
            DvrExportOptions {
                format: DvrExportFormat::Markdown,
                ..Default::default()
            },
            None,
        )
        .expect("truncated md");
        assert_eq!(md_trunc.frame_count, MAX_DVR_EXPORT_FRAMES);
        let md_str = String::from_utf8(md_trunc.bytes).unwrap();
        assert!(md_str.contains("| **Captured DVR Frames** | 120 |"));
    }

    #[test]
    fn write_export_bytes_atomic_creates_overwrites_cleans_temps_and_rejects_dir() {
        let tmp_dir = std::env::temp_dir().join(format!(
            "versyxdesk-dvr-atomic-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&tmp_dir).unwrap();

        // Directory destination must fail
        assert!(write_export_bytes_atomic(&tmp_dir, b"nope").is_err());

        let dest = tmp_dir.join("replay.webp");
        write_export_bytes_atomic(&dest, b"v1-bytes").expect("fresh write");
        assert_eq!(std::fs::read(&dest).unwrap(), b"v1-bytes");

        write_export_bytes_atomic(&dest, b"v2-updated-bytes").expect("atomic overwrite");
        assert_eq!(std::fs::read(&dest).unwrap(), b"v2-updated-bytes");

        // Zero stray `.tmp-*` files left behind
        let entries: Vec<_> = std::fs::read_dir(&tmp_dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        assert_eq!(entries, vec!["replay.webp".to_string()]);

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn empty_timeline_rejected_for_animation_but_allowed_for_markdown() {
        let mut snap = sample_snapshot();
        snap.frames.clear();

        let err = export_dvr_replay(&snap, DvrExportOptions::default(), None).unwrap_err();
        assert_eq!(err, DvrExportError::EmptyTimeline);

        let md = export_dvr_replay(
            &snap,
            DvrExportOptions {
                format: DvrExportFormat::Markdown,
                ..Default::default()
            },
            None,
        )
        .expect("markdown on empty timeline");
        let text = String::from_utf8(md.bytes).unwrap();
        assert!(text.contains("No DVR frames were captured"));
    }

    #[test]
    fn filename_sanitization_and_paired_markdown_path_are_safe() {
        let name = build_dvr_export_filename("..\\My Host / PC?!", DvrExportFormat::Webp);
        assert!(name.starts_with("versyxdesk-dvr-my-host-pc-"));
        assert!(name.ends_with(".webp"));
        assert!(!name.contains('/') && !name.contains('\\') && !name.contains(".."));

        let paired = paired_markdown_path(Path::new("C:\\Exports\\qa-run.webp"));
        assert_eq!(
            paired.file_name().and_then(|s| s.to_str()),
            Some("qa-run-audit.md")
        );
    }

    #[test]
    fn dvr_export_options_deserializes_from_empty_json_object() {
        let opts: DvrExportOptions = serde_json::from_str("{}").expect("empty json defaults");
        assert_eq!(opts, DvrExportOptions::default());
    }

    #[test]
    fn two_tier_high_res_cache_takes_precedence_and_scales_hud_at_hd_and_fhd() {
        use crate::desktop::dvr_cache::DvrSessionCache;
        use crate::desktop::framebuffer::encode_dvr_frame_pair;
        use crate::types::RgbaFrame;

        let root = std::env::temp_dir().join(format!(
            "versyxdesk-dvr-two-tier-{}",
            uuid::Uuid::new_v4()
        ));
        let cache = DvrSessionCache::with_base_dir(root.clone(), "sess-hires-01");

        // Build a synthetic 1920x1080 RGBA frame and encode two-tier pair (1920w high-res + 480w thumb)
        let hi_rgba = RgbaFrame {
            width: 1920,
            height: 1080,
            data: Arc::new(vec![42u8; 1920 * 1080 * 4]),
            seq: 1,
        };
        let (hi_jpeg, thumb_jpeg) =
            encode_dvr_frame_pair(&hi_rgba, 1920, 1920, 84, 480, 74).expect("pair encode");
        let cached_file = cache
            .write_frame("dvr-hi-1", &hi_jpeg)
            .expect("write cached high-res frame");

        // Confirm thumbnail itself is compact 480x270
        let thumb_img = decode_image_bytes_rgba(&thumb_jpeg).expect("decode thumb");
        assert_eq!(thumb_img.dimensions(), (480, 270));

        let mut snap = DvrExportSnapshot {
            session_id: "sess-hires-01".into(),
            host_name: "Studio PC".into(),
            protocol: HostProtocol::Native,
            desktop_width: 1920,
            desktop_height: 1080,
            frames: vec![TimelineFrame {
                id: "dvr-hi-1".into(),
                timestamp: "2026-12-21T00:30:00Z".into(),
                source: ActionSource::Human,
                action_type: "click".into(),
                label: "Click (960, 540)".into(),
                thumbnail_data_url: format!("data:image/jpeg;base64,{}", STANDARD.encode(&thumb_jpeg)),
                desktop_width: Some(1920),
                desktop_height: Some(1080),
                highlight: Some(TimelineActionHighlight {
                    kind: "click".into(),
                    x: 960,
                    y: 540,
                    from_x: None,
                    from_y: None,
                }),
            }],
            actions: Vec::new(),
            high_res_frames: HashMap::from([("dvr-hi-1".to_string(), cached_file)]),
        };

        // 1. Default (1280w HD) reads high-res cache -> 1280x720 + 38px large HUD
        let hd = export_dvr_replay(&snap, DvrExportOptions::default(), None).expect("hd webp");
        assert_eq!(hd.width, 1280);
        assert_eq!(hd.height, 720 + HUD_BAR_HEIGHT_LG);
        assert_eq!(hd.height % 2, 0);

        // 2. Full HD (1920w) preserves native 1920x1080 + 38px large HUD
        let fhd = export_dvr_replay(
            &snap,
            DvrExportOptions {
                max_width: 1920,
                ..Default::default()
            },
            None,
        )
        .expect("fhd webp");
        assert_eq!(fhd.width, 1920);
        assert_eq!(fhd.height, 1080 + HUD_BAR_HEIGHT_LG);
        assert_eq!(fhd.height % 2, 0);

        // 3. When high-res cache is absent, falls back gracefully to 480x270 thumbnail + 24px HUD
        snap.high_res_frames.clear();
        let fallback =
            export_dvr_replay(&snap, DvrExportOptions::default(), None).expect("fallback webp");
        assert_eq!(fallback.width, 480);
        assert_eq!(fallback.height, 270 + HUD_BAR_HEIGHT_SM);

        cache.close();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn region_crop_exports_native_crop_maps_highlights_skips_off_region_and_rejects_invalid() {
        let mut snap = sample_snapshot();
        // Use a full 1280x720 source so a 480x320 crop produces exact 1:1 480x320 pixels
        let frame_1280 = make_solid_frame_data_url(1280, 720, [20, 28, 36, 255]);
        snap.frames.truncate(1);
        snap.frames[0].thumbnail_data_url = frame_1280;
        snap.frames[0].desktop_width = Some(1280);
        snap.frames[0].desktop_height = Some(720);
        snap.frames[0].highlight = Some(TimelineActionHighlight {
            kind: "click".into(),
            x: 640,
            y: 360,
            from_x: None,
            from_y: None,
        });

        let crop = ScreenRegion {
            x: 400,
            y: 200,
            width: 480,
            height: 320,
        };
        let art = export_dvr_replay(
            &snap,
            DvrExportOptions {
                format: DvrExportFormat::Webp,
                max_width: 1920,
                include_highlights: true,
                include_hud: true,
                region: Some(crop),
                ..Default::default()
            },
            None,
        )
        .expect("cropped webp export");
        // Never upscales past cropped 480x320; uses small 24px HUD because 480 < 1100
        assert_eq!(art.width, 480);
        assert_eq!(art.height, 320 + HUD_BAR_HEIGHT_SM);

        // Verify click at (640, 360) maps to center (240, 160) of the 480x320 crop
        let decoded = decode_thumbnail_rgba(&snap.frames[0].thumbnail_data_url).unwrap();
        let opts_in = DvrExportOptions {
            include_highlights: true,
            include_hud: false,
            region: Some(crop),
            ..Default::default()
        };
        let c_in = compose_export_frame(
            &snap,
            &snap.frames[0],
            decoded.clone(),
            0,
            1,
            480,
            320,
            320,
            0,
            1,
            &opts_in,
        );
        let center_idx = ((160 * 480 + 240) * 4) as usize;
        assert_eq!(&c_in.data[center_idx..center_idx + 4], &[255, 255, 255, 255]);

        // Click completely outside the crop (50, 50) must NOT draw onto the cropped canvas
        let mut outside_frame = snap.frames[0].clone();
        outside_frame.highlight = Some(TimelineActionHighlight {
            kind: "click".into(),
            x: 50,
            y: 50,
            from_x: None,
            from_y: None,
        });
        let c_out = compose_export_frame(
            &snap,
            &outside_frame,
            decoded.clone(),
            0,
            1,
            480,
            320,
            320,
            0,
            1,
            &opts_in,
        );
        let c_plain = compose_export_frame(
            &snap,
            &outside_frame,
            decoded,
            0,
            1,
            480,
            320,
            320,
            0,
            1,
            &DvrExportOptions {
                include_highlights: false,
                ..opts_in.clone()
            },
        );
        assert_eq!(c_out.data, c_plain.data);

        // Markdown audit documents the cropped region cleanly
        let md = render_dvr_markdown_audit(&snap, &opts_in, None);
        assert!(md.contains("| **Cropped Region** | `x=400, y=200, 480×320` |"));

        // Zero-area and out-of-bounds crop regions are rejected cleanly
        let zero_err = export_dvr_replay(
            &snap,
            DvrExportOptions {
                region: Some(ScreenRegion {
                    x: 10,
                    y: 10,
                    width: 0,
                    height: 100,
                }),
                ..Default::default()
            },
            None,
        )
        .unwrap_err();
        assert!(matches!(zero_err, DvrExportError::InvalidOptions(_)));

        let oob_err = export_dvr_replay(
            &snap,
            DvrExportOptions {
                region: Some(ScreenRegion {
                    x: 2000,
                    y: 100,
                    width: 200,
                    height: 200,
                }),
                ..Default::default()
            },
            None,
        )
        .unwrap_err();
        assert!(matches!(oob_err, DvrExportError::InvalidOptions(_)));

        // Standalone Markdown also rejects out-of-bounds crop region consistently
        let md_oob_err = export_dvr_replay(
            &snap,
            DvrExportOptions {
                format: DvrExportFormat::Markdown,
                region: Some(ScreenRegion {
                    x: 2000,
                    y: 100,
                    width: 200,
                    height: 200,
                }),
                ..Default::default()
            },
            None,
        )
        .unwrap_err();
        assert!(matches!(md_oob_err, DvrExportError::InvalidOptions(_)));
    }

    #[test]
    fn cropped_drag_clipping_handles_extreme_crossing_and_diagonal_outside_safely() {
        // Pure Liang-Barsky unit checks: (-0.6, 0.4) -> (0.4, -0.6) passes through (-0.1, -0.1)
        assert!(clip_segment_liang_barsky(-0.6, 0.4, 0.4, -0.6, -0.02, 1.02).is_none());
        let cross = clip_segment_liang_barsky(-100.0, 0.5, 100.0, 0.5, -0.02, 1.02)
            .expect("horizontal crossing segment must clip cleanly");
        assert!((cross.0 - -0.02).abs() < 1e-6 && (cross.2 - 1.02).abs() < 1e-6);

        let mut snap = sample_snapshot();
        snap.frames.truncate(1);
        let decoded = decode_thumbnail_rgba(&make_solid_frame_data_url(
            1280,
            720,
            [20, 28, 36, 255],
        ))
        .unwrap();
        let crop = ScreenRegion {
            x: 400,
            y: 200,
            width: 480,
            height: 320,
        };
        let opts = DvrExportOptions {
            include_highlights: true,
            include_hud: false,
            region: Some(crop),
            ..Default::default()
        };

        // 1. Extreme i32::MIN -> i32::MAX drag passing through crop must not overflow or hang
        let mut extreme = snap.frames[0].clone();
        extreme.highlight = Some(TimelineActionHighlight {
            kind: "drag".into(),
            x: i32::MAX,
            y: 360,
            from_x: Some(i32::MIN),
            from_y: Some(360),
        });
        let c_ext = compose_export_frame(
            &snap,
            &extreme,
            decoded.clone(),
            0,
            1,
            480,
            320,
            320,
            0,
            1,
            &opts,
        );
        // Horizontal line at y=160 across center x=240 must be drawn
        let mid_idx = ((160 * 480 + 240) * 4) as usize;
        assert!(c_ext.data[mid_idx] > 180, "clipped drag line should be painted");

        // 2. Diagonal outside corner must paint ZERO pixels
        let mut diag_out = snap.frames[0].clone();
        diag_out.highlight = Some(TimelineActionHighlight {
            kind: "drag".into(),
            x: 520,
            y: 40,
            from_x: Some(200),
            from_y: Some(360),
        });
        let c_diag = compose_export_frame(
            &snap,
            &diag_out,
            decoded.clone(),
            0,
            1,
            480,
            320,
            320,
            0,
            1,
            &opts,
        );
        let c_plain = compose_export_frame(
            &snap,
            &diag_out,
            decoded,
            0,
            1,
            480,
            320,
            320,
            0,
            1,
            &DvrExportOptions {
                include_highlights: false,
                ..opts
            },
        );
        assert_eq!(c_diag.data, c_plain.data);
    }

    #[test]
    fn mixed_resolution_crop_odd_dimensions_and_narrow_hud_work_cleanly() {
        // Frame 0 is smaller 800x600; Frame 1 is 1920x1080. Cropping at x=900,y=300 must succeed
        // using Frame 1's geometry instead of failing on Frame 0, leaving Frame 0 blank.
        let mut snap = sample_snapshot();
        let mut f0 = snap.frames[0].clone();
        f0.id = "dvr-small".into();
        f0.desktop_width = Some(800);
        f0.desktop_height = Some(600);
        f0.thumbnail_data_url = make_solid_frame_data_url(800, 600, [40, 40, 40, 255]);

        let mut f1 = snap.frames[1].clone();
        f1.id = "dvr-large".into();
        f1.desktop_width = Some(1920);
        f1.desktop_height = Some(1080);
        f1.thumbnail_data_url = make_solid_frame_data_url(1920, 1080, [24, 36, 48, 255]);

        snap.desktop_width = 1920;
        snap.desktop_height = 1080;
        snap.frames = vec![f0, f1];

        // Odd crop 481x321 -> even 480x320 + 24px small HUD (<1100w)
        let odd_crop = export_dvr_replay(
            &snap,
            DvrExportOptions {
                format: DvrExportFormat::Webp,
                max_width: 1920,
                include_hud: true,
                region: Some(ScreenRegion {
                    x: 900,
                    y: 300,
                    width: 481,
                    height: 321,
                }),
                ..Default::default()
            },
            None,
        )
        .expect("mixed-res odd crop should succeed");
        assert_eq!(odd_crop.width, 480);
        assert_eq!(odd_crop.width % 2, 0);
        assert_eq!(odd_crop.height, 320 + HUD_BAR_HEIGHT_SM);
        assert_eq!(odd_crop.height % 2, 0);

        // Large crop 1101x601 -> even 1100x600 + 38px large HUD (>=1100w)
        let large_crop = export_dvr_replay(
            &snap,
            DvrExportOptions {
                format: DvrExportFormat::Webp,
                max_width: 1920,
                include_hud: true,
                region: Some(ScreenRegion {
                    x: 100,
                    y: 100,
                    width: 1101,
                    height: 601,
                }),
                ..Default::default()
            },
            None,
        )
        .expect("large odd crop should use large HUD");
        assert_eq!(large_crop.width, 1100);
        assert_eq!(large_crop.height, 600 + HUD_BAR_HEIGHT_LG);
        assert_eq!(large_crop.height % 2, 0);

        // Narrow crop (48x200) HUD must render cleanly without panicking or timestamp overlap
        let narrow = export_dvr_replay(
            &snap,
            DvrExportOptions {
                format: DvrExportFormat::Webp,
                max_width: 1920,
                include_hud: true,
                region: Some(ScreenRegion {
                    x: 900,
                    y: 300,
                    width: 48,
                    height: 200,
                }),
                ..Default::default()
            },
            None,
        )
        .expect("narrow crop with HUD");
        assert_eq!(narrow.width, 48);
        assert_eq!(narrow.height, 200 + HUD_BAR_HEIGHT_SM);

        // Portrait + landscape frames must NOT form a synthetic 1920x1920 union box:
        // crop at (1200, 1200) intersects NEITHER 1080x1920 NOR 1920x1080 and must fail for both
        // Markdown and animated exports consistently.
        let mut p_frame = snap.frames[0].clone();
        p_frame.id = "dvr-portrait".into();
        p_frame.desktop_width = Some(1080);
        p_frame.desktop_height = Some(1920);
        p_frame.thumbnail_data_url = make_solid_frame_data_url(270, 480, [20, 20, 20, 255]);
        snap.frames = vec![p_frame, snap.frames[1].clone()];
        let synthetic_region = ScreenRegion {
            x: 1200,
            y: 1200,
            width: 200,
            height: 200,
        };
        for fmt in [DvrExportFormat::Markdown, DvrExportFormat::Webp] {
            let err = export_dvr_replay(
                &snap,
                DvrExportOptions {
                    format: fmt,
                    region: Some(synthetic_region),
                    ..Default::default()
                },
                None,
            )
            .unwrap_err();
            assert!(
                matches!(err, DvrExportError::InvalidOptions(_)),
                "synthetic bounding box crop must fail consistently for {fmt:?}"
            );
        }
    }

    #[test]
    fn optional_mp4_export_succeeds_when_ffmpeg_is_installed() {
        if !is_ffmpeg_available() {
            return;
        }
        let snap = sample_snapshot();
        let art = export_dvr_replay(
            &snap,
            DvrExportOptions {
                format: DvrExportFormat::Mp4,
                frame_delay_ms: 500,
                include_highlights: true,
                include_hud: true,
                redact_text_inputs: false,
                max_width: 320,
                region: None,
            },
            None,
        )
        .expect("mp4 export with local ffmpeg");
        assert_eq!(art.format, DvrExportFormat::Mp4);
        assert_eq!(art.frame_count, 3);
        assert!(art.bytes.len() > 256);
        assert_eq!(&art.bytes[4..8], b"ftyp");
    }

    #[test]
    fn localized_markdown_audit_localizes_chrome_and_keeps_hud_ascii_safe() {
        let mut snap = sample_snapshot();
        snap.actions.push(RecordedAction {
            id: "act-secret-type".into(),
            timestamp: "2026-12-28T00:00:01Z".into(),
            source: ActionSource::Human,
            label: "Type super-secret-value".into(),
            action: DesktopAction::TypeText {
                text: "super-secret-value".into(),
                submit: Some(true),
                newline_mode: None,
                method: None,
                restore_clipboard: None,
            },
        });
        snap.actions.push(RecordedAction {
            id: "act-secret-clip".into(),
            timestamp: "2026-12-28T00:00:02Z".into(),
            source: ActionSource::Agent,
            label: "Set clipboard clipboard-secret-token".into(),
            action: DesktopAction::ClipboardSet {
                text: "clipboard-secret-token".into(),
            },
        });
        let opts = DvrExportOptions {
            format: DvrExportFormat::Markdown,
            redact_text_inputs: true,
            ..Default::default()
        };
        let pseudo = crate::i18n::ResolvedLanguage::pseudo();
        let md_en = render_dvr_markdown_audit(&snap, &opts, Some("replay.webp"));
        let md_pseudo = render_dvr_markdown_audit_localized(&snap, &opts, Some("replay.webp"), pseudo);
        assert!(md_en.contains("# VersyxDesk Session DVR Audit Report"));
        assert!(!md_pseudo.contains("# VersyxDesk Session DVR Audit Report"));
        // User-authored host name & session ID stay verbatim in localized output.
        assert!(md_pseudo.contains(&snap.host_name));
        assert!(md_pseudo.contains(&snap.session_id));
        // Secret text inputs & clipboard tokens MUST remain redacted under localized export.
        assert!(!md_pseudo.contains("super-secret-value"));
        assert!(!md_pseudo.contains("clipboard-secret-token"));
        // Protocol identifiers in redaction cell stay unmangled inside backticks.
        assert!(md_pseudo.contains("`TypeText`"));
        assert!(md_pseudo.contains("`ClipboardSet`"));
        // Pseudo-locale image alt escapes outer `[...]` so Markdown never emits `![[...]]`.
        assert!(!md_pseudo.contains("![["));
        assert!(md_pseudo.contains(r"![\["));

        // .mp4 replay link escapes pseudo-locale outer brackets while keeping filename inside
        // a Rust-controlled code span (and literal `|` without table backslash).
        let md_mp4_pseudo =
            render_dvr_markdown_audit_localized(&snap, &opts, Some("Demo [QA]|1.MP4"), pseudo);
        assert!(!md_mp4_pseudo.contains("- [["));
        assert!(md_mp4_pseudo.contains("`Demo [QA]|1.MP4`"));
        assert!(!md_mp4_pseudo.contains(r"`Demo [QA]\|1.MP4`"));

        // export_dvr_replay_localized produces UTF-8 localized Markdown bytes with secrets redacted.
        let art = export_dvr_replay_localized(&snap, opts, Some("Demo [QA].MP4"), pseudo)
            .expect("localized markdown export");
        let art_md = String::from_utf8(art.bytes).expect("valid utf-8 markdown");
        assert!(!art_md.contains("super-secret-value"));
        assert!(!art_md.contains("clipboard-secret-token"));
        assert!(art_md.contains("`Demo [QA].MP4`"));

        // 5x7 bitmap HUD source tags remain strictly ASCII even in non-ASCII locales.
        for src in [
            ActionSource::Human,
            ActionSource::Agent,
            ActionSource::Mcp,
            ActionSource::Api,
        ] {
            let hud_tag = format_source(src);
            assert!(hud_tag.is_ascii() && !hud_tag.trim().is_empty());
        }
    }
}
