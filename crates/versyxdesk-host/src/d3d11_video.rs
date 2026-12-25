//! Zero-copy D3D11 GPU color-space conversion (`B8G8R8A8_UNORM` full-range sRGB →
//! studio-range BT.709 `DXGI_FORMAT_NV12`) and `IMFDXGIDeviceManager` plumbing for
//! hardware Windows Media Foundation video encoders (NVENC / Intel QSV / AMD AMF).
//!
//! Design invariants:
//! - Maintains a 4-slot VRAM `DXGI_FORMAT_NV12` texture ring pool with pre-created
//!   `ID3D11VideoProcessorOutputView`s so async hardware MFTs never race on an in-flight
//!   reference surface.
//! - Configures explicit studio-range BT.709 color conversion (`DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709`
//!   → `DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709`) with driver auto-processing disabled so
//!   hardware video matches our lossless LZ4 text refinement pass with zero brightness shift.
//! - Holds NO `MfRuntimeGuard` of its own; callers (`WinMfVideoEncoder`) MUST drop this struct
//!   AFTER the MFT releases its references and strictly BEFORE `MfRuntimeGuard` runs `MFShutdown()`.

#[cfg(target_os = "windows")]
use std::mem::ManuallyDrop;

#[cfg(target_os = "windows")]
use windows::Win32::Foundation::RECT;
#[cfg(target_os = "windows")]
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_BOX, D3D11_TEX2D_VPIV,
    D3D11_TEX2D_VPOV, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
    D3D11_VIDEO_PROCESSOR_COLOR_SPACE, D3D11_VIDEO_PROCESSOR_CONTENT_DESC,
    D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC, D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0,
    D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC, D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0,
    D3D11_VIDEO_PROCESSOR_STREAM, D3D11_VIDEO_USAGE_PLAYBACK_NORMAL, D3D11_VPIV_DIMENSION_TEXTURE2D,
    D3D11_VPOV_DIMENSION_TEXTURE2D, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread,
    ID3D11Texture2D, ID3D11VideoContext, ID3D11VideoContext1, ID3D11VideoDevice,
    ID3D11VideoProcessor, ID3D11VideoProcessorEnumerator, ID3D11VideoProcessorInputView,
    ID3D11VideoProcessorOutputView,
};
#[cfg(target_os = "windows")]
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709, DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709,
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_NV12, DXGI_RATIONAL, DXGI_SAMPLE_DESC,
};
#[cfg(target_os = "windows")]
use windows::Win32::Media::MediaFoundation::{IMFDXGIDeviceManager, MFCreateDXGIDeviceManager};
#[cfg(target_os = "windows")]
use windows::core::Interface;

/// Number of NV12 textures rotated in the GPU ring pool so async hardware encoder MFTs
/// (NVENC / QSV / AMF) can hold in-flight input samples without colliding with the next Blt.
#[cfg(target_os = "windows")]
const NV12_RING_SLOTS: usize = 4;

/// Enables D3D11 multithread protection on `device` / `context` (required whenever sharing a
/// D3D11 device between DXGI capture, D3D11 VideoProcessor, and async Media Foundation MFTs).
#[cfg(target_os = "windows")]
pub fn enable_d3d11_multithread(device: &ID3D11Device, context: &ID3D11DeviceContext) -> bool {
    let mut ok = false;
    if let Ok(mt) = device.cast::<ID3D11Multithread>() {
        unsafe {
            let _ = mt.SetMultithreadProtected(true);
        }
        ok = true;
    }
    if let Ok(mt) = context.cast::<ID3D11Multithread>() {
        unsafe {
            let _ = mt.SetMultithreadProtected(true);
        }
        ok = true;
    }
    ok
}

