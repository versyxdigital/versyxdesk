#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextAlign {
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone)]
pub struct RgbaCanvas {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

impl RgbaCanvas {
    pub fn new(width: u32, height: u32) -> Self {
        let w = width.max(1);
        let h = height.max(1);
        Self {
            width: w,
            height: h,
            data: vec![0u8; (w as usize) * (h as usize) * 4],
        }
    }

    pub fn new_filled(width: u32, height: u32, rgba: [u8; 4]) -> Self {
        let mut canvas = Self::new(width, height);
        for px in canvas.data.as_chunks_mut::<4>().0 {
            px.copy_from_slice(&rgba);
        }
        canvas
    }

    #[inline]
    pub fn set_pixel(&mut self, x: i32, y: i32, color: [u8; 4]) {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return;
        }
        let idx = ((y as u32 * self.width + x as u32) * 4) as usize;
        self.data[idx..idx + 4].copy_from_slice(&color);
    }

    #[inline]
    pub fn blend_pixel(&mut self, x: i32, y: i32, src: [u8; 4]) {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return;
        }
        let sa = src[3];
        if sa == 0 {
            return;
        }
        let idx = ((y as usize) * (self.width as usize) + (x as usize)) * 4;
        if sa == 255 {
            self.data[idx..idx + 4].copy_from_slice(&src);
            return;
        }
        let da = self.data[idx + 3];
        if da == 255 {
            // Fast integer Porter-Duff over opaque destination (common case)
            let sa_u = sa as u16;
            let inv = 255 - sa_u;
            self.data[idx] = ((src[0] as u16 * sa_u + self.data[idx] as u16 * inv + 127) / 255) as u8;
            self.data[idx + 1] = ((src[1] as u16 * sa_u + self.data[idx + 1] as u16 * inv + 127) / 255) as u8;
            self.data[idx + 2] = ((src[2] as u16 * sa_u + self.data[idx + 2] as u16 * inv + 127) / 255) as u8;
            self.data[idx + 3] = 255;
            return;
        }
        if da == 0 {
            self.data[idx..idx + 4].copy_from_slice(&src);
            return;
        }
        // General fixed-point Porter-Duff source-over
        let sa_u = sa as u32;
        let da_u = da as u32;
        let inv_sa = 255 - sa_u;
        let da_scaled = (da_u * inv_sa + 127) / 255;
        let out_a = sa_u + da_scaled;
        if out_a == 0 {
            self.data[idx..idx + 4].copy_from_slice(&[0, 0, 0, 0]);
            return;
        }
        let half = out_a / 2;
        for (c, &s_val) in src.iter().enumerate().take(3) {
            let num = s_val as u32 * sa_u + self.data[idx + c] as u32 * da_scaled + half;
            self.data[idx + c] = (num / out_a).min(255) as u8;
        }
        self.data[idx + 3] = out_a.min(255) as u8;
    }

    pub fn clear_rect(&mut self, x: i32, y: i32, w: i32, h: i32) {
        if w <= 0 || h <= 0 {
            return;
        }
        let max_w = self.width.min(i32::MAX as u32) as i32;
        let max_h = self.height.min(i32::MAX as u32) as i32;
        let x0 = x.clamp(0, max_w);
        let y0 = y.clamp(0, max_h);
        let x1 = x.saturating_add(w).clamp(0, max_w);
        let y1 = y.saturating_add(h).clamp(0, max_h);
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        for py in y0..y1 {
            let row_start = ((py as usize) * (self.width as usize) + (x0 as usize)) * 4;
            let row_end = ((py as usize) * (self.width as usize) + (x1 as usize)) * 4;
            self.data[row_start..row_end].fill(0);
        }
    }

    pub fn fill_rect(&mut self, x: i32, y: i32, w: i32, h: i32, color: [u8; 4]) {
        if w <= 0 || h <= 0 || color[3] == 0 {
            return;
        }
        let max_w = self.width.min(i32::MAX as u32) as i32;
        let max_h = self.height.min(i32::MAX as u32) as i32;
        let x0 = x.clamp(0, max_w);
        let y0 = y.clamp(0, max_h);
        let x1 = x.saturating_add(w).clamp(0, max_w);
        let y1 = y.saturating_add(h).clamp(0, max_h);
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        if color[3] == 255 {
            for py in y0..y1 {
                let row_start = ((py as usize) * (self.width as usize) + (x0 as usize)) * 4;
                let row_end = ((py as usize) * (self.width as usize) + (x1 as usize)) * 4;
                for px in self.data[row_start..row_end].as_chunks_mut::<4>().0 {
                    px.copy_from_slice(&color);
                }
            }
            return;
        }
        for py in y0..y1 {
            for px in x0..x1 {
                self.blend_pixel(px, py, color);
            }
        }
    }

    pub fn fill_rect_clipped(
        &mut self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        color: [u8; 4],
        clip: (i32, i32, i32, i32),
    ) {
        let cx0 = x.max(clip.0);
        let cy0 = y.max(clip.1);
        let cx1 = (x + w).min(clip.0 + clip.2);
        let cy1 = (y + h).min(clip.1 + clip.3);
        if cx1 > cx0 && cy1 > cy0 {
            self.fill_rect(cx0, cy0, cx1 - cx0, cy1 - cy0, color);
        }
    }

    pub fn stroke_rect(&mut self, x: i32, y: i32, w: i32, h: i32, color: [u8; 4]) {
        if w <= 0 || h <= 0 {
            return;
        }
        self.fill_rect(x, y, w, 1, color);
        self.fill_rect(x, y + h - 1, w, 1, color);
        self.fill_rect(x, y, 1, h, color);
        self.fill_rect(x + w - 1, y, 1, h, color);
    }

    pub fn fill_round_rect(&mut self, x: i32, y: i32, w: i32, h: i32, r: i32, color: [u8; 4]) {
        if w <= 0 || h <= 0 || color[3] == 0 {
            return;
        }
        let rad = r.max(0).min(w / 2).min(h / 2);
        let x0 = x.max(0).min(self.width as i32);
        let y0 = y.max(0).min(self.height as i32);
        let x1 = (x + w).max(0).min(self.width as i32);
        let y1 = (y + h).max(0).min(self.height as i32);
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        let rad_sq = (rad * rad) as f32;
        for py in y0..y1 {
            for px in x0..x1 {
                let inside = if rad == 0 {
                    true
                } else {
                    let dx = if px < x + rad {
                        (x + rad - px) as f32
                    } else if px >= x + w - rad {
                        (px - (x + w - rad - 1)) as f32
                    } else {
                        0.0
                    };
                    let dy = if py < y + rad {
                        (y + rad - py) as f32
                    } else if py >= y + h - rad {
                        (py - (y + h - rad - 1)) as f32
                    } else {
                        0.0
                    };
                    dx == 0.0 || dy == 0.0 || (dx * dx + dy * dy) <= rad_sq
                };
                if inside {
                    self.blend_pixel(px, py, color);
                }
            }
        }
    }

    pub fn stroke_round_rect(&mut self, x: i32, y: i32, w: i32, h: i32, r: i32, color: [u8; 4]) {
        if w <= 1 || h <= 1 || color[3] == 0 {
            return;
        }
        let rad = r.max(0).min(w / 2).min(h / 2) as f32;
        let x0 = x.max(0).min(self.width as i32);
        let y0 = y.max(0).min(self.height as i32);
        let x1 = (x + w).max(0).min(self.width as i32);
        let y1 = (y + h).max(0).min(self.height as i32);
        let r_i = rad as i32;
        for py in y0..y1 {
            for px in x0..x1 {
                let in_x_edge = px == x || px == x + w - 1;
                let in_y_edge = py == y || py == y + h - 1;
                let in_corner_x = px < x + r_i || px >= x + w - r_i;
                let in_corner_y = py < y + r_i || py >= y + h - r_i;
                let draw = if in_corner_x && in_corner_y && r_i > 0 {
                    let cx = if px < x + r_i {
                        (x + r_i) as f32
                    } else {
                        (x + w - r_i - 1) as f32
                    };
                    let cy = if py < y + r_i {
                        (y + r_i) as f32
                    } else {
                        (y + h - r_i - 1) as f32
                    };
                    let d = ((px as f32 - cx).powi(2) + (py as f32 - cy).powi(2)).sqrt();
                    (d - rad).abs() <= 0.75
                } else {
                    (in_x_edge && !in_corner_y) || (in_y_edge && !in_corner_x)
                };
                if draw {
                    self.blend_pixel(px, py, color);
                }
            }
        }
    }

    pub fn draw_line(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, color: [u8; 4]) {
        let mut x = x0;
        let mut y = y0;
        let dx = (x1 - x0).abs();
        let sx = if x0 < x1 { 1 } else { -1 };
        let dy = -(y1 - y0).abs();
        let sy = if y0 < y1 { 1 } else { -1 };
        let mut err = dx + dy;
        loop {
            self.blend_pixel(x, y, color);
            if x == x1 && y == y1 {
                break;
            }
            let e2 = 2 * err;
            if e2 >= dy {
                err += dy;
                x += sx;
            }
            if e2 <= dx {
                err += dx;
                y += sy;
            }
        }
    }

    pub fn fill_diagonal_gradient(&mut self, c_start: [u8; 4], c_mid: [u8; 4], c_end: [u8; 4]) {
        let w = self.width.max(1) as f32;
        let h = self.height.max(1) as f32;
        for py in 0..self.height {
            let ny = py as f32 / h;
            for px in 0..self.width {
                let nx = px as f32 / w;
                let t = ((nx + ny) * 0.5).clamp(0.0, 1.0);
                let col = if t < 0.5 {
                    lerp_rgba(c_start, c_mid, t * 2.0)
                } else {
                    lerp_rgba(c_mid, c_end, (t - 0.5) * 2.0)
                };
                let idx = ((py * self.width + px) * 4) as usize;
                self.data[idx..idx + 4].copy_from_slice(&col);
            }
        }
    }

    pub fn fill_radial_glow(&mut self, cx: f32, cy: f32, radius: f32, color: [u8; 4]) {
        if radius <= 1.0 || color[3] == 0 {
            return;
        }
        let x0 = ((cx - radius).floor() as i32).max(0);
        let y0 = ((cy - radius).floor() as i32).max(0);
        let x1 = ((cx + radius).ceil() as i32).min(self.width as i32);
        let y1 = ((cy + radius).ceil() as i32).min(self.height as i32);
        let r2 = radius * radius;
        for py in y0..y1 {
            let dy = py as f32 - cy;
            for px in x0..x1 {
                let dx = px as f32 - cx;
                let d2 = dx * dx + dy * dy;
                if d2 < r2 {
                    let t = 1.0 - (d2.sqrt() / radius);
                    let falloff = t * t;
                    let a = (color[3] as f32 * falloff).round() as u8;
                    if a > 0 {
                        self.blend_pixel(px, py, [color[0], color[1], color[2], a]);
                    }
                }
            }
        }
    }

    pub fn draw_image_over(
        &mut self,
        src: &[u8],
        src_w: u32,
        src_h: u32,
        dst_x: i32,
        dst_y: i32,
        clear_src_first: bool,
    ) {
        if src_w == 0 || src_h == 0 || self.width == 0 || self.height == 0 {
            return;
        }
        let Some(src_expected) = (src_w as usize)
            .checked_mul(src_h as usize)
            .and_then(|px| px.checked_mul(4))
        else {
            return;
        };
        if src.len() < src_expected {
            return;
        }
        let sx_start = dst_x.saturating_neg().max(0) as u32;
        let sy_start = dst_y.saturating_neg().max(0) as u32;
        let dx_start = dst_x.max(0) as u32;
        let dy_start = dst_y.max(0) as u32;
        if sx_start >= src_w || sy_start >= src_h || dx_start >= self.width || dy_start >= self.height
        {
            return;
        }
        let copy_w = (src_w - sx_start).min(self.width - dx_start);
        let copy_h = (src_h - sy_start).min(self.height - dy_start);
        let row_bytes = (copy_w as usize) * 4;

        if clear_src_first {
            // COMP_SRC: direct row memcpy (no per-pixel blending overhead)
            for row in 0..copy_h {
                let s_off = (((sy_start + row) as usize) * (src_w as usize) + (sx_start as usize)) * 4;
                let d_off = (((dy_start + row) as usize) * (self.width as usize) + (dx_start as usize)) * 4;
                self.data[d_off..d_off + row_bytes]
                    .copy_from_slice(&src[s_off..s_off + row_bytes]);
            }
            return;
        }

        for row in 0..copy_h {
            let s_off = (((sy_start + row) as usize) * (src_w as usize) + (sx_start as usize)) * 4;
            let d_off = (((dy_start + row) as usize) * (self.width as usize) + (dx_start as usize)) * 4;
            let s_row = &src[s_off..s_off + row_bytes];
            let d_row = &mut self.data[d_off..d_off + row_bytes];

            // Fast-path: opaque rows (99%+ of VNC/RDP JPEG/PNG tiles) copy directly!
            if s_row.as_chunks::<4>().0.iter().all(|p| p[3] == 255) {
                d_row.copy_from_slice(s_row);
            } else {
                for (sp, dp) in s_row
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip(d_row.as_chunks_mut::<4>().0.iter_mut())
                {
                    let a = sp[3];
                    if a == 255 {
                        *dp = *sp;
                    } else if a > 0 {
                        let sa = a as u16;
                        let inv = 255 - sa;
                        dp[0] = ((sp[0] as u16 * sa + dp[0] as u16 * inv + 127) / 255) as u8;
                        dp[1] = ((sp[1] as u16 * sa + dp[1] as u16 * inv + 127) / 255) as u8;
                        dp[2] = ((sp[2] as u16 * sa + dp[2] as u16 * inv + 127) / 255) as u8;
                        dp[3] = ((sa * 255 + dp[3] as u16 * inv + 127) / 255).min(255) as u8;
                    }
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn blit_from(
        &mut self,
        src: &RgbaCanvas,
        src_x: i32,
        src_y: i32,
        w: i32,
        h: i32,
        dst_x: i32,
        dst_y: i32,
        clear_dst_first: bool,
    ) {
        if w <= 0 || h <= 0 || src.width == 0 || src.height == 0 || self.width == 0 || self.height == 0
        {
            return;
        }
        // Pre-clamp source & destination bounds once outside the inner loop
        let mut sx = src_x;
        let mut sy = src_y;
        let mut dx = dst_x;
        let mut dy = dst_y;
        let mut cw = w;
        let mut ch = h;

        if sx < 0 {
            dx = dx.saturating_sub(sx);
            cw = cw.saturating_add(sx);
            sx = 0;
        }
        if sy < 0 {
            dy = dy.saturating_sub(sy);
            ch = ch.saturating_add(sy);
            sy = 0;
        }
        if dx < 0 {
            sx = sx.saturating_sub(dx);
            cw = cw.saturating_add(dx);
            dx = 0;
        }
        if dy < 0 {
            sy = sy.saturating_sub(dy);
            ch = ch.saturating_add(dy);
            dy = 0;
        }
        let src_w_i = src.width.min(i32::MAX as u32) as i32;
        let src_h_i = src.height.min(i32::MAX as u32) as i32;
        let dst_w_i = self.width.min(i32::MAX as u32) as i32;
        let dst_h_i = self.height.min(i32::MAX as u32) as i32;
        cw = cw
            .min(src_w_i.saturating_sub(sx))
            .min(dst_w_i.saturating_sub(dx));
        ch = ch
            .min(src_h_i.saturating_sub(sy))
            .min(dst_h_i.saturating_sub(dy));
        if cw <= 0 || ch <= 0 {
            return;
        }

        let copy_w = cw as u32;
        let copy_h = ch as u32;
        let sx_u = sx as u32;
        let sy_u = sy as u32;
        let dx_u = dx as u32;
        let dy_u = dy as u32;
        let row_bytes = (copy_w as usize) * 4;

        if clear_dst_first {
            for row in 0..copy_h {
                let s_off = (((sy_u + row) as usize) * (src.width as usize) + (sx_u as usize)) * 4;
                let d_off = (((dy_u + row) as usize) * (self.width as usize) + (dx_u as usize)) * 4;
                self.data[d_off..d_off + row_bytes]
                    .copy_from_slice(&src.data[s_off..s_off + row_bytes]);
            }
            return;
        }

        for row in 0..copy_h {
            let s_off = (((sy_u + row) as usize) * (src.width as usize) + (sx_u as usize)) * 4;
            let d_off = (((dy_u + row) as usize) * (self.width as usize) + (dx_u as usize)) * 4;
            let s_row = &src.data[s_off..s_off + row_bytes];
            let d_row = &mut self.data[d_off..d_off + row_bytes];
            if s_row.as_chunks::<4>().0.iter().all(|p| p[3] == 255) {
                d_row.copy_from_slice(s_row);
            } else {
                for (sp, dp) in s_row
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip(d_row.as_chunks_mut::<4>().0.iter_mut())
                {
                    let a = sp[3];
                    if a == 255 {
                        *dp = *sp;
                    } else if a > 0 {
                        let sa = a as u16;
                        let inv = 255 - sa;
                        dp[0] = ((sp[0] as u16 * sa + dp[0] as u16 * inv + 127) / 255) as u8;
                        dp[1] = ((sp[1] as u16 * sa + dp[1] as u16 * inv + 127) / 255) as u8;
                        dp[2] = ((sp[2] as u16 * sa + dp[2] as u16 * inv + 127) / 255) as u8;
                        dp[3] = ((sa * 255 + dp[3] as u16 * inv + 127) / 255).min(255) as u8;
                    }
                }
            }
        }
    }

    pub fn measure_text_width(&self, text: &str, scale: i32) -> i32 {
        let s = scale.max(1);
        let chars = text.chars().count() as i32;
        if chars == 0 {
            0
        } else {
            chars * 6 * s - s
        }
    }

    pub fn draw_text(
        &mut self,
        text: &str,
        x: i32,
        y: i32,
        scale: i32,
        color: [u8; 4],
        align: TextAlign,
    ) {
        let s = scale.max(1);
        let total_w = self.measure_text_width(text, s);
        let start_x = match align {
            TextAlign::Left => x,
            TextAlign::Center => x - total_w / 2,
            TextAlign::Right => x - total_w,
        };
        let top_y = y;

        for (i, ch) in text.chars().enumerate() {
            let gx = start_x + (i as i32) * 6 * s;
            if gx + 5 * s < 0 || gx >= self.width as i32 {
                continue;
            }
            let glyph = glyph_5x7(ch);
            for (row, &bits) in glyph.iter().enumerate() {
                for col in 0..5 {
                    if (bits & (1 << (4 - col))) != 0 {
                        self.fill_rect(gx + col * s, top_y + (row as i32) * s, s, s, color);
                    }
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_text_clipped(
        &mut self,
        text: &str,
        x: i32,
        y: i32,
        scale: i32,
        color: [u8; 4],
        align: TextAlign,
        clip: (i32, i32, i32, i32),
    ) {
        let s = scale.max(1);
        let total_w = self.measure_text_width(text, s);
        let start_x = match align {
            TextAlign::Left => x,
            TextAlign::Center => x - total_w / 2,
            TextAlign::Right => x - total_w,
        };
        for (i, ch) in text.chars().enumerate() {
            let gx = start_x + (i as i32) * 6 * s;
            if gx + 5 * s < clip.0 || gx >= clip.0 + clip.2 {
                continue;
            }
            let glyph = glyph_5x7(ch);
            for (row, &bits) in glyph.iter().enumerate() {
                for col in 0..5 {
                    if (bits & (1 << (4 - col))) != 0 {
                        self.fill_rect_clipped(
                            gx + col * s,
                            y + (row as i32) * s,
                            s,
                            s,
                            color,
                            clip,
                        );
                    }
                }
            }
        }
    }
}

fn lerp_rgba(a: [u8; 4], b: [u8; 4], t: f32) -> [u8; 4] {
    let u = t.clamp(0.0, 1.0);
    [
        (a[0] as f32 + (b[0] as f32 - a[0] as f32) * u).round() as u8,
        (a[1] as f32 + (b[1] as f32 - a[1] as f32) * u).round() as u8,
        (a[2] as f32 + (b[2] as f32 - a[2] as f32) * u).round() as u8,
        (a[3] as f32 + (b[3] as f32 - a[3] as f32) * u).round() as u8,
    ]
}

/// Crisp 5x7 pixel font for ASCII + UI math/icon glyphs.
fn glyph_5x7(ch: char) -> [u8; 7] {
    match ch {
        ' ' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
        '!' => [0x04, 0x04, 0x04, 0x04, 0x04, 0x00, 0x04],
        '"' => [0x0a, 0x0a, 0x00, 0x00, 0x00, 0x00, 0x00],
        '#' => [0x0a, 0x1f, 0x0a, 0x0a, 0x1f, 0x0a, 0x00],
        '$' => [0x04, 0x0f, 0x14, 0x0e, 0x05, 0x1e, 0x04],
        '%' => [0x18, 0x19, 0x02, 0x04, 0x08, 0x13, 0x03],
        '&' => [0x0c, 0x12, 0x14, 0x08, 0x15, 0x12, 0x0d],
        '\'' => [0x04, 0x04, 0x08, 0x00, 0x00, 0x00, 0x00],
        '(' => [0x02, 0x04, 0x08, 0x08, 0x08, 0x04, 0x02],
        ')' => [0x08, 0x04, 0x02, 0x02, 0x02, 0x04, 0x08],
        '*' => [0x00, 0x04, 0x15, 0x0e, 0x15, 0x04, 0x00],
        '+' => [0x00, 0x04, 0x04, 0x1f, 0x04, 0x04, 0x00],
        ',' => [0x00, 0x00, 0x00, 0x00, 0x04, 0x04, 0x08],
        '-' | '−' => [0x00, 0x00, 0x00, 0x1f, 0x00, 0x00, 0x00],
        '.' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x06, 0x06],
        '/' => [0x01, 0x01, 0x02, 0x04, 0x08, 0x10, 0x10],
        '0' => [0x0e, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0e],
        '1' => [0x04, 0x0c, 0x04, 0x04, 0x04, 0x04, 0x0e],
        '2' => [0x0e, 0x11, 0x01, 0x06, 0x08, 0x10, 0x1f],
        '3' => [0x1f, 0x02, 0x04, 0x06, 0x01, 0x11, 0x0e],
        '4' => [0x02, 0x06, 0x0a, 0x12, 0x1f, 0x02, 0x02],
        '5' => [0x1f, 0x10, 0x1e, 0x01, 0x01, 0x11, 0x0e],
        '6' => [0x06, 0x08, 0x10, 0x1e, 0x11, 0x11, 0x0e],
        '7' => [0x1f, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        '8' => [0x0e, 0x11, 0x11, 0x0e, 0x11, 0x11, 0x0e],
        '9' => [0x0e, 0x11, 0x11, 0x0f, 0x01, 0x02, 0x0c],
        ':' => [0x00, 0x06, 0x06, 0x00, 0x06, 0x06, 0x00],
        ';' => [0x00, 0x06, 0x06, 0x00, 0x06, 0x06, 0x08],
        '<' => [0x02, 0x04, 0x08, 0x10, 0x08, 0x04, 0x02],
        '=' => [0x00, 0x00, 0x1f, 0x00, 0x1f, 0x00, 0x00],
        '>' | '›' => [0x08, 0x04, 0x02, 0x01, 0x02, 0x04, 0x08],
        '?' => [0x0e, 0x11, 0x01, 0x02, 0x04, 0x00, 0x04],
        '@' => [0x0e, 0x11, 0x17, 0x15, 0x17, 0x10, 0x0e],
        'A' => [0x0e, 0x11, 0x11, 0x1f, 0x11, 0x11, 0x11],
        'B' => [0x1e, 0x11, 0x11, 0x1e, 0x11, 0x11, 0x1e],
        'C' => [0x0e, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0e],
        'D' => [0x1c, 0x12, 0x11, 0x11, 0x11, 0x12, 0x1c],
        'E' => [0x1f, 0x10, 0x10, 0x1e, 0x10, 0x10, 0x1f],
        'F' => [0x1f, 0x10, 0x10, 0x1e, 0x10, 0x10, 0x10],
        'G' => [0x0e, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0f],
        'H' => [0x11, 0x11, 0x11, 0x1f, 0x11, 0x11, 0x11],
        'I' => [0x0e, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0e],
        'J' => [0x07, 0x02, 0x02, 0x02, 0x02, 0x12, 0x0c],
        'K' => [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11],
        'L' => [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1f],
        'M' => [0x11, 0x1b, 0x15, 0x15, 0x11, 0x11, 0x11],
        'N' => [0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11],
        'O' => [0x0e, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0e],
        'P' => [0x1e, 0x11, 0x11, 0x1e, 0x10, 0x10, 0x10],
        'Q' => [0x0e, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0d],
        'R' => [0x1e, 0x11, 0x11, 0x1e, 0x14, 0x12, 0x11],
        'S' => [0x0f, 0x10, 0x10, 0x0e, 0x01, 0x01, 0x1e],
        'T' => [0x1f, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        'U' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0e],
        'V' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x0a, 0x04],
        'W' => [0x11, 0x11, 0x11, 0x15, 0x15, 0x1b, 0x11],
        'X' => [0x11, 0x11, 0x0a, 0x04, 0x0a, 0x11, 0x11],
        'Y' => [0x11, 0x11, 0x0a, 0x04, 0x04, 0x04, 0x04],
        'Z' => [0x1f, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1f],
        '[' => [0x0e, 0x08, 0x08, 0x08, 0x08, 0x08, 0x0e],
        '\\' => [0x10, 0x10, 0x08, 0x04, 0x02, 0x01, 0x01],
        ']' => [0x0e, 0x02, 0x02, 0x02, 0x02, 0x02, 0x0e],
        '^' => [0x04, 0x0a, 0x11, 0x00, 0x00, 0x00, 0x00],
        '_' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x1f],
        '`' => [0x08, 0x04, 0x02, 0x00, 0x00, 0x00, 0x00],
        'a' => [0x00, 0x00, 0x0e, 0x01, 0x0f, 0x11, 0x0f],
        'b' => [0x10, 0x10, 0x16, 0x19, 0x11, 0x11, 0x1e],
        'c' => [0x00, 0x00, 0x0e, 0x10, 0x10, 0x11, 0x0e],
        'd' => [0x01, 0x01, 0x0d, 0x13, 0x11, 0x11, 0x0f],
        'e' => [0x00, 0x00, 0x0e, 0x11, 0x1f, 0x10, 0x0e],
        'f' => [0x06, 0x09, 0x08, 0x1c, 0x08, 0x08, 0x08],
        'g' => [0x00, 0x00, 0x0f, 0x11, 0x0f, 0x01, 0x0e],
        'h' => [0x10, 0x10, 0x16, 0x19, 0x11, 0x11, 0x11],
        'i' => [0x04, 0x00, 0x0c, 0x04, 0x04, 0x04, 0x0e],
        'j' => [0x02, 0x00, 0x06, 0x02, 0x02, 0x12, 0x0c],
        'k' => [0x10, 0x10, 0x12, 0x14, 0x18, 0x14, 0x12],
        'l' => [0x0c, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0e],
        'm' => [0x00, 0x00, 0x1a, 0x15, 0x15, 0x11, 0x11],
        'n' => [0x00, 0x00, 0x16, 0x19, 0x11, 0x11, 0x11],
        'o' => [0x00, 0x00, 0x0e, 0x11, 0x11, 0x11, 0x0e],
        'p' => [0x00, 0x00, 0x1e, 0x11, 0x1e, 0x10, 0x10],
        'q' => [0x00, 0x00, 0x0d, 0x13, 0x0f, 0x01, 0x01],
        'r' => [0x00, 0x00, 0x16, 0x19, 0x10, 0x10, 0x10],
        's' => [0x00, 0x00, 0x0f, 0x10, 0x0e, 0x01, 0x1e],
        't' => [0x08, 0x08, 0x1c, 0x08, 0x08, 0x09, 0x06],
        'u' => [0x00, 0x00, 0x11, 0x11, 0x11, 0x13, 0x0d],
        'v' => [0x00, 0x00, 0x11, 0x11, 0x11, 0x0a, 0x04],
        'w' => [0x00, 0x00, 0x11, 0x11, 0x15, 0x15, 0x0a],
        'x' => [0x00, 0x00, 0x11, 0x0a, 0x04, 0x0a, 0x11],
        'y' => [0x00, 0x00, 0x11, 0x11, 0x0f, 0x01, 0x0e],
        'z' => [0x00, 0x00, 0x1f, 0x02, 0x04, 0x08, 0x1f],
        '{' => [0x02, 0x04, 0x04, 0x08, 0x04, 0x04, 0x02],
        '|' => [0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        '}' => [0x08, 0x04, 0x04, 0x02, 0x04, 0x04, 0x08],
        '~' => [0x00, 0x00, 0x08, 0x15, 0x02, 0x00, 0x00],
        '•' => [0x00, 0x00, 0x0e, 0x0e, 0x0e, 0x00, 0x00],
        '×' => [0x00, 0x11, 0x0a, 0x04, 0x0a, 0x11, 0x00],
        '÷' => [0x00, 0x04, 0x00, 0x1f, 0x00, 0x04, 0x00],
        '±' => [0x04, 0x04, 0x1f, 0x04, 0x04, 0x00, 0x1f],
        '█' => [0x1f, 0x1f, 0x1f, 0x1f, 0x1f, 0x1f, 0x1f],
        '⊞' => [0x1f, 0x15, 0x15, 0x1f, 0x15, 0x15, 0x1f],
        '←' => [0x00, 0x04, 0x08, 0x1f, 0x08, 0x04, 0x00],
        '→' => [0x00, 0x04, 0x02, 0x1f, 0x02, 0x04, 0x00],
        '—' => [0x00, 0x00, 0x00, 0x1f, 0x00, 0x00, 0x00],
        _ => [0x0e, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0e],
    }
}
