//! Hardened, off-Tokio sandboxed `RDPDR` (MS-RDPEFS) drive redirection backend mounting a single
//! user-chosen local folder as `\\tsclient\VersyxDesk` on Direct RDP sessions.
//!
//! Security & threading invariants:
//! - Strictly opt-in (`host.rdp_drive_redirection == Some(true)`), never exposing full drive letters.
//! - Zero blocking filesystem I/O on Tokio async workers: all disk operations run on a dedicated
//!   `versyxdesk-rdp-drive` OS thread whose completions wake the RDP loop via `wake_tx` and are
//!   drained by `BoundedRdpdrSvc::poll_deferred_messages()`.
//! - Enforces a strict 2 MiB SVC message cap (`MAX_RDPDR_CHANNEL_MSG_BYTES`), 128 in-flight IRP
//!   queue cap, 256 open handle cap, 1 MiB per-Read cap, 2 GiB max file size cap, and 10,000-entry
//!   directory enumeration cap.
//! - Blocks path traversal (`..`, `.`), NTFS Alternate Data Streams (`:`), Windows reserved DOS
//!   device names (`CON`, `NUL`, `COM1`..`COM9`, `COM¹`..`COM³`, `LPT1`..`LPT9`, etc.), trailing
//!   dots/spaces, and symlinks / NTFS junctions / non-Cloud-Files reparse points at every segment.
//! - Read-only mode fails closed with `STATUS_MEDIA_WRITE_PROTECTED` on any mutating Create, Write,
//!   SetInformation, Rename, or Delete-on-Close IRP.

use crate::desktop::native_proto::{
    is_disallowed_reparse_path, move_file_no_replace, validate_dir_chain_no_disallowed_reparse,
    validate_opened_regular_file_under_base_dir,
};
use crate::store::config::sanitize_optional_rdp_shared_dir;
use crate::types::RdpDriveActivityEntry;
use chrono::Utc;
use ironrdp_pdu::gcc::{ChannelName, ChannelOptions};
use ironrdp_pdu::ironrdp_core::impl_as_any;
use ironrdp_pdu::PduResult;
use ironrdp_rdpdr::pdu::efs::{
    AnyIoCtlCode, Boolean as RdpBool, Characteristics, ClientDriveLockControlResponse,
    ClientDriveNotifyChangeDirectoryResponse, ClientDriveQueryDirectoryResponse,
    ClientDriveQueryInformationResponse, ClientDriveQuerySecurityResponse,
    ClientDriveQueryVolumeInformationResponse, ClientDriveSetInformationResponse,
    ClientDriveSetSecurityResponse, CreateDisposition, CreateOptions, DecodedDeviceControlRequest,
    DesiredAccess, DeviceCloseRequest, DeviceCloseResponse, DeviceControlRequest,
    DeviceControlResponse, DeviceCreateRequest, DeviceCreateResponse, DeviceFlushBuffersRequest,
    DeviceFlushBuffersResponse, DeviceIoRequest, DeviceIoResponse, DeviceReadRequest,
    DeviceReadResponse, DeviceWriteRequest, DeviceWriteResponse, FileAttributeTagInformation,
    FileAttributes, FileBasicInformation, FileBothDirectoryInformation, FileDirectoryInformation,
    FileFullDirectoryInformation, FileInformationClass, FileInformationClassLevel,
    FileNamesInformation, FileStandardInformation, FileSystemAttributes,
    FileSystemInformationClass, FileSystemInformationClassLevel, FileFsAttributeInformation,
    FileFsDeviceInformation, FileFsFullSizeInformation, FileFsSizeInformation,
    FileFsVolumeInformation, Information as CreateInfo, NtStatus, ServerDeviceAnnounceResponse,
    ServerDriveIoRequest, ServerDriveLockControlRequest, ServerDriveNotifyChangeDirectoryRequest,
    ServerDriveQueryDirectoryRequest, ServerDriveQueryInformationRequest,
    ServerDriveQueryVolumeInformationRequest, ServerDriveSetInformationRequest,
};
use ironrdp_rdpdr::pdu::esc::{ScardCall, ScardIoCtlCode};
use ironrdp_rdpdr::pdu::RdpdrPdu;
use ironrdp_rdpdr::{Rdpdr, RdpdrBackend};
use ironrdp_svc::{CompressionCondition, SvcClientProcessor, SvcMessage, SvcProcessor};
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, mpsc as std_mpsc};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::sync::mpsc as tokio_mpsc;

/// Hard cap on any reassembled `rdpdr` SVC channel message (2 MiB).
pub const MAX_RDPDR_CHANNEL_MSG_BYTES: usize = 2 * 1024 * 1024;
/// Fixed RDPDR device ID for the single sandboxed `\\tsclient\VersyxDesk` drive.
pub const RDP_DRIVE_DEVICE_ID: u32 = 1;
/// Share name visible inside the remote RDP session (`\\tsclient\VersyxDesk`).
pub const RDP_DRIVE_SHARE_NAME: &str = "VersyxDesk";
/// Maximum RDPDR completion messages flushed in a single event-loop tick so pipelined 1 MiB reads
/// never allocate >16 MiB at once or starve FastPath input/graphics.
const MAX_RDPDR_COMPLETIONS_PER_TICK: usize = 16;
/// Bounded concurrent in-flight IRPs queued to the blocking worker thread.
const MAX_PENDING_WORKER_IRPS: usize = 128;
/// Bounded open file/directory handle cap per RDP session.
pub const MAX_RDPDR_OPEN_HANDLES: usize = 256;
/// Hard per-file size limit (2 GiB).
pub const MAX_RDPDR_FILE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
/// Hard per-Read response size limit (1 MiB).
pub const MAX_RDPDR_READ_BYTES: usize = 1024 * 1024;
/// Maximum directory entries snapshotted per directory query handle.
const MAX_RDPDR_DIR_ENTRIES: usize = 10_000;
/// Maximum nested path depth inside the jail.
const MAX_RDPDR_PATH_DEPTH: usize = 32;
/// Maximum path length inside the jail.
const MAX_RDPDR_PATH_CHARS: usize = 512;
/// Windows FILE_DEVICE_DISK constant.
const FILE_DEVICE_DISK: u32 = 0x0000_0007;
/// Windows FILETIME epoch offset between 1601-01-01 and 1970-01-01 in 100-ns ticks.
const WINDOWS_TICK_EPOCH_DIFF: u64 = 116_444_736_000_000_000;

/// Bounded `SvcProcessor` wrapper enforcing `MAX_RDPDR_CHANNEL_MSG_BYTES` on static `rdpdr`
/// wire reassembly before `ironrdp-rdpdr` decodes any PDU.
#[derive(Debug)]
pub struct BoundedRdpdrSvc(Rdpdr);

impl BoundedRdpdrSvc {
    pub fn new(inner: Rdpdr) -> Self {
        Self(inner)
    }

    pub fn poll_deferred_messages(&mut self) -> PduResult<Vec<SvcMessage>> {
        self.0.poll_deferred_messages()
    }
}

impl_as_any!(BoundedRdpdrSvc);

impl SvcProcessor for BoundedRdpdrSvc {
    fn channel_name(&self) -> ChannelName {
        self.0.channel_name()
    }

    fn compression_condition(&self) -> CompressionCondition {
        self.0.compression_condition()
    }

    fn channel_options(&self) -> ChannelOptions {
        self.0.channel_options()
    }

    fn max_message_size(&self) -> Option<usize> {
        Some(MAX_RDPDR_CHANNEL_MSG_BYTES)
    }

    fn message_context(&self) -> Option<u64> {
        self.0.message_context()
    }

    fn start(&mut self) -> PduResult<Vec<SvcMessage>> {
        self.0.start()
    }

    fn process(&mut self, payload: &[u8]) -> PduResult<Vec<SvcMessage>> {
        self.0.process(payload)
    }

    fn process_with_context(&mut self, context: u64, payload: &[u8]) -> PduResult<Vec<SvcMessage>> {
        self.0.process_with_context(context, payload)
    }
}

impl SvcClientProcessor for BoundedRdpdrSvc {}

/// Resolves, creates (if missing), and strictly validates the local folder backing
/// `\\tsclient\VersyxDesk`. Must be called on a blocking thread (never on a Tokio async worker).
pub fn resolve_and_prepare_rdp_shared_dir(configured: Option<&str>) -> Result<PathBuf, String> {
    let target = match configured.map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => {
            let clean = sanitize_optional_rdp_shared_dir(raw).ok_or_else(|| {
                "Invalid RDP Shared Folder path (must be a non-root local folder without traversal, UNC prefix, or reserved names)."
                    .to_string()
            })?;
            PathBuf::from(clean)
        }
        None => {
            let base = dirs::download_dir()
                .or_else(dirs::home_dir)
                .ok_or_else(|| {
                    "Could not resolve local Downloads/Home folder for RDP Shared Drive."
                        .to_string()
                })?;
            let candidate = base.join("VersyxDesk RDP Share");
            let candidate_str = candidate.to_string_lossy();
            let clean = sanitize_optional_rdp_shared_dir(&candidate_str).ok_or_else(|| {
                "Default RDP Shared Folder resolves to an unsupported UNC or root path; configure a local folder in Edit Host."
                    .to_string()
            })?;
            PathBuf::from(clean)
        }
    };

    validate_dir_chain_no_disallowed_reparse(&target)?;
    fs::create_dir_all(&target)
        .map_err(|e| format!("Failed creating RDP Shared Folder '{}': {e}", target.display()))?;
    validate_dir_chain_no_disallowed_reparse(&target)?;
    let meta = fs::symlink_metadata(&target)
        .map_err(|e| format!("Failed inspecting RDP Shared Folder '{}': {e}", target.display()))?;
    if !meta.is_dir() || is_disallowed_reparse_path(&target)? {
        return Err(format!(
            "RDP Shared Folder '{}' must be a real directory (not a symlink or NTFS junction).",
            target.display()
        ));
    }
    let canonical = fs::canonicalize(&target).map_err(|e| {
        format!(
            "Failed canonicalizing RDP Shared Folder '{}': {e}",
            target.display()
        )
    })?;
    Ok(canonical)
}

