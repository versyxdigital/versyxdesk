use crate::state::VersyxDeskWorkbench;
use crate::theme;
use gpui::{
    AnyElement, Bounds, Context, Corners, Hsla, InteractiveElement as _, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, ParentElement as _, Pixels, Point, RenderImage,
    StatefulInteractiveElement as _, Styled as _, Window, canvas, div, fill, point,
    prelude::FluentBuilder as _, px, rgba, size,
};
use gpui_component::{Icon, IconName};
use image::{Frame, ImageBuffer, Rgba};
use smallvec::SmallVec;
use std::sync::Arc;
use versyxdesk_core::i18n::{MsgKey, t};

pub const SPECTRUM_W: f32 = 192.0;
pub const SPECTRUM_H: f32 = 188.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorInputMode {
    Rgb,
    Hsv,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GridColorDrag {
    None,
    Spectrum,
    ValueSlider,
}

/// Curated quick-contrast swatches for light and dark remote Windows backgrounds.
pub const QUICK_GRID_SWATCHES: [(&str, u8, u8, u8); 8] = [
    ("Silver", 0xec, 0xec, 0xec),
    ("Cyan", 0x00, 0xe5, 0xff),
    ("Green", 0x4a, 0xde, 0x80),
    ("Amber", 0xfb, 0xbf, 0x24),
    ("Magenta", 0xf4, 0x72, 0xb6),
    ("Red", 0xf8, 0x71, 0x71),
    ("Blue", 0x60, 0xa5, 0xfa),
    ("Black", 0x00, 0x00, 0x00),
];

/// Converts HSV (`h` in `[0, 360]`, `s` in `[0, 1]`, `v` in `[0, 1]`) to 8-bit `(r, g, b)`.
pub fn hsv_to_rgb(h: f32, s: f32, v: f32) -> (u8, u8, u8) {
    let h = h.rem_euclid(360.0);
    let s = s.clamp(0.0, 1.0);
    let v = v.clamp(0.0, 1.0);
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = v - c;
    let (rf, gf, bf) = if h < 60.0 {
        (c, x, 0.0)
    } else if h < 120.0 {
        (x, c, 0.0)
    } else if h < 180.0 {
        (0.0, c, x)
    } else if h < 240.0 {
        (0.0, x, c)
    } else if h < 300.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };
    (
        ((rf + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((gf + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((bf + m) * 255.0).round().clamp(0.0, 255.0) as u8,
    )
}

/// Converts 8-bit `(r, g, b)` to HSV (`h` in `[0, 360)`, `s` in `[0, 1]`, `v` in `[0, 1]`),
/// preserving `fallback_hue` when achromatic (`s == 0`) and `fallback_sat` when black (`v == 0`).
pub fn rgb_to_hsv(r: u8, g: u8, b: u8, fallback_hue: f32, fallback_sat: f32) -> (f32, f32, f32) {
    let rf = r as f32 / 255.0;
    let gf = g as f32 / 255.0;
    let bf = b as f32 / 255.0;
    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    let delta = max - min;

    let v = max;
    let s = if max <= 1e-6 {
        fallback_sat.clamp(0.0, 1.0)
    } else {
        delta / max
    };
    let h = if delta <= 1e-6 {
        fallback_hue.rem_euclid(360.0)
    } else {
        let raw = if (max - rf).abs() < 1e-6 {
            60.0 * (((gf - bf) / delta) % 6.0)
        } else if (max - gf).abs() < 1e-6 {
            60.0 * (((bf - rf) / delta) + 2.0)
        } else {
            60.0 * (((rf - gf) / delta) + 4.0)
        };
        raw.rem_euclid(360.0)
    };
    (h, s, v)
}

/// Formats `(r, g, b)` as uppercase `#RRGGBB`.
pub fn format_hex(r: u8, g: u8, b: u8) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}

/// Parses `#RRGGBB`, `RRGGBB`, `#RGB`, or `RGB` (case-insensitive) into `(r, g, b)`.
pub fn parse_hex_color(raw: &str) -> Option<(u8, u8, u8)> {
    let trimmed = raw.trim();
    let hex = trimmed.strip_prefix('#').unwrap_or(trimmed);
    match hex.len() {
        6 => {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            Some((r, g, b))
        }
        3 => {
            let r = u8::from_str_radix(&hex[0..1], 16).ok()?;
            let g = u8::from_str_radix(&hex[1..2], 16).ok()?;
            let b = u8::from_str_radix(&hex[2..3], 16).ok()?;
            Some((r * 17, g * 17, b * 17))
        }
        _ => None,
    }
}

/// Converts 8-bit `(r, g, b)` and `alpha` (`0..=255`) into a GPUI `Hsla`.
#[inline]
pub fn rgb_to_hsla(r: u8, g: u8, b: u8, alpha: u8) -> Hsla {
    let packed = ((r as u32) << 24) | ((g as u32) << 16) | ((b as u32) << 8) | (alpha as u32);
    rgba(packed).into()
}

/// Relative perceptual luminance in `[0.0, 1.0]` used to pick dark vs light contrast pill backdrops.
#[inline]
pub fn relative_luminance(r: u8, g: u8, b: u8) -> f32 {
    (0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32) / 255.0
}

/// Builds a single static GPU-ready BGRA `RenderImage` for the 2D Hue × Saturation spectrum
/// (`X = Hue 0°..360°`, `Y = Saturation 1.0 top → 0.0 white bottom`, `V = 1.0`).
pub fn build_hsv_spectrum_image(width: u32, height: u32) -> Arc<RenderImage> {
    let w = width.max(2);
    let h = height.max(2);
    let mut bgra = Vec::with_capacity((w * h * 4) as usize);
    let denom_x = (w - 1) as f32;
    let denom_y = (h - 1) as f32;
    for y in 0..h {
        let sat = 1.0 - (y as f32 / denom_y);
        for x in 0..w {
            let hue = (x as f32 / denom_x) * 360.0;
            let (r, g, b) = hsv_to_rgb(hue, sat, 1.0);
            // GPUI RenderImage expects BGRA8888 on Direct3D
            bgra.extend_from_slice(&[b, g, r, 255]);
        }
    }
    let buf: ImageBuffer<Rgba<u8>, Vec<u8>> =
        ImageBuffer::from_raw(w, h, bgra).expect("valid HSV spectrum buffer");
    let mut frames: SmallVec<[Frame; 1]> = SmallVec::new();
    frames.push(Frame::new(buf));
    Arc::new(RenderImage::new(frames))
}

/// Maps a window-coordinate mouse point inside `bounds` to normalized `(u, v)` in `[0.0, 1.0]`.
pub fn normalized_point_in_bounds(pos: Point<Pixels>, bounds: Bounds<Pixels>) -> (f32, f32) {
    let px_x: f32 = pos.x.into();
    let px_y: f32 = pos.y.into();
    let ox: f32 = bounds.origin.x.into();
    let oy: f32 = bounds.origin.y.into();
    let w: f32 = bounds.size.width.into();
    let h: f32 = bounds.size.height.into();
    let u = if w > 1.0 {
        ((px_x - ox) / w).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let v = if h > 1.0 {
        ((px_y - oy) / h).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (u, v)
}

/// Renders the floating Grid Overlay popover: On|Off segmented switch + Windows 11-style HSV/RGB colour picker.
pub fn render_grid_popover(
    wb: &VersyxDeskWorkbench,
    left_px: f32,
    _window: &mut Window,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> AnyElement {
    let (r, g, b) = wb.grid_rgb();
    let active_swatch = rgb_to_hsla(r, g, b, 0xff);
    let hex_badge = format_hex(r, g, b);
    let hue = wb.grid_hue;
    let sat = wb.grid_sat;
    let val = wb.grid_val;
    let mode = wb.grid_color_mode;
    let mode_dropdown_open = wb.grid_mode_dropdown_open;

    let lang = wb.resolved_language;
    let (ch1_lbl, ch2_lbl, ch3_lbl) = match mode {
        ColorInputMode::Rgb => (
            t(lang, MsgKey::ColorRed),
            t(lang, MsgKey::ColorGreen),
            t(lang, MsgKey::ColorBlue),
        ),
        ColorInputMode::Hsv => (
            t(lang, MsgKey::ColorHue),
            t(lang, MsgKey::ColorSat),
            t(lang, MsgKey::ColorVal),
        ),
    };

    let spec_img = wb.grid_spectrum_image.clone();
    let spec_bounds_cell = wb.grid_spectrum_bounds.clone();
    let slider_bounds_cell = wb.grid_slider_bounds.clone();

    let reticle_x = (hue.rem_euclid(360.0) / 360.0 * SPECTRUM_W).clamp(7.0, SPECTRUM_W - 7.0);
    let reticle_y = ((1.0 - sat.clamp(0.0, 1.0)) * SPECTRUM_H).clamp(7.0, SPECTRUM_H - 7.0);
    let knob_y = ((1.0 - val.clamp(0.0, 1.0)) * (SPECTRUM_H - 14.0)).clamp(0.0, SPECTRUM_H - 14.0);

    div()
        .id("popover-grid")
        .occlude()
        .absolute()
        .top(px(4.))
        .left(px(left_px))
        .w(px(420.))
        .max_w_full()
        .rounded(px(theme::RADIUS_LG))
        .bg(theme::chrome_title_bg())
        .border_1()
        .border_color(theme::chrome_divider())
        .shadow_lg()
        .p(px(12.))
        .flex()
        .flex_col()
        .gap(px(11.))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| {
                if this.grid_mode_dropdown_open {
                    this.grid_mode_dropdown_open = false;
                    cx.notify();
                }
                cx.stop_propagation();
            }),
        )
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        // ---------------- HEADER: Title + Segmented On | Off Switch ----------------
        .child(
            div()
                .pb(px(9.))
                .border_b_1()
                .border_color(theme::border_subtle())
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(theme::TEXT_SM))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text_white())
                                .child(t(lang, MsgKey::ColorGridOverlay).into_owned()),
                        )
                        .child(
                            div()
                                .flex_none()
                                .px(px(5.))
                                .py(px(1.))
                                .rounded(px(theme::RADIUS_XS))
                                .bg(theme::bg_input())
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_2XS))
                                .text_color(theme::text_muted())
                                .child(hex_badge),
                        ),
                )
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        // Flat borderless On | Off switch matching Fit/Fill/1:1 & Human/Co-Pilot/Auto
                        .child(
                            div()
                                .h(px(26.))
                                .flex()
                                .items_center()
                                .gap(px(2.))
                                .child(grid_toggle_pill(
                                    true,
                                    t(lang, MsgKey::CommonOn).into_owned(),
                                    wb.show_grid,
                                    cx,
                                ))
                                .child(grid_toggle_pill(
                                    false,
                                    t(lang, MsgKey::CommonOff).into_owned(),
                                    wb.show_grid,
                                    cx,
                                )),
                        )
                        .child(
                            div()
                                .id("grid-pop-close")
                                .p(px(4.))
                                .rounded(px(theme::RADIUS_SM))
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::bg_hover()))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.close_topbar_popovers_and_restore_focus(window, cx);
                                }))
                                .child(
                                    Icon::new(IconName::Close)
                                        .size(px(13.))
                                        .text_color(theme::text_muted()),
                                ),
                        ),
                ),
        )
        // ---------------- MAIN WINDOWS 11-STYLE COLOUR PICKER ROW ----------------
        .child(
            div()
                .w_full()
                .h(px(SPECTRUM_H))
                .flex()
                .items_start()
                .gap(px(10.))
                // 1. 2D Hue × Saturation Spectrum Square
                .child(
                    div()
                        .id("grid-spectrum")
                        .relative()
                        .flex_none()
                        .w(px(SPECTRUM_W))
                        .h(px(SPECTRUM_H))
                        .rounded(px(theme::RADIUS_SM))
                        .border_1()
                        .border_color(theme::border_hairline())
                        .overflow_hidden()
                        .cursor_crosshair()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, evt: &MouseDownEvent, window, cx| {
                                this.grid_mode_dropdown_open = false;
                                this.grid_dragging = GridColorDrag::Spectrum;
                                this.update_grid_from_spectrum_point(evt.position, window, cx);
                                cx.stop_propagation();
                            }),
                        )
                        .on_mouse_move(cx.listener(|this, evt: &MouseMoveEvent, window, cx| {
                            if this.grid_dragging == GridColorDrag::Spectrum {
                                this.update_grid_from_spectrum_point(evt.position, window, cx);
                                cx.stop_propagation();
                            }
                        }))
                        .child(
                            canvas(
                                move |bounds, _, _| {
                                    spec_bounds_cell.set(Some(bounds));
                                    bounds
                                },
                                move |bounds, _, window, _cx| {
                                    let _ = window.paint_image(
                                        bounds,
                                        bounds,
                                        Corners::all(px(3.)),
                                        spec_img.clone(),
                                        0,
                                        false,
                                    );
                                },
                            )
                            .absolute()
                            .inset_0(),
                        )
                        // High-contrast circular reticle tracking (Hue, Saturation)
                        .child(
                            div()
                                .absolute()
                                .left(px(reticle_x - 7.0))
                                .top(px(reticle_y - 7.0))
                                .size(px(14.))
                                .rounded_full()
                                .border_1()
                                .border_color(rgba(0x000000cc))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    div()
                                        .size(px(12.))
                                        .rounded_full()
                                        .border_2()
                                        .border_color(rgba(0xffffffff)),
                                ),
                        ),
                )
                // 2. Vertical Live Selected Colour Preview Bar
                .child(
                    div()
                        .flex_none()
                        .w(px(24.))
                        .h(px(SPECTRUM_H))
                        .rounded(px(theme::RADIUS_SM))
                        .bg(active_swatch)
                        .border_1()
                        .border_color(theme::border_hairline()),
                )
                // 3. Vertical Brightness / Value Slider (Full HSV color top -> Black bottom)
                .child(
                    div()
                        .id("grid-val-slider")
                        .relative()
                        .flex_none()
                        .w(px(18.))
                        .h(px(SPECTRUM_H))
                        .cursor_pointer()
                        .flex()
                        .justify_center()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, evt: &MouseDownEvent, window, cx| {
                                this.grid_mode_dropdown_open = false;
                                this.grid_dragging = GridColorDrag::ValueSlider;
                                this.update_grid_from_slider_point(evt.position, window, cx);
                                cx.stop_propagation();
                            }),
                        )
                        .on_mouse_move(cx.listener(|this, evt: &MouseMoveEvent, window, cx| {
                            if this.grid_dragging == GridColorDrag::ValueSlider {
                                this.update_grid_from_slider_point(evt.position, window, cx);
                                cx.stop_propagation();
                            }
                        }))
                        .child(
                            div()
                                .w(px(8.))
                                .h_full()
                                .rounded_full()
                                .border_1()
                                .border_color(theme::border_hairline())
                                .overflow_hidden()
                                .child(
                                    canvas(
                                        move |bounds, _, _| {
                                            slider_bounds_cell.set(Some(bounds));
                                            bounds
                                        },
                                        move |bounds, _, window, _cx| {
                                            let ox: f32 = bounds.origin.x.into();
                                            let oy: f32 = bounds.origin.y.into();
                                            let bw: f32 = bounds.size.width.into();
                                            let bh: f32 = bounds.size.height.into();
                                            let steps = 64usize;
                                            let slice_h = bh / steps as f32;
                                            for i in 0..steps {
                                                let t = 1.0 - (i as f32 / (steps - 1) as f32);
                                                let (sr, sg, sb) = hsv_to_rgb(hue, sat, t);
                                                let col = rgb_to_hsla(sr, sg, sb, 0xff);
                                                window.paint_quad(fill(
                                                    Bounds::new(
                                                        point(px(ox), px(oy + i as f32 * slice_h)),
                                                        size(px(bw), px(slice_h + 1.0)),
                                                    ),
                                                    col,
                                                ));
                                            }
                                        },
                                    )
                                    .size_full(),
                                ),
                        )
                        // Circular slider thumb knob (matching Windows 11 colour picker)
                        .child(
                            div()
                                .absolute()
                                .left(px(2.))
                                .top(px(knob_y))
                                .size(px(14.))
                                .rounded_full()
                                .bg(rgba(0x1e1e1eff))
                                .border_1()
                                .border_color(rgba(0x525252ff))
                                .shadow_sm()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(div().size(px(8.)).rounded_full().bg(rgba(0xffffffff))),
                        ),
                )
                // 4. Right Column: #Hex + RGB/HSV Mode Dropdown + 3 Channel Inputs
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .flex()
                        .flex_col()
                        .justify_between()
                        .gap(px(7.))
                        // #RRGGBB Hex input (32px)
                        .child(
                            theme::styled_compact_input(&wb.grid_hex_input)
                                .font_family(theme::MONO_FONT),
                        )
                        // RGB / HSV mode selector dropdown trigger (30px)
                        .child(
                            div()
                                .id("grid-mode-select")
                                .w_full()
                                .h(px(30.))
                                .px(px(9.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(theme::bg_pill())
                                .border_1()
                                .border_color(if mode_dropdown_open {
                                    theme::border_strong()
                                } else {
                                    theme::border_hairline()
                                })
                                .flex()
                                .items_center()
                                .justify_between()
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text_primary())
                                .cursor_pointer()
                                .hover(|s| {
                                    s.bg(theme::bg_pill_hover())
                                        .border_color(theme::border_strong())
                                })
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.grid_mode_dropdown_open = !this.grid_mode_dropdown_open;
                                    cx.notify();
                                }))
                                .child(match mode {
                                    ColorInputMode::Rgb => "RGB",
                                    ColorInputMode::Hsv => "HSV",
                                })
                                .child(
                                    Icon::new(IconName::ChevronDown)
                                        .size(px(12.))
                                        .text_color(theme::text_muted()),
                                ),
                        )
                        // Channel 1 (Red / Hue)
                        .child(channel_input_row(&wb.grid_ch1_input, ch1_lbl.into_owned()))
                        // Channel 2 (Green / Sat)
                        .child(channel_input_row(&wb.grid_ch2_input, ch2_lbl.into_owned()))
                        // Channel 3 (Blue / Val)
                        .child(channel_input_row(&wb.grid_ch3_input, ch3_lbl.into_owned()))
                        // Floating RGB / HSV selector menu
                        .when(mode_dropdown_open, |col| {
                            col.child(
                                div()
                                    .id("grid-mode-menu")
                                    .absolute()
                                    .top(px(70.))
                                    .left_0()
                                    .right_0()
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(theme::bg_elevated())
                                    .border_1()
                                    .border_color(theme::border_strong())
                                    .shadow_md()
                                    .p(px(3.))
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation()
                                    })
                                    .child(mode_menu_item("RGB", ColorInputMode::Rgb, mode, cx))
                                    .child(mode_menu_item("HSV", ColorInputMode::Hsv, mode, cx)),
                            )
                        }),
                ),
        )
        // ---------------- QUICK CONTRAST SWATCHES ----------------
        .child(
            div()
                .pt(px(8.))
                .border_t_1()
                .border_color(theme::border_subtle())
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_family(theme::MONO_FONT)
                        .text_size(px(theme::TEXT_2XS))
                        .text_color(theme::text_dim())
                        .child(t(lang, MsgKey::ColorPresets).into_owned()),
                )
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .children(QUICK_GRID_SWATCHES.into_iter().enumerate().map(
                            |(ix, (_name, sr, sg, sb))| {
                                let is_cur = r == sr && g == sg && b == sb;
                                div()
                                    .id(("grid-swatch", ix))
                                    .size(px(18.))
                                    .rounded(px(theme::RADIUS_XS))
                                    .bg(rgb_to_hsla(sr, sg, sb, 0xff))
                                    .border_1()
                                    .border_color(if is_cur {
                                        rgba(0xffffffff).into()
                                    } else {
                                        theme::border_strong()
                                    })
                                    .cursor_pointer()
                                    .hover(|s| s.border_color(rgba(0xffffffff)))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.set_grid_rgb(sr, sg, sb, window, cx);
                                    }))
                            },
                        )),
                ),
        )
        .into_any_element()
}

