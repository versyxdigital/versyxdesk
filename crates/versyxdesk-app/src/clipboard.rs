use std::borrow::Cow;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;
use tokio::sync::oneshot;
use versyxdesk_core::desktop::clipboard_image::{
    clipboard_image_sha256, decode_clipboard_png_to_rgba, encode_rgba_to_clipboard_png,
    sha256_hex, validate_clipboard_image_dims,
};
use versyxdesk_core::desktop::native_proto::NativeClipboardImage;
use versyxdesk_core::desktop::session_manager::DesktopSession;

#[cfg(target_os = "windows")]
use windows::Win32::System::DataExchange::GetClipboardSequenceNumber;

const MAX_CLIPBOARD_TEXT_BYTES: usize = 1024 * 1024;
const LOCAL_CLIPBOARD_POLL_INTERVAL: Duration = Duration::from_millis(300);
const CLIPBOARD_WRITE_RETRY_COUNT: usize = 3;
const CLIPBOARD_WRITE_RETRY_DELAY: Duration = Duration::from_millis(25);

#[derive(Debug, Clone, PartialEq, Eq)]
enum LastClipboardContent {
    None,
    Text(String),
    ImageHash([u8; 32]),
}

enum PendingRemoteWrite {
    Text {
        /// `Some(id)` for automatic session-scoped sync; `None` for explicit user copy actions.
        expected_session_id: Option<String>,
        text: String,
    },
    Image {
        expected_session_id: Option<String>,
        image: Arc<NativeClipboardImage>,
        done_tx: Option<oneshot::Sender<Result<(), String>>>,
    },
}

impl PendingRemoteWrite {
    fn is_automatic(&self) -> bool {
        match self {
            Self::Text {
                expected_session_id,
                ..
            }
            | Self::Image {
                expected_session_id,
                ..
            } => expected_session_id.is_some(),
        }
    }
}

struct WatcherShared {
    active_session: Option<Arc<DesktopSession>>,
    connected: bool,
    auto_sync: bool,
    shutdown: bool,
    pending_write: Option<PendingRemoteWrite>,
    last_seq: u32,
    last_content: LastClipboardContent,
    /// Tracks the latest locally-pushed text/PNG hash so even a remote server that echoes our own
    /// clipboard update back over the wire can never clobber a newer local copy or force a 4K PNG decode.
    recent_pushed_text: Option<String>,
    recent_pushed_png_sha256: Option<String>,
}

impl WatcherShared {
    fn is_polling_active(&self) -> bool {
        self.auto_sync && self.connected && self.active_session.is_some()
    }

    /// Advances `last_seq` to the current Windows clipboard sequence AND unconditionally clears
    /// `last_content` + echo markers so pre-existing clipboard contents do not leak automatically
    /// on session switch / reconnect / toggle, while a deliberate new `Ctrl+C` always pushes.
    fn discard_local_change_locked(&mut self) {
        self.last_seq = current_clipboard_seq();
        self.last_content = LastClipboardContent::None;
        self.recent_pushed_text = None;
        self.recent_pushed_png_sha256 = None;
    }

    fn clear_automatic_pending_write(&mut self) {
        if self
            .pending_write
            .as_ref()
            .is_some_and(PendingRemoteWrite::is_automatic)
        {
            self.pending_write = None;
        }
    }

    fn evaluate_local_text(&mut self, text: String) -> Option<String> {
        if text.is_empty() {
            return None;
        }
        if text.len() > MAX_CLIPBOARD_TEXT_BYTES {
            self.last_content = LastClipboardContent::None;
            return None;
        }
        if matches!(&self.last_content, LastClipboardContent::Text(prev) if prev == &text) {
            return None;
        }
        self.last_content = LastClipboardContent::Text(text.clone());
        Some(text)
    }

    fn evaluate_local_image_hashed(
        &mut self,
        hash: [u8; 32],
    ) -> bool {
        if self.last_content == LastClipboardContent::ImageHash(hash) {
            return false;
        }
        self.last_content = LastClipboardContent::ImageHash(hash);
        true
    }