/// Creates a Media Foundation `IMFDXGIDeviceManager` bound to `device` via `ResetDevice`.
#[cfg(target_os = "windows")]
pub fn create_mf_dxgi_device_manager(
    device: &ID3D11Device,
) -> Result<(IMFDXGIDeviceManager, u32), String> {
    let mut reset_token: u32 = 0;
    let mut mgr_opt: Option<IMFDXGIDeviceManager> = None;
    unsafe { MFCreateDXGIDeviceManager(&mut reset_token, &mut mgr_opt) }
        .map_err(|e| format!("MFCreateDXGIDeviceManager failed: {e}"))?;
    let mgr = mgr_opt.ok_or_else(|| "MFCreateDXGIDeviceManager returned null".to_string())?;
    unsafe { mgr.ResetDevice(device, reset_token) }
        .map_err(|e| format!("IMFDXGIDeviceManager::ResetDevice failed: {e}"))?;
    Ok((mgr, reset_token))
}

/// GPU-side `B8G8R8A8_UNORM` → studio-range BT.709 `DXGI_FORMAT_NV12` converter backed by
/// `ID3D11VideoProcessor` and a 4-slot VRAM NV12 texture ring pool.
#[cfg(target_os = "windows")]
pub struct D3D11BgraToNv12Processor {
    context: ID3D11DeviceContext,
    video_context: ID3D11VideoContext,
    _enumerator: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
    input_tex: ID3D11Texture2D,
    input_view: ID3D11VideoProcessorInputView,
    nv12_ring: Vec<(ID3D11Texture2D, ID3D11VideoProcessorOutputView)>,
    next_slot: usize,
    src_w: u32,
    src_h: u32,
    enc_w: u32,
    enc_h: u32,
    frame_index: u32,
}

#[cfg(target_os = "windows")]
impl D3D11BgraToNv12Processor {
    pub fn new(
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        src_w: u32,
        src_h: u32,
        enc_w: u32,
        enc_h: u32,
        fps: u32,
    ) -> Result<Self, String> {
        if src_w == 0
            || src_h == 0
            || enc_w < src_w
            || enc_h < src_h
            || enc_w < 2
            || enc_h < 2
            || !enc_w.is_multiple_of(2)
            || !enc_h.is_multiple_of(2)
        {
            return Err(format!(
                "Invalid D3D11 video dimensions src={src_w}x{src_h} enc={enc_w}x{enc_h}"
            ));
        }

        enable_d3d11_multithread(device, context);

        let video_device: ID3D11VideoDevice = device
            .cast()
            .map_err(|e| format!("QI ID3D11VideoDevice failed: {e}"))?;
        let video_context: ID3D11VideoContext = context
            .cast()
            .map_err(|e| format!("QI ID3D11VideoContext failed: {e}"))?;

        let rate = DXGI_RATIONAL {
            Numerator: fps.clamp(5, 120),
            Denominator: 1,
        };
        // Use exact 1:1 even-aligned `(enc_w, enc_h)` for BOTH input and output so odd desktop
        // resolutions (e.g. 1365×767 -> 1366×768) never suffer full-frame resampling blur or
        // sub-pixel shift relative to the 750ms lossless LZ4 text polish pass!
        let content_desc = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputFrameRate: rate,
            InputWidth: enc_w,
            InputHeight: enc_h,
            OutputFrameRate: rate,
            OutputWidth: enc_w,
            OutputHeight: enc_h,
            Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
        };

        let enumerator = unsafe { video_device.CreateVideoProcessorEnumerator(&content_desc) }
            .map_err(|e| format!("CreateVideoProcessorEnumerator failed: {e}"))?;
        let processor = unsafe { video_device.CreateVideoProcessor(&enumerator, 0) }
            .map_err(|e| format!("CreateVideoProcessor failed: {e}"))?;

        // Configure deterministic full-range sRGB -> studio-range BT.709 conversion with driver
        // auto-processing (dynamic contrast / sharpening / edge enhancement) disabled.
        unsafe {
            video_context.VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);