fn grid_toggle_pill(
    target_on: bool,
    label: String,
    current_on: bool,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement + use<> {
    let active = current_on == target_on;
    let (bg, col) = if target_on {
        (theme::signal_live_bg(), theme::signal_live_text())
    } else {
        (theme::bg_selected(), theme::text_white())
    };
    div()
        .id(("grid-sw", usize::from(target_on)))
        .h_full()
        .px(px(9.))
        .rounded(px(theme::RADIUS_SM))
        .flex()
        .items_center()
        .justify_center()
        .whitespace_nowrap()
        .text_size(px(theme::TEXT_XS))
        .font_weight(gpui::FontWeight::MEDIUM)
        .bg(if active {
            bg
        } else {
            rgba(0x00000000).into()
        })
        .text_color(if active { col } else { theme::text_muted() })
        .cursor_pointer()
        .hover(|s| {
            if !active {
                s.text_color(theme::text_white()).bg(theme::bg_hover())
            } else {
                s
            }
        })
        .on_click(cx.listener(move |this, _, _, cx| {
            this.show_grid = target_on;
            cx.notify();
        }))
        .child(label)
}

fn channel_input_row(
    state: &gpui::Entity<gpui_component::input::InputState>,
    label: impl Into<gpui::SharedString>,
) -> impl IntoElement {
    div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(8.))
        .child(
            div()
                .w(px(78.))
                .flex_none()
                .child(theme::styled_compact_input(state).font_family(theme::MONO_FONT)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(theme::TEXT_XS))
                .text_color(theme::text_secondary())
                .child(label.into()),
        )
}