    fn consume_self_echo_text(&mut self, text: &str) -> bool {
        if self.recent_pushed_text.as_deref() == Some(text) {
            self.recent_pushed_text = None;
            true
        } else {
            false
        }
    }

    fn consume_self_echo_png_sha256(&mut self, png_sha256: &str) -> bool {
        if self.recent_pushed_png_sha256.as_deref() == Some(png_sha256) {
            self.recent_pushed_png_sha256 = None;
            true
        } else {
            false
        }
    }
}

/// Client-side bidirectional clipboard watcher & writer running on a dedicated OS thread
/// (`versyxdesk-app-clipboard`).
///
/// Invariants:
/// - NEVER holds the shared mutex across Win32 `OpenClipboard` / `GetClipboardData` /
///   `SetClipboardData` or SHA-256 / PNG encode / PNG decode so the GPUI main thread never stalls.
/// - Parks on `Condvar::wait_while` at strictly 0 wakeups/sec when disconnected, detached,
///   or when `auto_sync == false`.
/// - Suppresses bidirectional echo loops via `(GetClipboardSequenceNumber, LastClipboardContent)`
///   plus O(1) self-echo consumption (immune to newer-copy clobbering and redundant 4K decodes).
/// - Preserves `last_seq` on transient `ClipboardOccupied` (common with `Win+Shift+S`).
pub struct ClientClipboardWatcher {
    state: Arc<(Mutex<WatcherShared>, Condvar)>,
}

impl ClientClipboardWatcher {
    pub fn new(initial_auto_sync: bool) -> Self {
        let state = Arc::new((
            Mutex::new(WatcherShared {
                active_session: None,
                connected: false,
                auto_sync: initial_auto_sync,
                shutdown: false,
                pending_write: None,
                last_seq: current_clipboard_seq(),
                last_content: LastClipboardContent::None,
                recent_pushed_text: None,
                recent_pushed_png_sha256: None,
            }),
            Condvar::new(),
        ));
        let bg = state.clone();
        let _ = std::thread::Builder::new()
            .name("versyxdesk-app-clipboard".into())
            .spawn(move || run_clipboard_watcher_loop(bg));
        Self { state }
    }

    pub fn set_active_session(&self, session: Option<Arc<DesktopSession>>, connected: bool) {
        let (lock, cvar) = &*self.state;
        let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
        let session_changed = st.active_session.as_ref().map(|s| s.id.as_str())
            != session.as_ref().map(|s| s.id.as_str());
        st.active_session = session;
        st.connected = connected;
        if session_changed || connected {
            st.discard_local_change_locked();
        }
        if session_changed {
            st.clear_automatic_pending_write();
        }
        cvar.notify_all();
    }

    pub fn set_connected(&self, connected: bool) {
        let (lock, cvar) = &*self.state;
        let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
        if st.connected == connected {
            return;
        }
        st.connected = connected;
        if connected {
            st.discard_local_change_locked();
        } else {
            st.clear_automatic_pending_write();
        }
        cvar.notify_all();
    }

    pub fn set_auto_sync(&self, enabled: bool) {
        let (lock, cvar) = &*self.state;
        let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
        if st.auto_sync == enabled {
            return;
        }
        st.auto_sync = enabled;
        if enabled {
            st.discard_local_change_locked();
        } else {
            st.clear_automatic_pending_write();
        }
        cvar.notify_all();
    }