/// Formats a canonicalized path cleanly for user-facing display (`\\?\C:\...` -> `C:\...`,
/// `\\?\UNC\server\share` -> `\\server\share`).
pub fn display_rdp_shared_dir(canonical: &Path) -> String {
    let raw = canonical.to_string_lossy();
    if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else {
        raw.strip_prefix(r"\\?\").unwrap_or(&raw).to_string()
    }
}

fn is_windows_reserved_device_name(seg: &str) -> bool {
    let stem = seg
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end_matches(char::is_whitespace)
        .to_ascii_uppercase();
    matches!(
        stem.as_str(),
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

fn validate_rdp_segment(seg: &str) -> Result<(), NtStatus> {
    if seg.is_empty()
        || seg == "."
        || seg == ".."
        || seg.len() > 255
        || seg.ends_with('.')
        || seg.ends_with(' ')
        || seg.chars().any(|c| {
            (c as u32) < 0x20
                || matches!(
                    c,
                    '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'
                        | '\u{061C}'
                        | '\u{200E}'
                        | '\u{200F}'
                        | '\u{202A}'..='\u{202E}'
                        | '\u{2066}'..='\u{2069}'
                )
        })
        || is_windows_reserved_device_name(seg)
    {
        return Err(NtStatus::OBJECT_NAME_INVALID);
    }
    Ok(())
}

/// Strictly resolves an MS-RDPEFS relative path (e.g. `""`, `"\\"`, `"\\docs\\report.txt"`)
/// inside `canonical_root`, rejecting traversal, ADS (`:`), reserved DOS names, and any symlink or
/// NTFS junction along the entire path.
pub fn resolve_jailed_rdp_path(
    canonical_root: &Path,
    raw_rdp_path: &str,
) -> Result<(PathBuf, String), NtStatus> {
    if raw_rdp_path.len() > MAX_RDPDR_PATH_CHARS
        || raw_rdp_path.contains('\0')
        || raw_rdp_path.contains(':')
    {
        return Err(NtStatus::OBJECT_NAME_INVALID);
    }
    // Always re-verify the jail root itself has not been swapped for a symlink/junction.
    if is_disallowed_reparse_path(canonical_root).unwrap_or(true) {
        return Err(NtStatus::ACCESS_DENIED);
    }
    let normalized = raw_rdp_path.replace('/', "\\");
    let trimmed = normalized.trim_matches('\\');
    if trimmed.is_empty() {
        return Ok((canonical_root.to_path_buf(), "\\".to_string()));
    }

    let mut cur = canonical_root.to_path_buf();
    let mut clean_parts: Vec<&str> = Vec::new();
    for seg in trimmed.split('\\') {
        if seg.is_empty() {
            continue;
        }
        if clean_parts.len() >= MAX_RDPDR_PATH_DEPTH {
            return Err(NtStatus::OBJECT_NAME_INVALID);
        }
        validate_rdp_segment(seg)?;
        cur.push(seg);
        match fs::symlink_metadata(&cur) {
            Ok(_) => {
                if is_disallowed_reparse_path(&cur).unwrap_or(true) {
                    return Err(NtStatus::ACCESS_DENIED);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Err(NtStatus::ACCESS_DENIED),
        }
        clean_parts.push(seg);
    }

    // Verify existing target (or nearest existing parent) canonicalizes strictly within root.
    let check_path = if cur.exists() {
        Some(cur.as_path())
    } else {
        cur.parent()
    };
    if let Some(p) = check_path
        && p.exists()
    {
        let canon = fs::canonicalize(p).map_err(|_| NtStatus::ACCESS_DENIED)?;
        if !canon.starts_with(canonical_root) {
            return Err(NtStatus::ACCESS_DENIED);
        }
    }

    let display = format!("\\{}", clean_parts.join("\\"));
    Ok((cur, display))
}

/// Linear-time case-insensitive DOS/Windows wildcard matcher (`*` and `?`) — zero regex/ReDoS.
pub fn rdp_glob_matches(pattern: &str, name: &str) -> bool {
    if pattern.is_empty() || pattern == "*" || pattern == "*.*" {
        return true;
    }
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let s: Vec<char> = name.to_lowercase().chars().collect();
    let (mut pi, mut si) = (0usize, 0usize);
    let mut star_pi: Option<usize> = None;
    let mut star_si: usize = 0;

    while si < s.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == s[si]) {
            pi += 1;
            si += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_pi = Some(pi);
            star_si = si;
            pi += 1;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            star_si += 1;
            si = star_si;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

fn system_time_to_filetime(t: SystemTime) -> i64 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => {
            let ticks = d
                .as_secs()
                .saturating_mul(10_000_000)
                .saturating_add(u64::from(d.subsec_nanos() / 100));
            WINDOWS_TICK_EPOCH_DIFF
                .saturating_add(ticks)
                .min(i64::MAX as u64) as i64
        }
        Err(_) => WINDOWS_TICK_EPOCH_DIFF as i64,
    }
}

fn metadata_timestamps(meta: &fs::Metadata) -> (i64, i64, i64, i64) {
    let now_ft = system_time_to_filetime(SystemTime::now());
    let modified = meta
        .modified()
        .map(system_time_to_filetime)
        .unwrap_or(now_ft);
    let created = meta
        .created()
        .map(system_time_to_filetime)
        .unwrap_or(modified);
    let accessed = meta
        .accessed()
        .map(system_time_to_filetime)
        .unwrap_or(modified);
    (created, accessed, modified, modified)
}

fn metadata_file_attributes(meta: &fs::Metadata, read_only_volume: bool) -> FileAttributes {
    let mut attrs = if meta.is_dir() {
        FileAttributes::FILE_ATTRIBUTE_DIRECTORY
    } else {
        FileAttributes::FILE_ATTRIBUTE_ARCHIVE
    };
    if read_only_volume || meta.permissions().readonly() {
        attrs.insert(FileAttributes::FILE_ATTRIBUTE_READONLY);
    }
    attrs
}

fn query_disk_space(root: &Path) -> (i64, i64, u32, u32) {
    let bytes_per_sector = 4096u32;
    let sectors_per_cluster = 1u32;
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows::core::PCWSTR;
        use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

        let wide: Vec<u16> = root
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let mut free_avail = 0u64;
        let mut total_bytes = 0u64;
        let mut total_free = 0u64;
        // SAFETY: `wide` is NUL-terminated and all out-pointers are valid stack variables.
        let ok = unsafe {
            GetDiskFreeSpaceExW(
                PCWSTR(wide.as_ptr()),
                Some(&mut free_avail),
                Some(&mut total_bytes),
                Some(&mut total_free),
            )
            .is_ok()
        };
        if ok && total_bytes > 0 {
            let unit = u64::from(bytes_per_sector) * u64::from(sectors_per_cluster);
            let total_units = (total_bytes / unit).min(i64::MAX as u64) as i64;
            let avail_units = (free_avail / unit).min(i64::MAX as u64) as i64;
            return (total_units, avail_units, sectors_per_cluster, bytes_per_sector);
        }
    }
    #[cfg(not(target_os = "windows"))]
    let _ = root;
    // Safe fallback: 16 GiB total / 8 GiB free in 4 KiB units
    (4 * 1024 * 1024, 2 * 1024 * 1024, sectors_per_cluster, bytes_per_sector)
}

fn is_mutating_create(req: &DeviceCreateRequest) -> bool {
    if req.create_disposition != CreateDisposition::FILE_OPEN {
        return true;
    }
    if req
        .create_options
        .contains(CreateOptions::FILE_DELETE_ON_CLOSE)
    {
        return true;
    }
    let write_mask = DesiredAccess::FILE_WRITE_DATA_OR_FILE_ADD_FILE
        | DesiredAccess::FILE_APPEND_DATA_OR_FILE_ADD_SUBDIRECTORY
        | DesiredAccess::FILE_DELETE_CHILD
        | DesiredAccess::FILE_WRITE_ATTRIBUTES
        | DesiredAccess::FILE_WRITE_EA
        | DesiredAccess::DELETE
        | DesiredAccess::WRITE_DAC
        | DesiredAccess::WRITE_OWNER
        | DesiredAccess::GENERIC_WRITE
        | DesiredAccess::GENERIC_ALL;
    req.desired_access.intersects(write_mask)
}

fn io_err_to_ntstatus(err: &std::io::Error) -> NtStatus {
    match err.kind() {
        std::io::ErrorKind::NotFound => NtStatus::NO_SUCH_FILE,
        std::io::ErrorKind::AlreadyExists => NtStatus::OBJECT_NAME_COLLISION,
        std::io::ErrorKind::PermissionDenied => NtStatus::ACCESS_DENIED,
        std::io::ErrorKind::DirectoryNotEmpty => NtStatus::DIRECTORY_NOT_EMPTY,
        std::io::ErrorKind::IsADirectory => NtStatus::FILE_IS_A_DIRECTORY,
        std::io::ErrorKind::NotADirectory => NtStatus::NOT_A_DIRECTORY,
        std::io::ErrorKind::InvalidInput => NtStatus::INVALID_PARAMETER,
        _ => NtStatus::UNSUCCESSFUL,
    }
}

struct DirSnapshotEntry {
    name: String,
    is_dir: bool,
    size: i64,
    creation_time: i64,
    last_access_time: i64,
    last_write_time: i64,
    change_time: i64,
    attrs: FileAttributes,
}

struct OpenDriveHandle {
    path: PathBuf,
    display_path: String,
    is_dir: bool,
    writable: bool,
    file: Option<File>,
    delete_pending: bool,
    dir_entries: Vec<DirSnapshotEntry>,
    dir_cursor: usize,
    dir_queried: bool,
    bytes_read_reported: u64,
    bytes_written_reported: u64,
}

enum WorkerMsg {
    DriveIo {
        epoch: u64,
        req: Box<ServerDriveIoRequest>,
    },
    Reset {
        epoch: u64,
    },
    RemoveDrive {
        device_id: u32,
    },
}

struct RdpDriveWorker {
    canonical_root: PathBuf,
    read_only: bool,
    device_id: u32,
    next_file_id: u32,
    handles: HashMap<u32, OpenDriveHandle>,
    generation: Arc<AtomicU64>,
    last_gen: u64,
    resp_tx: std_mpsc::Sender<(u64, SvcMessage)>,
    wake_tx: tokio_mpsc::Sender<()>,
    activity_tx: tokio_mpsc::Sender<RdpDriveActivityEntry>,
}

impl RdpDriveWorker {
    fn emit_response(&self, pdu: RdpdrPdu) {
        let _ = self.resp_tx.send((self.last_gen, SvcMessage::from(pdu)));
        let _ = self.wake_tx.try_send(());
    }

    fn sync_generation(&mut self) -> u64 {
        let cur = self.generation.load(Ordering::Acquire);
        if cur != self.last_gen {
            self.handles.clear();
            self.last_gen = cur;
        }
        cur
    }

    fn emit_activity(&self, action: &str, path: &str, bytes: u64) {
        let _ = self.activity_tx.try_send(RdpDriveActivityEntry {
            action: action.to_string(),
            path: path.to_string(),
            bytes,
            timestamp_ms: Utc::now().timestamp_millis(),
        });
    }

    fn alloc_file_id(&mut self) -> Option<u32> {
        for _ in 0..=MAX_RDPDR_OPEN_HANDLES {
            let candidate = self.next_file_id;
            self.next_file_id = self.next_file_id.wrapping_add(1).max(1);
            if !self.handles.contains_key(&candidate) {
                return Some(candidate);
            }
        }
        None
    }

    fn run(mut self, req_rx: std_mpsc::Receiver<WorkerMsg>) {
        while let Ok(msg) = req_rx.recv() {
            let cur_gen = self.sync_generation();
            match msg {
                WorkerMsg::Reset { epoch } => {
                    if epoch >= self.last_gen {
                        self.handles.clear();
                        self.last_gen = epoch;
                    }
                }
                WorkerMsg::RemoveDrive { device_id } => {
                    if device_id == self.device_id {
                        self.handles.clear();
                    }
                }
                WorkerMsg::DriveIo { epoch, req } => {
                    if epoch != cur_gen {
                        continue;
                    }
                    self.handle_drive_io(*req);
                }
            }
        }
    }

    fn handle_drive_io(&mut self, req: ServerDriveIoRequest) {
        match req {
            ServerDriveIoRequest::ServerCreateDriveRequest(r) => self.handle_create(r),
            ServerDriveIoRequest::DeviceCloseRequest(r) => self.handle_close(r),
            ServerDriveIoRequest::DeviceReadRequest(r) => self.handle_read(r),
            ServerDriveIoRequest::DeviceWriteRequest(r) => self.handle_write(r),
            ServerDriveIoRequest::DeviceFlushBuffersRequest(r) => self.handle_flush(r),
            ServerDriveIoRequest::ServerDriveQueryInformationRequest(r) => {
                self.handle_query_information(r)
            }
            ServerDriveIoRequest::ServerDriveSetInformationRequest(r) => {
                self.handle_set_information(r)
            }
            ServerDriveIoRequest::ServerDriveQueryDirectoryRequest(r) => {
                self.handle_query_directory(r)
            }
            ServerDriveIoRequest::ServerDriveQueryVolumeInformationRequest(r) => {
                self.handle_query_volume_info(r)
            }
            ServerDriveIoRequest::ServerDriveNotifyChangeDirectoryRequest(r) => {
                self.handle_notify_change(r)
            }
            ServerDriveIoRequest::ServerDriveLockControlRequest(r) => self.handle_lock_control(r),
            ServerDriveIoRequest::DeviceControlRequest(r) => self.handle_device_control(r),
            ServerDriveIoRequest::ServerDriveQuerySecurityRequest(r) => {
                self.emit_response(RdpdrPdu::ClientDriveQuerySecurityResponse(
                    ClientDriveQuerySecurityResponse {
                        device_io_response: DeviceIoResponse::new(
                            r.device_io_request,
                            NtStatus::NOT_SUPPORTED,
                        ),
                        security_descriptor: None,
                    },
                ));
            }
            ServerDriveIoRequest::ServerDriveSetSecurityRequest(r) => {
                let status = if self.read_only {
                    NtStatus::MEDIA_WRITE_PROTECTED
                } else {
                    NtStatus::NOT_SUPPORTED
                };
                if let Ok(resp) = ClientDriveSetSecurityResponse::new(&r, status) {
                    self.emit_response(RdpdrPdu::ClientDriveSetSecurityResponse(resp));
                }
            }
        }
    }

    fn fail_create(&self, dev_req: DeviceIoRequest, status: NtStatus) {
        self.emit_response(RdpdrPdu::DeviceCreateResponse(DeviceCreateResponse {
            device_io_reply: DeviceIoResponse::new(dev_req, status),
            file_id: 0,
            information: CreateInfo::empty(),
        }));
    }

    fn handle_create(&mut self, req: DeviceCreateRequest) {
        let dev_req = req.device_io_request.clone();
        if self.read_only && is_mutating_create(&req) {
            self.fail_create(dev_req, NtStatus::MEDIA_WRITE_PROTECTED);
            return;
        }
        if self.handles.len() >= MAX_RDPDR_OPEN_HANDLES {
            self.fail_create(dev_req, NtStatus::INSUFFICIENT_RESOURCES);
            return;
        }

        let (target_path, display_path) = match resolve_jailed_rdp_path(&self.canonical_root, &req.path)
        {
            Ok(pair) => pair,
            Err(status) => {
                self.fail_create(dev_req, status);
                return;
            }
        };

        let is_root = target_path == self.canonical_root;
        let delete_on_close = req
            .create_options
            .contains(CreateOptions::FILE_DELETE_ON_CLOSE);
        if is_root && delete_on_close {
            self.fail_create(dev_req, NtStatus::ACCESS_DENIED);
            return;
        }

        let want_dir = req
            .create_options
            .contains(CreateOptions::FILE_DIRECTORY_FILE);
        let want_non_dir = req
            .create_options
            .contains(CreateOptions::FILE_NON_DIRECTORY_FILE);
        let existing_meta = match fs::symlink_metadata(&target_path) {
            Ok(m) => {
                if is_disallowed_reparse_path(&target_path).unwrap_or(true) {
                    self.fail_create(dev_req, NtStatus::ACCESS_DENIED);
                    return;
                }
                Some(m)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => {
                self.fail_create(dev_req, io_err_to_ntstatus(&e));
                return;
            }
        };

        if let Some(ref meta) = existing_meta {
            if meta.is_dir() && want_non_dir {
                self.fail_create(dev_req, NtStatus::FILE_IS_A_DIRECTORY);
                return;
            }
            if !meta.is_dir() && want_dir {
                self.fail_create(dev_req, NtStatus::NOT_A_DIRECTORY);
                return;
            }
        }

        let is_dir_target = existing_meta
            .as_ref()
            .map(|m| m.is_dir())
            .unwrap_or(want_dir);

        let (file_opt, opened_writable, info) = if is_dir_target {
            match req.create_disposition {
                CreateDisposition::FILE_OPEN => {
                    if existing_meta.is_none() {
                        self.fail_create(dev_req, NtStatus::NO_SUCH_FILE);
                        return;
                    }
                    (None, false, CreateInfo::file_opened())
                }
                CreateDisposition::FILE_CREATE => {
                    if existing_meta.is_some() {
                        self.fail_create(dev_req, NtStatus::OBJECT_NAME_COLLISION);
                        return;
                    }
                    if let Err(e) = fs::create_dir(&target_path) {
                        self.fail_create(dev_req, io_err_to_ntstatus(&e));
                        return;
                    }
                    self.emit_activity("mkdir", &display_path, 0);
                    (None, false, CreateInfo::file_created())
                }
                CreateDisposition::FILE_OPEN_IF => {
                    if existing_meta.is_some() {
                        (None, false, CreateInfo::file_opened())
                    } else {
                        if let Err(e) = fs::create_dir(&target_path) {
                            self.fail_create(dev_req, io_err_to_ntstatus(&e));
                            return;
                        }
                        self.emit_activity("mkdir", &display_path, 0);
                        (None, false, CreateInfo::file_created())
                    }
                }
                _ => {
                    self.fail_create(dev_req, NtStatus::INVALID_PARAMETER);
                    return;
                }
            }
        } else {
            let need_write = !self.read_only
                && (req.create_disposition != CreateDisposition::FILE_OPEN
                    || req.desired_access.intersects(
                        DesiredAccess::FILE_WRITE_DATA_OR_FILE_ADD_FILE
                            | DesiredAccess::FILE_APPEND_DATA_OR_FILE_ADD_SUBDIRECTORY
                            | DesiredAccess::GENERIC_WRITE
                            | DesiredAccess::GENERIC_ALL
                            | DesiredAccess::MAXIMUM_ALLOWED,
                    ));
            let mut opts = OpenOptions::new();
            opts.read(true);
            let existed = existing_meta.is_some();
            // Never set `.truncate(true)` before live-handle jail/reparse verification completes!
            let mut want_truncate = false;
            let mut want_write_flag = false;
            let info = match req.create_disposition {
                CreateDisposition::FILE_OPEN => {
                    if !existed {
                        self.fail_create(dev_req, NtStatus::NO_SUCH_FILE);
                        return;
                    }
                    if need_write {
                        opts.write(true);
                        want_write_flag = true;
                    }
                    CreateInfo::file_opened()
                }
                CreateDisposition::FILE_CREATE => {
                    if existed {
                        self.fail_create(dev_req, NtStatus::OBJECT_NAME_COLLISION);
                        return;
                    }
                    opts.write(true).create_new(true);
                    want_write_flag = true;
                    CreateInfo::file_created()
                }
                CreateDisposition::FILE_OPEN_IF => {
                    let w = need_write || !existed;
                    opts.write(w).create(true);
                    want_write_flag = w;
                    if existed {
                        CreateInfo::file_opened()
                    } else {
                        CreateInfo::file_created()
                    }
                }
                CreateDisposition::FILE_OVERWRITE => {
                    if !existed {
                        self.fail_create(dev_req, NtStatus::NO_SUCH_FILE);
                        return;
                    }
                    opts.write(true);
                    want_write_flag = true;
                    want_truncate = true;
                    CreateInfo::file_overwritten()
                }
                CreateDisposition::FILE_OVERWRITE_IF => {
                    opts.write(true).create(true);
                    want_write_flag = true;
                    want_truncate = true;
                    if existed {
                        CreateInfo::file_overwritten()
                    } else {
                        CreateInfo::file_created()
                    }
                }
                CreateDisposition::FILE_SUPERSEDE => {
                    opts.write(true).create(true);
                    want_write_flag = true;
                    want_truncate = true;
                    if existed {
                        CreateInfo::file_superseded()
                    } else {
                        CreateInfo::file_created()
                    }
                }
                _ => {
                    self.fail_create(dev_req, NtStatus::INVALID_PARAMETER);
                    return;
                }
            };

            let (opened, actual_writable) = match opts.open(&target_path) {
                Ok(f) => (f, want_write_flag),
                Err(e)
                    if e.kind() == std::io::ErrorKind::PermissionDenied
                        && existed
                        && req.create_disposition == CreateDisposition::FILE_OPEN
                        && req.desired_access.contains(DesiredAccess::MAXIMUM_ALLOWED) =>
                {
                    // Fallback to read-only open when MAXIMUM_ALLOWED hits a read-only file
                    match OpenOptions::new().read(true).open(&target_path) {
                        Ok(f) => (f, false),
                        Err(e2) => {
                            self.fail_create(dev_req, io_err_to_ntstatus(&e2));
                            return;
                        }
                    }
                }
                Err(e) => {
                    self.fail_create(dev_req, io_err_to_ntstatus(&e));
                    return;
                }
            };
            // Post-open live-HANDLE verification (GetFileInformationByHandleEx + GetFinalPathNameByHandleW)
            // eliminates ancestor-junction TOCTOU before any truncation or I/O occurs.
            if validate_opened_regular_file_under_base_dir(&opened, &self.canonical_root).is_err()
            {
                drop(opened);
                self.fail_create(dev_req, NtStatus::ACCESS_DENIED);
                return;
            }
            if want_truncate && let Err(e) = opened.set_len(0) {
                drop(opened);
                self.fail_create(dev_req, io_err_to_ntstatus(&e));
                return;
            }
            if !existed {
                self.emit_activity("create", &display_path, 0);
            }
            (Some(opened), actual_writable, info)
        };

        let Some(file_id) = self.alloc_file_id() else {
            self.fail_create(dev_req, NtStatus::INSUFFICIENT_RESOURCES);
            return;
        };

        self.handles.insert(
            file_id,
            OpenDriveHandle {
                path: target_path,
                display_path,
                is_dir: is_dir_target,
                writable: opened_writable,
                file: file_opt,
                delete_pending: delete_on_close && !self.read_only,
                dir_entries: Vec::new(),
                dir_cursor: 0,
                dir_queried: false,
                bytes_read_reported: 0,
                bytes_written_reported: 0,
            },
        );

        self.emit_response(RdpdrPdu::DeviceCreateResponse(DeviceCreateResponse {
            device_io_reply: DeviceIoResponse::new(dev_req, NtStatus::SUCCESS),
            file_id,
            information: info,
        }));
    }

    fn handle_close(&mut self, req: DeviceCloseRequest) {
        let dev_req = req.device_io_request;
        let handle = self.handles.remove(&dev_req.file_id);
        let mut status = NtStatus::SUCCESS;
        if let Some(mut h) = handle {
            if let Some(mut f) = h.file.take() {
                let _ = f.flush();
                drop(f);
            }
            if h.bytes_read_reported > 0 {
                self.emit_activity("read", &h.display_path, h.bytes_read_reported);
            }
            if h.bytes_written_reported > 0 {
                self.emit_activity("write", &h.display_path, h.bytes_written_reported);
            }
            if h.delete_pending && !self.read_only && h.path != self.canonical_root {
                // Re-verify the entire ancestor chain & canonical jail containment immediately
                // before deleting (defense-in-depth against ancestor junction swaps after Create).
                match resolve_jailed_rdp_path(&self.canonical_root, &h.display_path) {
                    Err(st) => status = st,
                    Ok((resolved, _)) if resolved != h.path || resolved == self.canonical_root => {
                        status = NtStatus::ACCESS_DENIED;
                    }
                    Ok(_) => match fs::symlink_metadata(&h.path) {
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                        Err(e) => status = io_err_to_ntstatus(&e),
                        Ok(_) => {
                            let res = if h.is_dir {
                                fs::remove_dir(&h.path)
                            } else {
                                fs::remove_file(&h.path)
                            };
                            match res {
                                Ok(()) => self.emit_activity("delete", &h.display_path, 0),
                                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                                    status = io_err_to_ntstatus(&e);
                                }
                                Err(_) => {}
                            }
                        }
                    },
                }
            }
        }
        self.emit_response(RdpdrPdu::DeviceCloseResponse(DeviceCloseResponse {
            device_io_response: DeviceIoResponse::new(dev_req, status),
        }));
    }

    fn handle_read(&mut self, req: DeviceReadRequest) {
        let dev_req = req.device_io_request;
        let Some(h) = self.handles.get_mut(&dev_req.file_id) else {
            self.emit_response(RdpdrPdu::DeviceReadResponse(DeviceReadResponse {
                device_io_reply: DeviceIoResponse::new(dev_req, NtStatus::INVALID_HANDLE),
                read_data: Vec::new(),
            }));
            return;
        };
        if h.is_dir {
            self.emit_response(RdpdrPdu::DeviceReadResponse(DeviceReadResponse {
                device_io_reply: DeviceIoResponse::new(dev_req, NtStatus::INVALID_DEVICE_REQUEST),
                read_data: Vec::new(),
            }));
            return;
        }
        let Some(ref mut file) = h.file else {
            self.emit_response(RdpdrPdu::DeviceReadResponse(DeviceReadResponse {
                device_io_reply: DeviceIoResponse::new(dev_req, NtStatus::INVALID_HANDLE),
                read_data: Vec::new(),
            }));
            return;
        };
        let to_read = (req.length as usize).min(MAX_RDPDR_READ_BYTES);
        if let Err(e) = file.seek(SeekFrom::Start(req.offset)) {
            self.emit_response(RdpdrPdu::DeviceReadResponse(DeviceReadResponse {
                device_io_reply: DeviceIoResponse::new(dev_req, io_err_to_ntstatus(&e)),
                read_data: Vec::new(),
            }));
            return;
        }
        let alloc_len = file
            .metadata()
            .map(|m| m.len().saturating_sub(req.offset))
            .unwrap_or(to_read as u64)
            .min(to_read as u64) as usize;
        let mut buf = vec![0u8; alloc_len];
        let mut filled = 0usize;
        while filled < alloc_len {
            match file.read(&mut buf[filled..]) {
                Ok(0) => break,
                Ok(n) => filled += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => {
                    self.emit_response(RdpdrPdu::DeviceReadResponse(DeviceReadResponse {
                        device_io_reply: DeviceIoResponse::new(dev_req, io_err_to_ntstatus(&e)),
                        read_data: Vec::new(),
                    }));
                    return;
                }
            }
        }
        buf.truncate(filled);
        h.bytes_read_reported = h.bytes_read_reported.saturating_add(filled as u64);
        self.emit_response(RdpdrPdu::DeviceReadResponse(DeviceReadResponse {
            device_io_reply: DeviceIoResponse::new(dev_req, NtStatus::SUCCESS),
            read_data: buf,
        }));
    }

    fn handle_write(&mut self, req: DeviceWriteRequest) {
        let dev_req = req.device_io_request;
        if self.read_only {
            self.emit_response(RdpdrPdu::DeviceWriteResponse(DeviceWriteResponse {
                device_io_reply: DeviceIoResponse::new(dev_req, NtStatus::MEDIA_WRITE_PROTECTED),
                length: 0,
            }));
            return;
        }
        let Some(h) = self.handles.get_mut(&dev_req.file_id) else {
            self.emit_response(RdpdrPdu::DeviceWriteResponse(DeviceWriteResponse {
                device_io_reply: DeviceIoResponse::new(dev_req, NtStatus::INVALID_HANDLE),
                length: 0,
            }));
            return;
        };
        if h.is_dir {
            self.emit_response(RdpdrPdu::DeviceWriteResponse(DeviceWriteResponse {
                device_io_reply: DeviceIoResponse::new(dev_req, NtStatus::INVALID_DEVICE_REQUEST),
                length: 0,
            }));
            return;
        }
        let write_end = req.offset.saturating_add(req.write_data.len() as u64);
        if write_end > MAX_RDPDR_FILE_BYTES {
            self.emit_response(RdpdrPdu::DeviceWriteResponse(DeviceWriteResponse {
                device_io_reply: DeviceIoResponse::new(dev_req, NtStatus::DISK_FULL),
                length: 0,
            }));
            return;
        }
        let Some(ref mut file) = h.file else {
            self.emit_response(RdpdrPdu::DeviceWriteResponse(DeviceWriteResponse {
                device_io_reply: DeviceIoResponse::new(dev_req, NtStatus::INVALID_HANDLE),
                length: 0,
            }));
            return;
        };
        if let Err(e) = file.seek(SeekFrom::Start(req.offset)) {
            self.emit_response(RdpdrPdu::DeviceWriteResponse(DeviceWriteResponse {
                device_io_reply: DeviceIoResponse::new(dev_req, io_err_to_ntstatus(&e)),
                length: 0,
            }));
            return;
        }
        if let Err(e) = file.write_all(&req.write_data) {
            self.emit_response(RdpdrPdu::DeviceWriteResponse(DeviceWriteResponse {
                device_io_reply: DeviceIoResponse::new(dev_req, io_err_to_ntstatus(&e)),
                length: 0,
            }));
            return;
        }
        let written = req.write_data.len().min(u32::MAX as usize) as u32;
        h.bytes_written_reported = h.bytes_written_reported.saturating_add(u64::from(written));
        self.emit_response(RdpdrPdu::DeviceWriteResponse(DeviceWriteResponse {
            device_io_reply: DeviceIoResponse::new(dev_req, NtStatus::SUCCESS),
            length: written,
        }));
    }

    fn handle_flush(&mut self, req: DeviceFlushBuffersRequest) {
        let dev_req = req.device_io_request;
        let status = match self.handles.get_mut(&dev_req.file_id) {
            Some(h) => {
                if let Some(ref mut f) = h.file {
                    match f.flush() {
                        Ok(()) => NtStatus::SUCCESS,
                        Err(e) => io_err_to_ntstatus(&e),
                    }
                } else {
                    NtStatus::SUCCESS
                }
            }
            None => NtStatus::INVALID_HANDLE,
        };
        self.emit_response(RdpdrPdu::DeviceFlushBuffersResponse(
            DeviceFlushBuffersResponse {
                device_io_response: DeviceIoResponse::new(dev_req, status),
            },
        ));
    }

    fn handle_query_information(&mut self, req: ServerDriveQueryInformationRequest) {
        let dev_req = req.device_io_request;
        let Some(h) = self.handles.get(&dev_req.file_id) else {
            self.emit_response(RdpdrPdu::ClientDriveQueryInformationResponse(
                ClientDriveQueryInformationResponse {
                    device_io_response: DeviceIoResponse::new(dev_req, NtStatus::INVALID_HANDLE),
                    buffer: None,
                },
            ));
            return;
        };
        let meta = match h.file.as_ref() {
            Some(f) => f.metadata(),
            None => fs::symlink_metadata(&h.path),
        };
        let meta = match meta {
            Ok(m) => m,
            Err(e) => {
                self.emit_response(RdpdrPdu::ClientDriveQueryInformationResponse(
                    ClientDriveQueryInformationResponse {
                        device_io_response: DeviceIoResponse::new(dev_req, io_err_to_ntstatus(&e)),
                        buffer: None,
                    },
                ));
                return;
            }
        };
        let attrs = metadata_file_attributes(&meta, self.read_only);
        let (created, accessed, modified, changed) = metadata_timestamps(&meta);
        let file_size = if meta.is_dir() {
            0
        } else {
            meta.len().min(i64::MAX as u64) as i64
        };

        let (status, buffer) = match req.file_info_class_lvl {
            FileInformationClassLevel::FILE_BASIC_INFORMATION => (
                NtStatus::SUCCESS,
                Some(FileInformationClass::Basic(FileBasicInformation {
                    creation_time: created,
                    last_access_time: accessed,
                    last_write_time: modified,
                    change_time: changed,
                    file_attributes: attrs,
                })),
            ),
            FileInformationClassLevel::FILE_STANDARD_INFORMATION => (
                NtStatus::SUCCESS,
                Some(FileInformationClass::Standard(FileStandardInformation {
                    allocation_size: file_size,
                    end_of_file: file_size,
                    number_of_links: 1,
                    delete_pending: if h.delete_pending {
                        RdpBool::True
                    } else {
                        RdpBool::False
                    },
                    directory: if meta.is_dir() {
                        RdpBool::True
                    } else {
                        RdpBool::False
                    },
                })),
            ),
            FileInformationClassLevel::FILE_ATTRIBUTE_TAG_INFORMATION => (
                NtStatus::SUCCESS,
                Some(FileInformationClass::AttributeTag(
                    FileAttributeTagInformation {
                        file_attributes: attrs,
                        reparse_tag: 0,
                    },
                )),
            ),
            _ => (NtStatus::NOT_SUPPORTED, None),
        };
        self.emit_response(RdpdrPdu::ClientDriveQueryInformationResponse(
            ClientDriveQueryInformationResponse {
                device_io_response: DeviceIoResponse::new(dev_req, status),
                buffer,
            },
        ));
    }

    fn handle_set_information(&mut self, req: ServerDriveSetInformationRequest) {
        if self.read_only {
            if let Ok(resp) =
                ClientDriveSetInformationResponse::new(&req, NtStatus::MEDIA_WRITE_PROTECTED)
            {
                self.emit_response(RdpdrPdu::ClientDriveSetInformationResponse(resp));
            }
            return;
        }
        let file_id = req.device_io_request.file_id;
        let status = match &req.set_buffer {
            FileInformationClass::Basic(_) => {
                if self.handles.contains_key(&file_id) {
                    NtStatus::SUCCESS
                } else {
                    NtStatus::INVALID_HANDLE
                }
            }
            FileInformationClass::EndOfFile(eof) => {
                if eof.end_of_file < 0 || (eof.end_of_file as u64) > MAX_RDPDR_FILE_BYTES {
                    NtStatus::DISK_FULL
                } else if let Some(h) = self.handles.get_mut(&file_id) {
                    if let Some(ref mut f) = h.file {
                        match f.set_len(eof.end_of_file as u64) {
                            Ok(()) => NtStatus::SUCCESS,
                            Err(e) => io_err_to_ntstatus(&e),
                        }
                    } else {
                        NtStatus::INVALID_DEVICE_REQUEST
                    }
                } else {
                    NtStatus::INVALID_HANDLE
                }
            }
            FileInformationClass::Allocation(alloc) => {
                if alloc.allocation_size < 0 || (alloc.allocation_size as u64) > MAX_RDPDR_FILE_BYTES
                {
                    NtStatus::DISK_FULL
                } else if let Some(h) = self.handles.get_mut(&file_id) {
                    if let Some(ref mut f) = h.file {
                        // Per [MS-FSCC] 2.4.4, FileAllocationInformation truncates EndOfFile ONLY
                        // when allocation_size < current EOF and must never extend EOF with NULs.
                        let new_alloc = alloc.allocation_size as u64;
                        match f.metadata() {
                            Ok(meta) if new_alloc < meta.len() => match f.set_len(new_alloc) {
                                Ok(()) => NtStatus::SUCCESS,
                                Err(e) => io_err_to_ntstatus(&e),
                            },
                            Ok(_) => NtStatus::SUCCESS,
                            Err(e) => io_err_to_ntstatus(&e),
                        }
                    } else {
                        NtStatus::INVALID_DEVICE_REQUEST
                    }
                } else {
                    NtStatus::INVALID_HANDLE
                }
            }
            FileInformationClass::Disposition(disp) => {
                if let Some(h) = self.handles.get_mut(&file_id) {
                    if h.path == self.canonical_root {
                        NtStatus::ACCESS_DENIED
                    } else {
                        if disp.delete_pending != 0 && h.is_dir {
                            // Refuse deleting a non-empty directory immediately (matches Windows NTFS).
                            match fs::read_dir(&h.path) {
                                Ok(mut it) => {
                                    if it.next().is_some() {
                                        if let Ok(resp) = ClientDriveSetInformationResponse::new(
                                            &req,
                                            NtStatus::DIRECTORY_NOT_EMPTY,
                                        ) {
                                            self.emit_response(
                                                RdpdrPdu::ClientDriveSetInformationResponse(resp),
                                            );
                                        }
                                        return;
                                    }
                                }
                                Err(e) => {
                                    if let Ok(resp) = ClientDriveSetInformationResponse::new(
                                        &req,
                                        io_err_to_ntstatus(&e),
                                    ) {
                                        self.emit_response(
                                            RdpdrPdu::ClientDriveSetInformationResponse(resp),
                                        );
                                    }
                                    return;
                                }
                            }
                        }
                        h.delete_pending = disp.delete_pending != 0;
                        NtStatus::SUCCESS
                    }
                } else {
                    NtStatus::INVALID_HANDLE
                }
            }
            FileInformationClass::Rename(rename) => {
                let Some(h) = self.handles.get_mut(&file_id) else {
                    if let Ok(resp) =
                        ClientDriveSetInformationResponse::new(&req, NtStatus::INVALID_HANDLE)
                    {
                        self.emit_response(RdpdrPdu::ClientDriveSetInformationResponse(resp));
                    }
                    return;
                };
                if h.path == self.canonical_root {
                    NtStatus::ACCESS_DENIED
                } else {
                    match resolve_jailed_rdp_path(&self.canonical_root, &rename.file_name) {
                        Err(st) => st,
                        Ok((dest_path, dest_display)) => {
                            if dest_path == self.canonical_root {
                                NtStatus::ACCESS_DENIED
                            } else if dest_path == h.path {
                                NtStatus::SUCCESS
                            } else {
                                let is_case_only_rename = cfg!(target_os = "windows")
                                    && h.path.to_string_lossy().to_lowercase()
                                        == dest_path.to_string_lossy().to_lowercase();
                                let dest_exists = !is_case_only_rename
                                    && fs::symlink_metadata(&dest_path).is_ok();
                                if dest_exists && rename.replace_if_exists == RdpBool::False {
                                    NtStatus::OBJECT_NAME_COLLISION
                                } else if dest_exists
                                    && is_disallowed_reparse_path(&dest_path).unwrap_or(true)
                                {
                                    NtStatus::ACCESS_DENIED
                                } else {
                                    // Drop open Windows handle before renaming so Windows doesn't
                                    // return ERROR_SHARING_VIOLATION, then reopen at the new path.
                                    let was_open_file = h.file.take().is_some();
                                    let old_path = h.path.clone();
                                    let root = self.canonical_root.as_path();
                                    let reopen = |path: &Path, writable: &mut bool| -> Option<File> {
                                        let opened = if *writable {
                                            if let Ok(f) =
                                                OpenOptions::new().read(true).write(true).open(path)
                                            {
                                                Some(f)
                                            } else {
                                                *writable = false;
                                                OpenOptions::new().read(true).open(path).ok()
                                            }
                                        } else {
                                            OpenOptions::new().read(true).open(path).ok()
                                        }?;
                                        validate_opened_regular_file_under_base_dir(&opened, root)
                                            .ok()?;
                                        Some(opened)
                                    };
                                    // Re-verify source ancestor chain & canonical containment
                                    // immediately before executing rename (blocks ancestor swaps).
                                    let source_ok = matches!(
                                        resolve_jailed_rdp_path(root, &h.display_path),
                                        Ok((ref resolved, _))
                                            if resolved == &old_path && resolved != root
                                    );
                                    if !source_ok {
                                        if was_open_file {
                                            h.file = reopen(&old_path, &mut h.writable);
                                        }
                                        NtStatus::ACCESS_DENIED
                                    } else {
                                        let rename_res = if is_case_only_rename
                                            || rename.replace_if_exists == RdpBool::True
                                        {
                                            // On Windows, `std::fs::rename` performs an atomic replace
                                            // (`FileRenameInfo`) and preserves case-only renames safely.
                                            fs::rename(&old_path, &dest_path)
                                        } else {
                                            move_file_no_replace(&old_path, &dest_path)
                                        };
                                        match rename_res {
                                            Ok(()) => {
                                                h.path = dest_path.clone();
                                                h.display_path = dest_display.clone();
                                                if was_open_file {
                                                    h.file = reopen(&dest_path, &mut h.writable);
                                                }
                                                self.emit_activity("rename", &dest_display, 0);
                                                NtStatus::SUCCESS
                                            }
                                            Err(e) => {
                                                if was_open_file {
                                                    h.file = reopen(&old_path, &mut h.writable);
                                                }
                                                io_err_to_ntstatus(&e)
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            _ => NtStatus::NOT_SUPPORTED,
        };
        if let Ok(resp) = ClientDriveSetInformationResponse::new(&req, status) {
            self.emit_response(RdpdrPdu::ClientDriveSetInformationResponse(resp));
        }
    }

    fn handle_query_directory(&mut self, req: ServerDriveQueryDirectoryRequest) {
        let dev_req = req.device_io_request;
        let Some(h) = self.handles.get_mut(&dev_req.file_id) else {
            self.emit_response(RdpdrPdu::ClientDriveQueryDirectoryResponse(
                ClientDriveQueryDirectoryResponse {
                    device_io_reply: DeviceIoResponse::new(dev_req, NtStatus::INVALID_HANDLE),
                    buffer: None,
                },
            ));
            return;
        };
        if !h.is_dir {
            self.emit_response(RdpdrPdu::ClientDriveQueryDirectoryResponse(
                ClientDriveQueryDirectoryResponse {
                    device_io_reply: DeviceIoResponse::new(dev_req, NtStatus::NOT_A_DIRECTORY),
                    buffer: None,
                },
            ));
            return;
        }

        let is_initial = req.initial_query != 0 || !h.dir_queried;
        if is_initial {
            h.dir_entries.clear();
            h.dir_cursor = 0;
            h.dir_queried = true;

            // Extract trailing wildcard pattern from `req.path` (e.g. `\sub\*` -> `*`, `\*` -> `*`).
            let norm = req.path.replace('/', "\\");
            let pattern = norm
                .rsplit('\\')
                .next()
                .unwrap_or("*")
                .trim_matches('\0');
            let pattern = if pattern.is_empty() { "*" } else { pattern };

            // Re-verify the directory's ancestor chain & canonical jail containment before reading.
            let dir_ok = matches!(
                resolve_jailed_rdp_path(&self.canonical_root, &h.display_path),
                Ok((ref resolved, _)) if resolved == &h.path
            );
            if !dir_ok {
                self.emit_response(RdpdrPdu::ClientDriveQueryDirectoryResponse(
                    ClientDriveQueryDirectoryResponse {
                        device_io_reply: DeviceIoResponse::new(dev_req, NtStatus::ACCESS_DENIED),
                        buffer: None,
                    },
                ));
                return;
            }
            if let Ok(read_dir) = fs::read_dir(&h.path) {
                for entry in read_dir.flatten() {
                    if h.dir_entries.len() >= MAX_RDPDR_DIR_ENTRIES {
                        break;
                    }
                    let path = entry.path();
                    if is_disallowed_reparse_path(&path).unwrap_or(true) {
                        continue;
                    }
                    let name = entry.file_name().to_string_lossy().to_string();
                    if !rdp_glob_matches(pattern, &name) {
                        continue;
                    }
                    let Ok(meta) = fs::symlink_metadata(&path) else {
                        continue;
                    };
                    let (created, accessed, modified, changed) = metadata_timestamps(&meta);
                    let attrs = metadata_file_attributes(&meta, self.read_only);
                    let size = if meta.is_dir() {
                        0
                    } else {
                        meta.len().min(i64::MAX as u64) as i64
                    };
                    h.dir_entries.push(DirSnapshotEntry {
                        name,
                        is_dir: meta.is_dir(),
                        size,
                        creation_time: created,
                        last_access_time: accessed,
                        last_write_time: modified,
                        change_time: changed,
                        attrs,
                    });
                }
            }
            // Deterministic sort: folders first, then case-insensitive alphabetical.
            h.dir_entries.sort_by(|a, b| {
                b.is_dir
                    .cmp(&a.is_dir)
                    .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            });
        }

        let Some(entry) = h.dir_entries.get(h.dir_cursor) else {
            let status = if is_initial {
                NtStatus::NO_SUCH_FILE
            } else {
                NtStatus::NO_MORE_FILES
            };
            self.emit_response(RdpdrPdu::ClientDriveQueryDirectoryResponse(
                ClientDriveQueryDirectoryResponse {
                    device_io_reply: DeviceIoResponse::new(dev_req, status),
                    buffer: None,
                },
            ));
            return;
        };
        h.dir_cursor += 1;

        let info = match req.file_info_class_lvl {
            FileInformationClassLevel::FILE_DIRECTORY_INFORMATION => {
                FileInformationClass::Directory(FileDirectoryInformation::new(
                    entry.creation_time,
                    entry.last_access_time,
                    entry.last_write_time,
                    entry.change_time,
                    entry.size,
                    entry.attrs.clone(),
                    entry.name.clone(),
                ))
            }
            FileInformationClassLevel::FILE_FULL_DIRECTORY_INFORMATION => {
                FileInformationClass::FullDirectory(FileFullDirectoryInformation::new(
                    entry.creation_time,
                    entry.last_access_time,
                    entry.last_write_time,
                    entry.change_time,
                    entry.size,
                    entry.attrs.clone(),
                    entry.name.clone(),
                ))
            }
            FileInformationClassLevel::FILE_BOTH_DIRECTORY_INFORMATION => {
                FileInformationClass::BothDirectory(FileBothDirectoryInformation::new(
                    entry.creation_time,
                    entry.last_access_time,
                    entry.last_write_time,
                    entry.change_time,
                    entry.size,
                    entry.attrs.clone(),
                    entry.name.clone(),
                ))
            }
            FileInformationClassLevel::FILE_NAMES_INFORMATION => {
                FileInformationClass::Names(FileNamesInformation::new(entry.name.clone()))
            }
            _ => {
                self.emit_response(RdpdrPdu::ClientDriveQueryDirectoryResponse(
                    ClientDriveQueryDirectoryResponse {
                        device_io_reply: DeviceIoResponse::new(dev_req, NtStatus::NOT_SUPPORTED),
                        buffer: None,
                    },
                ));
                return;
            }
        };

        self.emit_response(RdpdrPdu::ClientDriveQueryDirectoryResponse(
            ClientDriveQueryDirectoryResponse {
                device_io_reply: DeviceIoResponse::new(dev_req, NtStatus::SUCCESS),
                buffer: Some(info),
            },
        ));
    }

    fn handle_query_volume_info(&mut self, req: ServerDriveQueryVolumeInformationRequest) {
        let dev_req = req.device_io_request;
        let (total_units, avail_units, sectors_per_unit, bytes_per_sector) =
            query_disk_space(&self.canonical_root);
        let (status, buffer) = match req.fs_info_class_lvl {
            FileSystemInformationClassLevel::FILE_FS_VOLUME_INFORMATION => {
                let created = fs::symlink_metadata(&self.canonical_root)
                    .ok()
                    .and_then(|m| m.created().ok())
                    .map(system_time_to_filetime)
                    .unwrap_or_else(|| system_time_to_filetime(SystemTime::now()));
                (
                    NtStatus::SUCCESS,
                    Some(FileSystemInformationClass::FileFsVolumeInformation(
                        FileFsVolumeInformation {
                            volume_creation_time: created,
                            volume_serial_number: 0x5658_4431, // 'VXD1'
                            supports_objects: RdpBool::False,
                            volume_label: RDP_DRIVE_SHARE_NAME.to_string(),
                        },
                    )),
                )
            }
            FileSystemInformationClassLevel::FILE_FS_SIZE_INFORMATION => (
                NtStatus::SUCCESS,
                Some(FileSystemInformationClass::FileFsSizeInformation(
                    FileFsSizeInformation {
                        total_alloc_units: total_units,
                        available_alloc_units: if self.read_only { 0 } else { avail_units },
                        sectors_per_alloc_unit: sectors_per_unit,
                        bytes_per_sector,
                    },
                )),
            ),
            FileSystemInformationClassLevel::FILE_FS_FULL_SIZE_INFORMATION => {
                let avail = if self.read_only { 0 } else { avail_units };
                (
                    NtStatus::SUCCESS,
                    Some(FileSystemInformationClass::FileFsFullSizeInformation(
                        FileFsFullSizeInformation {
                            total_alloc_units: total_units,
                            caller_available_alloc_units: avail,
                            actual_available_alloc_units: avail,
                            sectors_per_alloc_unit: sectors_per_unit,
                            bytes_per_sector,
                        },
                    )),
                )
            }
            FileSystemInformationClassLevel::FILE_FS_ATTRIBUTE_INFORMATION => {
                let mut fs_attrs = FileSystemAttributes::FILE_CASE_PRESERVED_NAMES
                    | FileSystemAttributes::FILE_UNICODE_ON_DISK;
                if self.read_only {
                    fs_attrs.insert(FileSystemAttributes::FILE_READ_ONLY_VOLUME);
                }
                (
                    NtStatus::SUCCESS,
                    Some(FileSystemInformationClass::FileFsAttributeInformation(
                        FileFsAttributeInformation {
                            file_system_attributes: fs_attrs,
                            max_component_name_len: 255,
                            file_system_name: "NTFS".to_string(),
                        },
                    )),
                )
            }
            FileSystemInformationClassLevel::FILE_FS_DEVICE_INFORMATION => {
                let mut chars = Characteristics::FILE_REMOTE_DEVICE
                    | Characteristics::FILE_DEVICE_IS_MOUNTED;
                if self.read_only {
                    chars.insert(Characteristics::FILE_READ_ONLY_DEVICE);
                }
                (
                    NtStatus::SUCCESS,
                    Some(FileSystemInformationClass::FileFsDeviceInformation(
                        FileFsDeviceInformation {
                            device_type: FILE_DEVICE_DISK,
                            characteristics: chars,
                        },
                    )),
                )
            }
            _ => (NtStatus::NOT_SUPPORTED, None),
        };
        self.emit_response(RdpdrPdu::ClientDriveQueryVolumeInformationResponse(
            ClientDriveQueryVolumeInformationResponse::new(dev_req, status, buffer),
        ));
    }

    fn handle_notify_change(&mut self, req: ServerDriveNotifyChangeDirectoryRequest) {
        self.emit_response(RdpdrPdu::ClientDriveNotifyChangeDirectoryResponse(
            ClientDriveNotifyChangeDirectoryResponse::new(
                req.device_io_request,
                NtStatus::NOT_SUPPORTED,
                Vec::new(),
            ),
        ));
    }

    fn handle_lock_control(&mut self, req: ServerDriveLockControlRequest) {
        let status = if self.handles.contains_key(&req.device_io_request.file_id) {
            NtStatus::SUCCESS
        } else {
            NtStatus::INVALID_HANDLE
        };
        self.emit_response(RdpdrPdu::ClientDriveLockControlResponse(
            ClientDriveLockControlResponse::new(req.device_io_request, status),
        ));
    }

    fn handle_device_control(&mut self, req: DeviceControlRequest<AnyIoCtlCode>) {
        self.emit_response(RdpdrPdu::DeviceControlResponse(DeviceControlResponse {
            device_io_reply: DeviceIoResponse::new(req.header, NtStatus::NOT_SUPPORTED),
            output_buffer: None,
        }));
    }
}

/// Non-blocking `RdpdrBackend` delegating all filesystem IRPs to a dedicated `versyxdesk-rdp-drive`
/// OS thread and waking the RDP session event loop via `wake_tx` whenever completions are ready.
pub struct VersyxRdpdrBackend {
    req_tx: std_mpsc::SyncSender<WorkerMsg>,
    resp_rx: std_mpsc::Receiver<(u64, SvcMessage)>,
    wake_tx: tokio_mpsc::Sender<()>,
    generation: Arc<AtomicU64>,
    read_only: bool,
}

impl std::fmt::Debug for VersyxRdpdrBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VersyxRdpdrBackend")
            .field("read_only", &self.read_only)
            .finish_non_exhaustive()
    }
}

impl_as_any!(VersyxRdpdrBackend);

impl VersyxRdpdrBackend {
    pub fn spawn(
        canonical_root: PathBuf,
        read_only: bool,
        wake_tx: tokio_mpsc::Sender<()>,
        activity_tx: tokio_mpsc::Sender<RdpDriveActivityEntry>,
    ) -> Result<Self, String> {
        let (req_tx, req_rx) = std_mpsc::sync_channel::<WorkerMsg>(MAX_PENDING_WORKER_IRPS);
        let (resp_tx, resp_rx) = std_mpsc::channel::<(u64, SvcMessage)>();
        let generation = Arc::new(AtomicU64::new(1));
        let worker = RdpDriveWorker {
            canonical_root,
            read_only,
            device_id: RDP_DRIVE_DEVICE_ID,
            next_file_id: 1,
            handles: HashMap::new(),
            generation: generation.clone(),
            last_gen: 1,
            resp_tx,
            wake_tx: wake_tx.clone(),
            activity_tx,
        };
        std::thread::Builder::new()
            .name("versyxdesk-rdp-drive".into())
            .spawn(move || worker.run(req_rx))
            .map_err(|e| format!("Failed spawning RDP drive worker thread: {e}"))?;
        Ok(Self {
            req_tx,
            resp_rx,
            wake_tx,
            generation,
            read_only,
        })
    }

    fn immediate_error_for_req(req: ServerDriveIoRequest, status: NtStatus) -> Option<SvcMessage> {
        let pdu = match req {
            ServerDriveIoRequest::ServerCreateDriveRequest(r) => {
                RdpdrPdu::DeviceCreateResponse(DeviceCreateResponse {
                    device_io_reply: DeviceIoResponse::new(r.device_io_request, status),
                    file_id: 0,
                    information: CreateInfo::empty(),
                })
            }
            ServerDriveIoRequest::DeviceCloseRequest(r) => {
                RdpdrPdu::DeviceCloseResponse(DeviceCloseResponse {
                    device_io_response: DeviceIoResponse::new(r.device_io_request, status),
                })
            }
            ServerDriveIoRequest::DeviceReadRequest(r) => {
                RdpdrPdu::DeviceReadResponse(DeviceReadResponse {
                    device_io_reply: DeviceIoResponse::new(r.device_io_request, status),
                    read_data: Vec::new(),
                })
            }
            ServerDriveIoRequest::DeviceWriteRequest(r) => {
                RdpdrPdu::DeviceWriteResponse(DeviceWriteResponse {
                    device_io_reply: DeviceIoResponse::new(r.device_io_request, status),
                    length: 0,
                })
            }
            ServerDriveIoRequest::DeviceFlushBuffersRequest(r) => {
                RdpdrPdu::DeviceFlushBuffersResponse(DeviceFlushBuffersResponse {
                    device_io_response: DeviceIoResponse::new(r.device_io_request, status),
                })
            }
            ServerDriveIoRequest::ServerDriveQueryInformationRequest(r) => {
                RdpdrPdu::ClientDriveQueryInformationResponse(ClientDriveQueryInformationResponse {
                    device_io_response: DeviceIoResponse::new(r.device_io_request, status),
                    buffer: None,
                })
            }
            ServerDriveIoRequest::ServerDriveSetInformationRequest(r) => {
                let resp = ClientDriveSetInformationResponse::new(&r, status).ok()?;
                RdpdrPdu::ClientDriveSetInformationResponse(resp)
            }
            ServerDriveIoRequest::ServerDriveQueryDirectoryRequest(r) => {
                RdpdrPdu::ClientDriveQueryDirectoryResponse(ClientDriveQueryDirectoryResponse {
                    device_io_reply: DeviceIoResponse::new(r.device_io_request, status),
                    buffer: None,
                })
            }
            ServerDriveIoRequest::ServerDriveQueryVolumeInformationRequest(r) => {
                RdpdrPdu::ClientDriveQueryVolumeInformationResponse(
                    ClientDriveQueryVolumeInformationResponse::new(
                        r.device_io_request,
                        status,
                        None,
                    ),
                )
            }
            ServerDriveIoRequest::ServerDriveNotifyChangeDirectoryRequest(r) => {
                RdpdrPdu::ClientDriveNotifyChangeDirectoryResponse(
                    ClientDriveNotifyChangeDirectoryResponse::new(
                        r.device_io_request,
                        status,
                        Vec::new(),
                    ),
                )
            }
            ServerDriveIoRequest::ServerDriveLockControlRequest(r) => {
                RdpdrPdu::ClientDriveLockControlResponse(ClientDriveLockControlResponse::new(
                    r.device_io_request,
                    status,
                ))
            }
            ServerDriveIoRequest::DeviceControlRequest(r) => {
                RdpdrPdu::DeviceControlResponse(DeviceControlResponse {
                    device_io_reply: DeviceIoResponse::new(r.header, status),
                    output_buffer: None,
                })
            }
            ServerDriveIoRequest::ServerDriveQuerySecurityRequest(r) => {
                RdpdrPdu::ClientDriveQuerySecurityResponse(ClientDriveQuerySecurityResponse {
                    device_io_response: DeviceIoResponse::new(r.device_io_request, status),
                    security_descriptor: None,
                })
            }
            ServerDriveIoRequest::ServerDriveSetSecurityRequest(r) => {
                let resp = ClientDriveSetSecurityResponse::new(&r, status).ok()?;
                RdpdrPdu::ClientDriveSetSecurityResponse(resp)
            }
        };
        Some(SvcMessage::from(pdu))
    }
}

impl RdpdrBackend for VersyxRdpdrBackend {
    fn reset(&mut self) -> PduResult<()> {
        let next_gen = self.generation.fetch_add(1, Ordering::SeqCst).wrapping_add(1);
        let _ = self.req_tx.try_send(WorkerMsg::Reset { epoch: next_gen });
        while self.resp_rx.try_recv().is_ok() {}
        Ok(())
    }

    fn restore_drive(&mut self, _device_id: u32) -> PduResult<()> {
        Ok(())
    }

    fn remove_drive(&mut self, device_id: u32) -> PduResult<Vec<SvcMessage>> {
        let cur_gen = self.generation.load(Ordering::Acquire);
        let _ = self.req_tx.try_send(WorkerMsg::RemoveDrive { device_id });
        let mut drained = Vec::new();
        while let Ok((msg_gen, msg)) = self.resp_rx.try_recv() {
            if msg_gen == cur_gen {
                drained.push(msg);
            }
        }
        Ok(drained)
    }

    fn handle_server_device_announce_response(
        &mut self,
        pdu: ServerDeviceAnnounceResponse,
    ) -> PduResult<()> {
        if pdu.result_code != NtStatus::SUCCESS {
            tracing::warn!(
                device_id = pdu.device_id,
                status = ?pdu.result_code,
                "RDP server rejected redirected drive announcement"
            );
        }
        Ok(())
    }

    fn handle_scard_call(
        &mut self,
        req: DeviceControlRequest<ScardIoCtlCode>,
        _call: ScardCall,
    ) -> PduResult<Vec<SvcMessage>> {
        Ok(vec![SvcMessage::from(RdpdrPdu::DeviceControlResponse(
            DeviceControlResponse {
                device_io_reply: DeviceIoResponse::new(req.header, NtStatus::NOT_SUPPORTED),
                output_buffer: None,
            },
        ))])
    }

    fn handle_drive_io_request(&mut self, req: ServerDriveIoRequest) -> PduResult<Vec<SvcMessage>> {
        let cur_gen = self.generation.load(Ordering::Acquire);
        match self.req_tx.try_send(WorkerMsg::DriveIo {
            epoch: cur_gen,
            req: Box::new(req),
        }) {
            Ok(()) => Ok(Vec::new()),
            Err(std_mpsc::TrySendError::Full(WorkerMsg::DriveIo { req, .. })) => Ok(
                Self::immediate_error_for_req(*req, NtStatus::INSUFFICIENT_RESOURCES)
                    .into_iter()
                    .collect(),
            ),
            Err(std_mpsc::TrySendError::Disconnected(WorkerMsg::DriveIo { req, .. })) => Ok(
                Self::immediate_error_for_req(*req, NtStatus::UNSUCCESSFUL)
                    .into_iter()
                    .collect(),
            ),
            Err(_) => Ok(Vec::new()),
        }
    }

    fn handle_drive_device_control(
        &mut self,
        req: DecodedDeviceControlRequest<AnyIoCtlCode>,
    ) -> PduResult<Vec<SvcMessage>> {
        Ok(vec![SvcMessage::from(RdpdrPdu::DeviceControlResponse(
            DeviceControlResponse {
                device_io_reply: DeviceIoResponse::new(
                    req.request.header,
                    NtStatus::NOT_SUPPORTED,
                ),
                output_buffer: None,
            },
        ))])
    }

    fn poll_deferred_messages(&mut self) -> PduResult<Vec<SvcMessage>> {
        let cur_gen = self.generation.load(Ordering::Acquire);
        let mut out = Vec::new();
        while out.len() < MAX_RDPDR_COMPLETIONS_PER_TICK {
            match self.resp_rx.try_recv() {
                Ok((msg_gen, msg)) => {
                    if msg_gen == cur_gen {
                        out.push(msg);
                    }
                }
                Err(_) => break,
            }
        }
        if out.len() == MAX_RDPDR_COMPLETIONS_PER_TICK {
            // Re-wake the RDP loop so any remaining completions drain on the next tick without
            // allocating >16 MiB at once or starving FastPath input/graphics.
            let _ = self.wake_tx.try_send(());
        }
        Ok(out)
    }
}

/// Sanitizes a single leaf filename and chooses a collision-safe target path inside `shared_dir`
/// (`report.pdf` -> `report (1).pdf`), verifying reparse-point safety before writing.
fn pick_collision_safe_shared_dest(
    shared_dir: &Path,
    raw_filename: &str,
) -> Result<(PathBuf, String), String> {
    let leaf = Path::new(raw_filename)
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| "Invalid filename.".to_string())?;
    let clean: String = leaf
        .chars()
        .map(|c| {
            if matches!(
                c,
                '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'
                    | '\u{061C}'
                    | '\u{200E}'
                    | '\u{200F}'
                    | '\u{202A}'..='\u{202E}'
                    | '\u{2066}'..='\u{2069}'
            ) || (c as u32) < 0x20
            {
                '_'
            } else {
                c
            }
        })
        .collect::<String>()
        .trim()
        .trim_end_matches(['.', ' '])
        .to_string();
    if clean.is_empty() || clean == "." || clean == ".." || is_windows_reserved_device_name(&clean) {
        return Err("Invalid or reserved Windows filename.".into());
    }
    validate_dir_chain_no_disallowed_reparse(shared_dir)?;
    let canon_root = fs::canonicalize(shared_dir)
        .map_err(|e| format!("Failed resolving RDP shared folder: {e}"))?;
    if is_disallowed_reparse_path(&canon_root)? {
        return Err("RDP shared folder is a disallowed symlink or NTFS junction.".into());
    }

    let (stem, ext) = match clean.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s, Some(e)),
        _ => (clean.as_str(), None),
    };
    for attempt in 0u32..1000 {
        let candidate_name = if attempt == 0 {
            clean.clone()
        } else if let Some(e) = ext {
            format!("{stem} ({attempt}).{e}")
        } else {
            format!("{stem} ({attempt})")
        };
        let candidate_path = canon_root.join(&candidate_name);
        match fs::symlink_metadata(&candidate_path) {
            Ok(_) => continue,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok((candidate_path, candidate_name));
            }
            Err(e) => return Err(format!("Failed checking destination path: {e}")),
        }
    }
    Err("Too many colliding filenames in RDP shared folder.".into())
}

/// Copies a local regular file into the active RDP shared folder (`\\tsclient\VersyxDesk`) with
/// collision-safe naming and reparse/size guards. Run on a blocking thread (`spawn_blocking`).
pub fn copy_local_file_to_rdp_shared_dir(
    shared_dir: &Path,
    source_path: &Path,
) -> Result<(PathBuf, String, u64), String> {
    let src_meta = fs::symlink_metadata(source_path)
        .map_err(|e| format!("Failed inspecting source file: {e}"))?;
    if !src_meta.is_file() || src_meta.file_type().is_symlink() {
        return Err("Only regular local files can be copied into the RDP Shared Drive.".into());
    }
    if src_meta.len() > MAX_RDPDR_FILE_BYTES {
        return Err(format!(
            "File exceeds RDP Shared Drive maximum size of {} MiB.",
            MAX_RDPDR_FILE_BYTES / (1024 * 1024)
        ));
    }
    let raw_name = source_path
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| "Source file has no valid filename.".to_string())?;
    let (dest_path, dest_name) = pick_collision_safe_shared_dest(shared_dir, raw_name)?;

    let reader = File::open(source_path).map_err(|e| format!("Failed opening source file: {e}"))?;
    let mut limited = reader.take(MAX_RDPDR_FILE_BYTES + 1);
    let mut writer = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&dest_path)
        .map_err(|e| format!("Failed creating file in RDP shared folder: {e}"))?;
    let copied = match std::io::copy(&mut limited, &mut writer) {
        Ok(n) => n,
        Err(e) => {
            drop(writer);
            let _ = fs::remove_file(&dest_path);
            return Err(format!("Failed copying file into RDP shared folder: {e}"));
        }
    };
    if copied > MAX_RDPDR_FILE_BYTES {
        drop(writer);
        let _ = fs::remove_file(&dest_path);
        return Err(format!(
            "File grew past RDP Shared Drive maximum size of {} MiB while copying.",
            MAX_RDPDR_FILE_BYTES / (1024 * 1024)
        ));
    }
    let _ = writer.flush();
    Ok((dest_path, dest_name, copied))
}

/// Writes an in-memory payload into the active RDP shared folder (`\\tsclient\VersyxDesk`) with
/// collision-safe naming and reparse/size guards. Run on a blocking thread (`spawn_blocking`).
pub fn write_bytes_to_rdp_shared_dir(
    shared_dir: &Path,
    raw_filename: &str,
    bytes: &[u8],
) -> Result<(PathBuf, String, u64), String> {
    if (bytes.len() as u64) > MAX_RDPDR_FILE_BYTES {
        return Err(format!(
            "File exceeds RDP Shared Drive maximum size of {} MiB.",
            MAX_RDPDR_FILE_BYTES / (1024 * 1024)
        ));
    }
    let (dest_path, dest_name) = pick_collision_safe_shared_dest(shared_dir, raw_filename)?;
    let mut writer = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&dest_path)
        .map_err(|e| format!("Failed creating file in RDP shared folder: {e}"))?;
    if let Err(e) = writer.write_all(bytes) {
        drop(writer);
        let _ = fs::remove_file(&dest_path);
        return Err(format!("Failed writing file into RDP shared folder: {e}"));
    }
    let _ = writer.flush();
    Ok((dest_path, dest_name, bytes.len() as u64))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ironrdp_pdu::ironrdp_core::ReadCursor;
    use ironrdp_rdpdr::pdu::efs::{
        FileDispositionInformation, FileEndOfFileInformation, FileRenameInformation, MajorFunction,
        MinorFunction, SharedAccess,
    };
    use ironrdp_rdpdr::pdu::{PacketId, SharedHeader};

    fn mk_dev_req(
        file_id: u32,
        completion_id: u32,
        major: MajorFunction,
        minor: MinorFunction,
    ) -> DeviceIoRequest {
        DeviceIoRequest {
            device_id: RDP_DRIVE_DEVICE_ID,
            file_id,
            completion_id,
            major_function: major,
            minor_function: minor,
        }
    }

    fn decode_svc_completion(
        msg: &SvcMessage,
        major: MajorFunction,
        minor: MinorFunction,
        info_class: Option<FileInformationClassLevel>,
        vol_class: Option<FileSystemInformationClassLevel>,
    ) -> RdpdrPdu {
        let buf = msg.encode_unframed_pdu().expect("encode SvcMessage");
        let mut rc = ReadCursor::new(&buf);
        let hdr = SharedHeader::decode(&mut rc).expect("decode header");
        assert_eq!(hdr.packet_id, PacketId::CoreDeviceIoCompletion);
        let io_rsp = DeviceIoResponse::decode(&mut rc).expect("decode DeviceIoResponse");
        RdpdrPdu::decode_io_completion(major, minor, info_class, vol_class, io_rsp, &mut rc)
            .expect("decode completion")
    }

    async fn dispatch_and_wait(
        backend: &mut VersyxRdpdrBackend,
        wake_rx: &mut tokio_mpsc::Receiver<()>,
        req: ServerDriveIoRequest,
    ) -> SvcMessage {
        let immediate = backend.handle_drive_io_request(req).expect("dispatch");
        if let Some(m) = immediate.into_iter().next() {
            return m;
        }
        loop {
            let deferred = backend.poll_deferred_messages().expect("poll");
            if let Some(m) = deferred.into_iter().next() {
                return m;
            }
            tokio::time::timeout(std::time::Duration::from_secs(3), wake_rx.recv())
                .await
                .expect("worker wake");
        }
    }

    #[test]
    fn rdp_glob_matches_dos_patterns_linearly() {
        assert!(rdp_glob_matches("*", "anything.txt"));
        assert!(rdp_glob_matches("*.*", "noext"));
        assert!(rdp_glob_matches("*.TXT", "Report.txt"));
        assert!(!rdp_glob_matches("*.txt", "report.pdf"));
        assert!(rdp_glob_matches("doc_?.pdf", "DOC_7.PDF"));
        assert!(!rdp_glob_matches("doc_?.pdf", "doc_12.pdf"));
        // Adversarial backtracking pattern completes instantaneously
        let evil_pat = "*a*a*a*a*a*a*a*a*a*a*a*a*a*a*b";
        let evil_name = "a".repeat(200);
        assert!(!rdp_glob_matches(evil_pat, &evil_name));
    }

    #[test]
    fn jailed_path_rejects_traversal_ads_reserved_devices_and_junctions() {
        let tmp = std::env::temp_dir().join(format!("vxd-rdp-jail-{}", uuid::Uuid::new_v4()));
        let root = tmp.join("share");
        let outside = tmp.join("secret");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("secret.txt"), b"top-secret").unwrap();
        let canon_root = fs::canonicalize(&root).unwrap();

        // Root & valid relative paths succeed
        assert_eq!(resolve_jailed_rdp_path(&canon_root, "").unwrap().1, "\\");
        assert_eq!(resolve_jailed_rdp_path(&canon_root, "\\").unwrap().1, "\\");
        assert_eq!(
            resolve_jailed_rdp_path(&canon_root, "\\docs\\note.txt")
                .unwrap()
                .1,
            "\\docs\\note.txt"
        );

        // Traversal, dot segments, ADS colons, trailing dot/space, reserved DOS devices fail!
        for bad in [
            "\\..\\secret\\secret.txt",
            "\\docs\\..\\..\\secret.txt",
            "\\.\\foo",
            "\\file.txt:zone.identifier",
            "\\C:\\Windows\\win.ini",
            "\\CON",
            "\\sub\\NUL.txt",
            "\\COM\u{00B9}.log",
            "\\CON .txt",
            "\\trailing.",
            "\\trailing ",
            "\\bad*name",
            "\\bad?name",
            "\\bad\0null",
        ] {
            assert!(
                resolve_jailed_rdp_path(&canon_root, bad).is_err(),
                "expected rejection for path {bad:?}"
            );
        }

        // NTFS junction placed inside the jail MUST be blocked with ACCESS_DENIED!
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            let junc = root.join("escape_link");
            let status = std::process::Command::new("cmd")
                .args([
                    "/C",
                    "mklink",
                    "/J",
                    &junc.to_string_lossy(),
                    &outside.to_string_lossy(),
                ])
                .creation_flags(0x0800_0000)
                .status()
                .unwrap();
            if status.success() {
                assert_eq!(
                    resolve_jailed_rdp_path(&canon_root, "\\escape_link\\secret.txt"),
                    Err(NtStatus::ACCESS_DENIED)
                );
                assert_eq!(
                    resolve_jailed_rdp_path(&canon_root, "\\escape_link"),
                    Err(NtStatus::ACCESS_DENIED)
                );
            }
        }

        let _ = fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn rdp_drive_full_rw_lifecycle_readonly_enforcement_and_handle_cap() {
        let tmp = std::env::temp_dir().join(format!("vxd-rdp-drv-{}", uuid::Uuid::new_v4()));
        let share = tmp.join("share");
        fs::create_dir_all(&share).unwrap();
        let canon = resolve_and_prepare_rdp_shared_dir(Some(&share.to_string_lossy())).unwrap();

        // 1. Read-write backend: Create -> Write -> Flush -> Read -> QueryInfo -> QueryDir -> Rename -> Delete -> Close
        let (wake_tx, mut wake_rx) = tokio_mpsc::channel(4);
        let (act_tx, mut act_rx) = tokio_mpsc::channel(32);
        let mut rw = VersyxRdpdrBackend::spawn(canon.clone(), false, wake_tx, act_tx).unwrap();

        // Create file \hello.txt
        let create_msg = dispatch_and_wait(
            &mut rw,
            &mut wake_rx,
            ServerDriveIoRequest::ServerCreateDriveRequest(DeviceCreateRequest {
                device_io_request: mk_dev_req(0, 1, MajorFunction::Create, MinorFunction::from(0)),
                desired_access: DesiredAccess::GENERIC_READ | DesiredAccess::GENERIC_WRITE,
                allocation_size: 0,
                file_attributes: FileAttributes::FILE_ATTRIBUTE_NORMAL,
                shared_access: SharedAccess::FILE_SHARE_READ,
                create_disposition: CreateDisposition::FILE_CREATE,
                create_options: CreateOptions::FILE_NON_DIRECTORY_FILE,
                path: "\\hello.txt".into(),
            }),
        )
        .await;
        let RdpdrPdu::DeviceCreateResponse(cr) = decode_svc_completion(
            &create_msg,
            MajorFunction::Create,
            MinorFunction::from(0),
            None,
            None,
        ) else {
            panic!("expected DeviceCreateResponse");
        };
        assert_eq!(cr.device_io_reply.io_status, NtStatus::SUCCESS);
        let fid = cr.file_id;
        assert_ne!(fid, 0);

        // Write payload
        let payload = b"Hello VersyxDesk RDPDR!".to_vec();
        let w_msg = dispatch_and_wait(
            &mut rw,
            &mut wake_rx,
            ServerDriveIoRequest::DeviceWriteRequest(DeviceWriteRequest {
                device_io_request: mk_dev_req(fid, 2, MajorFunction::Write, MinorFunction::from(0)),
                offset: 0,
                write_data: payload.clone(),
            }),
        )
        .await;
        let RdpdrPdu::DeviceWriteResponse(wr) =
            decode_svc_completion(&w_msg, MajorFunction::Write, MinorFunction::from(0), None, None)
        else {
            panic!("expected DeviceWriteResponse");
        };
        assert_eq!(wr.device_io_reply.io_status, NtStatus::SUCCESS);
        assert_eq!(wr.length as usize, payload.len());

        // Read payload back
        let r_msg = dispatch_and_wait(
            &mut rw,
            &mut wake_rx,
            ServerDriveIoRequest::DeviceReadRequest(DeviceReadRequest {
                device_io_request: mk_dev_req(fid, 3, MajorFunction::Read, MinorFunction::from(0)),
                length: 1024,
                offset: 0,
            }),
        )
        .await;
        let RdpdrPdu::DeviceReadResponse(rr) =
            decode_svc_completion(&r_msg, MajorFunction::Read, MinorFunction::from(0), None, None)
        else {
            panic!("expected DeviceReadResponse");
        };
        assert_eq!(rr.device_io_reply.io_status, NtStatus::SUCCESS);
        assert_eq!(rr.read_data, payload);

        // Enforce 2 GiB file size cap on Write & SetEndOfFile
        let huge_eof = dispatch_and_wait(
            &mut rw,
            &mut wake_rx,
            ServerDriveIoRequest::ServerDriveSetInformationRequest(
                ServerDriveSetInformationRequest {
                    device_io_request: mk_dev_req(
                        fid,
                        4,
                        MajorFunction::SetInformation,
                        MinorFunction::from(0),
                    ),
                    set_buffer: FileInformationClass::EndOfFile(FileEndOfFileInformation {
                        end_of_file: (MAX_RDPDR_FILE_BYTES + 1) as i64,
                    }),
                },
            ),
        )
        .await;
        let RdpdrPdu::ClientDriveSetInformationResponse(sr) = decode_svc_completion(
            &huge_eof,
            MajorFunction::SetInformation,
            MinorFunction::from(0),
            None,
            None,
        ) else {
            panic!("expected SetInformationResponse");
        };
        assert_eq!(sr.device_io_reply().io_status, NtStatus::DISK_FULL);

        // Rename \hello.txt -> \renamed.txt (and verify jail escape rename rejected!)
        let bad_ren = dispatch_and_wait(
            &mut rw,
            &mut wake_rx,
            ServerDriveIoRequest::ServerDriveSetInformationRequest(
                ServerDriveSetInformationRequest {
                    device_io_request: mk_dev_req(
                        fid,
                        5,
                        MajorFunction::SetInformation,
                        MinorFunction::from(0),
                    ),
                    set_buffer: FileInformationClass::Rename(FileRenameInformation {
                        replace_if_exists: RdpBool::True,
                        file_name: "\\..\\escaped.txt".into(),
                    }),
                },
            ),
        )
        .await;
        let RdpdrPdu::ClientDriveSetInformationResponse(br) = decode_svc_completion(
            &bad_ren,
            MajorFunction::SetInformation,
            MinorFunction::from(0),
            None,
            None,
        ) else {
            panic!("expected SetInformationResponse");
        };
        assert_eq!(br.device_io_reply().io_status, NtStatus::OBJECT_NAME_INVALID);

        let ok_ren = dispatch_and_wait(
            &mut rw,
            &mut wake_rx,
            ServerDriveIoRequest::ServerDriveSetInformationRequest(
                ServerDriveSetInformationRequest {
                    device_io_request: mk_dev_req(
                        fid,
                        6,
                        MajorFunction::SetInformation,
                        MinorFunction::from(0),
                    ),
                    set_buffer: FileInformationClass::Rename(FileRenameInformation {
                        replace_if_exists: RdpBool::True,
                        file_name: "\\renamed.txt".into(),
                    }),
                },
            ),
        )
        .await;
        let RdpdrPdu::ClientDriveSetInformationResponse(rr2) = decode_svc_completion(
            &ok_ren,
            MajorFunction::SetInformation,
            MinorFunction::from(0),
            None,
            None,
        ) else {
            panic!("expected SetInformationResponse");
        };
        assert_eq!(rr2.device_io_reply().io_status, NtStatus::SUCCESS);
        assert!(canon.join("renamed.txt").is_file());

        // Close file handle
        let close_msg = dispatch_and_wait(
            &mut rw,
            &mut wake_rx,
            ServerDriveIoRequest::DeviceCloseRequest(DeviceCloseRequest {
                device_io_request: mk_dev_req(fid, 7, MajorFunction::Close, MinorFunction::from(0)),
            }),
        )
        .await;
        let RdpdrPdu::DeviceCloseResponse(clr) = decode_svc_completion(
            &close_msg,
            MajorFunction::Close,
            MinorFunction::from(0),
            None,
            None,
        ) else {
            panic!("expected CloseResponse");
        };
        assert_eq!(clr.device_io_response.io_status, NtStatus::SUCCESS);

        // QueryDirectory on root `\` finds `renamed.txt` then returns NO_MORE_FILES
        let dir_open = dispatch_and_wait(
            &mut rw,
            &mut wake_rx,
            ServerDriveIoRequest::ServerCreateDriveRequest(DeviceCreateRequest {
                device_io_request: mk_dev_req(0, 8, MajorFunction::Create, MinorFunction::from(0)),
                desired_access: DesiredAccess::FILE_READ_DATA_OR_FILE_LIST_DIRECTORY,
                allocation_size: 0,
                file_attributes: FileAttributes::FILE_ATTRIBUTE_DIRECTORY,
                shared_access: SharedAccess::FILE_SHARE_READ,
                create_disposition: CreateDisposition::FILE_OPEN,
                create_options: CreateOptions::FILE_DIRECTORY_FILE,
                path: "\\".into(),
            }),
        )
        .await;
        let RdpdrPdu::DeviceCreateResponse(dcr) = decode_svc_completion(
            &dir_open,
            MajorFunction::Create,
            MinorFunction::from(0),
            None,
            None,
        ) else {
            panic!("expected dir create");
        };
        let dir_fid = dcr.file_id;
        let q1 = dispatch_and_wait(
            &mut rw,
            &mut wake_rx,
            ServerDriveIoRequest::ServerDriveQueryDirectoryRequest(
                ServerDriveQueryDirectoryRequest {
                    device_io_request: mk_dev_req(
                        dir_fid,
                        9,
                        MajorFunction::DirectoryControl,
                        MinorFunction::IRP_MN_QUERY_DIRECTORY,
                    ),
                    file_info_class_lvl: FileInformationClassLevel::FILE_BOTH_DIRECTORY_INFORMATION,
                    initial_query: 1,
                    path: "\\*.txt".into(),
                },
            ),
        )
        .await;
        let RdpdrPdu::ClientDriveQueryDirectoryResponse(qr1) = decode_svc_completion(
            &q1,
            MajorFunction::DirectoryControl,
            MinorFunction::IRP_MN_QUERY_DIRECTORY,
            Some(FileInformationClassLevel::FILE_BOTH_DIRECTORY_INFORMATION),
            None,
        ) else {
            panic!("expected QueryDirResponse");
        };
        assert_eq!(qr1.device_io_reply.io_status, NtStatus::SUCCESS);
        let Some(FileInformationClass::BothDirectory(ref bdi)) = qr1.buffer else {
            panic!("expected BothDirectory entry");
        };
        assert_eq!(bdi.file_name, "renamed.txt");

        let q2 = dispatch_and_wait(
            &mut rw,
            &mut wake_rx,
            ServerDriveIoRequest::ServerDriveQueryDirectoryRequest(
                ServerDriveQueryDirectoryRequest {
                    device_io_request: mk_dev_req(
                        dir_fid,
                        10,
                        MajorFunction::DirectoryControl,
                        MinorFunction::IRP_MN_QUERY_DIRECTORY,
                    ),
                    file_info_class_lvl: FileInformationClassLevel::FILE_BOTH_DIRECTORY_INFORMATION,
                    initial_query: 0,
                    path: String::new(),
                },
            ),
        )
        .await;
        let RdpdrPdu::ClientDriveQueryDirectoryResponse(qr2) = decode_svc_completion(
            &q2,
            MajorFunction::DirectoryControl,
            MinorFunction::IRP_MN_QUERY_DIRECTORY,
            Some(FileInformationClassLevel::FILE_BOTH_DIRECTORY_INFORMATION),
            None,
        ) else {
            panic!("expected QueryDirResponse");
        };
        assert_eq!(qr2.device_io_reply.io_status, NtStatus::NO_MORE_FILES);

        // Activity events emitted cleanly
        let mut actions = Vec::new();
        while let Ok(a) = act_rx.try_recv() {
            actions.push(a.action);
        }
        assert!(actions.contains(&"create".to_string()));
        assert!(actions.contains(&"read".to_string()));
        assert!(actions.contains(&"write".to_string()));
        assert!(actions.contains(&"rename".to_string()));

        // 2. Read-only backend: rejects create/write/disposition/rename with MEDIA_WRITE_PROTECTED
        let (ro_wake_tx, mut ro_wake_rx) = tokio_mpsc::channel(4);
        let (ro_act_tx, _ro_act_rx) = tokio_mpsc::channel(16);
        let mut ro =
            VersyxRdpdrBackend::spawn(canon.clone(), true, ro_wake_tx, ro_act_tx).unwrap();

        let ro_create = dispatch_and_wait(
            &mut ro,
            &mut ro_wake_rx,
            ServerDriveIoRequest::ServerCreateDriveRequest(DeviceCreateRequest {
                device_io_request: mk_dev_req(0, 20, MajorFunction::Create, MinorFunction::from(0)),
                desired_access: DesiredAccess::GENERIC_WRITE,
                allocation_size: 0,
                file_attributes: FileAttributes::FILE_ATTRIBUTE_NORMAL,
                shared_access: SharedAccess::FILE_SHARE_READ,
                create_disposition: CreateDisposition::FILE_CREATE,
                create_options: CreateOptions::FILE_NON_DIRECTORY_FILE,
                path: "\\blocked.txt".into(),
            }),
        )
        .await;
        let RdpdrPdu::DeviceCreateResponse(rcr) = decode_svc_completion(
            &ro_create,
            MajorFunction::Create,
            MinorFunction::from(0),
            None,
            None,
        ) else {
            panic!("expected CreateResponse");
        };
        assert_eq!(rcr.device_io_reply.io_status, NtStatus::MEDIA_WRITE_PROTECTED);

        // Read-only open + read succeeds, while Write & SetInformation fail MEDIA_WRITE_PROTECTED
        let ro_open = dispatch_and_wait(
            &mut ro,
            &mut ro_wake_rx,
            ServerDriveIoRequest::ServerCreateDriveRequest(DeviceCreateRequest {
                device_io_request: mk_dev_req(0, 21, MajorFunction::Create, MinorFunction::from(0)),
                desired_access: DesiredAccess::GENERIC_READ,
                allocation_size: 0,
                file_attributes: FileAttributes::FILE_ATTRIBUTE_NORMAL,
                shared_access: SharedAccess::FILE_SHARE_READ,
                create_disposition: CreateDisposition::FILE_OPEN,
                create_options: CreateOptions::FILE_NON_DIRECTORY_FILE,
                path: "\\renamed.txt".into(),
            }),
        )
        .await;
        let RdpdrPdu::DeviceCreateResponse(rocr) = decode_svc_completion(
            &ro_open,
            MajorFunction::Create,
            MinorFunction::from(0),
            None,
            None,
        ) else {
            panic!("expected CreateResponse");
        };
        assert_eq!(rocr.device_io_reply.io_status, NtStatus::SUCCESS);
        let ro_fid = rocr.file_id;

        let ro_del = dispatch_and_wait(
            &mut ro,
            &mut ro_wake_rx,
            ServerDriveIoRequest::ServerDriveSetInformationRequest(
                ServerDriveSetInformationRequest {
                    device_io_request: mk_dev_req(
                        ro_fid,
                        22,
                        MajorFunction::SetInformation,
                        MinorFunction::from(0),
                    ),
                    set_buffer: FileInformationClass::Disposition(FileDispositionInformation {
                        delete_pending: 1,
                    }),
                },
            ),
        )
        .await;
        let RdpdrPdu::ClientDriveSetInformationResponse(rdel) = decode_svc_completion(
            &ro_del,
            MajorFunction::SetInformation,
            MinorFunction::from(0),
            None,
            None,
        ) else {
            panic!("expected SetInfoResponse");
        };
        assert_eq!(rdel.device_io_reply().io_status, NtStatus::MEDIA_WRITE_PROTECTED);

        // 3. Collision-safe local file copy into shared folder
        let (_, name1, len1) =
            write_bytes_to_rdp_shared_dir(&canon, "renamed.txt", b"second-copy").unwrap();
        assert_eq!(name1, "renamed (1).txt");
        assert_eq!(len1, 11);

        // 4. Enforce MAX_RDPDR_OPEN_HANDLES (256) cap cleanly
        let (cap_wake_tx, mut cap_wake_rx) = tokio_mpsc::channel(4);
        let (cap_act_tx, _cap_act_rx) = tokio_mpsc::channel(32);
        let mut cap_backend =
            VersyxRdpdrBackend::spawn(canon.clone(), true, cap_wake_tx, cap_act_tx).unwrap();
        for i in 0..MAX_RDPDR_OPEN_HANDLES {
            let msg = dispatch_and_wait(
                &mut cap_backend,
                &mut cap_wake_rx,
                ServerDriveIoRequest::ServerCreateDriveRequest(DeviceCreateRequest {
                    device_io_request: mk_dev_req(0, 100 + i as u32, MajorFunction::Create, MinorFunction::from(0)),
                    desired_access: DesiredAccess::GENERIC_READ,
                    allocation_size: 0,
                    file_attributes: FileAttributes::FILE_ATTRIBUTE_NORMAL,
                    shared_access: SharedAccess::FILE_SHARE_READ,
                    create_disposition: CreateDisposition::FILE_OPEN,
                    create_options: CreateOptions::FILE_NON_DIRECTORY_FILE,
                    path: "\\renamed.txt".into(),
                }),
            )
            .await;
            let RdpdrPdu::DeviceCreateResponse(cr) = decode_svc_completion(
                &msg,
                MajorFunction::Create,
                MinorFunction::from(0),
                None,
                None,
            ) else {
                panic!("expected CreateResponse");
            };
            assert_eq!(cr.device_io_reply.io_status, NtStatus::SUCCESS);
        }
        let overflow_msg = dispatch_and_wait(
            &mut cap_backend,
            &mut cap_wake_rx,
            ServerDriveIoRequest::ServerCreateDriveRequest(DeviceCreateRequest {
                device_io_request: mk_dev_req(0, 999, MajorFunction::Create, MinorFunction::from(0)),
                desired_access: DesiredAccess::GENERIC_READ,
                allocation_size: 0,
                file_attributes: FileAttributes::FILE_ATTRIBUTE_NORMAL,
                shared_access: SharedAccess::FILE_SHARE_READ,
                create_disposition: CreateDisposition::FILE_OPEN,
                create_options: CreateOptions::FILE_NON_DIRECTORY_FILE,
                path: "\\renamed.txt".into(),
            }),
        )
        .await;
        let RdpdrPdu::DeviceCreateResponse(ocr) = decode_svc_completion(
            &overflow_msg,
            MajorFunction::Create,
            MinorFunction::from(0),
            None,
            None,
        ) else {
            panic!("expected CreateResponse");
        };
        assert_eq!(ocr.device_io_reply.io_status, NtStatus::INSUFFICIENT_RESOURCES);

        // 5. Reset increments generation, clears handles, and allows fresh opens
        cap_backend.reset().unwrap();
        let after_reset = dispatch_and_wait(
            &mut cap_backend,
            &mut cap_wake_rx,
            ServerDriveIoRequest::ServerCreateDriveRequest(DeviceCreateRequest {
                device_io_request: mk_dev_req(0, 1000, MajorFunction::Create, MinorFunction::from(0)),
                desired_access: DesiredAccess::GENERIC_READ,
                allocation_size: 0,
                file_attributes: FileAttributes::FILE_ATTRIBUTE_NORMAL,
                shared_access: SharedAccess::FILE_SHARE_READ,
                create_disposition: CreateDisposition::FILE_OPEN,
                create_options: CreateOptions::FILE_NON_DIRECTORY_FILE,
                path: "\\renamed.txt".into(),
            }),
        )
        .await;
        let RdpdrPdu::DeviceCreateResponse(ar) = decode_svc_completion(
            &after_reset,
            MajorFunction::Create,
            MinorFunction::from(0),
            None,
            None,
        ) else {
            panic!("expected CreateResponse after reset");
        };
        assert_eq!(ar.device_io_reply.io_status, NtStatus::SUCCESS);

        // 6. BoundedRdpdrSvc enforces strict 2 MiB wire message cap
        let (svc_w_tx, _) = tokio_mpsc::channel(2);
        let (svc_a_tx, _) = tokio_mpsc::channel(2);
        let svc_backend = VersyxRdpdrBackend::spawn(canon.clone(), true, svc_w_tx, svc_a_tx).unwrap();
        let bounded = BoundedRdpdrSvc::new(Rdpdr::new(Box::new(svc_backend), "Test".into()));
        assert_eq!(bounded.max_message_size(), Some(MAX_RDPDR_CHANNEL_MSG_BYTES));

        let _ = fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn rdp_drive_case_only_rename_allocation_delete_and_query_info() {
        use ironrdp_rdpdr::pdu::efs::FileAllocationInformation;

        let tmp = std::env::temp_dir().join(format!("vxd-rdp-edge-{}", uuid::Uuid::new_v4()));
        let share = tmp.join("share");
        fs::create_dir_all(&share).unwrap();
        let canon = resolve_and_prepare_rdp_shared_dir(Some(&share.to_string_lossy())).unwrap();

        let (wake_tx, mut wake_rx) = tokio_mpsc::channel(4);
        let (act_tx, _act_rx) = tokio_mpsc::channel(32);
        let mut rw = VersyxRdpdrBackend::spawn(canon.clone(), false, wake_tx, act_tx).unwrap();

        // Create \report.txt and write 10 bytes
        let c_msg = dispatch_and_wait(
            &mut rw,
            &mut wake_rx,
            ServerDriveIoRequest::ServerCreateDriveRequest(DeviceCreateRequest {
                device_io_request: mk_dev_req(0, 1, MajorFunction::Create, MinorFunction::from(0)),
                desired_access: DesiredAccess::GENERIC_READ | DesiredAccess::GENERIC_WRITE,
                allocation_size: 0,
                file_attributes: FileAttributes::FILE_ATTRIBUTE_NORMAL,
                shared_access: SharedAccess::FILE_SHARE_READ,
                create_disposition: CreateDisposition::FILE_CREATE,
                create_options: CreateOptions::FILE_NON_DIRECTORY_FILE,
                path: "\\report.txt".into(),
            }),
        )
        .await;
        let RdpdrPdu::DeviceCreateResponse(cr) =
            decode_svc_completion(&c_msg, MajorFunction::Create, MinorFunction::from(0), None, None)
        else {
            panic!("expected CreateResponse");
        };
        let fid = cr.file_id;
        let _ = dispatch_and_wait(
            &mut rw,
            &mut wake_rx,
            ServerDriveIoRequest::DeviceWriteRequest(DeviceWriteRequest {
                device_io_request: mk_dev_req(fid, 2, MajorFunction::Write, MinorFunction::from(0)),
                offset: 0,
                write_data: b"0123456789".to_vec(),
            }),
        )
        .await;

        // 1. FileAllocationInformation > EOF MUST NOT zero-pad or extend EOF ([MS-FSCC] 2.4.4)
        let alloc_grow = dispatch_and_wait(
            &mut rw,
            &mut wake_rx,
            ServerDriveIoRequest::ServerDriveSetInformationRequest(
                ServerDriveSetInformationRequest {
                    device_io_request: mk_dev_req(
                        fid,
                        3,
                        MajorFunction::SetInformation,
                        MinorFunction::from(0),
                    ),
                    set_buffer: FileInformationClass::Allocation(FileAllocationInformation {
                        allocation_size: 4096,
                    }),
                },
            ),
        )
        .await;
        let RdpdrPdu::ClientDriveSetInformationResponse(ag) = decode_svc_completion(
            &alloc_grow,
            MajorFunction::SetInformation,
            MinorFunction::from(0),
            None,
            None,
        ) else {
            panic!("expected SetInfoResponse");
        };
        assert_eq!(ag.device_io_reply().io_status, NtStatus::SUCCESS);
        assert_eq!(fs::read(canon.join("report.txt")).unwrap(), b"0123456789");

        // FileAllocationInformation < EOF MUST truncate
        let alloc_shrink = dispatch_and_wait(
            &mut rw,
            &mut wake_rx,
            ServerDriveIoRequest::ServerDriveSetInformationRequest(
                ServerDriveSetInformationRequest {
                    device_io_request: mk_dev_req(
                        fid,
                        4,
                        MajorFunction::SetInformation,
                        MinorFunction::from(0),
                    ),
                    set_buffer: FileInformationClass::Allocation(FileAllocationInformation {
                        allocation_size: 5,
                    }),
                },
            ),
        )
        .await;
        let RdpdrPdu::ClientDriveSetInformationResponse(as_rsp) = decode_svc_completion(
            &alloc_shrink,
            MajorFunction::SetInformation,
            MinorFunction::from(0),
            None,
            None,
        ) else {
            panic!("expected SetInfoResponse");
        };
        assert_eq!(as_rsp.device_io_reply().io_status, NtStatus::SUCCESS);
        assert_eq!(fs::read(canon.join("report.txt")).unwrap(), b"01234");

        // 2. Case-only rename on Windows with replace_if_exists=false AND true MUST preserve data!
        for (cid, target, replace) in [
            (5u32, "\\Report.txt", RdpBool::False),
            (6u32, "\\REPORT.txt", RdpBool::True),
        ] {
            let ren = dispatch_and_wait(
                &mut rw,
                &mut wake_rx,
                ServerDriveIoRequest::ServerDriveSetInformationRequest(
                    ServerDriveSetInformationRequest {
                        device_io_request: mk_dev_req(
                            fid,
                            cid,
                            MajorFunction::SetInformation,
                            MinorFunction::from(0),
                        ),
                        set_buffer: FileInformationClass::Rename(FileRenameInformation {
                            replace_if_exists: replace,
                            file_name: target.into(),
                        }),
                    },
                ),
            )
            .await;
            let RdpdrPdu::ClientDriveSetInformationResponse(rr) = decode_svc_completion(
                &ren,
                MajorFunction::SetInformation,
                MinorFunction::from(0),
                None,
                None,
            ) else {
                panic!("expected SetInfoResponse");
            };
            assert_eq!(
                rr.device_io_reply().io_status,
                NtStatus::SUCCESS,
                "case-only rename to {target} (replace={replace:?}) must succeed"
            );
            assert_eq!(fs::read(canon.join("REPORT.txt")).unwrap(), b"01234");
        }

        // 3. QueryInformation (Standard) & QueryVolumeInformation (Attribute)
        let qi = dispatch_and_wait(
            &mut rw,
            &mut wake_rx,
            ServerDriveIoRequest::ServerDriveQueryInformationRequest(
                ServerDriveQueryInformationRequest {
                    device_io_request: mk_dev_req(
                        fid,
                        7,
                        MajorFunction::QueryInformation,
                        MinorFunction::from(0),
                    ),
                    file_info_class_lvl: FileInformationClassLevel::FILE_STANDARD_INFORMATION,
                },
            ),
        )
        .await;
        let RdpdrPdu::ClientDriveQueryInformationResponse(qir) = decode_svc_completion(
            &qi,
            MajorFunction::QueryInformation,
            MinorFunction::from(0),
            Some(FileInformationClassLevel::FILE_STANDARD_INFORMATION),
            None,
        ) else {
            panic!("expected QueryInfoResponse");
        };
        assert_eq!(qir.device_io_response.io_status, NtStatus::SUCCESS);
        let Some(FileInformationClass::Standard(std_info)) = qir.buffer else {
            panic!("expected Standard info");
        };
        assert_eq!(std_info.end_of_file, 5);

        let qv = dispatch_and_wait(
            &mut rw,
            &mut wake_rx,
            ServerDriveIoRequest::ServerDriveQueryVolumeInformationRequest(
                ServerDriveQueryVolumeInformationRequest {
                    device_io_request: mk_dev_req(
                        fid,
                        8,
                        MajorFunction::QueryVolumeInformation,
                        MinorFunction::from(0),
                    ),
                    fs_info_class_lvl: FileSystemInformationClassLevel::FILE_FS_ATTRIBUTE_INFORMATION,
                },
            ),
        )
        .await;
        let RdpdrPdu::ClientDriveQueryVolumeInformationResponse(qvr) = decode_svc_completion(
            &qv,
            MajorFunction::QueryVolumeInformation,
            MinorFunction::from(0),
            None,
            Some(FileSystemInformationClassLevel::FILE_FS_ATTRIBUTE_INFORMATION),
        ) else {
            panic!("expected QueryVolumeInfoResponse");
        };
        assert_eq!(qvr.device_io_reply.io_status, NtStatus::SUCCESS);

        // 4. Mark file delete-pending via Disposition and close -> file removed from disk
        let disp = dispatch_and_wait(
            &mut rw,
            &mut wake_rx,
            ServerDriveIoRequest::ServerDriveSetInformationRequest(
                ServerDriveSetInformationRequest {
                    device_io_request: mk_dev_req(
                        fid,
                        9,
                        MajorFunction::SetInformation,
                        MinorFunction::from(0),
                    ),
                    set_buffer: FileInformationClass::Disposition(FileDispositionInformation {
                        delete_pending: 1,
                    }),
                },
            ),
        )
        .await;
        let RdpdrPdu::ClientDriveSetInformationResponse(dr) = decode_svc_completion(
            &disp,
            MajorFunction::SetInformation,
            MinorFunction::from(0),
            None,
            None,
        ) else {
            panic!("expected SetInfoResponse");
        };
        assert_eq!(dr.device_io_reply().io_status, NtStatus::SUCCESS);
        let _ = dispatch_and_wait(
            &mut rw,
            &mut wake_rx,
            ServerDriveIoRequest::DeviceCloseRequest(DeviceCloseRequest {
                device_io_request: mk_dev_req(fid, 10, MajorFunction::Close, MinorFunction::from(0)),
            }),
        )
        .await;
        assert!(!canon.join("REPORT.txt").exists());

        // 5. Non-empty directory Disposition fails DIRECTORY_NOT_EMPTY; root Disposition fails ACCESS_DENIED
        fs::create_dir_all(canon.join("sub")).unwrap();
        fs::write(canon.join("sub").join("child.txt"), b"x").unwrap();
        for (cid, path, expected_status) in [
            (11u32, "\\sub", NtStatus::DIRECTORY_NOT_EMPTY),
            (12u32, "\\", NtStatus::ACCESS_DENIED),
        ] {
            let d_open = dispatch_and_wait(
                &mut rw,
                &mut wake_rx,
                ServerDriveIoRequest::ServerCreateDriveRequest(DeviceCreateRequest {
                    device_io_request: mk_dev_req(0, cid, MajorFunction::Create, MinorFunction::from(0)),
                    desired_access: DesiredAccess::GENERIC_READ,
                    allocation_size: 0,
                    file_attributes: FileAttributes::FILE_ATTRIBUTE_DIRECTORY,
                    shared_access: SharedAccess::FILE_SHARE_READ,
                    create_disposition: CreateDisposition::FILE_OPEN,
                    create_options: CreateOptions::FILE_DIRECTORY_FILE,
                    path: path.into(),
                }),
            )
            .await;
            let RdpdrPdu::DeviceCreateResponse(dcr) = decode_svc_completion(
                &d_open,
                MajorFunction::Create,
                MinorFunction::from(0),
                None,
                None,
            ) else {
                panic!("expected dir create");
            };
            let d_disp = dispatch_and_wait(
                &mut rw,
                &mut wake_rx,
                ServerDriveIoRequest::ServerDriveSetInformationRequest(
                    ServerDriveSetInformationRequest {
                        device_io_request: mk_dev_req(
                            dcr.file_id,
                            cid + 100,
                            MajorFunction::SetInformation,
                            MinorFunction::from(0),
                        ),
                        set_buffer: FileInformationClass::Disposition(FileDispositionInformation {
                            delete_pending: 1,
                        }),
                    },
                ),
            )
            .await;
            let RdpdrPdu::ClientDriveSetInformationResponse(ddr) = decode_svc_completion(
                &d_disp,
                MajorFunction::SetInformation,
                MinorFunction::from(0),
                None,
                None,
            ) else {
                panic!("expected SetInfoResponse");
            };
            assert_eq!(ddr.device_io_reply().io_status, expected_status);
        }

        let _ = fs::remove_dir_all(&tmp);
    }
}
