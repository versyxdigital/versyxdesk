use crate::store::config::{resolve_data_dir, restrict_path_to_owner};
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// High-res cached DVR capture maximum dimensions (1080p landscape or portrait, never upscales).
pub const DVR_HIGH_RES_MAX_WIDTH: u32 = 1920;
pub const DVR_HIGH_RES_MAX_HEIGHT: u32 = 1920;
pub const DVR_HIGH_RES_JPEG_QUALITY: u8 = 84;

/// Compact in-RAM thumbnail dimensions for the sidebar filmstrip and WS/REST timeline events.
pub const DVR_THUMBNAIL_MAX_WIDTH: u32 = 480;
pub const DVR_THUMBNAIL_JPEG_QUALITY: u8 = 74;

/// Hard upper bound on any single cached high-res JPEG read from disk (prevents OOM on tamper).
pub const MAX_CACHED_DVR_JPEG_BYTES: usize = 8 * 1024 * 1024;

/// Process-local lock serializing `pid-<pid>` directory creation/removal across concurrent
/// sessions so one session dropping its empty `pid-<pid>` dir can never race another session
/// creating `<pid_dir>/<session_id>`.
static PID_DIR_LOCK: Mutex<()> = Mutex::new(());

#[cfg(windows)]
fn is_symlink_or_reparse(meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
    meta.file_type().is_symlink() || (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0
}

#[cfg(not(windows))]
fn is_symlink_or_reparse(meta: &fs::Metadata) -> bool {
    meta.file_type().is_symlink()
}

/// Returns `true` when removing `meta` requires `fs::remove_dir` rather than `fs::remove_file`.
/// On Windows, `Metadata::is_dir()` returns `false` for directory symlinks (`mklink /D`), even
/// though Windows requires `RemoveDirectoryW` (`fs::remove_dir`) to unlink them.
#[cfg(windows)]
fn needs_remove_dir(meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x0010;
    meta.is_dir() || (meta.file_attributes() & FILE_ATTRIBUTE_DIRECTORY) != 0
}

#[cfg(not(windows))]
fn needs_remove_dir(meta: &fs::Metadata) -> bool {
    meta.is_dir() && !meta.file_type().is_symlink()
}

fn is_safe_cache_token(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Ensures `dir` exists as a real (non-symlink, non-reparse) owner-restricted directory, handling
/// concurrent `AlreadyExists` creation races safely and failing closed if ACL hardening fails.
fn ensure_safe_owner_dir(dir: &Path) -> Result<(), String> {
    let verify_existing = |meta: &fs::Metadata| -> Result<(), String> {
        if is_symlink_or_reparse(meta) {
            return Err(format!(
                "Refusing to use symlink or reparse point for DVR cache: {}",
                dir.display()
            ));
        }
        if !meta.is_dir() {
            return Err(format!(
                "DVR cache path exists and is not a directory: {}",
                dir.display()
            ));
        }
        Ok(())
    };

    match fs::symlink_metadata(dir) {
        Ok(meta) => verify_existing(&meta)?,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => match fs::create_dir(dir) {
            Ok(()) => {}
            Err(create_err) if create_err.kind() == std::io::ErrorKind::AlreadyExists => {
                let meta = fs::symlink_metadata(dir).map_err(|e| {
                    format!(
                        "Failed verifying concurrently created DVR cache dir {}: {e}",
                        dir.display()
                    )
                })?;
                verify_existing(&meta)?;
            }
            Err(create_err) => {
                return Err(format!(
                    "Failed creating DVR cache dir {}: {create_err}",
                    dir.display()
                ));
            }
        },
        Err(err) => {
            return Err(format!(
                "Failed inspecting DVR cache dir {}: {err}",
                dir.display()
            ));
        }
    }

    if let Err(err) = restrict_path_to_owner(dir) {
        tracing::warn!(
            path = %dir.display(),
            error = %err,
            "Failed applying owner-only ACL to DVR cache directory; refusing unhardened write"
        );
        return Err(err);
    }
    Ok(())
}

/// Verifies `dir` exists as a real non-symlink directory (creating it if missing, without altering
/// ACLs on pre-existing parent roots such as `%TEMP%` or `<data_dir>`).
fn ensure_existing_non_symlink_parent(dir: &Path) -> Result<(), String> {
    match fs::symlink_metadata(dir) {
        Ok(meta) => {
            if is_symlink_or_reparse(&meta) {
                return Err(format!(
                    "Refusing to traverse symlink or reparse parent for DVR cache: {}",
                    dir.display()
                ));
            }
            if !meta.is_dir() {
                return Err(format!(
                    "DVR cache parent is not a directory: {}",
                    dir.display()
                ));
            }
            Ok(())
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir_all(dir).map_err(|e| {
                format!(
                    "Failed creating DVR cache parent {}: {e}",
                    dir.display()
                )
            })
        }
        Err(err) => Err(format!(
            "Failed inspecting DVR cache parent {}: {err}",
            dir.display()
        )),
    }
}

/// Recursively deletes a directory tree without ever following symlinks or Windows reparse points.
fn remove_dir_tree_no_follow(root: &Path, depth: u8) {
    if depth > 4 {
        return;
    }
    let Ok(meta) = fs::symlink_metadata(root) else {
        return;
    };
    if is_symlink_or_reparse(&meta) || !meta.is_dir() {
        return;
    }
    if let Ok(entries) = fs::read_dir(root) {
        for entry in entries.take(512).flatten() {
            let path = entry.path();
            let Ok(child_meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if is_symlink_or_reparse(&child_meta) {
                // Never follow symlinks/junctions; unlink only the reparse link itself.
                if needs_remove_dir(&child_meta) {
                    let _ = fs::remove_dir(&path);
                } else {
                    let _ = fs::remove_file(&path);
                }
            } else if child_meta.is_dir() {
                remove_dir_tree_no_follow(&path, depth + 1);
            } else {
                let _ = fs::remove_file(&path);
            }
        }
    }
    let _ = fs::remove_dir(root);
}

#[derive(Debug)]
struct CachedSessionDir {
    dir: PathBuf,
    pid_dir: PathBuf,
}

impl Drop for CachedSessionDir {
    fn drop(&mut self) {
        remove_dir_tree_no_follow(&self.dir, 0);
        // Serialize empty `pid-<pid>` removal against concurrent session directory creation.
        let _pid_guard = PID_DIR_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _ = fs::remove_dir(&self.pid_dir);
    }
}

/// RAII handle to a single high-resolution DVR frame JPEG stored in the owner-protected ephemeral
/// session cache.
///
/// Cloning an `Arc<CachedFrameFile>` into a [`crate::desktop::dvr_export::DvrExportSnapshot`] keeps
/// the file alive on disk for the duration of an in-flight export even if the session evicts old
/// frames, clears its timeline, or disposes concurrently. When the final `Arc` drops, the file (and
/// its session directory once empty) is deleted automatically.
#[derive(Debug)]
pub struct CachedFrameFile {
    path: PathBuf,
    _session_dir: Arc<CachedSessionDir>,
}

impl CachedFrameFile {
    /// Reads the cached JPEG bytes from disk without following symlinks/reparse points (eliminating
    /// check-then-open TOCTOU on Windows via `FILE_FLAG_OPEN_REPARSE_POINT`) and enforcing the
    /// [`MAX_CACHED_DVR_JPEG_BYTES`] safety cap.
    pub fn read_bytes(&self) -> std::io::Result<Vec<u8>> {
        let mut opts = OpenOptions::new();
        opts.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
            opts.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
        }
        #[cfg(not(windows))]
        {
            let pre_meta = fs::symlink_metadata(&self.path)?;
            if is_symlink_or_reparse(&pre_meta) || !pre_meta.is_file() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "Cached DVR frame is not a regular local file.",
                ));
            }
        }
        let file = opts.open(&self.path)?;
        let meta = file.metadata()?;
        if is_symlink_or_reparse(&meta) || !meta.is_file() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "Cached DVR frame is not a regular local file.",
            ));
        }
        let cap = usize::try_from(meta.len())
            .unwrap_or(MAX_CACHED_DVR_JPEG_BYTES)
            .min(MAX_CACHED_DVR_JPEG_BYTES);
        let mut buf = Vec::with_capacity(cap);
        file.take((MAX_CACHED_DVR_JPEG_BYTES as u64) + 1)
            .read_to_end(&mut buf)?;
        if buf.len() > MAX_CACHED_DVR_JPEG_BYTES {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "Cached DVR frame exceeds 8 MiB safety cap.",
            ));
        }
        Ok(buf)
    }

    #[cfg(test)]
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for CachedFrameFile {
    fn drop(&mut self) {
        if let Ok(meta) = fs::symlink_metadata(&self.path)
            && !is_symlink_or_reparse(&meta)
            && meta.is_file()
        {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// Manages the ephemeral per-session disk cache for high-resolution DVR capture frames.
///
/// Layout: `<data_dir>/cache/dvr/pid-<pid>/<session_id>/<frame_id>.jpg`
/// Directories are created lazily on first frame write and hardened with owner-only ACLs.
#[derive(Debug)]
pub struct DvrSessionCache {
    base_dir: PathBuf,
    harden_cache_parent: bool,
    session_id: String,
    dir_guard: Mutex<Option<Arc<CachedSessionDir>>>,
    closed: AtomicBool,
}

impl DvrSessionCache {
    pub fn new(session_id: impl Into<String>) -> Self {
        Self {
            base_dir: default_dvr_cache_root(),
            harden_cache_parent: true,
            session_id: session_id.into(),
            dir_guard: Mutex::new(None),
            closed: AtomicBool::new(false),
        }
    }

    /// Creates a cache rooted at an explicit `base_dir` (never mutates ACLs on `base_dir.parent()`).
    pub fn with_base_dir(base_dir: PathBuf, session_id: impl Into<String>) -> Self {
        Self {
            base_dir,
            harden_cache_parent: false,
            session_id: session_id.into(),
            dir_guard: Mutex::new(None),
            closed: AtomicBool::new(false),
        }
    }

    fn ensure_session_dir(&self) -> Result<Arc<CachedSessionDir>, String> {
        let mut guard = self
            .dir_guard
            .lock()
            .map_err(|_| "DVR session cache mutex poisoned.".to_string())?;
        if self.closed.load(Ordering::Acquire) {
            return Err("DVR session cache is closed.".into());
        }
        if let Some(ref existing) = *guard {
            return Ok(existing.clone());
        }
        if !is_safe_cache_token(&self.session_id) {
            return Err(format!(
                "Invalid session id for DVR cache: {}",
                self.session_id
            ));
        }

        let _pid_guard = PID_DIR_LOCK.lock().unwrap_or_else(|e| e.into_inner());

        // Never mutate ACLs on arbitrary caller parents (e.g. `%TEMP%` or `/tmp` in tests).
        // Only harden `<data_dir>/cache` when rooted under `resolve_data_dir()`.
        if self.harden_cache_parent {
            if let Some(cache_dir) = self.base_dir.parent() {
                if let Some(data_dir) = cache_dir.parent() {
                    ensure_existing_non_symlink_parent(data_dir)?;
                }
                ensure_safe_owner_dir(cache_dir)?;
            }
        } else if let Some(parent) = self.base_dir.parent()
            && !parent.as_os_str().is_empty()
        {
            ensure_existing_non_symlink_parent(parent)?;
        }

        ensure_safe_owner_dir(&self.base_dir)?;

        let pid_dir = self.base_dir.join(format!("pid-{}", std::process::id()));
        ensure_safe_owner_dir(&pid_dir)?;

        let session_dir = pid_dir.join(&self.session_id);
        ensure_safe_owner_dir(&session_dir)?;

        let dir_arc = Arc::new(CachedSessionDir {
            dir: session_dir,
            pid_dir,
        });
        *guard = Some(dir_arc.clone());
        Ok(dir_arc)
    }

    /// Writes `jpeg_bytes` into a unique `<frame_id>.jpg` inside the session's owner-restricted
    /// cache directory and returns an RAII [`CachedFrameFile`] handle.
    pub fn write_frame(
        &self,
        frame_id: &str,
        jpeg_bytes: &[u8],
    ) -> Result<Arc<CachedFrameFile>, String> {
        if self.closed.load(Ordering::Acquire) {
            return Err("DVR session cache is closed.".into());
        }
        if !is_safe_cache_token(frame_id) {
            return Err(format!("Invalid DVR frame id for cache: {frame_id}"));
        }
        if jpeg_bytes.is_empty() || jpeg_bytes.len() > MAX_CACHED_DVR_JPEG_BYTES {
            return Err(format!(
                "DVR frame JPEG payload length {} outside allowed range.",
                jpeg_bytes.len()
            ));
        }
        let session_dir = self.ensure_session_dir()?;
        let target = session_dir.dir.join(format!("{frame_id}.jpg"));

        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts.open(&target).map_err(|e| {
            format!(
                "Failed creating cached DVR frame {}: {e}",
                target.display()
            )
        })?;
        if let Err(err) = file.write_all(jpeg_bytes) {
            drop(file);
            let _ = fs::remove_file(&target);
            return Err(format!(
                "Failed writing cached DVR frame {}: {err}",
                target.display()
            ));
        }
        drop(file);
        Ok(Arc::new(CachedFrameFile {
            path: target,
            _session_dir: session_dir,
        }))
    }

    /// Marks the cache closed without touching disk so late background workers immediately stop
    /// writing while blocking directory cleanup is offloaded to a background thread.
    pub fn mark_closed(&self) {
        self.closed.store(true, Ordering::Release);
    }

    /// Closes the cache and releases the session's hold on its cache directory. Subsequent writes
    /// are rejected so late background capture workers cannot recreate the directory after session
    /// disposal. Any live [`CachedFrameFile`] handles cloned into an in-flight export keep the
    /// directory alive until they drop, at which point the directory is deleted automatically.
    pub fn close(&self) {
        let old = {
            let mut guard = self.dir_guard.lock().unwrap_or_else(|e| e.into_inner());
            self.closed.store(true, Ordering::Release);
            guard.take()
        };
        drop(old);
    }
}

pub fn default_dvr_cache_root() -> PathBuf {
    resolve_data_dir().join("cache").join("dvr")
}

/// Sweeps orphaned `pid-<pid>` directories left behind by previously crashed or force-killed
/// VersyxDesk processes inside `<data_dir>/cache/dvr`.
pub fn cleanup_stale_dvr_caches() {
    cleanup_stale_dvr_caches_in(&default_dvr_cache_root());
}

pub fn cleanup_stale_dvr_caches_in(base_dir: &Path) {
    let Ok(root_meta) = fs::symlink_metadata(base_dir) else {
        return;
    };
    if is_symlink_or_reparse(&root_meta) || !root_meta.is_dir() {
        return;
    }
    let Ok(rd) = fs::read_dir(base_dir) else {
        return;
    };
    let my_pid = std::process::id();
    for entry in rd.take(256).flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        let Some(pid_str) = name_str.strip_prefix("pid-") else {
            continue;
        };
        let Ok(pid) = pid_str.parse::<u32>() else {
            continue;
        };
        if pid == my_pid || is_process_alive(pid) {
            continue;
        }
        let path = entry.path();
        if let Ok(meta) = fs::symlink_metadata(&path)
            && !is_symlink_or_reparse(&meta)
            && meta.is_dir()
        {
            remove_dir_tree_no_follow(&path, 0);
        }
    }
}

#[cfg(windows)]
fn is_process_alive(pid: u32) -> bool {
    use windows::Win32::Foundation::{CloseHandle, ERROR_INVALID_PARAMETER, STILL_ACTIVE};
    use windows::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    if pid == 0 || pid == std::process::id() {
        return true;
    }
    // SAFETY: Queries process exit code using a read-only handle and always closes it.
    unsafe {
        match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            Ok(handle) => {
                let mut exit_code: u32 = 0;
                let ok = GetExitCodeProcess(handle, &mut exit_code).is_ok();
                let _ = CloseHandle(handle);
                !ok || exit_code == STILL_ACTIVE.0 as u32
            }
            Err(err) => {
                // Fail-closed: only treat `ERROR_INVALID_PARAMETER` (non-existent PID) as
                // definitively dead; `ERROR_ACCESS_DENIED` or transient errors keep the dir safe.
                err.code() != ERROR_INVALID_PARAMETER.to_hresult()
            }
        }
    }
}

#[cfg(not(windows))]
fn is_process_alive(pid: u32) -> bool {
    if pid == 0 || pid == std::process::id() {
        return true;
    }
    Path::new(&format!("/proc/{pid}")).exists()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_read_and_raii_drop_cleans_up_files_and_session_dir() {
        let root = std::env::temp_dir().join(format!(
            "versyxdesk-dvr-cache-test-{}",
            uuid::Uuid::new_v4()
        ));
        let cache = DvrSessionCache::with_base_dir(root.clone(), "sess-abc123");

        let f1 = cache
            .write_frame("dvr-0001", b"\xFF\xD8\xFF\xE0stub-jpeg-1")
            .expect("write frame 1");
        let f2 = cache
            .write_frame("dvr-0002", b"\xFF\xD8\xFF\xE0stub-jpeg-2")
            .expect("write frame 2");

        let p1 = f1.path().to_path_buf();
        let p2 = f2.path().to_path_buf();
        let session_dir = p1.parent().unwrap().to_path_buf();
        assert!(p1.is_file());
        assert!(p2.is_file());
        assert_eq!(f1.read_bytes().unwrap(), b"\xFF\xD8\xFF\xE0stub-jpeg-1");

        // Clone f1 to simulate an in-flight export snapshot holding onto a frame
        let snapshot_ref = f1.clone();
        drop(f1);
        assert!(p1.is_file(), "snapshot Arc should keep file alive on disk");

        // Evict f2 immediately -> deleted right away
        drop(f2);
        assert!(!p2.exists(), "dropping final Arc must delete cached JPEG");

        // Session disposes while snapshot is still in flight -> session dir stays alive until snapshot drops
        cache.close();
        assert!(p1.is_file());
        assert!(session_dir.is_dir());
        assert!(
            cache.write_frame("dvr-after-close", b"abc").is_err(),
            "writes after close must be rejected"
        );

        // Snapshot finishes -> file and session dir are automatically cleaned up
        drop(snapshot_ref);
        assert!(!p1.exists());
        assert!(!session_dir.exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_invalid_tokens_and_oversized_payloads() {
        let root = std::env::temp_dir().join(format!(
            "versyxdesk-dvr-cache-invalid-{}",
            uuid::Uuid::new_v4()
        ));
        let cache = DvrSessionCache::with_base_dir(root.clone(), "sess-valid");
        assert!(cache.write_frame("../escape", b"abc").is_err());
        assert!(cache.write_frame("a/b", b"abc").is_err());
        assert!(cache.write_frame("", b"abc").is_err());
        assert!(cache.write_frame("dvr-empty", b"").is_err());

        let bad_sess = DvrSessionCache::with_base_dir(root.clone(), "..\\evil");
        assert!(bad_sess.write_frame("dvr-1", b"abc").is_err());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn concurrent_sessions_share_pid_dir_without_creation_or_drop_races() {
        let root = std::env::temp_dir().join(format!(
            "versyxdesk-dvr-cache-conc-{}",
            uuid::Uuid::new_v4()
        ));
        let mut handles = Vec::new();
        for i in 0..8 {
            let base = root.clone();
            handles.push(std::thread::spawn(move || {
                for round in 0..4 {
                    let cache = DvrSessionCache::with_base_dir(
                        base.clone(),
                        format!("sess-{i}-{round}"),
                    );
                    let f = cache
                        .write_frame("dvr-frame-1", b"\xFF\xD8\xFF\xE0concurrent")
                        .expect("concurrent write must succeed");
                    assert_eq!(f.read_bytes().unwrap(), b"\xFF\xD8\xFF\xE0concurrent");
                    drop(f);
                    cache.close();
                }
            }));
        }
        for h in handles {
            h.join().expect("worker thread panicked");
        }
        // After all sessions close, the shared `pid-<pid>` dir should be cleaned up automatically
        assert!(!root.join(format!("pid-{}", std::process::id())).exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn stale_pid_cleanup_removes_dead_pid_and_preserves_live_pid() {
        let root = std::env::temp_dir().join(format!(
            "versyxdesk-dvr-cache-stale-{}",
            uuid::Uuid::new_v4()
        ));
        let live_dir = root.join(format!("pid-{}", std::process::id())).join("sess-live");
        // PID 4_000_004 is safely outside realistic running Windows PIDs (and divisible by 4)
        let dead_pid = 4_000_004u32;
        assert!(!is_process_alive(dead_pid));
        let dead_dir = root.join(format!("pid-{dead_pid}")).join("sess-dead");
        fs::create_dir_all(&live_dir).unwrap();
        fs::create_dir_all(&dead_dir).unwrap();
        fs::write(live_dir.join("dvr-1.jpg"), b"live").unwrap();
        fs::write(dead_dir.join("dvr-1.jpg"), b"dead").unwrap();

        cleanup_stale_dvr_caches_in(&root);

        assert!(live_dir.join("dvr-1.jpg").is_file());
        assert!(!root.join(format!("pid-{dead_pid}")).exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    #[test]
    fn junction_reparse_point_is_rejected_and_never_followed_on_cleanup() {
        use std::os::windows::process::CommandExt;
        use std::process::Command;

        let outer = std::env::temp_dir().join(format!(
            "versyxdesk-dvr-cache-junc-{}",
            uuid::Uuid::new_v4()
        ));
        let victim_dir = outer.join("victim");
        let victim_file = victim_dir.join("keep.txt");
        let cache_root = outer.join("dvr");
        let dead_pid = 4_000_008u32;
        assert!(!is_process_alive(dead_pid));
        let dead_pid_dir = cache_root.join(format!("pid-{dead_pid}"));
        fs::create_dir_all(&victim_dir).unwrap();
        fs::create_dir_all(&dead_pid_dir).unwrap();
        fs::write(&victim_file, b"must-survive").unwrap();

        // Create an NTFS junction (no admin privileges required on Windows) inside dead_pid_dir
        let link_inside = dead_pid_dir.join("sess-junc");
        let status = Command::new("cmd.exe")
            .args([
                "/C",
                "mklink",
                "/J",
                &link_inside.to_string_lossy(),
                &victim_dir.to_string_lossy(),
            ])
            .creation_flags(0x0800_0000)
            .status()
            .expect("mklink /J");
        assert!(status.success(), "mklink /J should succeed");

        // 1. Writing through a junction base_dir must be rejected
        let junc_base_cache = DvrSessionCache::with_base_dir(link_inside.clone(), "sess-x");
        assert!(junc_base_cache.write_frame("dvr-1", b"nope").is_err());

        // 2. Stale PID cleanup removes the junction itself WITHOUT deleting victim_dir contents!
        cleanup_stale_dvr_caches_in(&cache_root);
        assert!(
            !dead_pid_dir.exists(),
            "dead pid dir including junction link itself should be removed"
        );
        assert!(
            victim_file.is_file(),
            "junction target contents MUST survive cleanup untouched"
        );

        let _ = fs::remove_dir_all(&outer);
    }

    #[test]
    fn read_bytes_rejects_oversized_or_tampered_cached_file() {
        let root = std::env::temp_dir().join(format!(
            "versyxdesk-dvr-cache-cap-{}",
            uuid::Uuid::new_v4()
        ));
        let cache = DvrSessionCache::with_base_dir(root.clone(), "sess-cap");
        let f = cache
            .write_frame("dvr-cap", b"\xFF\xD8\xFF\xE0ok")
            .expect("write initial frame");
        // Tamper the cached file on disk to exceed MAX_CACHED_DVR_JPEG_BYTES (8 MiB)
        let oversized = vec![0xAAu8; MAX_CACHED_DVR_JPEG_BYTES + 16];
        fs::write(f.path(), &oversized).expect("tamper oversized file");
        let err = f.read_bytes().unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
        drop(f);
        cache.close();
        let _ = fs::remove_dir_all(&root);
    }
}
