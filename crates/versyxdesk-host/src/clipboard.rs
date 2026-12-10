use std::sync::{Arc, Mutex};

#[cfg(target_os = "windows")]
use windows::Win32::System::DataExchange::GetClipboardSequenceNumber;

#[derive(Clone)]
pub struct HostClipboardSync {
    inner: Arc<Mutex<ClipboardState>>,
}

struct ClipboardState {
    last_seq: u32,
    last_text: Option<String>,
}

impl Default for HostClipboardSync {
    fn default() -> Self {
        Self::new()
    }
}

impl HostClipboardSync {
    pub fn new() -> Self {
        let seq = current_clipboard_seq();
        let initial_text = arboard::Clipboard::new()
            .ok()
            .and_then(|mut cb| cb.get_text().ok());
        Self {
            inner: Arc::new(Mutex::new(ClipboardState {
                last_seq: seq,
                last_text: initial_text,
            })),
        }
    }

    /// Writes text sent by a remote client to the local Windows clipboard without echoing it back.
    pub fn set_from_remote(&self, text: &str) {
        const MAX_CLIPBOARD_BYTES: usize = 1024 * 1024;
        let bounded: &str = if text.len() > MAX_CLIPBOARD_BYTES {
            let mut end = MAX_CLIPBOARD_BYTES;
            while end > 0 && !text.is_char_boundary(end) {
                end -= 1;
            }
            &text[..end]
        } else {
            text
        };
        let mut st = self.inner.lock().unwrap();
        if let Ok(mut cb) = arboard::Clipboard::new()
            && cb.set_text(bounded.to_string()).is_ok()
        {
            st.last_text = Some(bounded.to_string());
            st.last_seq = current_clipboard_seq();
        }
    }

    /// Checks whether the local Windows clipboard changed since last poll and returns new text.
    pub fn poll_local_change(&self) -> Option<String> {
        let seq = current_clipboard_seq();
        let mut st = self.inner.lock().unwrap();
        #[cfg(target_os = "windows")]
        if seq == st.last_seq {
            return None;
        }
        st.last_seq = seq;

        let text = arboard::Clipboard::new()
            .ok()
            .and_then(|mut cb| cb.get_text().ok())?;
        if st.last_text.as_deref() == Some(text.as_str()) {
            return None;
        }
        // Cap clipboard push at 1 MiB to keep stream responsive
        if text.len() > 1024 * 1024 {
            return None;
        }
        st.last_text = Some(text.clone());
        Some(text)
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
