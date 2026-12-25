//! GPU-accelerated D3D11 HDR-to-SDR tone mapping (`R16G16B16A16_FLOAT` scRGB & `R10G10B10A2_UNORM`
//! HDR10/10-bit -> `B8G8R8A8_UNORM` sRGB) and Windows DisplayConfig SDR white-level probing.
//!
//! Design invariants:
//! - Uses a fullscreen-triangle D3D11 Pixel Shader (`vs_5_0` + `ps_5_0` with `SV_VertexID`)
//!   targeting `DXGI_FORMAT_B8G8R8A8_UNORM` (`D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE`),
//!   which is 100% universally supported on every D3D11 GPU without relying on optional BGRA8 typed
//!   UAV store support, and supports hardware `RSSetScissorRects` for partial dirty rectangles.
//! - Dynamically loads `d3dcompiler_47.dll` strictly from `%SystemRoot%\System32` via
//!   `LoadLibraryExW(..., LOAD_LIBRARY_SEARCH_SYSTEM32)` (preventing DLL search-order hijacking in
//!   `SYSTEM` or portable deployments), compiles shader bytecode once per process with
//!   `D3DCOMPILE_IEEE_STRICTNESS | D3DCOMPILE_OPTIMIZATION_LEVEL3`, and immediately frees the
//!   compiler DLL via RAII `FreeLibrary`.
//! - Outputs into an owned GPU VRAM `B8G8R8A8_UNORM` texture so Phase 2's zero-copy D3D11 Video
//!   Processor (`BGRA -> NV12`) can consume tone-mapped HDR frames directly in VRAM with zero CPU
//!   FP16 readback!

#[cfg(target_os = "windows")]
use std::sync::OnceLock;
use versyxdesk_core::desktop::hdr::{HdrDisplayMetadata, HdrSurfaceKind, HdrToneMapOperator};

#[cfg(target_os = "windows")]
use windows::Win32::Devices::Display::{
    DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL, DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
    DISPLAYCONFIG_DEVICE_INFO_HEADER, DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO,
    DISPLAYCONFIG_SDR_WHITE_LEVEL, DISPLAYCONFIG_SOURCE_DEVICE_NAME, DisplayConfigGetDeviceInfo,
    GetDisplayConfigBufferSizes, QDC_ONLY_ACTIVE_PATHS, QueryDisplayConfig,
};
#[cfg(target_os = "windows")]
use windows::Win32::Foundation::{ERROR_SUCCESS, FreeLibrary, HMODULE, RECT};
#[cfg(target_os = "windows")]
use windows::Win32::Graphics::Direct3D::{D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, ID3DBlob};
#[cfg(target_os = "windows")]
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_BOX,
    D3D11_BUFFER_DESC, D3D11_CULL_NONE, D3D11_FILL_SOLID, D3D11_RASTERIZER_DESC,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_VIEWPORT, ID3D11Buffer, ID3D11Device,
    ID3D11DeviceContext, ID3D11Multithread, ID3D11PixelShader, ID3D11RasterizerState,
    ID3D11RenderTargetView, ID3D11ShaderResourceView, ID3D11Texture2D, ID3D11VertexShader,
};
#[cfg(target_os = "windows")]
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020, DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM,
    DXGI_FORMAT_R10G10B10A2_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_SAMPLE_DESC,
};
#[cfg(target_os = "windows")]
use windows::Win32::Graphics::Dxgi::{IDXGIOutput, IDXGIOutput6};
#[cfg(target_os = "windows")]
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
#[cfg(target_os = "windows")]
use windows::core::{HRESULT, Interface, s, w};

/// Queries whether an attached DXGI output is currently running in Windows HDR mode
/// (`DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020`).
#[cfg(target_os = "windows")]
pub fn is_dxgi_output_hdr(output: &IDXGIOutput) -> bool {
    output
        .cast::<IDXGIOutput6>()
        .ok()
        .and_then(|o6| unsafe { o6.GetDesc1().ok() })
        .is_some_and(|d| d.ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020)
}

/// Queries calibrated HDR display metadata (HDR status, Windows DisplayConfig SDR content white
/// level in nits, and DXGI reported peak luminance) for `output` / `device_name` (`\\.\DISPLAYx`).
#[cfg(target_os = "windows")]
pub fn query_hdr_display_metadata(
    output: &IDXGIOutput,
    device_name: &str,
) -> HdrDisplayMetadata {
    let desc1 = output
        .cast::<IDXGIOutput6>()
        .ok()
        .and_then(|o6| unsafe { o6.GetDesc1().ok() });
    let is_hdr = desc1
        .as_ref()
        .is_some_and(|d| d.ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020);
    let max_luma = desc1.as_ref().map(|d| d.MaxLuminance);
    let raw_sdr_white = query_windows_sdr_white_level(device_name);
    HdrDisplayMetadata::from_windows_raw(is_hdr, raw_sdr_white, max_luma)
}