    /// Queues remote-originated text to be written to the local Windows clipboard (when
    /// `auto_sync` is on), coalescing rapid bursts and ignoring wire self-echoes in O(1).
    pub fn write_remote_text(&self, session_id: String, text: String) {
        let bounded = clamp_clipboard_text(&text).to_string();
        if bounded.is_empty() {
            return;
        }
        let (lock, cvar) = &*self.state;
        let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
        if !st.auto_sync {
            return;
        }
        if st.active_session.as_ref().map(|s| s.id.as_str()) != Some(session_id.as_str()) {
            return;
        }
        if st.consume_self_echo_text(&bounded) {
            return;
        }
        #[cfg(target_os = "windows")]
        if matches!(&st.last_content, LastClipboardContent::Text(prev) if prev == &bounded)
            && current_clipboard_seq() == st.last_seq
        {
            return;
        }
        // Never overwrite an explicit user Copy Image request with an automatic remote write.
        if st
            .pending_write
            .as_ref()
            .is_some_and(|w| !w.is_automatic())
        {
            return;
        }
        st.pending_write = Some(PendingRemoteWrite::Text {
            expected_session_id: Some(session_id),
            text: bounded,
        });
        cvar.notify_all();
    }

    /// Queues a remote-originated PNG clipboard image to be decoded and written to the local
    /// Windows clipboard (when `auto_sync` is on), coalescing bursts and ignoring wire self-echoes.
    pub fn write_remote_image(
        &self,
        session_id: String,
        image: Arc<NativeClipboardImage>,
        png_sha256: &str,
    ) {
        let (lock, cvar) = &*self.state;
        let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
        if !st.auto_sync {
            return;
        }
        if st.active_session.as_ref().map(|s| s.id.as_str()) != Some(session_id.as_str()) {
            return;
        }
        if st.consume_self_echo_png_sha256(png_sha256) {
            return;
        }
        if st
            .pending_write
            .as_ref()
            .is_some_and(|w| !w.is_automatic())
        {
            return;
        }
        st.pending_write = Some(PendingRemoteWrite::Image {
            expected_session_id: Some(session_id),
            image,
            done_tx: None,
        });
        cvar.notify_all();
    }

    /// Explicitly copies a remote clipboard image to the local Windows clipboard (even when
    /// `auto_sync == false`), returning a completion oneshot so the UI reports actual outcome.
    pub fn copy_image_to_local_now(
        &self,
        image: Arc<NativeClipboardImage>,
    ) -> oneshot::Receiver<Result<(), String>> {
        let (done_tx, done_rx) = oneshot::channel();
        let (lock, cvar) = &*self.state;
        let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
        st.pending_write = Some(PendingRemoteWrite::Image {
            expected_session_id: None,
            image,
            done_tx: Some(done_tx),
        });
        cvar.notify_all();
        done_rx
    }

    /// Records a local text write performed by the UI (`Copy Text` button) so the watcher doesn't
    /// redundantly push it right back to the remote host.
    pub fn mark_synced_local_text(&self, text: &str) {
        let bounded = clamp_clipboard_text(text);
        let (lock, _) = &*self.state;
        let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
        st.last_content = LastClipboardContent::Text(bounded.to_string());
        st.last_seq = current_clipboard_seq();
    }

    /// Records a manually pushed local text copy only if the clipboard sequence has not advanced
    /// since reading started, plus records the wire self-echo marker.
    pub fn mark_manual_pushed_text(&self, text: &str, seq_before: u32) {
        let bounded = clamp_clipboard_text(text);
        let (lock, _) = &*self.state;
        let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
        st.recent_pushed_text = Some(bounded.to_string());
        if current_clipboard_seq() == seq_before {
            st.last_seq = seq_before;
            st.last_content = LastClipboardContent::Text(bounded.to_string());
        }
    }

    /// Records a manually pushed local image only if the clipboard sequence has not advanced
    /// since reading started, plus records the PNG SHA-256 wire self-echo marker.
    pub fn mark_manual_pushed_image(
        &self,
        rgba_hash: [u8; 32],
        png_sha256: String,
        seq_before: u32,
    ) {
        let (lock, _) = &*self.state;
        let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
        st.recent_pushed_png_sha256 = Some(png_sha256);
        if current_clipboard_seq() == seq_before {
            st.last_seq = seq_before;
            st.last_content = LastClipboardContent::ImageHash(rgba_hash);
        }
    }
}

