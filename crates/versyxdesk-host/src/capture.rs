use std::time::Instant;
use versyxdesk_core::desktop::native_proto::{
    MoveRect, NativeFrameUpdate, TileEncodeScratch, encode_dirty_tile_from_bgra_with_scratch,
};
use versyxdesk_core::types::MonitorInfo;

#[cfg(target_os = "windows")]
use windows::Win32::Foundation::{HMODULE, RECT};
#[cfg(target_os = "windows")]
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
#[cfg(target_os = "windows")]
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BOX, D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ,
    D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
};
#[cfg(target_os = "windows")]
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
#[cfg(target_os = "windows")]
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_MORE_DATA, DXGI_ERROR_NOT_FOUND,
    DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO, DXGI_OUTDUPL_MOVE_RECT, IDXGIAdapter,
    IDXGIFactory1, IDXGIOutput1, IDXGIOutputDuplication, IDXGIResource,
};
#[cfg(target_os = "windows")]
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleBitmap,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits,
    HBITMAP, HDC, HGDIOBJ, ReleaseDC, SRCCOPY, SelectObject,
};
#[cfg(target_os = "windows")]
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN,
};
#[cfg(target_os = "windows")]
use windows::core::Interface;

#[derive(Debug, Clone)]
pub struct EnumeratedMonitor {
    pub info: MonitorInfo,
    pub adapter_index: u32,
    pub output_index: u32,
}

#[derive(Debug)]
pub enum CaptureError {
    ReinitRequired(String),
    FallbackToGdi(String),
}

impl std::fmt::Display for CaptureError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CaptureError::ReinitRequired(s) => write!(f, "Capture reinit required: {s}"),
            CaptureError::FallbackToGdi(s) => write!(f, "Switching to GDI capture: {s}"),
        }
    }
}

/// Enumerates all desktop-attached Windows monitors via DXGI (with system-metrics fallback).
pub fn enumerate_monitors() -> Vec<EnumeratedMonitor> {
    #[cfg(target_os = "windows")]
    {
        let mut monitors = Vec::new();
        if let Ok(factory) = unsafe { CreateDXGIFactory1::<IDXGIFactory1>() } {
            let mut adapter_idx = 0u32;
            loop {
                let adapter = match unsafe { factory.EnumAdapters1(adapter_idx) } {
                    Ok(a) => a,
                    Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break,
                    Err(_) => break,
                };
                let mut output_idx = 0u32;
                loop {
                    let output = match unsafe { adapter.EnumOutputs(output_idx) } {
                        Ok(o) => o,
                        Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break,
                        Err(_) => break,
                    };
                    if let Ok(desc) = unsafe { output.GetDesc() }
                        && desc.AttachedToDesktop.as_bool()
                    {
                        let r = desc.DesktopCoordinates;
                        let w = (r.right - r.left).max(1) as u32;
                        let h = (r.bottom - r.top).max(1) as u32;
                        let primary = r.left == 0 && r.top == 0;
                        let display_num = monitors.len() + 1;
                        let name = if primary {
                            format!("Display {display_num} (Primary)")
                        } else {
                            format!("Display {display_num}")
                        };
                        monitors.push(EnumeratedMonitor {
                            info: MonitorInfo {
                                index: monitors.len() as u32,
                                name,
                                width: w,
                                height: h,
                                x: r.left,
                                y: r.top,
                                primary,
                            },
                            adapter_index: adapter_idx,
                            output_index: output_idx,
                        });
                    }
                    output_idx += 1;
                }
                adapter_idx += 1;
            }
        }

        // Sort primary monitor first and re-index cleanly 0..N
        monitors.sort_by_key(|m| (!m.info.primary, m.info.x, m.info.y));
        for (i, m) in monitors.iter_mut().enumerate() {
            m.info.index = i as u32;
            m.info.name = if m.info.primary {
                format!("Display {} (Primary)", i + 1)
            } else {
                format!("Display {}", i + 1)
            };
        }

        if !monitors.is_empty() {
            return monitors;
        }

        let w = unsafe { GetSystemMetrics(SM_CXSCREEN) }.max(1) as u32;
        let h = unsafe { GetSystemMetrics(SM_CYSCREEN) }.max(1) as u32;
        vec![EnumeratedMonitor {
            info: MonitorInfo {
                index: 0,
                name: "Display 1 (Primary)".into(),
                width: w,
                height: h,
                x: 0,
                y: 0,
                primary: true,
            },
            adapter_index: 0,
            output_index: 0,
        }]
    }

    #[cfg(not(target_os = "windows"))]
    {
        vec![EnumeratedMonitor {
            info: MonitorInfo {
                index: 0,
                name: "Display 1 (Primary)".into(),
                width: 1280,
                height: 720,
                x: 0,
                y: 0,
                primary: true,
            },
            adapter_index: 0,
            output_index: 0,
        }]
    }
}

pub enum DesktopCapturer {
    #[cfg(target_os = "windows")]
    Dxgi(DxgiCapturer),
    Gdi(GdiCapturer),
}

impl DesktopCapturer {
    pub fn open(target: &EnumeratedMonitor) -> Self {
        Self::open_inner(target, true)
    }

