use std::borrow::Cow;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use versyxdesk_core::desktop::clipboard_image::{
    clipboard_image_sha256, decode_clipboard_png_to_rgba, encode_rgba_to_clipboard_png,
    validate_clipboard_image_dims,
};
use versyxdesk_core::desktop::native_proto::NativeClipboardImage;

#[cfg(target_os = "windows")]
use windows::Win32::System::DataExchange::GetClipboardSequenceNumber;

const MAX_CLIPBOARD_TEXT_BYTES: usize = 1024 * 1024;
const CLIPBOARD_OCCUPIED_RETRIES: usize = 3;
const CLIPBOARD_OCCUPIED_RETRY_DELAY: Duration = Duration::from_millis(25);

#[derive(Debug, Clone)]
pub enum HostClipboardChange {
    Text(String),
    Image(NativeClipboardImage),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum LastClipboardContent {
    None,
    Text(String),
    ImageHash([u8; 32]),
}

/// Process-wide Win32 clipboard lock: `OpenClipboard(NULL)` / `CloseClipboard()` is per-process
/// on Windows, so concurrent `arboard::Clipboard` calls on different threads in the same process
/// can close another thread's active clipboard handle mid-read.
static PROCESS_CLIPBOARD_LOCK: Mutex<()> = Mutex::new(());

#[derive(Clone)]
pub struct HostClipboardSync {
    /// Strictly O(1) metadata state — never held across Win32 `arboard` calls, SHA-256 over
    /// multi-MB RGBA buffers, or PNG encoding/decoding. Safe to acquire from UI or Tokio threads.
    state: Arc<Mutex<ClipboardState>>,
}

struct ClipboardState {
    last_seq: u32,
    last_content: LastClipboardContent,
}

impl Default for HostClipboardSync {
    fn default() -> Self {
        Self::new()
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

#[derive(Debug, PartialEq, Eq)]
enum RetryOutcome<T> {
    Ok(T),
    Aborted,
    Err(String),
}

fn retry_on_occupied_with_delay<T, F, G>(
    delay: Duration,
    can_continue: &G,
    mut op: F,
) -> RetryOutcome<T>
where
    F: FnMut() -> Result<T, arboard::Error>,
    G: Fn() -> bool,
{
    for attempt in 0..=CLIPBOARD_OCCUPIED_RETRIES {
        if !can_continue() {
            return RetryOutcome::Aborted;
        }
        match op() {
            Ok(v) => return RetryOutcome::Ok(v),
            Err(arboard::Error::ClipboardOccupied) if attempt < CLIPBOARD_OCCUPIED_RETRIES => {
                if !delay.is_zero() {
                    std::thread::sleep(delay);
                }
            }
            Err(err) => return RetryOutcome::Err(err.to_string()),
        }
    }
    RetryOutcome::Err(arboard::Error::ClipboardOccupied.to_string())
}

enum RawClipboardRead {
    EmptyOrOther,
    Text(String),
    ImageRgba { width: usize, height: usize, rgba: Vec<u8> },
}

impl ClipboardState {
    fn discard_local_change(&mut self, seq: u32) {
        self.last_seq = seq;
        self.last_content = LastClipboardContent::None;
    }

    fn evaluate_text(&mut self, text: String) -> Option<String> {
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

    fn evaluate_image_hash(&mut self, hash: [u8; 32]) -> bool {
        if self.last_content == LastClipboardContent::ImageHash(hash) {
            return false;
        }
        self.last_content = LastClipboardContent::ImageHash(hash);
        true
    }
}

impl HostClipboardSync {
    pub fn new() -> Self {
        let seq = current_clipboard_seq();
        let initial_content = {
            let _proc_lock = PROCESS_CLIPBOARD_LOCK
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            arboard::Clipboard::new()
                .ok()
                .and_then(|mut cb| cb.get_text().ok())
                .filter(|t| !t.is_empty() && t.len() <= MAX_CLIPBOARD_TEXT_BYTES)
                .map(LastClipboardContent::Text)
                .unwrap_or(LastClipboardContent::None)
        };
        Self {
            state: Arc::new(Mutex::new(ClipboardState {
                last_seq: seq,
                last_content: initial_content,
            })),
        }
    }

    #[cfg(test)]
    pub(crate) fn new_for_tests() -> Self {
        Self {
            state: Arc::new(Mutex::new(ClipboardState {
                last_seq: 0,
                last_content: LastClipboardContent::None,
            })),
        }
    }

    /// Advances the tracked Windows clipboard sequence number and clears cached deduplication
    /// state without opening the clipboard or contending on `PROCESS_CLIPBOARD_LOCK`. Safe to call
    /// from the Host Card GPUI UI thread and Tokio async workers.
    pub fn discard_pending_local_change(&self) {
        let seq = current_clipboard_seq();
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.discard_local_change(seq);
    }

    /// Writes text sent by a remote client to the local Windows clipboard without echoing it back,
    /// retrying transient `ClipboardOccupied` contention and re-checking `can_write` before write.
    pub fn set_from_remote(&self, text: &str, can_write: impl Fn() -> bool) {
        if !can_write() {
            return;
        }
        let bounded = clamp_clipboard_text(text).to_string();
        let _io = PROCESS_CLIPBOARD_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if !can_write() {
            return;
        }
        let Ok(mut cb) = arboard::Clipboard::new() else {
            return;
        };
        if let RetryOutcome::Ok(()) = retry_on_occupied_with_delay(
            CLIPBOARD_OCCUPIED_RETRY_DELAY,
            &can_write,
            || cb.set_text(bounded.clone()),
        ) {
            let seq = current_clipboard_seq();
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.last_content = LastClipboardContent::Text(bounded);
            st.last_seq = seq;
        }
    }

    /// Decodes a validated PNG clipboard image from a remote client and writes it to the local
    /// Windows clipboard (`CF_DIBV5`) without echoing it back. PNG decoding and SHA-256 hashing
    /// run completely off-lock, `can_write` is re-checked after decode (closing Secure Desktop /
    /// permission TOCTOU windows), and `ClipboardOccupied` retries 3×25 ms.
    pub fn set_image_from_remote(
        &self,
        img: &NativeClipboardImage,
        can_write: impl Fn() -> bool,
    ) -> Result<(), String> {
        if !can_write() {
            return Ok(());
        }
        let (w, h, rgba) = decode_clipboard_png_to_rgba(img)?;
        let hash = clipboard_image_sha256(w, h, &rgba);

        let _io = PROCESS_CLIPBOARD_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if !can_write() {
            return Ok(());
        }
        #[cfg(target_os = "windows")]
        {
            let seq = current_clipboard_seq();
            let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if st.last_content == LastClipboardContent::ImageHash(hash) && seq == st.last_seq {
                return Ok(());
            }
        }
        let mut cb = arboard::Clipboard::new()
            .map_err(|e| format!("Failed opening Windows clipboard: {e}"))?;
        match retry_on_occupied_with_delay(CLIPBOARD_OCCUPIED_RETRY_DELAY, &can_write, || {
            cb.set_image(arboard::ImageData {
                width: w as usize,
                height: h as usize,
                bytes: Cow::Borrowed(&rgba),
            })
        }) {
            RetryOutcome::Ok(()) => {
                let seq = current_clipboard_seq();
                let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                st.last_content = LastClipboardContent::ImageHash(hash);
                st.last_seq = seq;
                Ok(())
            }
            RetryOutcome::Aborted => Ok(()),
            RetryOutcome::Err(e) => Err(format!("Failed writing clipboard image: {e}")),
        }
    }

    /// Polls the local Windows clipboard for new text or image content.
    ///
    /// - Fast-paths in O(1) via `GetClipboardSequenceNumber()` without taking `PROCESS_CLIPBOARD_LOCK`.
    /// - Never holds `self.state` across `arboard` I/O, SHA-256 hashing, or PNG encoding.
    /// - Preserves `last_seq` on transient `ClipboardOccupied` so the next poll retries cleanly.
    /// - Skips image extraction and PNG encoding completely when `include_images == false`.
    pub fn poll_local_change(&self, include_images: bool) -> Option<HostClipboardChange> {
        #[cfg(target_os = "windows")]
        {
            let seq = current_clipboard_seq();
            let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if seq == st.last_seq {
                return None;
            }
        }

        let (seq, raw) = {
            let _io = PROCESS_CLIPBOARD_LOCK
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let seq = current_clipboard_seq();
            #[cfg(target_os = "windows")]
            {
                let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                if seq == st.last_seq {
                    return None;
                }
            }

            let Ok(mut cb) = arboard::Clipboard::new() else {
                return None;
            };

            // On Windows, `arboard` calls `OpenClipboard` inside `get_text()` / `get_image()`,
            // NOT in `Clipboard::new()`. Never advance `st.last_seq` on `ClipboardOccupied`.
            let read = match cb.get_text() {
                Ok(text) if !text.is_empty() => RawClipboardRead::Text(text),
                Err(arboard::Error::ClipboardOccupied) => return None,
                Ok(_) | Err(_) => {
                    if include_images {
                        match cb.get_image() {
                            Ok(img) => RawClipboardRead::ImageRgba {
                                width: img.width,
                                height: img.height,
                                rgba: img.bytes.into_owned(),
                            },
                            Err(arboard::Error::ClipboardOccupied) => return None,
                            Err(_) => RawClipboardRead::EmptyOrOther,
                        }
                    } else {
                        RawClipboardRead::EmptyOrOther
                    }
                }
            };

            // Text and empty transitions are O(1) — record under `PROCESS_CLIPBOARD_LOCK` immediately
            // so rapid remote writes cannot race ahead of the local text sequence number.
            match read {
                RawClipboardRead::EmptyOrOther => {
                    let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                    st.last_seq = seq;
                    st.last_content = LastClipboardContent::None;
                    return None;
                }
                RawClipboardRead::Text(text) => {
                    let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                    st.last_seq = seq;
                    return st.evaluate_text(text).map(HostClipboardChange::Text);
                }
                RawClipboardRead::ImageRgba {
                    width,
                    height,
                    rgba,
                } => (seq, (width, height, rgba)),
            }
        };

        // Heavy RGBA validation + SHA-256 + PNG encoding run completely outside BOTH locks.
        let (width, height, rgba) = raw;
        let validated = u32::try_from(width)
            .ok()
            .zip(u32::try_from(height).ok())
            .and_then(|(w, h)| {
                let expected = validate_clipboard_image_dims(w, h).ok()?;
                (rgba.len() == expected).then_some((w, h))
            });
        let Some((w, h)) = validated else {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if current_clipboard_seq() == seq {
                st.last_seq = seq;
                st.last_content = LastClipboardContent::None;
            }
            return None;
        };

        let hash = clipboard_image_sha256(w, h, &rgba);
        let should_encode = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            // If the clipboard changed again while we hashed 64 MiB (e.g. a remote write or newer
            // local copy), leave `st` untouched and let the next poll handle the newer sequence.
            #[cfg(target_os = "windows")]
            if current_clipboard_seq() != seq || st.last_seq == seq {
                return None;
            }
            st.last_seq = seq;
            st.evaluate_image_hash(hash)
        };
        if !should_encode {
            return None;
        }

        match encode_rgba_to_clipboard_png(w, h, &rgba) {
            Ok(png_img) => Some(HostClipboardChange::Image(png_img)),
            Err(err) => {
                tracing::debug!("Skipped local clipboard image ({w}x{h}): {err}");
                None
            }
        }
    }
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
        ClipboardState, LastClipboardContent, MAX_CLIPBOARD_TEXT_BYTES, RetryOutcome,
        clamp_clipboard_text, clipboard_image_sha256, retry_on_occupied_with_delay,
    };
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::Duration;

    #[test]
    fn clipboard_state_suppresses_echoes_and_handles_text_image_transitions() {
        let mut st = ClipboardState {
            last_seq: 0,
            last_content: LastClipboardContent::None,
        };

        // 1. Fresh text emits once; identical repeat is suppressed.
        assert_eq!(st.evaluate_text("hello".into()).as_deref(), Some("hello"));
        assert_eq!(st.evaluate_text("hello".into()), None);
        assert_eq!(st.evaluate_text(String::new()), None);

        // 2. Oversized text (> 1 MiB) is suppressed AND resets state so re-copying `"hello"` emits.
        assert_eq!(
            st.evaluate_text("x".repeat(MAX_CLIPBOARD_TEXT_BYTES + 1)),
            None
        );
        assert_eq!(st.evaluate_text("hello".into()).as_deref(), Some("hello"));

        // 3. Fresh 4x2 image hash emits once; identical repeat is suppressed.
        let hash_a = clipboard_image_sha256(4, 2, &[0x42u8; 4 * 2 * 4]);
        assert!(st.evaluate_image_hash(hash_a));
        assert!(!st.evaluate_image_hash(hash_a));

        // 4. Switching back to previous text `"hello"` MUST re-emit because image overwrote state!
        assert_eq!(st.evaluate_text("hello".into()).as_deref(), Some("hello"));
        // 5. Switching back to previous image `hash_a` MUST re-emit because text overwrote state!
        assert!(st.evaluate_image_hash(hash_a));
    }

    #[test]
    fn discard_local_change_unconditionally_clears_cached_content_even_when_seq_unchanged() {
        let mut st = ClipboardState {
            last_seq: 42,
            last_content: LastClipboardContent::Text("foo".into()),
        };
        // Even if seq is still 42, discarding on client disconnect/reconnect must clear last_content
        // so re-copying "foo" later for a new client is NOT suppressed as a stale duplicate.
        st.discard_local_change(42);
        assert_eq!(st.last_seq, 42);
        assert_eq!(st.last_content, LastClipboardContent::None);
        assert_eq!(st.evaluate_text("foo".into()).as_deref(), Some("foo"));
    }

    #[test]
    fn retry_on_occupied_retries_transient_busy_and_aborts_when_gate_closes() {
        let attempts = AtomicUsize::new(0);
        let ok = retry_on_occupied_with_delay(
            Duration::ZERO,
            &|| true,
            || {
                if attempts.fetch_add(1, Ordering::SeqCst) < 2 {
                    Err(arboard::Error::ClipboardOccupied)
                } else {
                    Ok(7usize)
                }
            },
        );
        assert_eq!(ok, RetryOutcome::Ok(7));
        assert_eq!(attempts.load(Ordering::SeqCst), 3);

        // If Secure Desktop / permission toggle flips false mid-retry, abort immediately.
        let gate = AtomicBool::new(true);
        let tries = AtomicUsize::new(0);
        let aborted = retry_on_occupied_with_delay(
            Duration::ZERO,
            &|| gate.load(Ordering::Acquire),
            || {
                tries.fetch_add(1, Ordering::SeqCst);
                gate.store(false, Ordering::Release);
                Err::<(), _>(arboard::Error::ClipboardOccupied)
            },
        );
        assert_eq!(aborted, RetryOutcome::Aborted);
        assert_eq!(tries.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn clamp_clipboard_text_preserves_utf8_boundaries() {
        let short = "hello world";
        assert_eq!(clamp_clipboard_text(short), short);

        // Multi-byte emoji ('🔥' = 4 bytes) straddling the 1 MiB limit must never panic.
        let mut oversized = "a".repeat(MAX_CLIPBOARD_TEXT_BYTES - 2);
        oversized.push('🔥');
        oversized.push_str("tail");
        let clamped = clamp_clipboard_text(&oversized);
        assert_eq!(clamped.len(), MAX_CLIPBOARD_TEXT_BYTES - 2);
        assert!(clamped.is_char_boundary(clamped.len()));
    }
}