fn mode_menu_item(
    label: &'static str,
    target: ColorInputMode,
    current: ColorInputMode,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement + use<> {
    let active = target == current;
    div()
        .id(("grid-mode-opt", usize::from(target == ColorInputMode::Hsv)))
        .w_full()
        .px(px(8.))
        .py(px(5.))
        .rounded(px(theme::RADIUS_SM))
        .bg(if active {
            theme::bg_selected()
        } else {
            rgba(0x00000000).into()
        })
        .flex()
        .items_center()
        .justify_between()
        .text_size(px(theme::TEXT_XS))
        .font_weight(if active {
            gpui::FontWeight::SEMIBOLD
        } else {
            gpui::FontWeight::NORMAL
        })
        .text_color(if active {
            theme::text_white()
        } else {
            theme::text_secondary()
        })
        .cursor_pointer()
        .hover(|s| s.bg(theme::bg_pill_hover()).text_color(theme::text_white()))
        .on_click(cx.listener(move |this, _, window, cx| {
            this.set_grid_color_mode(target, window, cx);
        }))
        .child(label)
        .when(active, |r| {
            r.child(
                Icon::new(IconName::Check)
                    .size(px(11.))
                    .text_color(theme::signal_live_text()),
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hsv_rgb_roundtrip_primary_and_grayscale_colors() {
        let cases: [(u8, u8, u8); 7] = [
            (255, 0, 0),
            (0, 255, 0),
            (0, 0, 255),
            (0, 229, 255),
            (251, 191, 36),
            (236, 236, 236),
            (0, 0, 0),
        ];
        for (r, g, b) in cases {
            let (h, s, v) = rgb_to_hsv(r, g, b, 210.0, 0.5);
            let (rr, gg, bb) = hsv_to_rgb(h, s, v);
            assert!((r as i16 - rr as i16).abs() <= 1, "r mismatch for ({r},{g},{b})");
            assert!((g as i16 - gg as i16).abs() <= 1, "g mismatch for ({r},{g},{b})");
            assert!((b as i16 - bb as i16).abs() <= 1, "b mismatch for ({r},{g},{b})");
        }
        // Black preserves fallback hue and saturation so the 2D spectrum reticle doesn't jump
        let (h, s, v) = rgb_to_hsv(0, 0, 0, 240.0, 0.72);
        assert_eq!(h, 240.0);
        assert_eq!(s, 0.72);
        assert_eq!(v, 0.0);
    }

    #[test]
    fn hex_parsing_and_formatting_handle_3_and_6_digits() {
        assert_eq!(parse_hex_color("#00e5ff"), Some((0, 229, 255)));
        assert_eq!(parse_hex_color("ECECEC"), Some((236, 236, 236)));
        assert_eq!(parse_hex_color("#f0a"), Some((255, 0, 170)));
        assert_eq!(parse_hex_color("000"), Some((0, 0, 0)));
        assert_eq!(parse_hex_color("#12345"), None);
        assert_eq!(parse_hex_color("#GGGGGG"), None);
        assert_eq!(format_hex(0, 229, 255), "#00E5FF");
        assert_eq!(format_hex(0, 0, 0), "#000000");
    }

    #[test]
    fn luminance_distinguishes_dark_vs_light_grid_colors() {
        assert!(relative_luminance(0, 0, 0) < 0.05);
        assert!(relative_luminance(255, 255, 255) > 0.95);
        assert!(relative_luminance(0, 229, 255) > 0.5);
    }
}