    pub fn open_gdi(target: &EnumeratedMonitor) -> Self {
        DesktopCapturer::Gdi(GdiCapturer::new(target.info.clone()))
    }

    pub fn open_quiet(target: &EnumeratedMonitor) -> Self {
        Self::open_inner(target, false)
    }

    fn open_inner(target: &EnumeratedMonitor, log_events: bool) -> Self {
        #[cfg(target_os = "windows")]
        {
            match DxgiCapturer::new(target) {
                Ok(dxgi) => {
                    if log_events {
                        tracing::info!(
                            "DXGI Desktop Duplication active on {} ({}×{})",
                            target.info.name,
                            target.info.width,
                            target.info.height
                        );
                    }
                    return DesktopCapturer::Dxgi(dxgi);
                }
                Err(err) => {
                    if log_events {
                        tracing::warn!(
                            "DXGI Desktop Duplication unavailable on {} ({err}); using GDI BitBlt fallback",
                            target.info.name
                        );
                    }
                }
            }
        }
        DesktopCapturer::Gdi(GdiCapturer::new(target.info.clone()))
    }

    pub fn backend_name(&self) -> &'static str {
        match self {
            #[cfg(target_os = "windows")]
            DesktopCapturer::Dxgi(_) => "DXGI",
            DesktopCapturer::Gdi(_) => "GDI",
        }
    }

    pub fn capture_frame(
        &mut self,
        seq: u64,
        timeout_ms: u32,
        quality: u8,
        force_keyframe: bool,
    ) -> Result<Option<(NativeFrameUpdate, bool)>, CaptureError> {
        match self {
            #[cfg(target_os = "windows")]
            DesktopCapturer::Dxgi(d) => d.capture_frame(seq, timeout_ms, quality, force_keyframe),
            DesktopCapturer::Gdi(g) => g.capture_frame(seq, timeout_ms, quality, force_keyframe),
        }
    }
}

#[cfg(target_os = "windows")]
struct FrameReleaseGuard<'a>(&'a IDXGIOutputDuplication);

#[cfg(target_os = "windows")]
impl Drop for FrameReleaseGuard<'_> {
    fn drop(&mut self) {
        unsafe {
            let _ = self.0.ReleaseFrame();
        }
    }
}

#[cfg(target_os = "windows")]
struct StagingUnmapGuard<'a> {
    ctx: &'a ID3D11DeviceContext,
    tex: &'a ID3D11Texture2D,
}

#[cfg(target_os = "windows")]
impl Drop for StagingUnmapGuard<'_> {
    fn drop(&mut self) {
        unsafe {
            self.ctx.Unmap(self.tex, 0);
        }
    }
}

/// Coalesces overlapping and near-adjacent dirty rectangles, and greedily merges minimum-overhead
/// pairs if more than `max_rects` remain (avoids collapsing opposite corners into a 4K full frame).
fn coalesce_dirty_rects(
    mut rects: Vec<(u32, u32, u32, u32)>,
    max_rects: usize,
    screen_w: u32,
    screen_h: u32,
) -> Vec<(u32, u32, u32, u32)> {
    rects.retain(|&(x, y, rw, rh)| rw > 0 && rh > 0 && x < screen_w && y < screen_h);
    if rects.len() <= 1 {
        return rects;
    }

    // Pass 1: merge overlapping or near-adjacent rects (within 16 px) if bbox waste is small
    const MARGIN: u32 = 16;
    let mut merged = true;
    while merged && rects.len() > 1 {
        merged = false;
        'outer: for i in 0..rects.len() {
            let (ax, ay, aw, ah) = rects[i];
            let ax2 = ax.saturating_add(aw);
            let ay2 = ay.saturating_add(ah);
            let area_a = (aw as u64) * (ah as u64);
            for (j, &(bx, by, bw, bh)) in rects.iter().enumerate().skip(i + 1) {
                let bx2 = bx.saturating_add(bw);
                let by2 = by.saturating_add(bh);
                let near_x = ax <= bx2.saturating_add(MARGIN) && bx <= ax2.saturating_add(MARGIN);
                let near_y = ay <= by2.saturating_add(MARGIN) && by <= ay2.saturating_add(MARGIN);
                if !near_x || !near_y {
                    continue;
                }
                let ux = ax.min(bx);
                let uy = ay.min(by);
                let ux2 = ax2.max(bx2).min(screen_w);
                let uy2 = ay2.max(by2).min(screen_h);
                let uw = ux2.saturating_sub(ux);
                let uh = uy2.saturating_sub(uy);
                let union_area = (uw as u64) * (uh as u64);
                let sum_area = area_a + (bw as u64) * (bh as u64);
                if union_area <= sum_area + (sum_area / 4) + 1024 {
                    rects[i] = (ux, uy, uw, uh);
                    rects.swap_remove(j);
                    merged = true;
                    break 'outer;
                }
            }
        }
    }

    // Pass 2: if still > max_rects, greedily merge the pair adding the least extra area
    while rects.len() > max_rects {
        let mut best_pair = (0usize, 1usize);
        let mut best_waste = u64::MAX;
        let mut best_union = (0u32, 0u32, 0u32, 0u32);
        for i in 0..rects.len() {
            let (ax, ay, aw, ah) = rects[i];
            let ax2 = ax.saturating_add(aw);
            let ay2 = ay.saturating_add(ah);
            let area_a = (aw as u64) * (ah as u64);
            for (j, &(bx, by, bw, bh)) in rects.iter().enumerate().skip(i + 1) {
                let bx2 = bx.saturating_add(bw);
                let by2 = by.saturating_add(bh);
                let ux = ax.min(bx);
                let uy = ay.min(by);
                let ux2 = ax2.max(bx2).min(screen_w);
                let uy2 = ay2.max(by2).min(screen_h);
                let uw = ux2.saturating_sub(ux);
                let uh = uy2.saturating_sub(uy);
                let union_area = (uw as u64) * (uh as u64);
                let waste = union_area.saturating_sub(area_a + (bw as u64) * (bh as u64));
                if waste < best_waste {
                    best_waste = waste;
                    best_pair = (i, j);
                    best_union = (ux, uy, uw, uh);
                }
            }
        }
        rects[best_pair.0] = best_union;
        rects.swap_remove(best_pair.1);
    }

    rects
}