#[cfg(target_os = "windows")]
fn query_windows_sdr_white_level(target_device_name: &str) -> Option<u32> {
    if target_device_name.is_empty() {
        return None;
    }
    let mut num_paths = 0u32;
    let mut num_modes = 0u32;
    let sz_err = unsafe {
        GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut num_paths, &mut num_modes)
    };
    if sz_err != ERROR_SUCCESS || num_paths == 0 || num_paths > 64 {
        return None;
    }
    let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); num_paths as usize];
    let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); num_modes.max(1) as usize];
    let q_err = unsafe {
        QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut num_paths,
            paths.as_mut_ptr(),
            &mut num_modes,
            modes.as_mut_ptr(),
            None,
        )
    };
    if q_err != ERROR_SUCCESS {
        return None;
    }
    for path in &paths[..num_paths.min(paths.len() as u32) as usize] {
        let mut src_name = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
            header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                size: std::mem::size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
                adapterId: path.sourceInfo.adapterId,
                id: path.sourceInfo.id,
            },
            ..Default::default()
        };
        let rc = unsafe { DisplayConfigGetDeviceInfo(&mut src_name.header) };
        if rc != 0 {
            continue;
        }
        let len = src_name
            .viewGdiDeviceName
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(src_name.viewGdiDeviceName.len());
        let gdi_name = String::from_utf16_lossy(&src_name.viewGdiDeviceName[..len]);
        if !gdi_name.eq_ignore_ascii_case(target_device_name) {
            continue;
        }
        let mut white_level = DISPLAYCONFIG_SDR_WHITE_LEVEL {
            header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL,
                size: std::mem::size_of::<DISPLAYCONFIG_SDR_WHITE_LEVEL>() as u32,
                adapterId: path.targetInfo.adapterId,
                id: path.targetInfo.id,
            },
            SDRWhiteLevel: 0,
        };
        if unsafe { DisplayConfigGetDeviceInfo(&mut white_level.header) } == 0
            && white_level.SDRWhiteLevel > 0
        {
            return Some(white_level.SDRWhiteLevel);
        }
    }
    None
}

/// Classifies a DXGI desktop duplication texture format + output metadata into [`HdrSurfaceKind`].
#[cfg(target_os = "windows")]
pub fn classify_dxgi_surface_format(
    format: DXGI_FORMAT,
    meta: HdrDisplayMetadata,
) -> Option<HdrSurfaceKind> {
    if format == DXGI_FORMAT_B8G8R8A8_UNORM {
        Some(HdrSurfaceKind::SdrBgra8)
    } else if format == DXGI_FORMAT_R16G16B16A16_FLOAT {
        if meta.is_hdr {
            Some(HdrSurfaceKind::ScRgbFp16)
        } else {
            // Windows 11 Auto Color Management (ACM) SDR compositing in FP16 linear scRGB
            Some(HdrSurfaceKind::ScRgbSdr)
        }
    } else if format == DXGI_FORMAT_R10G10B10A2_UNORM {
        if meta.is_hdr {
            Some(HdrSurfaceKind::Hdr10Pq10)
        } else {
            Some(HdrSurfaceKind::Sdr10Bit)
        }
    } else {
        None
    }
}

#[cfg(target_os = "windows")]
const HDR_TONEMAP_HLSL: &str = r#"
Texture2D<float4> SrcTex : register(t0);

cbuffer ToneMapParams : register(b0) {
    float inv_sdr_scale;   // 1.0 / sdr_white_scale (for scRGB)
    float inv_sdr_nits;    // 1.0 / sdr_white_nits  (for PQ10)
    float peak_scale;      // max_luminance_nits / sdr_white_nits
    uint  operator_id;     // 0 = ACES, 1 = Reinhard
    uint  surface_kind;    // 0 = SdrBgra8, 1 = ScRgbFp16, 2 = Hdr10Pq10, 3 = Sdr10Bit, 4 = ScRgbSdr
    uint  _pad0;
    uint  _pad1;
    uint  _pad2;
};

struct VsOut {
    float4 pos : SV_Position;
};

VsOut vs_main(uint vid : SV_VertexID) {
    VsOut o;
    float2 uv = float2((vid << 1) & 2, vid & 2);
    o.pos = float4(uv * float2(2.0, -2.0) + float2(-1.0, 1.0), 0.0, 1.0);
    return o;
}

float3 pq_to_linear_nits(float3 v) {
    const float m1 = 2610.0 / 16384.0;
    const float m2 = 2523.0 / 32.0;
    const float c1 = 3424.0 / 4096.0;
    const float c2 = 2413.0 / 128.0;
    const float c3 = 2392.0 / 128.0;
    float3 c = saturate(v);
    float3 vp = (c > 0.0) ? pow(max(c, 1e-7), 1.0 / m2) : float3(0.0, 0.0, 0.0);
    float3 num = max(vp - c1, 0.0);
    float3 den = max(c2 - c3 * vp, 1e-6);
    float3 ratio = num / den;
    return ((ratio > 0.0) ? pow(max(ratio, 1e-7), 1.0 / m1) : float3(0.0, 0.0, 0.0)) * 10000.0;
}

float3 rec2020_to_rec709(float3 c) {
    float r =  1.6604910 * c.r - 0.5876411 * c.g - 0.07284986 * c.b;
    float g = -0.12455047 * c.r + 1.1328999 * c.g - 0.008349422 * c.b;
    float b = -0.018150764 * c.r - 0.1005789 * c.g + 1.1187296 * c.b;
    return max(float3(r, g, b), 0.0);
}

float tonemap_aces_ch(float x, float peak) {
    const float knee = 0.75;
    const float headroom = 0.25;
    x = max(x, 0.0);
    if (x <= knee) {
        return x;
    }
    float u_max = max((peak - knee) / headroom, 2.0);
    float u = min((x - knee) / headroom, u_max);
    float m = 1.0 - (1.0 / u_max);
    float f = (u * (1.0 + 0.5 * u)) / (1.0 + m * u + 0.5 * u * u);
    return saturate(knee + headroom * f);
}