impl Drop for ClientClipboardWatcher {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.state;
        let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
        st.shutdown = true;
        st.active_session = None;
        st.pending_write = None;
        cvar.notify_all();
    }
}

fn clamp_clipboard_text(text: &str) -> &str {
    if text.len() > MAX_CLIPBOARD_TEXT_BYTES {
        let mut end = MAX_CLIPBOARD_TEXT_BYTES;
        while end > 0 && !text.is_char_boundary(end) {
            end -= 1;
        }
        &text[..end]
    } else {
        text
    }
}

fn write_clipboard_text_with_retry(text: &str) -> Result<(), String> {
    let mut last_err = String::new();
    for attempt in 0..CLIPBOARD_WRITE_RETRY_COUNT {
        match arboard::Clipboard::new().and_then(|mut cb| cb.set_text(text.to_string())) {
            Ok(()) => return Ok(()),
            Err(arboard::Error::ClipboardOccupied) if attempt + 1 < CLIPBOARD_WRITE_RETRY_COUNT => {
                std::thread::sleep(CLIPBOARD_WRITE_RETRY_DELAY);
            }
            Err(err) => {
                last_err = format!("Failed writing clipboard text: {err}");
                break;
            }
        }
    }
    Err(if last_err.is_empty() {
        "Local clipboard is currently busy.".into()
    } else {
        last_err
    })
}

fn write_clipboard_image_with_retry(width: u32, height: u32, rgba: Vec<u8>) -> Result<(), String> {
    let mut last_err = String::new();
    for attempt in 0..CLIPBOARD_WRITE_RETRY_COUNT {
        let res = arboard::Clipboard::new().and_then(|mut cb| {
            cb.set_image(arboard::ImageData {
                width: width as usize,
                height: height as usize,
                bytes: Cow::Borrowed(rgba.as_slice()),
            })
        });
        match res {
            Ok(()) => return Ok(()),
            Err(arboard::Error::ClipboardOccupied) if attempt + 1 < CLIPBOARD_WRITE_RETRY_COUNT => {
                std::thread::sleep(CLIPBOARD_WRITE_RETRY_DELAY);
            }
            Err(err) => {
                last_err = format!("Failed writing clipboard image: {err}");
                break;
            }
        }
    }
    Err(if last_err.is_empty() {
        "Local clipboard is currently busy.".into()
    } else {
        last_err
    })
}

fn run_clipboard_watcher_loop(state: Arc<(Mutex<WatcherShared>, Condvar)>) {
    let (lock, cvar) = &*state;
    loop {
        let (pending_write, poll_session) = {
            let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
            if st.shutdown {
                break;
            }
            if let Some(write_job) = st.pending_write.take() {
                (Some(write_job), None)
            } else if !st.is_polling_active() {
                st = cvar
                    .wait_while(st, |s| {
                        !s.shutdown && s.pending_write.is_none() && !s.is_polling_active()
                    })
                    .unwrap_or_else(|e| e.into_inner());
                if st.shutdown {
                    break;
                }
                if let Some(write_job) = st.pending_write.take() {
                    (Some(write_job), None)
                } else {
                    (None, None)
                }
            } else {
                let (mut st, _timeout) = cvar
                    .wait_timeout_while(st, LOCAL_CLIPBOARD_POLL_INTERVAL, |s| {
                        !s.shutdown && s.pending_write.is_none() && s.is_polling_active()
                    })
                    .unwrap_or_else(|e| e.into_inner());
                if st.shutdown {
                    break;
                }
                if let Some(write_job) = st.pending_write.take() {
                    (Some(write_job), None)
                } else if st.is_polling_active() {
                    (None, st.active_session.clone())
                } else {
                    (None, None)
                }
            }
        };

        if let Some(write_job) = pending_write {
            handle_remote_write(lock, write_job);
            continue;
        }

        if let Some(sess) = poll_session {
            poll_local_and_push(lock, &sess);
        }
    }
}