#[cfg(target_os = "windows")]
pub struct DxgiCapturer {
    pub monitor: MonitorInfo,
    _device: ID3D11Device,
    context: ID3D11DeviceContext,
    duplication: IDXGIOutputDuplication,
    staging: ID3D11Texture2D,
    move_buf: Vec<DXGI_OUTDUPL_MOVE_RECT>,
    dirty_buf: Vec<RECT>,
    encode_scratch: TileEncodeScratch,
    has_captured_once: bool,
    need_keyframe: bool,
    empty_present_skips: u32,
}

#[cfg(target_os = "windows")]
impl DxgiCapturer {
    pub fn new(target: &EnumeratedMonitor) -> Result<Self, String> {
        unsafe {
            let factory = CreateDXGIFactory1::<IDXGIFactory1>()
                .map_err(|e| format!("CreateDXGIFactory1 failed: {e}"))?;
            let adapter = factory
                .EnumAdapters1(target.adapter_index)
                .map_err(|e| format!("EnumAdapters1({}) failed: {e}", target.adapter_index))?;
            let output = adapter
                .EnumOutputs(target.output_index)
                .map_err(|e| format!("EnumOutputs({}) failed: {e}", target.output_index))?;
            let output1: IDXGIOutput1 = output
                .cast()
                .map_err(|e| format!("QI IDXGIOutput1 failed: {e}"))?;
            let adapter_base: IDXGIAdapter = adapter
                .cast()
                .map_err(|e| format!("QI IDXGIAdapter failed: {e}"))?;

            let mut device_opt: Option<ID3D11Device> = None;
            let mut context_opt: Option<ID3D11DeviceContext> = None;
            D3D11CreateDevice(
                Some(&adapter_base),
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device_opt),
                None,
                Some(&mut context_opt),
            )
            .map_err(|e| format!("D3D11CreateDevice failed: {e}"))?;

            let device = device_opt.ok_or("D3D11CreateDevice returned null device")?;
            let context = context_opt.ok_or("D3D11CreateDevice returned null context")?;

            let duplication = output1
                .DuplicateOutput(&device)
                .map_err(|e| format!("DuplicateOutput failed: {e}"))?;

            let desc = D3D11_TEXTURE2D_DESC {
                Width: target.info.width,
                Height: target.info.height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
            };
            let mut staging_opt: Option<ID3D11Texture2D> = None;
            device
                .CreateTexture2D(&desc, None, Some(&mut staging_opt))
                .map_err(|e| format!("CreateTexture2D staging failed: {e}"))?;
            let staging = staging_opt.ok_or("CreateTexture2D returned null staging texture")?;

            Ok(Self {
                monitor: target.info.clone(),
                _device: device,
                context,
                duplication,
                staging,
                move_buf: Vec::with_capacity(16),
                dirty_buf: Vec::with_capacity(64),
                encode_scratch: TileEncodeScratch::default(),
                has_captured_once: false,
                need_keyframe: true,
                empty_present_skips: 0,
            })
        }
    }

    pub fn capture_frame(
        &mut self,
        seq: u64,
        timeout_ms: u32,
        quality: u8,
        force_keyframe: bool,
    ) -> Result<Option<(NativeFrameUpdate, bool)>, CaptureError> {
        let mut frame_info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut desktop_resource: Option<IDXGIResource> = None;

        let acq = unsafe {
            self.duplication
                .AcquireNextFrame(timeout_ms, &mut frame_info, &mut desktop_resource)
        };

        if let Err(err) = acq {
            if err.code() == DXGI_ERROR_WAIT_TIMEOUT {
                // If we need an initial or requested keyframe on a completely static desktop, grab
                // a one-shot GDI snapshot so the client never waits on a black screen.
                if (force_keyframe || !self.has_captured_once)
                    && let Ok(bgra) = capture_gdi_bgra(&self.monitor)
                {
                    let w = self.monitor.width;
                    let h = self.monitor.height;
                    let Some(tile) = encode_dirty_tile_from_bgra_with_scratch(
                        &bgra,
                        (w as usize) * 4,
                        w,
                        h,
                        0,
                        0,
                        w,
                        h,
                        quality,
                        &mut self.encode_scratch,
                    ) else {
                        return Ok(None);
                    };
                    self.has_captured_once = true;
                    self.need_keyframe = false;
                    return Ok(Some((
                        NativeFrameUpdate {
                            seq,
                            width: w,
                            height: h,
                            monitor_index: self.monitor.index,
                            moves: Vec::new(),
                            tiles: vec![tile],
                        },
                        true,
                    )));
                }
                return Ok(None);
            }
            if err.code() == DXGI_ERROR_ACCESS_LOST {
                return Err(CaptureError::ReinitRequired("DXGI_ERROR_ACCESS_LOST".into()));
            }
            return Err(CaptureError::ReinitRequired(format!(
                "AcquireNextFrame failed: {err}"
            )));
        }

        let _release_guard = FrameReleaseGuard(&self.duplication);
        let Some(resource) = desktop_resource else {
            return Ok(None);
        };

        let mut send_keyframe = force_keyframe || self.need_keyframe || !self.has_captured_once;

        // Collect DXGI GPU move & dirty metadata (handling DXGI_ERROR_MORE_DATA with retry)
        let mut move_rects: Vec<MoveRect> = Vec::new();
        let mut dirty_rects: Vec<(u32, u32, u32, u32)> = Vec::new();
        let w = self.monitor.width;
        let h = self.monitor.height;

        if !send_keyframe && frame_info.TotalMetadataBufferSize > 0 {
            let mut move_bytes = 0u32;
            let move_item_sz = std::mem::size_of::<DXGI_OUTDUPL_MOVE_RECT>();
            let move_cap = (frame_info.TotalMetadataBufferSize as usize / move_item_sz).max(1);
            if self.move_buf.len() < move_cap {
                self.move_buf
                    .resize(move_cap, DXGI_OUTDUPL_MOVE_RECT::default());
            }
            let mut move_res = unsafe {
                self.duplication.GetFrameMoveRects(
                    (self.move_buf.len() * move_item_sz) as u32,
                    self.move_buf.as_mut_ptr(),
                    &mut move_bytes,
                )
            };
            if let Err(ref e) = move_res
                && e.code() == DXGI_ERROR_MORE_DATA
                && move_bytes > 0
            {
                let needed = (move_bytes as usize).div_ceil(move_item_sz);
                self.move_buf
                    .resize(needed, DXGI_OUTDUPL_MOVE_RECT::default());
                move_res = unsafe {
                    self.duplication.GetFrameMoveRects(
                        (self.move_buf.len() * move_item_sz) as u32,
                        self.move_buf.as_mut_ptr(),
                        &mut move_bytes,
                    )
                };
            }
            if move_res.is_ok() {
                let count = (move_bytes as usize) / move_item_sz;
                for mr in &self.move_buf[..count.min(self.move_buf.len())] {
                    let dst_x = mr.DestinationRect.left.max(0);
                    let dst_y = mr.DestinationRect.top.max(0);
                    let dst_r = mr.DestinationRect.right.clamp(0, w as i32);
                    let dst_b = mr.DestinationRect.bottom.clamp(0, h as i32);
                    let rw = dst_r.saturating_sub(dst_x).max(0) as u32;
                    let rh = dst_b.saturating_sub(dst_y).max(0) as u32;
                    let src_x = mr.SourcePoint.x.max(0);
                    let src_y = mr.SourcePoint.y.max(0);
                    if rw > 0
                        && rh > 0
                        && (src_x as u32).saturating_add(rw) <= w
                        && (src_y as u32).saturating_add(rh) <= h
                    {
                        move_rects.push(MoveRect {
                            src_x,
                            src_y,
                            dst_x,
                            dst_y,
                            w: rw,
                            h: rh,
                        });
                    }
                }
            } else {
                // Incomplete move metadata invalidates incremental diff — safely promote to keyframe
                send_keyframe = true;
            }

            if !send_keyframe {
                let mut dirty_bytes = 0u32;
                let dirty_item_sz = std::mem::size_of::<RECT>();
                let dirty_cap =
                    (frame_info.TotalMetadataBufferSize as usize / dirty_item_sz).max(1);
                if self.dirty_buf.len() < dirty_cap {
                    self.dirty_buf.resize(dirty_cap, RECT::default());
                }
                let mut dirty_res = unsafe {
                    self.duplication.GetFrameDirtyRects(
                        (self.dirty_buf.len() * dirty_item_sz) as u32,
                        self.dirty_buf.as_mut_ptr(),
                        &mut dirty_bytes,
                    )
                };
                if let Err(ref e) = dirty_res
                    && e.code() == DXGI_ERROR_MORE_DATA
                    && dirty_bytes > 0
                {
                    let needed = (dirty_bytes as usize).div_ceil(dirty_item_sz);
                    self.dirty_buf.resize(needed, RECT::default());
                    dirty_res = unsafe {
                        self.duplication.GetFrameDirtyRects(
                            (self.dirty_buf.len() * dirty_item_sz) as u32,
                            self.dirty_buf.as_mut_ptr(),
                            &mut dirty_bytes,
                        )
                    };
                }
                if dirty_res.is_ok() {
                    let count = (dirty_bytes as usize) / dirty_item_sz;
                    for r in &self.dirty_buf[..count.min(self.dirty_buf.len())] {
                        let x = r.left.clamp(0, w as i32) as u32;
                        let y = r.top.clamp(0, h as i32) as u32;
                        let right = r.right.clamp(0, w as i32) as u32;
                        let bottom = r.bottom.clamp(0, h as i32) as u32;
                        let rw = right.saturating_sub(x);
                        let rh = bottom.saturating_sub(y);
                        if rw > 0 && rh > 0 {
                            dirty_rects.push((x, y, rw, rh));
                        }
                    }
                } else {
                    send_keyframe = true;
                }
            }

            if send_keyframe {
                move_rects.clear();
                dirty_rects.clear();
            }
        }

        // Skip pure cursor-shape/position updates or empty-rect presents when no desktop pixels changed!
        // Also skip uninitialized initial DXGI frames where LastPresentTime == 0 so we don't transmit an all-black frame.
        if !send_keyframe
            && dirty_rects.is_empty()
            && move_rects.is_empty()
            && (frame_info.LastPresentTime == 0
                || frame_info.AccumulatedFrames == 0
                || frame_info.TotalMetadataBufferSize > 0)
        {
            return Ok(None);
        }

        if frame_info.LastPresentTime == 0
            && dirty_rects.is_empty()
            && move_rects.is_empty()
            && !self.has_captured_once
        {
            drop(_release_guard);
            self.empty_present_skips = self.empty_present_skips.saturating_add(1);
            if self.empty_present_skips >= 3
                && let Ok(bgra) = capture_gdi_bgra(&self.monitor)
                && let Some(tile) = encode_dirty_tile_from_bgra_with_scratch(
                    &bgra,
                    (w as usize) * 4,
                    w,
                    h,
                    0,
                    0,
                    w,
                    h,
                    quality,
                    &mut self.encode_scratch,
                )
            {
                self.has_captured_once = true;
                // Keep need_keyframe=true so the first real DXGI Present refreshes cleanly
                return Ok(Some((
                    NativeFrameUpdate {
                        seq,
                        width: w,
                        height: h,
                        monitor_index: self.monitor.index,
                        moves: Vec::new(),
                        tiles: vec![tile],
                    },
                    true,
                )));
            }
            return Ok(None);
        }

        // Fast-path: pure GPU move-rect frame (e.g. smooth scrolling) requires ZERO GPU->CPU readback!
        if !send_keyframe && dirty_rects.is_empty() && !move_rects.is_empty() {
            self.has_captured_once = true;
            self.need_keyframe = false;
            return Ok(Some((
                NativeFrameUpdate {
                    seq,
                    width: w,
                    height: h,
                    monitor_index: self.monitor.index,
                    moves: move_rects,
                    tiles: Vec::new(),
                },
                false,
            )));
        }

        let desktop_tex: ID3D11Texture2D = resource
            .cast()
            .map_err(|e| CaptureError::ReinitRequired(format!("Cast ID3D11Texture2D failed: {e}")))?;

        let mut tex_desc = D3D11_TEXTURE2D_DESC::default();
        unsafe {
            desktop_tex.GetDesc(&mut tex_desc);
        }
        if tex_desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM {
            return Err(CaptureError::FallbackToGdi(format!(
                "DXGI output surface format {:?} is non-BGRA8 (e.g. HDR); using tone-mapped GDI capture",
                tex_desc.Format
            )));
        }
        if tex_desc.Width != w || tex_desc.Height != h {
            return Err(CaptureError::ReinitRequired(format!(
                "DXGI desktop size changed ({}×{} -> {}×{})",
                w, h, tex_desc.Width, tex_desc.Height
            )));
        }

        // Coalesce dirty rectangles BEFORE GPU readback so we can use partial CopySubresourceRegion!
        let screen_area = (w as u64).saturating_mul(h as u64).max(1);
        let rects_to_encode: Vec<(u32, u32, u32, u32)> = if send_keyframe || dirty_rects.is_empty() {
            vec![(0, 0, w, h)]
        } else {
            let coalesced = coalesce_dirty_rects(dirty_rects, 24, w, h);
            let total_dirty_area: u64 = coalesced
                .iter()
                .map(|&(_, _, rw, rh)| (rw as u64) * (rh as u64))
                .sum();
            if total_dirty_area * 100 / screen_area >= 70 {
                vec![(0, 0, w, h)]
            } else {
                coalesced
            }
        };

        let copy_area: u64 = rects_to_encode
            .iter()
            .map(|&(_, _, rw, rh)| (rw as u64) * (rh as u64))
            .sum();
        let use_partial_copy = !send_keyframe
            && rects_to_encode.len() <= 24
            && copy_area * 100 / screen_area < 30;

        unsafe {
            if use_partial_copy {
                for &(rx, ry, rw, rh) in &rects_to_encode {
                    let src_box = D3D11_BOX {
                        left: rx,
                        top: ry,
                        front: 0,
                        right: rx + rw,
                        bottom: ry + rh,
                        back: 1,
                    };
                    self.context.CopySubresourceRegion(
                        &self.staging,
                        0,
                        rx,
                        ry,
                        0,
                        &desktop_tex,
                        0,
                        Some(&src_box),
                    );
                }
            } else {
                self.context.CopyResource(&self.staging, &desktop_tex);
            }
        }

        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            self.context
                .Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .map_err(|e| CaptureError::ReinitRequired(format!("Staging Map failed: {e}")))?;
        }
        let _unmap_guard = StagingUnmapGuard {
            ctx: &self.context,
            tex: &self.staging,
        };

        let row_pitch = mapped.RowPitch as usize;
        let compact_stride = (w as usize) * 4;
        if mapped.pData.is_null() || row_pitch < compact_stride {
            return Err(CaptureError::ReinitRequired(format!(
                "Invalid DXGI staging map (null={}, pitch={}, stride={})",
                mapped.pData.is_null(),
                row_pitch,
                compact_stride
            )));
        }
        let Some(total_mapped) = row_pitch.checked_mul(h as usize) else {
            return Err(CaptureError::ReinitRequired(
                "DXGI mapped buffer size overflow".into(),
            ));
        };
        let bgra_slice =
            unsafe { std::slice::from_raw_parts(mapped.pData as *const u8, total_mapped) };

        self.has_captured_once = true;
        self.need_keyframe = false;

        if send_keyframe {
            let Some(tile) = encode_dirty_tile_from_bgra_with_scratch(
                bgra_slice,
                row_pitch,
                w,
                h,
                0,
                0,
                w,
                h,
                quality,
                &mut self.encode_scratch,
            ) else {
                return Ok(None);
            };
            return Ok(Some((
                NativeFrameUpdate {
                    seq,
                    width: w,
                    height: h,
                    monitor_index: self.monitor.index,
                    moves: Vec::new(),
                    tiles: vec![tile],
                },
                true,
            )));
        }

        let mut dirty_tiles = Vec::with_capacity(rects_to_encode.len());
        for (rx, ry, rw, rh) in rects_to_encode {
            if rw == 0 || rh == 0 {
                continue;
            }
            if let Some(tile) = encode_dirty_tile_from_bgra_with_scratch(
                bgra_slice,
                row_pitch,
                w,
                h,
                rx,
                ry,
                rw,
                rh,
                quality,
                &mut self.encode_scratch,
            ) {
                dirty_tiles.push(tile);
            }
        }

        if move_rects.is_empty() && dirty_tiles.is_empty() {
            return Ok(None);
        }

        Ok(Some((
            NativeFrameUpdate {
                seq,
                width: w,
                height: h,
                monitor_index: self.monitor.index,
                moves: move_rects,
                tiles: dirty_tiles,
            },
            false,
        )))
    }
}