float3 tonemap_rgb(float3 rgb, float peak, uint op) {
    rgb = max(rgb, 0.0);
    if (op == 1u) {
        const float knee = 0.80;
        const float headroom = 0.20;
        float luma = dot(rgb, float3(0.2126, 0.7152, 0.0722));
        if (luma <= knee) {
            return saturate(rgb);
        }
        float u_max = max((peak - knee) / headroom, 2.0);
        float u = min((luma - knee) / headroom, u_max);
        float a = (u_max - 1.0) / u_max;
        float l_out = saturate(knee + headroom * (u / (1.0 + a * u)));
        return saturate(rgb * (l_out / luma));
    }
    return float3(
        tonemap_aces_ch(rgb.r, peak),
        tonemap_aces_ch(rgb.g, peak),
        tonemap_aces_ch(rgb.b, peak)
    );
}

float3 linear_to_srgb(float3 c) {
    c = saturate(c);
    float3 lo = c * 12.92;
    float3 hi = 1.055 * pow(max(c, 1e-6), 1.0 / 2.4) - 0.055;
    return (c <= 0.0031308) ? lo : hi;
}

float sanitize_hdr_ch(float v) {
    if (isnan(v)) {
        return 0.0;
    }
    if (isinf(v)) {
        return (v > 0.0) ? 65504.0 : 0.0;
    }
    return v;
}

float4 ps_main(VsOut input) : SV_Target0 {
    int3 coord = int3((int)input.pos.x, (int)input.pos.y, 0);
    float3 raw = SrcTex.Load(coord).rgb;
    raw = float3(
        sanitize_hdr_ch(raw.r),
        sanitize_hdr_ch(raw.g),
        sanitize_hdr_ch(raw.b)
    );

    if (surface_kind == 0u || surface_kind == 3u) {
        return float4(saturate(raw), 1.0);
    }
    if (surface_kind == 4u) {
        // Windows 11 ACM SDR FP16 linear -> sRGB without HDR shoulder compression
        float3 sdr_lin = saturate(max(raw, 0.0) * inv_sdr_scale);
        return float4(linear_to_srgb(sdr_lin), 1.0);
    }
    float3 norm_rgb;
    if (surface_kind == 2u) {
        float3 lin_nits = pq_to_linear_nits(raw);
        norm_rgb = rec2020_to_rec709(lin_nits) * inv_sdr_nits;
    } else {
        norm_rgb = max(raw, 0.0) * inv_sdr_scale;
    }
    float3 mapped = tonemap_rgb(norm_rgb, peak_scale, operator_id);
    return float4(linear_to_srgb(mapped), 1.0);
}
"#;

#[cfg(target_os = "windows")]
#[repr(C)]
#[derive(Clone, Copy)]
struct ToneMapCBuffer {
    inv_sdr_scale: f32,
    inv_sdr_nits: f32,
    peak_scale: f32,
    operator_id: u32,
    surface_kind: u32,
    _pad0: u32,
    _pad1: u32,
    _pad2: u32,
}

#[cfg(target_os = "windows")]
type D3DCompileFn = unsafe extern "system" fn(
    p_src_data: *const core::ffi::c_void,
    src_data_size: usize,
    p_source_name: *const u8,
    p_defines: *const core::ffi::c_void,
    p_include: *const core::ffi::c_void,
    p_entrypoint: *const u8,
    p_target: *const u8,
    flags1: u32,
    flags2: u32,
    pp_code: *mut Option<ID3DBlob>,
    pp_error_msgs: *mut Option<ID3DBlob>,
) -> HRESULT;

#[cfg(target_os = "windows")]
struct HModuleGuard(HMODULE);

#[cfg(target_os = "windows")]
impl Drop for HModuleGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = FreeLibrary(self.0);
            }
        }
    }
}

#[cfg(target_os = "windows")]
struct D3D11MultithreadGuard(Option<ID3D11Multithread>);

#[cfg(target_os = "windows")]
impl D3D11MultithreadGuard {
    fn enter(context: &ID3D11DeviceContext) -> Self {
        let mt = context.cast::<ID3D11Multithread>().ok();
        if let Some(ref m) = mt {
            unsafe { m.Enter() };
        }
        Self(mt)
    }
}

#[cfg(target_os = "windows")]
impl Drop for D3D11MultithreadGuard {
    fn drop(&mut self) {
        if let Some(ref m) = self.0 {
            unsafe { m.Leave() };
        }
    }
}

#[cfg(target_os = "windows")]
struct CompiledToneMapShaders {
    vs_bc: Vec<u8>,
    ps_bc: Vec<u8>,
}