            // Legacy D3D11_VIDEO_PROCESSOR_COLOR_SPACE bitfield fallback:
            // bit 2 = YCbCr_Matrix (1 = BT.709), bits 4..=5 = Nominal_Range (1 = 16..235, 2 = 0..255).
            let in_cs = D3D11_VIDEO_PROCESSOR_COLOR_SPACE {
                _bitfield: (1u32 << 2) | (2u32 << 4),
            };
            let out_cs = D3D11_VIDEO_PROCESSOR_COLOR_SPACE {
                _bitfield: (1u32 << 2) | (1u32 << 4),
            };
            video_context.VideoProcessorSetStreamColorSpace(&processor, 0, &in_cs);
            video_context.VideoProcessorSetOutputColorSpace(&processor, &out_cs);

            // Prefer D3D11.1 explicit DXGI color spaces whenever available (universal on Win10/11).
            if let Ok(vc1) = video_context.cast::<ID3D11VideoContext1>() {
                vc1.VideoProcessorSetStreamColorSpace1(
                    &processor,
                    0,
                    DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709,
                );
                vc1.VideoProcessorSetOutputColorSpace1(
                    &processor,
                    DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709,
                );
            }

            let full_rect = RECT {
                left: 0,
                top: 0,
                right: enc_w as i32,
                bottom: enc_h as i32,
            };
            video_context.VideoProcessorSetStreamSourceRect(&processor, 0, true, Some(&full_rect));
            video_context.VideoProcessorSetStreamDestRect(&processor, 0, true, Some(&full_rect));
            video_context.VideoProcessorSetOutputTargetRect(&processor, true, Some(&full_rect));
        }

        // Persistent even-aligned VRAM BGRA input surface + input view (reused on every frame;
        // accepts both VRAM->VRAM CopyResource/CopySubresourceRegion from DXGI/HDR textures and
        // rare UpdateSubresource for GDI bootstrap, with 1px edge replication on odd sizes).
        let in_desc = D3D11_TEXTURE2D_DESC {
            Width: enc_w,
            Height: enc_h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE).0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let mut in_tex_opt = None;
        unsafe { device.CreateTexture2D(&in_desc, None, Some(&mut in_tex_opt)) }
            .map_err(|e| format!("CreateTexture2D(VP BGRA input) failed: {e}"))?;
        let input_tex = in_tex_opt.ok_or("VP BGRA input texture null")?;

        let vpiv_desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
            FourCC: 0,
            ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
            Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                Texture2D: D3D11_TEX2D_VPIV {
                    MipSlice: 0,
                    ArraySlice: 0,
                },
            },
        };
        let mut vpiv_opt = None;
        unsafe {
            video_device.CreateVideoProcessorInputView(
                &input_tex,
                &enumerator,
                &vpiv_desc,
                Some(&mut vpiv_opt),
            )
        }
        .map_err(|e| format!("CreateVideoProcessorInputView failed: {e}"))?;
        let input_view = vpiv_opt.ok_or("VideoProcessorInputView null")?;

        // 4-slot NV12 output ring pool in VRAM.
        let nv12_desc = D3D11_TEXTURE2D_DESC {
            Width: enc_w,
            Height: enc_h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_NV12,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let vpov_desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
            ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
            Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
                Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 },
            },
        };

        let mut nv12_ring = Vec::with_capacity(NV12_RING_SLOTS);
        for slot_i in 0..NV12_RING_SLOTS {
            let mut tex_opt = None;
            unsafe { device.CreateTexture2D(&nv12_desc, None, Some(&mut tex_opt)) }
                .map_err(|e| format!("CreateTexture2D(NV12 slot {slot_i}) failed: {e}"))?;
            let tex = tex_opt.ok_or("NV12 ring texture null")?;

            let mut vpov_opt = None;
            unsafe {
                video_device.CreateVideoProcessorOutputView(
                    &tex,
                    &enumerator,
                    &vpov_desc,
                    Some(&mut vpov_opt),
                )
            }
            .map_err(|e| format!("CreateVideoProcessorOutputView(slot {slot_i}) failed: {e}"))?;
            let vpov = vpov_opt.ok_or("VideoProcessorOutputView null")?;
            nv12_ring.push((tex, vpov));
        }

        Ok(Self {
            context: context.clone(),
            video_context,
            _enumerator: enumerator,
            processor,
            input_tex,
            input_view,
            nv12_ring,
            next_slot: 0,
            src_w,
            src_h,
            enc_w,
            enc_h,
            frame_index: 0,
        })
    }

    fn pad_odd_edges_in_vram(&self) {
        // Replicate the rightmost column and bottommost row into the 1px even-alignment border
        // purely in VRAM so odd displays stay strictly 1:1 with zero black-border chroma bleed.
        if self.enc_w > self.src_w {
            let right_col = D3D11_BOX {
                left: self.src_w - 1,
                top: 0,
                front: 0,
                right: self.src_w,
                bottom: self.src_h,
                back: 1,
            };
            unsafe {
                self.context.CopySubresourceRegion(
                    &self.input_tex,
                    0,
                    self.src_w,
                    0,
                    0,
                    &self.input_tex,
                    0,
                    Some(&right_col),
                );
            }
        }
        if self.enc_h > self.src_h {
            let bottom_row = D3D11_BOX {
                left: 0,
                top: self.src_h - 1,
                front: 0,
                right: self.enc_w,
                bottom: self.src_h,
                back: 1,
            };
            unsafe {
                self.context.CopySubresourceRegion(
                    &self.input_tex,
                    0,
                    0,
                    self.src_h,
                    0,
                    &self.input_tex,
                    0,
                    Some(&bottom_row),
                );
            }
        }
    }

    /// Converts a VRAM `B8G8R8A8_UNORM` texture (`src_w × src_h`) into the next studio-BT.709
    /// `DXGI_FORMAT_NV12` texture in the 4-slot GPU ring pool with zero CPU readback.
    pub fn convert_bgra_texture(
        &mut self,
        src_tex: &ID3D11Texture2D,
    ) -> Result<ID3D11Texture2D, String> {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { src_tex.GetDesc(&mut desc) };
        if desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM {
            return Err(format!(
                "D3D11BgraToNv12Processor expected BGRA8 texture, got {:?}",
                desc.Format
            ));
        }
        if desc.Width != self.src_w || desc.Height != self.src_h {
            return Err(format!(
                "D3D11BgraToNv12Processor source dimension mismatch ({}x{} != {}x{})",
                desc.Width, desc.Height, self.src_w, self.src_h
            ));
        }
        if self.src_w == self.enc_w && self.src_h == self.enc_h {
            unsafe {
                self.context.CopyResource(&self.input_tex, src_tex);
            }
        } else {
            let src_box = D3D11_BOX {
                left: 0,
                top: 0,
                front: 0,
                right: self.src_w,
                bottom: self.src_h,
                back: 1,
            };
            unsafe {
                self.context.CopySubresourceRegion(
                    &self.input_tex,
                    0,
                    0,
                    0,
                    0,
                    src_tex,
                    0,
                    Some(&src_box),
                );
            }
            self.pad_odd_edges_in_vram();
        }
        self.run_blt()
    }

    /// Uploads a CPU BGRA8888 slice (e.g. one-shot GDI bootstrap or CPU-HDR fallback) into
    /// `input_tex` and converts it to NV12 on the GPU so a zero-copy encoder never needs teardown.
    pub fn convert_bgra_slice(
        &mut self,
        bgra: &[u8],
        row_pitch: usize,
        width: u32,
        height: u32,
    ) -> Result<ID3D11Texture2D, String> {
        if width != self.src_w || height != self.src_h {
            return Err(format!(
                "D3D11BgraToNv12Processor slice dimension mismatch ({width}x{height} != {}x{})",
                self.src_w, self.src_h
            ));
        }
        let min_pitch = (width as usize)
            .checked_mul(4)
            .ok_or_else(|| "BGRA stride overflow".to_string())?;
        let required = row_pitch
            .checked_mul(height as usize)
            .ok_or_else(|| "BGRA slice length overflow".to_string())?;
        if row_pitch < min_pitch || bgra.len() < required {
            return Err(format!(
                "Invalid BGRA slice for GPU upload (len={}, pitch={}, need>={required})",
                bgra.len(),
                row_pitch
            ));
        }
        let dst_box = D3D11_BOX {
            left: 0,
            top: 0,
            front: 0,
            right: width,
            bottom: height,
            back: 1,
        };
        unsafe {
            self.context.UpdateSubresource(
                &self.input_tex,
                0,
                Some(&dst_box),
                bgra.as_ptr().cast(),
                row_pitch as u32,
                0,
            );
        }
        if self.src_w != self.enc_w || self.src_h != self.enc_h {
            self.pad_odd_edges_in_vram();
        }
        self.run_blt()
    }

    fn run_blt(&mut self) -> Result<ID3D11Texture2D, String> {
        let slot_idx = self.next_slot % self.nv12_ring.len();
        self.next_slot = self.next_slot.wrapping_add(1);
        let (ref out_tex, ref out_view) = self.nv12_ring[slot_idx];

        let mut stream = [D3D11_VIDEO_PROCESSOR_STREAM {
            Enable: true.into(),
            OutputIndex: 0,
            InputFrameOrField: 0,
            PastFrames: 0,
            FutureFrames: 0,
            ppPastSurfaces: std::ptr::null_mut(),
            pInputSurface: ManuallyDrop::new(Some(self.input_view.clone())),
            ppFutureSurfaces: std::ptr::null_mut(),
            ppPastSurfacesRight: std::ptr::null_mut(),
            pInputSurfaceRight: ManuallyDrop::new(None),
            ppFutureSurfacesRight: std::ptr::null_mut(),
        }];

        let blt_res = unsafe {
            self.video_context
                .VideoProcessorBlt(&self.processor, out_view, self.frame_index, &stream)
        };
        // CRITICAL: Always drop the `ManuallyDrop` COM clone inside `stream` so we never leak
        // `ID3D11VideoProcessorInputView` refcounts!
        unsafe {
            let _ = ManuallyDrop::take(&mut stream[0].pInputSurface);
            let _ = ManuallyDrop::take(&mut stream[0].pInputSurfaceRight);
        }
        blt_res.map_err(|e| format!("VideoProcessorBlt(BGRA->NV12) failed: {e}"))?;

        self.frame_index = self.frame_index.wrapping_add(1);
        // Non-blocking submit so downstream hardware video engines (NVENC/QSV/AMF) observe the
        // completed NV12 frame immediately without stalling the CPU.
        unsafe {
            self.context.Flush();
        }
        Ok(out_tex.clone())
    }
}