#[cfg(target_os = "windows")]
struct PersistentGdiSurface {
    width: u32,
    height: u32,
    mem_dc: HDC,
    bitmap: HBITMAP,
    old_obj: HGDIOBJ,
    bits_ptr: *mut u8,
    byte_len: usize,
}

#[cfg(target_os = "windows")]
impl PersistentGdiSurface {
    fn new(width: u32, height: u32) -> Result<Self, String> {
        let w = width.clamp(1, 7680);
        let h = height.clamp(1, 4320);
        let byte_len = (w as usize)
            .checked_mul(h as usize)
            .and_then(|px| px.checked_mul(4))
            .ok_or_else(|| "GDI surface dimensions overflow".to_string())?;
        unsafe {
            let screen_dc = GetDC(None);
            if screen_dc.is_invalid() {
                return Err("GetDC(NULL) failed".into());
            }
            let mem_dc = CreateCompatibleDC(Some(screen_dc));
            if mem_dc.is_invalid() {
                let _ = ReleaseDC(None, screen_dc);
                return Err("CreateCompatibleDC failed".into());
            }
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w as i32,
                    biHeight: -(h as i32), // top-down 32bpp BGRA DIBSection
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits_void: *mut std::ffi::c_void = std::ptr::null_mut();
            let bitmap = match CreateDIBSection(
                Some(screen_dc),
                &bmi,
                DIB_RGB_COLORS,
                &mut bits_void,
                None,
                0,
            ) {
                Ok(bmp) if !bmp.is_invalid() && !bits_void.is_null() => bmp,
                Ok(bmp) => {
                    if !bmp.is_invalid() {
                        let _ = DeleteObject(bmp.into());
                    }
                    let _ = DeleteDC(mem_dc);
                    let _ = ReleaseDC(None, screen_dc);
                    return Err("CreateDIBSection returned null surface".into());
                }
                Err(e) => {
                    let _ = DeleteDC(mem_dc);
                    let _ = ReleaseDC(None, screen_dc);
                    return Err(format!("CreateDIBSection failed: {e}"));
                }
            };
            let old_obj = SelectObject(mem_dc, bitmap.into());
            let _ = ReleaseDC(None, screen_dc);
            Ok(Self {
                width: w,
                height: h,
                mem_dc,
                bitmap,
                old_obj,
                bits_ptr: bits_void as *mut u8,
                byte_len,
            })
        }
    }