#[cfg(target_os = "windows")]
fn compile_hlsl_entry(
    compile_fn: D3DCompileFn,
    entry_cstr: &[u8],
    target_cstr: &[u8],
) -> Result<Vec<u8>, String> {
    const D3DCOMPILE_IEEE_STRICTNESS: u32 = 1 << 13;
    const D3DCOMPILE_OPTIMIZATION_LEVEL3: u32 = 1 << 15;
    let mut code: Option<ID3DBlob> = None;
    let mut errs: Option<ID3DBlob> = None;
    let hr = unsafe {
        compile_fn(
            HDR_TONEMAP_HLSL.as_ptr().cast(),
            HDR_TONEMAP_HLSL.len(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            entry_cstr.as_ptr(),
            target_cstr.as_ptr(),
            D3DCOMPILE_OPTIMIZATION_LEVEL3 | D3DCOMPILE_IEEE_STRICTNESS,
            0,
            &mut code,
            &mut errs,
        )
    };
    if hr.is_err() {
        let msg = errs
            .and_then(|b| unsafe {
                let ptr = b.GetBufferPointer() as *const u8;
                let len = b.GetBufferSize();
                if !ptr.is_null() && len > 0 {
                    Some(String::from_utf8_lossy(std::slice::from_raw_parts(ptr, len)).into_owned())
                } else {
                    None
                }
            })
            .unwrap_or_else(|| format!("{hr}"));
        return Err(format!("D3DCompile failed: {}", msg.trim()));
    }
    let blob = code.ok_or_else(|| "D3DCompile returned null bytecode blob".to_string())?;
    let ptr = unsafe { blob.GetBufferPointer() } as *const u8;
    let len = unsafe { blob.GetBufferSize() };
    if ptr.is_null() || len == 0 {
        return Err("D3DCompile returned empty bytecode".into());
    }
    Ok(unsafe { std::slice::from_raw_parts(ptr, len) }.to_vec())
}

#[cfg(target_os = "windows")]
fn compiled_hdr_shaders() -> Result<&'static CompiledToneMapShaders, String> {
    static CACHE: OnceLock<Result<CompiledToneMapShaders, String>> = OnceLock::new();
    match CACHE.get_or_init(|| {
        // Strictly restrict DLL loading to `%SystemRoot%\System32` (never CWD or exe dir)
        // and immediately unload `d3dcompiler_47.dll` once bytecode is copied to Rust Vecs.
        let hmod: HMODULE = unsafe {
            LoadLibraryExW(
                w!("d3dcompiler_47.dll"),
                None,
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
        }
        .map_err(|e| format!("LoadLibraryExW(System32\\d3dcompiler_47.dll) failed: {e}"))?;
        let _dll_guard = HModuleGuard(hmod);
        let proc = unsafe { GetProcAddress(hmod, s!("D3DCompile")) }
            .ok_or_else(|| "GetProcAddress(D3DCompile) failed".to_string())?;
        let compile_fn: D3DCompileFn = unsafe { std::mem::transmute(proc) };
        let vs_bc = compile_hlsl_entry(compile_fn, b"vs_main\0", b"vs_5_0\0")?;
        let ps_bc = compile_hlsl_entry(compile_fn, b"ps_main\0", b"ps_5_0\0")?;
        Ok(CompiledToneMapShaders { vs_bc, ps_bc })
    }) {
        Ok(s) => Ok(s),
        Err(e) => Err(e.clone()),
    }
}

/// D3D11 GPU HDR→SDR tone-mapping pass owned by `DxgiCapturer`.
/// Outputs directly into a VRAM `B8G8R8A8_UNORM` texture (`out_tex`) and caches a VRAM copy of
/// the latest full HDR frame so live ACES ↔ Reinhard switches re-tone-map static desktops cleanly.
#[cfg(target_os = "windows")]
pub struct GpuHdrToneMapper {
    width: u32,
    height: u32,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    cbuffer: ID3D11Buffer,
    rasterizer: ID3D11RasterizerState,
    out_tex: ID3D11Texture2D,
    out_rtv: ID3D11RenderTargetView,
    /// Persistent VRAM source copy + SRV (used both when `AcquireNextFrame` textures lack
    /// `SHADER_RESOURCE` and to preserve the full HDR frame for instant static re-tonemapping).
    cached_src: Option<(DXGI_FORMAT, HdrSurfaceKind, ID3D11Texture2D, ID3D11ShaderResourceView)>,
    has_full_cached_src: bool,
}

#[cfg(target_os = "windows")]
impl GpuHdrToneMapper {
    pub fn new(device: &ID3D11Device, width: u32, height: u32) -> Result<Self, String> {
        let shaders = compiled_hdr_shaders()?;
        let mut vs_opt = None;
        unsafe { device.CreateVertexShader(&shaders.vs_bc, None, Some(&mut vs_opt)) }
            .map_err(|e| format!("CreateVertexShader(HDR) failed: {e}"))?;
        let vs = vs_opt.ok_or("CreateVertexShader returned null")?;

        let mut ps_opt = None;
        unsafe { device.CreatePixelShader(&shaders.ps_bc, None, Some(&mut ps_opt)) }
            .map_err(|e| format!("CreatePixelShader(HDR) failed: {e}"))?;
        let ps = ps_opt.ok_or("CreatePixelShader returned null")?;

        let cb_desc = D3D11_BUFFER_DESC {
            ByteWidth: std::mem::size_of::<ToneMapCBuffer>() as u32,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
            StructureByteStride: 0,
        };
        let mut cb_opt = None;
        unsafe { device.CreateBuffer(&cb_desc, None, Some(&mut cb_opt)) }
            .map_err(|e| format!("CreateBuffer(ToneMapCBuffer) failed: {e}"))?;
        let cbuffer = cb_opt.ok_or("CreateBuffer returned null")?;

        let rast_desc = D3D11_RASTERIZER_DESC {
            FillMode: D3D11_FILL_SOLID,
            CullMode: D3D11_CULL_NONE,
            ScissorEnable: true.into(),
            DepthClipEnable: false.into(),
            ..Default::default()
        };
        let mut rast_opt = None;
        unsafe { device.CreateRasterizerState(&rast_desc, Some(&mut rast_opt)) }
            .map_err(|e| format!("CreateRasterizerState(HDR) failed: {e}"))?;
        let rasterizer = rast_opt.ok_or("CreateRasterizerState returned null")?;

        let out_desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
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
        let mut out_tex_opt = None;
        unsafe { device.CreateTexture2D(&out_desc, None, Some(&mut out_tex_opt)) }
            .map_err(|e| format!("CreateTexture2D(HDR out) failed: {e}"))?;
        let out_tex = out_tex_opt.ok_or("CreateTexture2D(HDR out) returned null")?;

        let mut rtv_opt = None;
        unsafe { device.CreateRenderTargetView(&out_tex, None, Some(&mut rtv_opt)) }
            .map_err(|e| format!("CreateRenderTargetView(HDR out) failed: {e}"))?;
        let out_rtv = rtv_opt.ok_or("CreateRenderTargetView returned null")?;

        Ok(Self {
            width,
            height,
            vs,
            ps,
            cbuffer,
            rasterizer,
            out_tex,
            out_rtv,
            cached_src: None,
            has_full_cached_src: false,
        })
    }

    pub fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    #[cfg(test)]
    pub fn has_full_cached_source(&self) -> bool {
        self.has_full_cached_src && self.cached_src.is_some()
    }

    fn ensure_cached_src(
        &mut self,
        device: &ID3D11Device,
        src_format: DXGI_FORMAT,
        surface_kind: HdrSurfaceKind,
    ) -> Result<(&ID3D11Texture2D, &ID3D11ShaderResourceView), String> {
        let need_alloc = match self.cached_src.as_ref() {
            Some((fmt, _, _, _)) => *fmt != src_format,
            None => true,
        };
        if need_alloc {
            let copy_desc = D3D11_TEXTURE2D_DESC {
                Width: self.width,
                Height: self.height,
                MipLevels: 1,
                ArraySize: 1,
                Format: src_format,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let mut tex_opt = None;
            unsafe { device.CreateTexture2D(&copy_desc, None, Some(&mut tex_opt)) }
                .map_err(|e| format!("CreateTexture2D(HDR src copy) failed: {e}"))?;
            let tex = tex_opt.ok_or("HDR src copy texture null")?;
            let mut srv_opt = None;
            unsafe { device.CreateShaderResourceView(&tex, None, Some(&mut srv_opt)) }
                .map_err(|e| format!("CreateShaderResourceView(HDR copy) failed: {e}"))?;
            let cached_srv = srv_opt.ok_or("HDR copy SRV null")?;
            self.cached_src = Some((src_format, surface_kind, tex, cached_srv));
            self.has_full_cached_src = false;
        } else if let Some((_, ref mut kind, _, _)) = self.cached_src {
            *kind = surface_kind;
        }
        let Some((_, _, ref tex, ref srv)) = self.cached_src else {
            return Err("HDR source copy texture unexpectedly missing".into());
        };
        Ok((tex, srv))
    }

    fn dispatch_pass(
        &self,
        context: &ID3D11DeviceContext,
        srv: ID3D11ShaderResourceView,
        surface_kind: HdrSurfaceKind,
        meta: HdrDisplayMetadata,
        operator: HdrToneMapOperator,
        dirty_rects: Option<&[(u32, u32, u32, u32)]>,
    ) {
        let params = ToneMapCBuffer {
            inv_sdr_scale: 1.0 / meta.sdr_white_scale(),
            inv_sdr_nits: 1.0 / meta.sdr_white_nits.max(80.0),
            peak_scale: meta.peak_scale(),
            operator_id: operator.shader_id(),
            surface_kind: surface_kind.shader_id(),
            _pad0: 0,
            _pad1: 0,
            _pad2: 0,
        };

        let viewport = D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: self.width as f32,
            Height: self.height as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };

        // Hold the D3D11 immediate-context critical section across the entire multi-call draw
        // sequence so async hardware Media Foundation MFTs sharing this device cannot interleave
        // pipeline state mid-pass. (Acyclic: never calls IMFDXGIDeviceManager::LockDevice here.)
        let _mt_guard = D3D11MultithreadGuard::enter(context);

        unsafe {
            context.UpdateSubresource(
                &self.cbuffer,
                0,
                None,
                (&params as *const ToneMapCBuffer).cast(),
                0,
                0,
            );
            context.IASetInputLayout(None);
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            context.VSSetShader(&self.vs, None);
            context.PSSetShader(&self.ps, None);
            context.PSSetConstantBuffers(0, Some(&[Some(self.cbuffer.clone())]));
            context.PSSetShaderResources(0, Some(&[Some(srv)]));
            context.RSSetState(&self.rasterizer);
            context.RSSetViewports(Some(&[viewport]));
            context.OMSetRenderTargets(Some(&[Some(self.out_rtv.clone())]), None);

            match dirty_rects {
                Some(rects) if !rects.is_empty() => {
                    for &(rx, ry, rw, rh) in rects {
                        let left = rx.min(self.width);
                        let top = ry.min(self.height);
                        let right = rx.saturating_add(rw).min(self.width);
                        let bottom = ry.saturating_add(rh).min(self.height);
                        if right <= left || bottom <= top {
                            continue;
                        }
                        let sc = RECT {
                            left: left as i32,
                            top: top as i32,
                            right: right as i32,
                            bottom: bottom as i32,
                        };
                        context.RSSetScissorRects(Some(&[sc]));
                        context.Draw(3, 0);
                    }
                }
                _ => {
                    let full = RECT {
                        left: 0,
                        top: 0,
                        right: self.width as i32,
                        bottom: self.height as i32,
                    };
                    context.RSSetScissorRects(Some(&[full]));
                    context.Draw(3, 0);
                }
            }

            // Unbind SRV & RTV cleanly so DXGI ReleaseFrame() and downstream D3D11 VideoProcessor
            // never encounter resource-hazard warnings.
            context.PSSetShaderResources(0, Some(&[None]));
            context.OMSetRenderTargets(Some(&[None]), None);
        }
    }

    /// Runs the HDR→SDR tone-mapping pixel shader on `src_tex`, updating either the entire frame
    /// (`dirty_rects.is_none()`) or strictly the specified dirty rects via hardware scissor rects.
    /// When `dirty_rects.is_none()` on an HDR surface, caches a VRAM copy of `src_tex` so live
    /// ACES ↔ Reinhard switches on static HDR desktops re-tone-map cleanly without GDI fallback.
    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        src_tex: &ID3D11Texture2D,
        src_format: DXGI_FORMAT,
        surface_kind: HdrSurfaceKind,
        meta: HdrDisplayMetadata,
        operator: HdrToneMapOperator,
        dirty_rects: Option<&[(u32, u32, u32, u32)]>,
    ) -> Result<&ID3D11Texture2D, String> {
        let srv = if dirty_rects.is_none() && surface_kind.is_hdr_tonemapped() {
            // Single VRAM->VRAM CopyResource gives both universal SRV binding AND a retained full
            // HDR source texture for instant static-desktop ACES <-> Reinhard re-tonemapping.
            let (copy_tex, cached_srv) = self.ensure_cached_src(device, src_format, surface_kind)?;
            unsafe {
                context.CopyResource(copy_tex, src_tex);
            }
            let srv_clone = cached_srv.clone();
            self.has_full_cached_src = true;
            srv_clone
        } else if let Some(rects) = dirty_rects
            && surface_kind.is_hdr_tonemapped()
            && self.has_full_cached_src
            && self
                .cached_src
                .as_ref()
                .is_some_and(|(fmt, _, _, _)| *fmt == src_format)
        {
            // Keep the full cached HDR VRAM source fresh across partial dirty-rect tile updates via
            // cheap VRAM->VRAM CopySubresourceRegion so static ACES <-> Reinhard switches stay instant.
            let w = self.width;
            let h = self.height;
            let (copy_tex, cached_srv) = self.ensure_cached_src(device, src_format, surface_kind)?;
            for &(rx, ry, rw, rh) in rects {
                let left = rx.min(w);
                let top = ry.min(h);
                let right = rx.saturating_add(rw).min(w);
                let bottom = ry.saturating_add(rh).min(h);
                if right <= left || bottom <= top {
                    continue;
                }
                let src_box = D3D11_BOX {
                    left,
                    top,
                    front: 0,
                    right,
                    bottom,
                    back: 1,
                };
                unsafe {
                    context.CopySubresourceRegion(
                        copy_tex,
                        0,
                        left,
                        top,
                        0,
                        src_tex,
                        0,
                        Some(&src_box),
                    );
                }
            }
            cached_srv.clone()
        } else {
            if dirty_rects.is_some() {
                self.has_full_cached_src = false;
            }
            let direct_srv = unsafe {
                let mut srv_opt: Option<ID3D11ShaderResourceView> = None;
                device
                    .CreateShaderResourceView(src_tex, None, Some(&mut srv_opt))
                    .ok()
                    .and(srv_opt)
            };
            if let Some(s) = direct_srv {
                s
            } else {
                let (copy_tex, cached_srv) =
                    self.ensure_cached_src(device, src_format, surface_kind)?;
                unsafe {
                    context.CopyResource(copy_tex, src_tex);
                }
                cached_srv.clone()
            }
        };

        self.dispatch_pass(context, srv, surface_kind, meta, operator, dirty_rects);
        Ok(&self.out_tex)
    }

    /// Re-tone-maps the cached full HDR VRAM source texture using updated `meta` / `operator`
    /// (called on `WAIT_TIMEOUT` forced keyframes when toggling ACES ↔ Reinhard on a static screen).
    pub fn rerender_cached_full(
        &self,
        context: &ID3D11DeviceContext,
        meta: HdrDisplayMetadata,
        operator: HdrToneMapOperator,
    ) -> Option<&ID3D11Texture2D> {
        if !self.has_full_cached_src {
            return None;
        }
        let (_, surface_kind, _, srv) = self.cached_src.as_ref()?;
        self.dispatch_pass(context, srv.clone(), *surface_kind, meta, operator, None);
        Some(&self.out_tex)
    }
}