/// Executes a remote -> local clipboard write WITHOUT holding `lock` during PNG decoding,
/// SHA-256 hashing, or Win32 `OpenClipboard` / `SetClipboardData`.
fn handle_remote_write(lock: &Mutex<WatcherShared>, job: PendingRemoteWrite) {
    match job {
        PendingRemoteWrite::Text {
            expected_session_id,
            text,
        } => {
            // Brief validation check under lock, then drop lock BEFORE calling Win32 clipboard API.
            {
                let st = lock.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(ref sid) = expected_session_id
                    && (!st.auto_sync
                        || st.active_session.as_ref().map(|s| s.id.as_str()) != Some(sid.as_str()))
                {
                    return;
                }
                #[cfg(target_os = "windows")]
                if matches!(&st.last_content, LastClipboardContent::Text(prev) if prev == &text)
                    && current_clipboard_seq() == st.last_seq
                {
                    return;
                }
            }
            if write_clipboard_text_with_retry(&text).is_ok() {
                let seq = current_clipboard_seq();
                let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
                st.last_content = LastClipboardContent::Text(text);
                st.last_seq = seq;
            }
        }
        PendingRemoteWrite::Image {
            expected_session_id,
            image,
            done_tx,
        } => {
            // Decode PNG & compute SHA-256 strictly outside the mutex.
            let decoded = decode_clipboard_png_to_rgba(&image);
            let (w, h, rgba) = match decoded {
                Ok(v) => v,
                Err(err) => {
                    if let Some(tx) = done_tx {
                        let _ = tx.send(Err(err));
                    }
                    return;
                }
            };
            let hash = clipboard_image_sha256(w, h, &rgba);

            // Brief validation check under lock, then drop lock BEFORE calling Win32 clipboard API.
            {
                let st = lock.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(ref sid) = expected_session_id
                    && (!st.auto_sync
                        || st.active_session.as_ref().map(|s| s.id.as_str()) != Some(sid.as_str()))
                {
                    return;
                }
                #[cfg(target_os = "windows")]
                if expected_session_id.is_some()
                    && st.last_content == LastClipboardContent::ImageHash(hash)
                    && current_clipboard_seq() == st.last_seq
                {
                    return;
                }
            }

            let write_res = write_clipboard_image_with_retry(w, h, rgba);
            if write_res.is_ok() {
                let seq = current_clipboard_seq();
                let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
                st.last_content = LastClipboardContent::ImageHash(hash);
                st.last_seq = seq;
            }
            if let Some(tx) = done_tx {
                let _ = tx.send(write_res);
            }
        }
    }
}

enum UncommittedLocalRead {
    Occupied,
    Empty,
    Text(String),
    Image {
        width: u32,
        height: u32,
        rgba: Vec<u8>,
        rgba_hash: [u8; 32],
    },
}

