use agentguac_core::guac::keysyms::resolve_keysym;
use agentguac_core::types::RgbaFrame;
use gpui::{Hsla, Keystroke, RenderImage, rgba};
use image::{Frame, ImageBuffer, Rgba};
use smallvec::SmallVec;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScaleMode {
    Fit,
    Fill,
    Native,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SidebarTab {
    Agent,
    Dvr,
    Controls,
    Providers,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProvidersSubTab {
    Anthropic,
    OpenAISub,
    LocalHarness,
    Ollama,
}

pub fn bg_canvas() -> Hsla {
    rgba(0x070b12ff).into()
}

pub fn bg_surface() -> Hsla {
    rgba(0x0c121eff).into()
}

pub fn bg_card() -> Hsla {
    rgba(0x111a2bff).into()
}

pub fn bg_elevated() -> Hsla {
    rgba(0x172238ff).into()
}

pub fn border_subtle() -> Hsla {
    rgba(0x1e293bff).into()
}

pub fn accent_indigo() -> Hsla {
    rgba(0x6366f1ff).into()
}

pub fn accent_cyan() -> Hsla {
    rgba(0x22d3eeff).into()
}

pub fn status_green() -> Hsla {
    rgba(0x10b981ff).into()
}

pub fn status_amber() -> Hsla {
    rgba(0xf59e0bff).into()
}

pub fn status_red() -> Hsla {
    rgba(0xef4444ff).into()
}

pub fn text_primary() -> Hsla {
    rgba(0xf1f5f9ff).into()
}

pub fn text_muted() -> Hsla {
    rgba(0x94a3b8ff).into()
}

/// Converts raw RGBA8888 bytes into a GPUI `RenderImage` (converting RGBA -> BGRA as expected by GPUI textures).
pub fn rgba_to_render_image(frame: &RgbaFrame) -> Option<Arc<RenderImage>> {
    if frame.width == 0 || frame.height == 0 || frame.data.len() < (frame.width * frame.height * 4) as usize {
        return None;
    }
    let mut bgra = (*frame.data).clone();
    for px in bgra.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    let buf: ImageBuffer<Rgba<u8>, Vec<u8>> = ImageBuffer::from_raw(frame.width, frame.height, bgra)?;
    let mut frames: SmallVec<[Frame; 1]> = SmallVec::new();
    frames.push(Frame::new(buf));
    Some(Arc::new(RenderImage::new(frames)))
}

/// Decodes an encoded PNG/JPEG data-URL or raw image bytes into a GPUI `RenderImage`.
pub fn data_url_to_render_image(data_url: &str) -> Option<Arc<RenderImage>> {
    let b64 = data_url.split_once(',')?.1;
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let bytes = STANDARD.decode(b64).ok()?;
    let dyn_img = image::load_from_memory(&bytes).ok()?;
    let rgba_img = dyn_img.to_rgba8();
    let (w, h) = rgba_img.dimensions();
    let frame = RgbaFrame {
        width: w,
        height: h,
        data: Arc::new(rgba_img.into_raw()),
        seq: 0,
    };
    rgba_to_render_image(&frame)
}

/// Maps a GPUI `Keystroke` into an Apache Guacamole / X11 keysym.
pub fn keystroke_to_x11_keysym(ks: &Keystroke) -> Option<u32> {
    let lower = ks.key.to_lowercase();
    if let Some(sym) = resolve_keysym(&lower) {
        return Some(sym);
    }
    if let Some(ref ch_str) = ks.key_char
        && let Some(ch) = ch_str.chars().next() {
            if let Some(sym) = resolve_keysym(&ch.to_string()) {
                return Some(sym);
            }
            let cp = ch as u32;
            if (0x20..=0x7e).contains(&cp) {
                return Some(cp);
            }
            if cp >= 0x80 {
                return Some(0x0100_0000 | cp);
            }
        }
    None
}