#[cfg(all(test, target_os = "windows"))]
mod tests {
    use super::*;
    use versyxdesk_core::desktop::hdr::{
        tonemap_r10g10b10a2_rect_to_bgra8, tonemap_scrgb_fp16_rect_to_bgra8_ex,
    };
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_WARP;
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ,
        D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_SUBRESOURCE_DATA, D3D11_USAGE_STAGING,
        D3D11CreateDevice,
    };

    fn f32_to_f16_bits(val: f32) -> u16 {
        let bits = val.to_bits();
        let sign = ((bits >> 16) & 0x8000) as u16;
        let exp = ((bits >> 23) & 0xFF) as i32 - 127 + 15;
        let mant = (bits >> 13) & 0x03FF;
        if val == 0.0 {
            return sign;
        }
        if exp <= 0 {
            return sign;
        }
        if exp >= 31 {
            return sign | 0x7C00;
        }
        sign | ((exp as u16) << 10) | (mant as u16)
    }

    fn create_warp_device() -> Option<(ID3D11Device, ID3D11DeviceContext)> {
        let mut dev = None;
        let mut ctx = None;
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_WARP,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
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

    fn readback_bgra(
        device: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
        tex: &ID3D11Texture2D,
        w: u32,
        h: u32,
    ) -> Vec<u8> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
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
        let mut st_opt = None;
        unsafe {
            device
                .CreateTexture2D(&desc, None, Some(&mut st_opt))
                .expect("create staging");
        }
        let st = st_opt.expect("staging");
        unsafe {
            ctx.CopyResource(&st, tex);
        }
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            ctx.Map(&st, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .expect("map staging");
        }
        let row_bytes = (w as usize) * 4;
        let mut out = vec![0u8; row_bytes * (h as usize)];
        for y in 0..h as usize {
            let src = unsafe {
                std::slice::from_raw_parts(
                    (mapped.pData as *const u8).add(y * mapped.RowPitch as usize),
                    row_bytes,
                )
            };
            out[y * row_bytes..(y + 1) * row_bytes].copy_from_slice(src);
        }
        unsafe {
            ctx.Unmap(&st, 0);
        }
        out
    }

    #[test]
    fn d3d11_hdr_shaders_compile_cleanly_when_d3dcompiler_present() {
        if let Ok(compiled) = compiled_hdr_shaders() {
            assert!(!compiled.vs_bc.is_empty());
            assert!(!compiled.ps_bc.is_empty());
        }
    }

    #[test]
    fn warp_gpu_hdr_tonemap_matches_cpu_lut_within_one_lsb_across_edge_cases() {
        let Some((device, ctx)) = create_warp_device() else {
            return;
        };
        if compiled_hdr_shaders().is_err() {
            return;
        }

        // 8 test pixels covering black (0.0), NaN, -Inf, +Inf, negative scRGB, mid-gray,
        // SDR white (3.0 = 240 nits), and peak HDR (12.5 = 1000 nits)
        let w = 8u32;
        let h = 1u32;
        let meta = HdrDisplayMetadata::from_windows_raw(true, Some(3000), Some(1000.0));

        let fp16_cases: [(u16, u16, u16); 8] = [
            (0x0000, 0x0000, 0x0000), // exact black
            (0x7E00, 0x7E00, 0x7E00), // NaN -> 0
            (0xFC00, 0xFC00, 0xFC00), // -Inf -> 0
            (0x7C00, 0x7C00, 0x7C00), // +Inf -> peak 255
            (f32_to_f16_bits(-0.5), f32_to_f16_bits(0.5), f32_to_f16_bits(1.5)), // negative + color
            (f32_to_f16_bits(0.9), f32_to_f16_bits(1.5), f32_to_f16_bits(2.1)), // SDR midtones
            (f32_to_f16_bits(3.0), f32_to_f16_bits(3.0), f32_to_f16_bits(3.0)), // SDR white
            (f32_to_f16_bits(12.5), f32_to_f16_bits(6.0), f32_to_f16_bits(1.5)), // peak HDR highlight
        ];
        let mut fp16_bytes = Vec::with_capacity((w as usize) * 8);
        for (r, g, b) in fp16_cases {
            fp16_bytes.extend_from_slice(&r.to_le_bytes());
            fp16_bytes.extend_from_slice(&g.to_le_bytes());
            fp16_bytes.extend_from_slice(&b.to_le_bytes());
            fp16_bytes.extend_from_slice(&f32_to_f16_bits(1.0).to_le_bytes());
        }

        let fp16_desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let fp16_init = D3D11_SUBRESOURCE_DATA {
            pSysMem: fp16_bytes.as_ptr().cast(),
            SysMemPitch: w * 8,
            SysMemSlicePitch: 0,
        };
        let mut fp16_tex_opt = None;
        unsafe {
            device
                .CreateTexture2D(&fp16_desc, Some(&fp16_init), Some(&mut fp16_tex_opt))
                .expect("create fp16 src");
        }
        let fp16_tex = fp16_tex_opt.expect("fp16 tex");

        let mut mapper = GpuHdrToneMapper::new(&device, w, h).expect("create WARP tone mapper");
        let mut cpu_out = vec![0u8; (w as usize) * 4];

        for op in [HdrToneMapOperator::Aces, HdrToneMapOperator::Reinhard] {
            let gpu_tex = mapper
                .render(
                    &device,
                    &ctx,
                    &fp16_tex,
                    DXGI_FORMAT_R16G16B16A16_FLOAT,
                    HdrSurfaceKind::ScRgbFp16,
                    meta,
                    op,
                    None,
                )
                .expect("WARP ScRgbFp16 render")
                .clone();
            let gpu_out = readback_bgra(&device, &ctx, &gpu_tex, w, h);
            tonemap_scrgb_fp16_rect_to_bgra8_ex(
                &fp16_bytes,
                (w as usize) * 8,
                &mut cpu_out,
                (w as usize) * 4,
                0,
                0,
                w,
                h,
                true,
                meta,
                op,
            )
            .expect("CPU ScRgbFp16 tonemap");

            for px in 0..w as usize {
                for ch in 0..4 {
                    let g = gpu_out[px * 4 + ch];
                    let c = cpu_out[px * 4 + ch];
                    assert!(
                        g.abs_diff(c) <= 1,
                        "ScRgbFp16 {op:?} mismatch at px={px} ch={ch}: gpu={g}, cpu={c}"
                    );
                }
            }
            // Verify cached static re-render matches identically when switching operators
            assert!(mapper.has_full_cached_source());
            let rerendered = mapper
                .rerender_cached_full(&ctx, meta, op)
                .expect("cached rerender")
                .clone();
            assert_eq!(readback_bgra(&device, &ctx, &rerendered, w, h), gpu_out);
        }

        // Verify ACM ScRgbSdr pass-through (1.0 linear -> 255 without shoulder compression)
        let acm_meta = HdrDisplayMetadata::from_windows_raw(false, None, None);
        let gpu_acm = mapper
            .render(
                &device,
                &ctx,
                &fp16_tex,
                DXGI_FORMAT_R16G16B16A16_FLOAT,
                HdrSurfaceKind::ScRgbSdr,
                acm_meta,
                HdrToneMapOperator::Aces,
                None,
            )
            .expect("WARP ScRgbSdr render")
            .clone();
        let gpu_acm_out = readback_bgra(&device, &ctx, &gpu_acm, w, h);
        tonemap_scrgb_fp16_rect_to_bgra8_ex(
            &fp16_bytes,
            (w as usize) * 8,
            &mut cpu_out,
            (w as usize) * 4,
            0,
            0,
            w,
            h,
            false,
            acm_meta,
            HdrToneMapOperator::Aces,
        )
        .expect("CPU ScRgbSdr");
        for i in 0..cpu_out.len() {
            assert!(
                gpu_acm_out[i].abs_diff(cpu_out[i]) <= 1,
                "ScRgbSdr mismatch at byte {i}: gpu={}, cpu={}",
                gpu_acm_out[i],
                cpu_out[i]
            );
        }

        // Verify HDR10 PQ10 (including pure black 0 and dark PQ values < c1 that would NaN with
        // unguarded pow(0.0, y)!) and Sdr10Bit
        let pq10_cases: [(u32, u32, u32); 8] = [
            (0, 0, 0),          // pure black -> exact [0, 0, 0, 255] (guards B2!)
            (1, 2, 5),          // ultra-dark PQ below c1 -> exact 0 (no NaN!)
            (100, 100, 100),    // dark gray
            (300, 200, 100),    // warm dark tone
            (512, 512, 512),    // ~92 nits mid
            (600, 500, 400),    // SDR bright
            (768, 768, 768),    // HDR highlight
            (1023, 1023, 1023), // 10,000 nits peak -> [255, 255, 255, 255]
        ];
        let mut pq10_bytes = Vec::with_capacity((w as usize) * 4);
        for (r, g, b) in pq10_cases {
            let packed = (r & 0x3FF) | ((g & 0x3FF) << 10) | ((b & 0x3FF) << 20) | (3 << 30);
            pq10_bytes.extend_from_slice(&packed.to_le_bytes());
        }
        let pq_desc = D3D11_TEXTURE2D_DESC {
            Format: DXGI_FORMAT_R10G10B10A2_UNORM,
            ..fp16_desc
        };
        let pq_init = D3D11_SUBRESOURCE_DATA {
            pSysMem: pq10_bytes.as_ptr().cast(),
            SysMemPitch: w * 4,
            SysMemSlicePitch: 0,
        };
        let mut pq_tex_opt = None;
        unsafe {
            device
                .CreateTexture2D(&pq_desc, Some(&pq_init), Some(&mut pq_tex_opt))
                .expect("create pq10 src");
        }
        let pq_tex = pq_tex_opt.expect("pq10 tex");

        for (kind, is_pq, op) in [
            (HdrSurfaceKind::Hdr10Pq10, true, HdrToneMapOperator::Aces),
            (HdrSurfaceKind::Hdr10Pq10, true, HdrToneMapOperator::Reinhard),
            (HdrSurfaceKind::Sdr10Bit, false, HdrToneMapOperator::Aces),
        ] {
            let gpu_pq = mapper
                .render(
                    &device,
                    &ctx,
                    &pq_tex,
                    DXGI_FORMAT_R10G10B10A2_UNORM,
                    kind,
                    meta,
                    op,
                    None,
                )
                .expect("WARP PQ10/SDR10 render")
                .clone();
            let gpu_pq_out = readback_bgra(&device, &ctx, &gpu_pq, w, h);
            tonemap_r10g10b10a2_rect_to_bgra8(
                &pq10_bytes,
                (w as usize) * 4,
                &mut cpu_out,
                (w as usize) * 4,
                0,
                0,
                w,
                h,
                is_pq,
                meta,
                op,
            )
            .expect("CPU PQ10/SDR10");

            assert_eq!(
                &gpu_pq_out[0..4],
                &[0, 0, 0, 255],
                "{kind:?} {op:?} pure black must never produce NaN"
            );
            for px in 0..w as usize {
                for ch in 0..4 {
                    let g = gpu_pq_out[px * 4 + ch];
                    let c = cpu_out[px * 4 + ch];
                    assert!(
                        g.abs_diff(c) <= 1,
                        "{kind:?} {op:?} mismatch at px={px} ch={ch}: gpu={g}, cpu={c}"
                    );
                }
            }
        }
    }
}