    fn capture(&mut self, mon_x: i32, mon_y: i32) -> Result<&[u8], String> {
        unsafe {
            let screen_dc = GetDC(None);
            if screen_dc.is_invalid() {
                return Err("GetDC(NULL) failed".into());
            }
            let w = self.width as i32;
            let h = self.height as i32;
            let blt_res = BitBlt(
                self.mem_dc,
                0,
                0,
                w,
                h,
                Some(screen_dc),
                mon_x,
                mon_y,
                SRCCOPY | CAPTUREBLT,
            )
            .or_else(|_| {
                BitBlt(
                    self.mem_dc,
                    0,
                    0,
                    w,
                    h,
                    Some(screen_dc),
                    mon_x,
                    mon_y,
                    SRCCOPY,
                )
            });
            let _ = ReleaseDC(None, screen_dc);
            if blt_res.is_err() {
                return Err("GDI BitBlt capture failed".into());
            }
            Ok(std::slice::from_raw_parts(self.bits_ptr, self.byte_len))
        }
    }
}

#[cfg(target_os = "windows")]
impl Drop for PersistentGdiSurface {
    fn drop(&mut self) {
        unsafe {
            let _ = SelectObject(self.mem_dc, self.old_obj);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.mem_dc);
        }
    }
}

pub struct GdiCapturer {
    pub monitor: MonitorInfo,
    #[cfg(target_os = "windows")]
    surface: Option<PersistentGdiSurface>,
    prev_bgra: Vec<u8>,
    encode_scratch: TileEncodeScratch,
    last_capture: Option<Instant>,
}

