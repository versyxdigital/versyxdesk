use crate::SharedHostState;
use serde::{Deserialize, Serialize};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use tokio::sync::watch;
use versyxdesk_core::types::MonitorInfo;

pub const CONTROL_PIPE_NAME: &str = r"\\.\pipe\VersyxDeskHostControl";
pub const DEFAULT_LOG_IPC_READ_BYTES: usize = 256 * 1024;
const MAX_LOG_IPC_READ_BYTES: usize = 256 * 1024;
const MAX_IPC_MESSAGE_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionKind {
    Input,
    Clipboard,
    Files,
    PauseScreen,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectedClientDto {
    pub id: u64,
    pub peer: String,
    pub client_name: String,
    pub connected_secs: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostSnapshot {
    pub host_name: String,
    pub connect_ip: String,
    pub listen_port: u16,
    pub cert_fp: String,
    pub access_token: String,
    pub transfers_dir: String,
    pub log_path: String,
    pub fps: u32,
    pub monitors: Vec<MonitorInfo>,
    pub allow_input: bool,
    pub allow_clipboard: bool,
    pub allow_files: bool,
    pub pause_screen: bool,
    pub running_as_service: bool,
    pub active_desktop: String,
    pub clients: Vec<ConnectedClientDto>,
}

impl HostSnapshot {
    pub fn from_shared(shared: &SharedHostState) -> Self {
        let clients = shared
            .connected_clients_snapshot()
            .into_iter()
            .map(|c| ConnectedClientDto {
                id: c.id,
                peer: c.peer.to_string(),
                client_name: c.client_name,
                connected_secs: c.connected_at.elapsed().as_secs(),
            })
            .collect();

        let active_desktop = shared
            .active_desktop_name
            .read()
            .map(|g| g.clone())
            .unwrap_or_else(|_| "Default".to_string());

        Self {
            host_name: shared.host_name.clone(),
            connect_ip: shared.connect_ip.clone(),
            listen_port: shared.listen_port,
            cert_fp: shared.cert_fp.clone(),
            access_token: shared.current_token(),
            transfers_dir: shared.current_transfers_dir().to_string_lossy().to_string(),
            log_path: shared.log_path.to_string_lossy().to_string(),
            fps: shared.fps,
            monitors: shared.monitors.clone(),
            allow_input: shared.allow_input.load(Ordering::Relaxed),
            allow_clipboard: shared.allow_clipboard.load(Ordering::Relaxed),
            allow_files: shared.allow_files.load(Ordering::Relaxed),
            pause_screen: shared.pause_screen.load(Ordering::Relaxed),
            running_as_service: shared.running_as_service,
            active_desktop,
            clients,
        }
    }

    pub fn connect_address(&self) -> String {
        format!("{}:{}", self.connect_ip, self.listen_port)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum IpcRequest {
    GetState,
    SetPermission { kind: PermissionKind, value: bool },
    RotateToken,
    DisconnectAll,
    ReadLog {
        #[serde(default)]
        max_bytes: usize,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum IpcResponse {
    State {
        snapshot: Box<HostSnapshot>,
        #[serde(default)]
        message: Option<String>,
    },
    Log {
        content: String,
        path: String,
        truncated: bool,
    },
    Error {
        message: String,
    },
}

pub fn encode_framed_json<T: Serialize>(value: &T) -> Result<Vec<u8>, String> {
    let body = serde_json::to_vec(value).map_err(|e| format!("IPC serialize failed: {e}"))?;
    if body.len() > MAX_IPC_MESSAGE_BYTES {
        return Err(format!("IPC frame exceeds limit ({} bytes)", body.len()));
    }
    let mut out = Vec::with_capacity(4 + body.len());
    out.extend_from_slice(&(body.len() as u32).to_be_bytes());
    out.extend_from_slice(&body);
    Ok(out)
}

#[cfg(test)]
pub fn decode_framed_json<T: for<'de> Deserialize<'de>>(buf: &[u8]) -> Result<T, String> {
    if buf.len() < 4 {
        return Err("Truncated IPC header".into());
    }
    let len = u32::from_be_bytes([buf[0], buf[1], buf[2], buf[3]]) as usize;
    if len == 0 || len > MAX_IPC_MESSAGE_BYTES {
        return Err(format!("Invalid IPC payload length: {len}"));
    }
    if buf.len() < 4 + len {
        return Err("Truncated IPC body".into());
    }
    serde_json::from_slice(&buf[4..4 + len]).map_err(|e| format!("IPC JSON decode failed: {e}"))
}

fn dispatch_ipc_request(shared: &SharedHostState, req: IpcRequest) -> IpcResponse {
    match req {
        IpcRequest::GetState => IpcResponse::State {
            snapshot: Box::new(HostSnapshot::from_shared(shared)),
            message: None,
        },
        IpcRequest::SetPermission { kind, value } => {
            match kind {
                PermissionKind::Input => shared.set_allow_input(value),
                PermissionKind::Clipboard => shared.set_allow_clipboard(value),
                PermissionKind::Files => shared.set_allow_files(value),
                PermissionKind::PauseScreen => shared.set_pause_screen(value),
            }
            shared.ui_notify.notify_waiters();
            IpcResponse::State {
                snapshot: Box::new(HostSnapshot::from_shared(shared)),
                message: None,
            }
        }
        IpcRequest::RotateToken => match shared.rotate_access_token() {
            Ok(_) => IpcResponse::State {
                snapshot: Box::new(HostSnapshot::from_shared(shared)),
                message: Some("Rotated access token & saved".into()),
            },
            Err(err) => IpcResponse::Error {
                message: format!("Token rotate failed: {err}"),
            },
        },
        IpcRequest::DisconnectAll => {
            shared.disconnect_all_clients();
            IpcResponse::State {
                snapshot: Box::new(HostSnapshot::from_shared(shared)),
                message: Some("Disconnected remote client(s)".into()),
            }
        }
        IpcRequest::ReadLog { max_bytes } => match read_log_tail(&shared.log_path, max_bytes) {
            Ok((content, truncated)) => IpcResponse::Log {
                content,
                path: shared.log_path.to_string_lossy().to_string(),
                truncated,
            },
            Err(err) => IpcResponse::Error {
                message: format!("Failed reading host log: {err}"),
            },
        },
    }
}

pub(crate) fn read_log_tail(path: &Path, max_bytes: usize) -> Result<(String, bool), String> {
    let cap = if max_bytes == 0 {
        DEFAULT_LOG_IPC_READ_BYTES
    } else {
        max_bytes.min(MAX_LOG_IPC_READ_BYTES)
    };
    let mut file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Ok((String::new(), false));
        }
        Err(err) => return Err(err.to_string()),
    };
    let file_len = file.metadata().map(|m| m.len()).unwrap_or(0);
    let truncated = file_len > cap as u64;
    if truncated {
        file.seek(SeekFrom::Start(file_len - cap as u64))
            .map_err(|e| format!("seek failed: {e}"))?;
    }
    let mut buf = Vec::with_capacity((file_len.min(cap as u64)) as usize);
    file.take(cap as u64)
        .read_to_end(&mut buf)
        .map_err(|e| format!("read failed: {e}"))?;

    let slice = if truncated {
        match buf.iter().position(|&b| b == b'\n') {
            Some(pos) if pos + 1 < buf.len() => &buf[pos + 1..],
            _ => &buf[..],
        }
    } else {
        &buf[..]
    };
    Ok((String::from_utf8_lossy(slice).into_owned(), truncated))
}

/// Spawns the local-only Windows Named Pipe server (`\\.\pipe\VersyxDeskHostControl`) so the
/// interactive user's GPUI Host Card can view status, copy/rotate the token, and toggle live
/// permissions while the streaming worker runs as `NT AUTHORITY\SYSTEM`.
pub fn spawn_ipc_server(shared: Arc<SharedHostState>, shutdown: watch::Receiver<bool>) {
    #[cfg(target_os = "windows")]
    {
        std::thread::Builder::new()
            .name("versyxdesk-host-ipc".into())
            .spawn(move || {
                win_pipe::run_server(shared, shutdown);
            })
            .ok();
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = (shared, shutdown);
    }
}

/// Returns `true` if a live `VersyxDesk-Host` service/worker IPC pipe responds to `GetState`.
pub fn probe_service_ipc() -> Option<HostSnapshot> {
    match send_ipc_request(&IpcRequest::GetState) {
        Ok(IpcResponse::State { snapshot, .. }) => Some(*snapshot),
        _ => None,
    }
}

pub fn send_ipc_request(req: &IpcRequest) -> Result<IpcResponse, String> {
    #[cfg(target_os = "windows")]
    {
        win_pipe::client_roundtrip(req)
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = req;
        Err("Named pipe IPC is only supported on Windows".into())
    }
}

#[cfg(target_os = "windows")]
mod win_pipe {
    use super::{
        CONTROL_PIPE_NAME, IpcRequest, IpcResponse, MAX_IPC_MESSAGE_BYTES, dispatch_ipc_request,
        encode_framed_json,
    };
    use crate::SharedHostState;
    use std::ffi::c_void;
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::sync::watch;
    use windows::Win32::Foundation::{
        CloseHandle, ERROR_PIPE_CONNECTED, GENERIC_READ, GENERIC_WRITE, HANDLE, LocalFree,
    };
    use windows::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_NONE, FlushFileBuffers, OPEN_EXISTING,
        PIPE_ACCESS_DUPLEX, ReadFile, WriteFile,
    };
    use windows::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE,
        PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT, WaitNamedPipeW,
    };
    use windows::core::{PCWSTR, w};

    fn to_wide_null(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn read_exact_handle(h: HANDLE, buf: &mut [u8]) -> Result<(), String> {
        let mut offset = 0usize;
        while offset < buf.len() {
            let mut read = 0u32;
            unsafe {
                ReadFile(h, Some(&mut buf[offset..]), Some(&mut read), None)
                    .map_err(|e| format!("Pipe ReadFile failed: {e}"))?;
            }
            if read == 0 {
                return Err("Pipe EOF".into());
            }
            offset += read as usize;
        }
        Ok(())
    }

    fn write_all_handle(h: HANDLE, mut buf: &[u8]) -> Result<(), String> {
        while !buf.is_empty() {
            let mut written = 0u32;
            unsafe {
                WriteFile(h, Some(buf), Some(&mut written), None)
                    .map_err(|e| format!("Pipe WriteFile failed: {e}"))?;
            }
            if written == 0 {
                return Err("Pipe WriteFile wrote 0 bytes".into());
            }
            buf = &buf[written as usize..];
        }
        Ok(())
    }

    fn read_framed_handle<T: for<'de> serde::Deserialize<'de>>(h: HANDLE) -> Result<T, String> {
        let mut hdr = [0u8; 4];
        read_exact_handle(h, &mut hdr)?;
        let len = u32::from_be_bytes(hdr) as usize;
        if len == 0 || len > MAX_IPC_MESSAGE_BYTES {
            return Err(format!("Invalid IPC payload size: {len}"));
        }
        let mut body = vec![0u8; len];
        read_exact_handle(h, &mut body)?;
        serde_json::from_slice(&body).map_err(|e| format!("IPC decode error: {e}"))
    }

    pub fn run_server(shared: Arc<SharedHostState>, shutdown: watch::Receiver<bool>) {
        let wide_name = to_wide_null(CONTROL_PIPE_NAME);
        // Local-only DACL: SYSTEM (Full), Built-in Administrators (Full), Interactive console users (R/W).
        // Combined with PIPE_REJECT_REMOTE_CLIENTS so network logons are unconditionally denied.
        let sddl = w!("D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;GRGW;;;IU)");

        let mut sd = PSECURITY_DESCRIPTOR::default();
        let sd_ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl,
                SDDL_REVISION_1,
                &mut sd,
                None,
            )
            .is_ok()
        };
        if !sd_ok {
            tracing::warn!("Failed to build IPC named-pipe SDDL; falling back to default DACL");
        }

        while !*shutdown.borrow() {
            let sa = SECURITY_ATTRIBUTES {
                nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: if sd_ok {
                    sd.0
                } else {
                    std::ptr::null_mut::<c_void>()
                },
                bInheritHandle: false.into(),
            };

            let pipe = unsafe {
                CreateNamedPipeW(
                    PCWSTR(wide_name.as_ptr()),
                    PIPE_ACCESS_DUPLEX,
                    PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                    4,
                    64 * 1024,
                    64 * 1024,
                    500,
                    Some(&sa),
                )
            };

            if pipe.is_invalid() {
                std::thread::sleep(Duration::from_millis(300));
                continue;
            }

            let connected = unsafe {
                match ConnectNamedPipe(pipe, None) {
                    Ok(()) => true,
                    Err(e) => e.code() == ERROR_PIPE_CONNECTED.to_hresult(),
                }
            };

            if connected
                && !*shutdown.borrow()
                && let Ok(req) = read_framed_handle::<IpcRequest>(pipe)
            {
                let resp = dispatch_ipc_request(&shared, req);
                if let Ok(framed) = encode_framed_json(&resp) {
                    let _ = write_all_handle(pipe, &framed);
                    unsafe {
                        let _ = FlushFileBuffers(pipe);
                    }
                }
            }

            unsafe {
                let _ = DisconnectNamedPipe(pipe);
                let _ = CloseHandle(pipe);
            }
        }

        if sd_ok && !sd.0.is_null() {
            unsafe {
                let _ = LocalFree(Some(windows::Win32::Foundation::HLOCAL(sd.0)));
            }
        }
    }

    pub fn client_roundtrip(req: &IpcRequest) -> Result<IpcResponse, String> {
        let wide_name = to_wide_null(CONTROL_PIPE_NAME);
        let framed = encode_framed_json(req)?;

        let handle = unsafe {
            match CreateFileW(
                PCWSTR(wide_name.as_ptr()),
                GENERIC_READ.0 | GENERIC_WRITE.0,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                FILE_FLAGS_AND_ATTRIBUTES(0),
                None,
            ) {
                Ok(h) => h,
                Err(_) => {
                    let _ = WaitNamedPipeW(PCWSTR(wide_name.as_ptr()), 500);
                    CreateFileW(
                        PCWSTR(wide_name.as_ptr()),
                        GENERIC_READ.0 | GENERIC_WRITE.0,
                        FILE_SHARE_NONE,
                        None,
                        OPEN_EXISTING,
                        FILE_FLAGS_AND_ATTRIBUTES(0),
                        None,
                    )
                    .map_err(|e| format!("Could not connect to VersyxDesk Host service: {e}"))?
                }
            }
        };

        let result = (|| {
            write_all_handle(handle, &framed)?;
            read_framed_handle::<IpcResponse>(handle)
        })();

        unsafe {
            let _ = CloseHandle(handle);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ipc_request_frame_roundtrip() {
        let req = IpcRequest::SetPermission {
            kind: PermissionKind::PauseScreen,
            value: true,
        };
        let bytes = encode_framed_json(&req).expect("encode");
        let decoded: IpcRequest = decode_framed_json(&bytes).expect("decode");
        match decoded {
            IpcRequest::SetPermission { kind, value } => {
                assert_eq!(kind, PermissionKind::PauseScreen);
                assert!(value);
            }
            other => panic!("unexpected variant: {other:?}"),
        }
    }

    #[test]
    fn ipc_rejects_oversized_or_zero_frame() {
        assert!(decode_framed_json::<IpcRequest>(&[0, 0, 0, 0]).is_err());
        assert!(decode_framed_json::<IpcRequest>(&[0xFF, 0xFF, 0xFF, 0xFF]).is_err());
    }

    #[test]
    fn ipc_read_log_frame_roundtrip() {
        let req = IpcRequest::ReadLog { max_bytes: 8192 };
        let bytes = encode_framed_json(&req).expect("encode req");
        let decoded: IpcRequest = decode_framed_json(&bytes).expect("decode req");
        assert!(matches!(decoded, IpcRequest::ReadLog { max_bytes: 8192 }));

        let resp = IpcResponse::Log {
            content: "line 1\nline 2\n".into(),
            path: r"C:\ProgramData\VersyxDesk-Host\host.log".into(),
            truncated: true,
        };
        let rbytes = encode_framed_json(&resp).expect("encode resp");
        let rdec: IpcResponse = decode_framed_json(&rbytes).expect("decode resp");
        match rdec {
            IpcResponse::Log {
                content,
                path,
                truncated,
            } => {
                assert_eq!(content, "line 1\nline 2\n");
                assert!(path.ends_with("host.log"));
                assert!(truncated);
            }
            other => panic!("unexpected variant: {other:?}"),
        }
    }

    #[test]
    fn read_log_tail_handles_missing_small_and_truncated_files() {
        let tmp = std::env::temp_dir().join(format!(
            "versyxdesk-ipc-log-test-{}.log",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&tmp);

        let (empty, trunc) = read_log_tail(&tmp, 128).expect("missing file ok");
        assert!(empty.is_empty());
        assert!(!trunc);

        std::fs::write(&tmp, "alpha\nbeta\ngamma\n").expect("write small");
        let (small, trunc) = read_log_tail(&tmp, 128).expect("small file ok");
        assert_eq!(small, "alpha\nbeta\ngamma\n");
        assert!(!trunc);

        let mut big = String::new();
        for i in 0..40 {
            big.push_str(&format!("2026-12-10T00:00:{i:02}Z INFO entry-{i:02}\n"));
        }
        std::fs::write(&tmp, &big).expect("write big");
        let (tail, trunc) = read_log_tail(&tmp, 120).expect("truncated file ok");
        assert!(trunc);
        assert!(tail.ends_with("entry-39\n"));
        assert!(tail.starts_with("2026-12-10T"));

        let _ = std::fs::remove_file(&tmp);
    }
}