/// Polls local Windows clipboard -> pushes new text or PNG screenshot to the active session.
/// NEVER holds `lock` across `OpenClipboard`, `GetClipboardData`, SHA-256 hashing, or PNG encoding.
fn poll_local_and_push(lock: &Mutex<WatcherShared>, sess: &DesktopSession) {
    let info = sess.get_info();
    if !info.connected {
        return;
    }
    let include_images = info.clipboard_image_supported;

    // 1. O(1) sequence fast-path under brief lock.
    let seq = current_clipboard_seq();
    {
        let st = lock.lock().unwrap_or_else(|e| e.into_inner());
        if !st.is_polling_active()
            || st.active_session.as_ref().map(|s| s.id.as_str()) != Some(sess.id.as_str())
        {
            return;
        }
        #[cfg(target_os = "windows")]
        if seq == st.last_seq {
            return;
        }
    }

    // 2. Read clipboard & compute SHA-256 completely OUTSIDE `lock` so GPUI never stalls!
    let read = read_clipboard_for_poll(include_images);
    if matches!(read, UncommittedLocalRead::Occupied) {
        return;
    }

    // 3. Re-validate active session & commit `(last_seq, last_content)` under brief lock.
    enum PushAction {
        None,
        Text(String),
        Image {
            width: u32,
            height: u32,
            rgba: Vec<u8>,
        },
    }
    let action = {
        let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
        if !st.is_polling_active()
            || st.active_session.as_ref().map(|s| s.id.as_str()) != Some(sess.id.as_str())
        {
            return;
        }
        st.last_seq = seq;
        match read {
            UncommittedLocalRead::Occupied => PushAction::None,
            UncommittedLocalRead::Empty => {
                st.last_content = LastClipboardContent::None;
                PushAction::None
            }
            UncommittedLocalRead::Text(text) => {
                if let Some(next_text) = st.evaluate_local_text(text) {
                    st.recent_pushed_text = Some(next_text.clone());
                    PushAction::Text(next_text)
                } else {
                    PushAction::None
                }
            }
            UncommittedLocalRead::Image {
                width,
                height,
                rgba,
                rgba_hash,
            } => {
                if st.evaluate_local_image_hashed(rgba_hash) {
                    PushAction::Image {
                        width,
                        height,
                        rgba,
                    }
                } else {
                    PushAction::None
                }
            }
        }
    };

    // 4. Push text immediately, or encode PNG off-lock and re-verify session state before pushing!
    match action {
        PushAction::None => {}
        PushAction::Text(text) => {
            sess.set_clipboard(&text);
        }
        PushAction::Image {
            width,
            height,
            rgba,
        } => {
            let Ok(png_img) = encode_rgba_to_clipboard_png(width, height, &rgba) else {
                return;
            };
            let png_hash = sha256_hex(&png_img.png_bytes);
            let still_active = {
                let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
                let active = st.is_polling_active()
                    && st.active_session.as_ref().map(|s| s.id.as_str()) == Some(sess.id.as_str());
                if active {
                    st.recent_pushed_png_sha256 = Some(png_hash);
                }
                active
            };
            if still_active {
                let _ = sess.set_clipboard_image(png_img);
            }
        }
    }
}

fn read_clipboard_for_poll(include_images: bool) -> UncommittedLocalRead {
    let Ok(mut cb) = arboard::Clipboard::new() else {
        return UncommittedLocalRead::Occupied;
    };
    match cb.get_text() {
        Ok(text) if !text.is_empty() => UncommittedLocalRead::Text(text),
        Err(arboard::Error::ClipboardOccupied) => UncommittedLocalRead::Occupied,
        Ok(_) | Err(_) => {
            if !include_images {
                return UncommittedLocalRead::Empty;
            }
            match cb.get_image() {
                Ok(img) => {
                    let (Ok(width), Ok(height)) =
                        (u32::try_from(img.width), u32::try_from(img.height))
                    else {
                        return UncommittedLocalRead::Empty;
                    };
                    let Ok(expected_len) = validate_clipboard_image_dims(width, height) else {
                        return UncommittedLocalRead::Empty;
                    };
                    let rgba = img.bytes.into_owned();
                    if rgba.len() != expected_len {
                        return UncommittedLocalRead::Empty;
                    }
                    let rgba_hash = clipboard_image_sha256(width, height, &rgba);
                    UncommittedLocalRead::Image {
                        width,
                        height,
                        rgba,
                        rgba_hash,
                    }
                }
                Err(arboard::Error::ClipboardOccupied) => UncommittedLocalRead::Occupied,
                Err(_) => UncommittedLocalRead::Empty,
            }
        }
    }
}

/// Reads the current local Windows clipboard once (off-thread helper for the manual
/// `Sync Local → PC` button), returning either UTF-8 text or an encoded PNG screenshot along
/// with the clipboard sequence number captured *before* reading.
pub enum ManualLocalClipboardRead {
    Text {
        text: String,
        seq_before: u32,
    },
    Image {
        image: NativeClipboardImage,
        rgba_sha256: [u8; 32],
        png_sha256: String,
        seq_before: u32,
    },
    ImageUnsupportedOnHost,
    ImageError(String),
    Empty,
}