impl GdiCapturer {
    pub fn new(monitor: MonitorInfo) -> Self {
        Self {
            monitor,
            #[cfg(target_os = "windows")]
            surface: None,
            prev_bgra: Vec::new(),
            encode_scratch: TileEncodeScratch::default(),
            last_capture: None,
        }
    }

    pub fn capture_frame(
        &mut self,
        seq: u64,
        timeout_ms: u32,
        quality: u8,
        force_keyframe: bool,
    ) -> Result<Option<(NativeFrameUpdate, bool)>, CaptureError> {
        let min_interval = std::time::Duration::from_millis(timeout_ms.clamp(16, 100) as u64);
        if let Some(prev) = self.last_capture {
            let elapsed = prev.elapsed();
            if elapsed < min_interval && !force_keyframe {
                std::thread::sleep(min_interval - elapsed);
            }
        }
        self.last_capture = Some(Instant::now());

        let w = self.monitor.width.clamp(1, 7680);
        let h = self.monitor.height.clamp(1, 4320);
        let stride = (w as usize) * 4;

        #[cfg(target_os = "windows")]
        let bgra_guard_slice: &[u8] = {
            let need_init = self
                .surface
                .as_ref()
                .map(|s| s.width != w || s.height != h)
                .unwrap_or(true);
            if need_init {
                self.surface = Some(
                    PersistentGdiSurface::new(w, h).map_err(CaptureError::ReinitRequired)?,
                );
            }
            self.surface
                .as_mut()
                .unwrap()
                .capture(self.monitor.x, self.monitor.y)
                .map_err(CaptureError::ReinitRequired)?
        };
        #[cfg(not(target_os = "windows"))]
        let owned_fallback = capture_gdi_bgra(&self.monitor).map_err(CaptureError::ReinitRequired)?;
        #[cfg(not(target_os = "windows"))]
        let bgra_guard_slice: &[u8] = &owned_fallback;

        if force_keyframe || self.prev_bgra.len() != bgra_guard_slice.len() {
            let Some(tile) = encode_dirty_tile_from_bgra_with_scratch(
                bgra_guard_slice,
                stride,
                w,
                h,
                0,
                0,
                w,
                h,
                quality,
                &mut self.encode_scratch,
            ) else {
                return Ok(None);
            };
            self.prev_bgra.resize(bgra_guard_slice.len(), 0);
            self.prev_bgra.copy_from_slice(bgra_guard_slice);
            return Ok(Some((
                NativeFrameUpdate {
                    seq,
                    width: w,
                    height: h,
                    monitor_index: self.monitor.index,
                    moves: Vec::new(),
                    tiles: vec![tile],
                },
                true,
            )));
        }

        // Diff in 64x64 blocks, selectively updating `prev_bgra` only for changed blocks,
        // and coalescing horizontal runs + matching vertical strips!
        const BLOCK: u32 = 64;
        let mut dirty_rects: Vec<(u32, u32, u32, u32)> = Vec::new();
        let mut by = 0u32;
        while by < h {
            let bh = BLOCK.min(h - by);
            let mut run_start: Option<u32> = None;
            let mut bx = 0u32;
            while bx < w {
                let bw = BLOCK.min(w - bx);
                let mut block_changed = false;
                for row in by..(by + bh) {
                    let off = (row as usize) * stride + (bx as usize) * 4;
                    let len = (bw as usize) * 4;
                    if bgra_guard_slice[off..off + len] != self.prev_bgra[off..off + len] {
                        block_changed = true;
                        break;
                    }
                }
                if block_changed {
                    for row in by..(by + bh) {
                        let off = (row as usize) * stride + (bx as usize) * 4;
                        let len = (bw as usize) * 4;
                        self.prev_bgra[off..off + len]
                            .copy_from_slice(&bgra_guard_slice[off..off + len]);
                    }
                    if run_start.is_none() {
                        run_start = Some(bx);
                    }
                } else if let Some(sx) = run_start.take() {
                    push_or_extend_vertical(&mut dirty_rects, sx, by, bx - sx, bh);
                }
                bx += bw;
            }
            if let Some(sx) = run_start {
                push_or_extend_vertical(&mut dirty_rects, sx, by, w - sx, bh);
            }
            by += bh;
        }

        if dirty_rects.is_empty() {
            return Ok(None);
        }

        let coalesced = coalesce_dirty_rects(dirty_rects, 24, w, h);
        let total_area: u64 = coalesced
            .iter()
            .map(|&(_, _, rw, rh)| (rw as u64) * (rh as u64))
            .sum();
        let screen_area = (w as u64).saturating_mul(h as u64).max(1);
        let rects_to_encode = if total_area * 100 / screen_area >= 65 {
            vec![(0, 0, w, h)]
        } else {
            coalesced
        };

        let mut dirty_tiles = Vec::with_capacity(rects_to_encode.len());
        for (rx, ry, rw, rh) in rects_to_encode {
            if let Some(tile) = encode_dirty_tile_from_bgra_with_scratch(
                bgra_guard_slice,
                stride,
                w,
                h,
                rx,
                ry,
                rw,
                rh,
                quality,
                &mut self.encode_scratch,
            ) {
                dirty_tiles.push(tile);
            }
        }

        if dirty_tiles.is_empty() {
            return Ok(None);
        }

        Ok(Some((
            NativeFrameUpdate {
                seq,
                width: w,
                height: h,
                monitor_index: self.monitor.index,
                moves: Vec::new(),
                tiles: dirty_tiles,
            },
            false,
        )))
    }
}