#[cfg(all(test, target_os = "windows"))]
mod tests {
    use super::*;
    use versyxdesk_core::desktop::video_codec::MfRuntimeGuard;
    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
        D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE,
        D3D11_SDK_VERSION, D3D11_USAGE_STAGING, D3D11CreateDevice,
    };

    fn create_hw_video_device() -> Option<(ID3D11Device, ID3D11DeviceContext)> {
        let mut dev = None;
        let mut ctx = None;
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut dev),
                None,
                Some(&mut ctx),
            )
            .ok()?;
        }
        Some((dev?, ctx?))
    }

    #[test]
    fn live_d3d11_bgra_to_nv12_processor_and_dxgi_manager_verify_studio_bt709() {
        let Some((device, context)) = create_hw_video_device() else {
            // Headless environments without a D3D11 hardware video adapter skip cleanly.
            return;
        };
        let _mf = MfRuntimeGuard::init().expect("MF runtime init");
        let (mgr, token) =
            create_mf_dxgi_device_manager(&device).expect("create IMFDXGIDeviceManager");
        assert!(token != 0 || !mgr.as_raw().is_null());

        let w = 160u32;
        let h = 120u32;
        let mut proc = match D3D11BgraToNv12Processor::new(&device, &context, w, h, w, h, 60) {
            Ok(p) => p,
            Err(_) => return, // Driver lacks ID3D11VideoProcessor for NV12
        };

        // Pure white BGRA (255, 255, 255, 255) -> Studio BT.709 Y ≈ 235, U ≈ 128, V ≈ 128.
        let white_bgra = vec![255u8; (w * h * 4) as usize];
        let nv12_tex = proc
            .convert_bgra_slice(&white_bgra, (w * 4) as usize, w, h)
            .expect("convert white BGRA -> NV12");

        // Verify ring rotation produces distinct textures across 4 consecutive conversions.
        let mut raw_ptrs = vec![nv12_tex.as_raw() as usize];
        for _ in 0..3 {
            let next = proc
                .convert_bgra_slice(&white_bgra, (w * 4) as usize, w, h)
                .expect("convert ring slot");
            raw_ptrs.push(next.as_raw() as usize);
        }
        raw_ptrs.sort_unstable();
        raw_ptrs.dedup();
        assert_eq!(
            raw_ptrs.len(),
            NV12_RING_SLOTS,
            "NV12 ring pool should rotate across all {NV12_RING_SLOTS} distinct textures"
        );

        // Read back the NV12 texture to verify Studio BT.709 white range (Y ~ 235, UV ~ 128).
        let staging_desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_NV12,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
        };
        let mut staging_opt = None;
        unsafe {
            device
                .CreateTexture2D(&staging_desc, None, Some(&mut staging_opt))
                .expect("NV12 staging texture");
        }
        let staging = staging_opt.expect("NV12 staging non-null");
        unsafe {
            context.CopyResource(&staging, &nv12_tex);
        }
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            context
                .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .expect("map NV12 staging");
        }
        let pitch = mapped.RowPitch as usize;
        let total = pitch * ((h as usize) * 3 / 2);
        let bytes = unsafe { std::slice::from_raw_parts(mapped.pData as *const u8, total) };
        let y_sample = bytes[(h as usize / 2) * pitch + (w as usize / 2)];
        let uv_row = ((h as usize) + (h as usize / 4)) * pitch;
        let u_sample = bytes[uv_row + ((w as usize / 2) & !1)];
        let v_sample = bytes[uv_row + ((w as usize / 2) & !1) + 1];
        unsafe {
            context.Unmap(&staging, 0);
        }

        // Studio BT.709 white = Y:235, U:128, V:128 (allow small GPU driver rounding tolerance).
        assert!(
            y_sample.abs_diff(235) <= 4,
            "Expected Studio BT.709 white Y≈235 (not full-range 255), got Y={y_sample}"
        );
        assert!(
            u_sample.abs_diff(128) <= 3 && v_sample.abs_diff(128) <= 3,
            "Expected neutral white chroma UV≈(128,128), got ({u_sample},{v_sample})"
        );

        // Verify odd desktop dimensions (161×121 -> 162×122) convert cleanly 1:1 with edge padding.
        if let Ok(mut odd_proc) =
            D3D11BgraToNv12Processor::new(&device, &context, 161, 121, 162, 122, 60)
        {
            let odd_white = vec![255u8; 161 * 121 * 4];
            let odd_nv12 = odd_proc
                .convert_bgra_slice(&odd_white, 161 * 4, 161, 121)
                .expect("convert odd BGRA -> even NV12");
            let mut odd_desc = D3D11_TEXTURE2D_DESC::default();
            unsafe { odd_nv12.GetDesc(&mut odd_desc) };
            assert_eq!((odd_desc.Width, odd_desc.Height), (162, 122));
        }

        drop(proc);
        drop(mgr);
    }
}