pub fn read_local_clipboard_once(allow_images: bool) -> ManualLocalClipboardRead {
    let Ok(mut cb) = arboard::Clipboard::new() else {
        return ManualLocalClipboardRead::Empty;
    };
    for attempt in 0..CLIPBOARD_WRITE_RETRY_COUNT {
        let seq_before = current_clipboard_seq();
        match cb.get_text() {
            Ok(text) if !text.is_empty() => {
                return ManualLocalClipboardRead::Text {
                    text: clamp_clipboard_text(&text).to_string(),
                    seq_before,
                };
            }
            Err(arboard::Error::ClipboardOccupied)
                if attempt + 1 < CLIPBOARD_WRITE_RETRY_COUNT =>
            {
                std::thread::sleep(CLIPBOARD_WRITE_RETRY_DELAY);
            }
            Ok(_) | Err(_) => break,
        }
    }
    for attempt in 0..CLIPBOARD_WRITE_RETRY_COUNT {
        let seq_before = current_clipboard_seq();
        match cb.get_image() {
            Ok(img) => {
                if !allow_images {
                    return ManualLocalClipboardRead::ImageUnsupportedOnHost;
                }
                let (Ok(w), Ok(h)) = (u32::try_from(img.width), u32::try_from(img.height)) else {
                    return ManualLocalClipboardRead::ImageError(
                        "Clipboard image dimensions out of range.".into(),
                    );
                };
                if let Err(err) = validate_clipboard_image_dims(w, h) {
                    return ManualLocalClipboardRead::ImageError(err);
                }
                let rgba_sha256 = clipboard_image_sha256(w, h, img.bytes.as_ref());
                return match encode_rgba_to_clipboard_png(w, h, img.bytes.as_ref()) {
                    Ok(image) => {
                        let png_sha256 = sha256_hex(&image.png_bytes);
                        ManualLocalClipboardRead::Image {
                            image,
                            rgba_sha256,
                            png_sha256,
                            seq_before,
                        }
                    }
                    Err(err) => ManualLocalClipboardRead::ImageError(err),
                };
            }
            Err(arboard::Error::ClipboardOccupied)
                if attempt + 1 < CLIPBOARD_WRITE_RETRY_COUNT =>
            {
                std::thread::sleep(CLIPBOARD_WRITE_RETRY_DELAY);
            }
            Err(_) => break,
        }
    }
    ManualLocalClipboardRead::Empty
}