fn push_or_extend_vertical(
    rects: &mut Vec<(u32, u32, u32, u32)>,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
) {
    for r in rects.iter_mut().rev() {
        if r.0 == x && r.2 == w && r.1 + r.3 == y {
            r.3 += h;
            return;
        }
    }
    rects.push((x, y, w, h));
}

fn capture_gdi_bgra(monitor: &MonitorInfo) -> Result<Vec<u8>, String> {
    #[cfg(target_os = "windows")]
    unsafe {
        let w = monitor.width.max(1) as i32;
        let h = monitor.height.max(1) as i32;
        let screen_dc = GetDC(None);
        if screen_dc.is_invalid() {
            return Err("GetDC(NULL) failed".into());
        }
        let mem_dc = CreateCompatibleDC(Some(screen_dc));
        if mem_dc.is_invalid() {
            let _ = ReleaseDC(None, screen_dc);
            return Err("CreateCompatibleDC failed".into());
        }
        let bitmap = CreateCompatibleBitmap(screen_dc, w, h);
        if bitmap.is_invalid() {
            let _ = DeleteDC(mem_dc);
            let _ = ReleaseDC(None, screen_dc);
            return Err("CreateCompatibleBitmap failed".into());
        }
        let old = SelectObject(mem_dc, bitmap.into());
        let blt_res = BitBlt(
            mem_dc,
            0,
            0,
            w,
            h,
            Some(screen_dc),
            monitor.x,
            monitor.y,
            SRCCOPY | CAPTUREBLT,
        )
        .or_else(|_| {
            BitBlt(
                mem_dc,
                0,
                0,
                w,
                h,
                Some(screen_dc),
                monitor.x,
                monitor.y,
                SRCCOPY,
            )
        });

        let mut buf = vec![0u8; (w as usize) * (h as usize) * 4];
        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h, // top-down DIB
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let dib_lines = if blt_res.is_ok() {
            GetDIBits(
                mem_dc,
                bitmap,
                0,
                h as u32,
                Some(buf.as_mut_ptr() as *mut _),
                &mut bmi,
                DIB_RGB_COLORS,
            )
        } else {
            0
        };

        let _ = SelectObject(mem_dc, old);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(mem_dc);
        let _ = ReleaseDC(None, screen_dc);

        if blt_res.is_err() || dib_lines == 0 {
            return Err("GDI BitBlt/GetDIBits capture failed".into());
        }
        Ok(buf)
    }

    #[cfg(not(target_os = "windows"))]
    {
        let w = monitor.width.max(1) as usize;
        let h = monitor.height.max(1) as usize;
        Ok(vec![0u8; w * h * 4])
    }
}