fn current_clipboard_seq() -> u32 {
    #[cfg(target_os = "windows")]
    unsafe {
        GetClipboardSequenceNumber()
    }
    #[cfg(not(target_os = "windows"))]
    {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ClientClipboardWatcher, LastClipboardContent, MAX_CLIPBOARD_TEXT_BYTES,
        PendingRemoteWrite, WatcherShared, clamp_clipboard_text,
    };
    use std::sync::Arc;
    use versyxdesk_core::desktop::clipboard_image::{
        clipboard_image_sha256, encode_rgba_to_clipboard_png, sha256_hex,
    };

    fn make_watcher_shared() -> WatcherShared {
        WatcherShared {
            active_session: None,
            connected: false,
            auto_sync: true,
            shutdown: false,
            pending_write: None,
            last_seq: 10,
            last_content: LastClipboardContent::None,
            recent_pushed_text: None,
            recent_pushed_png_sha256: None,
        }
    }

    #[test]
    fn watcher_state_suppresses_echoes_and_resets_across_text_image_and_oversized() {
        let mut st = make_watcher_shared();

        assert!(!st.is_polling_active());
        assert_eq!(st.evaluate_local_text("alpha".into()).as_deref(), Some("alpha"));
        assert_eq!(st.evaluate_local_text("alpha".into()), None);

        // Oversized text resets state so copying "alpha" again emits cleanly
        assert_eq!(
            st.evaluate_local_text("z".repeat(MAX_CLIPBOARD_TEXT_BYTES + 1)),
            None
        );
        assert_eq!(st.evaluate_local_text("alpha".into()).as_deref(), Some("alpha"));

        // Image transition & deduplication
        let hash = clipboard_image_sha256(4, 3, &[0x77u8; 4 * 3 * 4]);
        assert!(st.evaluate_local_image_hashed(hash));
        assert!(!st.evaluate_local_image_hashed(hash));

        // Switching back to "alpha" emits again because image overwrote state
        assert_eq!(st.evaluate_local_text("alpha".into()).as_deref(), Some("alpha"));
        assert!(st.evaluate_local_image_hashed(hash));
    }

    #[test]
    fn discard_unconditionally_clears_last_content_and_self_echo_ignores_seq_advance() {
        let mut st = make_watcher_shared();
        st.last_content = LastClipboardContent::Text("session-a-secret".into());
        st.recent_pushed_text = Some("pushed-a".into());
        st.recent_pushed_png_sha256 = Some("deadbeef".into());

        // Even if Windows clipboard sequence did not change, switching sessions/reconnecting MUST
        // clear `last_content` so an explicit re-copy onto Session B still pushes cleanly!
        st.discard_local_change_locked();
        assert_eq!(st.last_content, LastClipboardContent::None);
        assert_eq!(st.recent_pushed_text, None);
        assert_eq!(st.recent_pushed_png_sha256, None);

        // Self-echo consumption works in O(1) even when local clipboard sequence has moved on
        // (prevents clobbering a newer local copy B with stale self-echo A, and avoids 4K decode).
        st.recent_pushed_text = Some("A".into());
        st.last_seq = st.last_seq.wrapping_add(5);
        assert!(st.consume_self_echo_text("A"));
        assert!(!st.consume_self_echo_text("A")); // single-use

        let png = encode_rgba_to_clipboard_png(4, 2, &[0x33u8; 32]).unwrap();
        let digest = sha256_hex(&png.png_bytes);
        st.recent_pushed_png_sha256 = Some(digest.clone());
        assert!(st.consume_self_echo_png_sha256(&digest));
        assert!(!st.consume_self_echo_png_sha256(&digest));
    }

    #[test]
    fn clearing_automatic_pending_write_preserves_explicit_user_copy() {
        let mut st = make_watcher_shared();
        st.pending_write = Some(PendingRemoteWrite::Text {
            expected_session_id: Some("sess-1".into()),
            text: "auto".into(),
        });
        st.clear_automatic_pending_write();
        assert!(st.pending_write.is_none());

        let img = Arc::new(encode_rgba_to_clipboard_png(2, 2, &[0xFFu8; 16]).unwrap());
        st.pending_write = Some(PendingRemoteWrite::Image {
            expected_session_id: None,
            image: img,
            done_tx: None,
        });
        st.clear_automatic_pending_write();
        assert!(
            st.pending_write.is_some(),
            "explicit user Copy Image must survive automatic session/toggle cleanup"
        );
    }

    #[test]
    fn watcher_lifecycle_transitions_and_clean_drop() {
        let watcher = ClientClipboardWatcher::new(true);
        watcher.set_auto_sync(false);
        watcher.set_connected(true);
        watcher.set_active_session(None, false);
        watcher.set_auto_sync(true);
        // Drop signals shutdown and wakes the parked background thread without blocking/panicking.
        drop(watcher);
    }

    #[test]
    fn clamp_clipboard_text_handles_multibyte_boundary() {
        let mut s = "a".repeat(MAX_CLIPBOARD_TEXT_BYTES - 1);
        s.push('€'); // 3-byte UTF-8 char straddling limit
        let clamped = clamp_clipboard_text(&s);
        assert_eq!(clamped.len(), MAX_CLIPBOARD_TEXT_BYTES - 1);
        assert!(clamped.is_char_boundary(clamped.len()));
    }
}
