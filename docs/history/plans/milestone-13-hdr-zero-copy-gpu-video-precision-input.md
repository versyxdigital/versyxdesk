# Milestone 13 Implementation Plan: HDR Capture, Zero-Copy GPU Video & Precision Input

## Goal Description

Implement all four deliverables of **Milestone 13** from [docs/ROADMAP.md](../../../docs/ROADMAP.md) across `versyxdesk-core`, `versyxdesk-host`, and `versyxdesk-app`, preserving 100% backward wire compatibility with `v0.1.25` peers, zero idle CPU on the host, zero new third-party crates, and strict adherence to VersyxDesk's GPUI, Media Foundation COM drop-order, VRAM, and security invariants:

1. **Phase 1 — HDR-to-SDR Tone Mapping in DXGI Capture** (`versyxdesk-core`, `versyxdesk-host`, `versyxdesk-app`): Upgrade DXGI capture to `IDXGIOutput5::DuplicateOutput1` supporting `DXGI_FORMAT_R16G16B16A16_FLOAT` scRGB (and `DXGI_FORMAT_R10G10B10A2_UNORM` HDR10 PQ / 10-bit SDR) surfaces, reading the monitor's live Windows SDR white level (`DISPLAYCONFIG_SDR_WHITE_LEVEL`) and peak luminance (`IDXGIOutput6::GetDesc1`) to run fast ACES / Extended Reinhard HDR-to-SDR tone mapping on the GPU (with a bit-exact pure-Rust CPU fallback) so Windows 11 HDR monitors stream naturally at full FPS without GDI fallback or clipped highlights.
2. **Phase 2 — Zero-Copy D3D11 Video Pipeline & Multi-Monitor Hardware Video Codec** (`versyxdesk-host`, `versyxdesk-core`, `versyxdesk-app`): Pass DXGI surfaces directly into hardware Windows Media Foundation encoders via `IMFDXGIDeviceManager` + `ID3D11VideoProcessor` (`BGRA → studio BT.709 NV12` on GPU) to eliminate 4K60/120Hz CPU staging readbacks during motion while preserving lossless LZ4 text refinement, and extend hardware H.264/HEVC streaming to subscribed secondary simultaneous monitors (both Side-by-Side and Pop-Out windows).
3. **Phase 3 — Relative Mouse Lock Mode (3D / CAD / Creative Apps)** (`versyxdesk-core`, `versyxdesk-host`, `versyxdesk-app`): Add toggleable raw relative-mouse lock (`WM_INPUT` + `ClipCursor` → `0x36 RelativeMouseEvent` → Win32 `SendInput` relative `MOUSEEVENTF_MOVE`) paired with `Grab All Keys` and the configurable `Ctrl+Alt+G` escape chord across both main and pop-out viewports.
4. **Phase 4 — Pen / Stylus Pressure & High-Precision Trackpad Gestures** (`versyxdesk-core`, `versyxdesk-host`, `versyxdesk-app`): Forward Windows stylus hover, pressure (`0..=1024`), tilt (`-90..=90`), rotation (`0..=359`), barrel, and eraser state (`WM_POINTER*` → `0x37 PenEvent` → `InjectSyntheticPointerInput` `PT_PEN`), alongside smooth fractional high-precision trackpad scrolling and Direct Manipulation pinch-to-zoom (`0x38 PinchGestureEvent`).

### Mandatory Quality & Review Gate Workflow

After **each phase (Phases 1–4)** is implemented and passes local `cargo check`, `cargo clippy --all-targets -- -D warnings`, and `cargo test`:
1. Spawn a fresh read-only review subagent instructed to execute the full `/review-versyxdesk-pr` skill against the phase diff and surrounding invariants.
2. Fix **every Blocker, Warning, Suggestion, and Nit** raised by the review subagent.
3. Re-run `cargo check --locked --workspace`, `cargo clippy --locked --workspace --all-targets -- -D warnings`, and `cargo test --locked --workspace`.
4. Re-invoke `/review-versyxdesk-pr` on the updated diff and repeat until zero findings remain.
5. After Phase 4 completes, perform **Phase 5: Final Milestone Verification, Docs Sync & Full Final Review** across the entire `main...HEAD` diff (plus isolated live smoke testing) until clean.

---

## User Review Required

> [!IMPORTANT]
> **New Versyx Native v2 Wire Tags & Capability Gating (100% Backward Compatible)**
> Milestone 13 adds three strictly post-auth, human-only Client → Host binary tags (`0x36 RelativeMouseEvent`, `0x37 PenEvent`, `0x38 PinchGestureEvent`) and additive `#[serde(default)]` capability fields on `ClientAuthPayload`, `AuthResultPayload`, `MonitorInfo`, `VideoCodecConfigPayload`, and `VideoCodecStatusPayload`.
> - Legacy `<= v0.1.25` clients never receive secondary-monitor `0x44 VideoFrame` packets (which old clients silently drop) and continue receiving `0x10 FrameUpdate` tiles on secondary displays.
> - Legacy `<= v0.1.25` hosts never receive `0x36`, `0x37`, or `0x38` packets.
> - **Zero MCP/AI exposure:** Relative mouse, stylus pen, and pinch gestures are strictly human-only input paths and remain excluded from all 25 external MCP tools and built-in AI agents.

> [!NOTE]
> **Zero New External Crates & Zero Static `d3dcompiler_47.dll` Dependency**
> All Win32 APIs (`IDXGIOutput5`, `IDXGIOutput6`, `DISPLAYCONFIG_SDR_WHITE_LEVEL`, `ID3D11VideoDevice`, `IMFDXGIDeviceManager`, `RegisterRawInputDevices`, `GetPointerPenInfo`, `CreateSyntheticPointerDevice`, `InjectSyntheticPointerInput`) are already present in the locked `windows = "0.61"` crate (enabling existing internal feature flags only; `Cargo.lock` stays unchanged). For the Phase 1 GPU HDR compute shader, `d3dcompiler_47.dll` is loaded dynamically via `LoadLibraryW`/`GetProcAddress("D3DCompile")` with automatic fallback to an identical pure-Rust CPU LUT tone mapper so `VersyxDesk-Host.exe` keeps zero new static DLL imports.

## Open Questions

> [!IMPORTANT]
> Please confirm your preference on these two defaults (or approve to proceed with the recommended defaults):
> 1. **Default HDR-to-SDR Tone-Mapping Operator:**
>    - **(Recommended) White-Normalized ACES Filmic** — preserves normal Windows SDR desktop white (`#FFFFFF`) accurately using the host's live `DISPLAYCONFIG_SDR_WHITE_LEVEL` while smoothly rolling off >100% specular HDR highlights, with an in-sidebar switch to **Extended Reinhard (Luminance-Preserving)** when an HDR monitor is detected.
> 2. **Default Trackpad Pinch-to-Zoom Injection Mode on Host:**
>    - **(Recommended) Universal Smooth `Ctrl + High-Res Wheel` by default, with an optional toggle for Native 2-Finger Synthetic Touch (`PT_TOUCH`)** — `Ctrl + High-Res Wheel` zooms smoothly in VS Code, Chrome/Edge, Blender, CAD, Photoshop, Office, and PDFs without triggering Windows 11 Tablet Touch Mode spacing or hiding the cursor, while enabling **Touch Pinch** switches `0x38` to `CreateSyntheticPointerDevice(PT_TOUCH, 2)` for native Direct Manipulation pinch in Photos/OneNote/Paint (with automatic fallback to `Ctrl + Wheel` on Secure Desktop).

---

## End-to-End Architecture Overview

```mermaid
flowchart LR
    subgraph Host["VersyxDesk-Host (Windows DXGI + MF + Input Thread)"]
        DXGI["IDXGIOutput5::DuplicateOutput1<br/>BGRA8 / scRGB FP16 / PQ10"]
        HDR["GPU CS_5_0 HDR→SDR Tone Map<br/>(ACES / Reinhard + SDR White Level)<br/>with CPU LUT fallback"]
        VP["D3D11 Video Processor<br/>BGRA → Studio BT.709 NV12<br/>(4-slot GPU Ring Pool)"]
        MF["WinMfVideoEncoder<br/>IMFDXGIDeviceManager Zero-Copy<br/>(Primary + Secondary Monitors)"]
        INP["InputThreadHandle<br/>SendInput RelMouse / PT_PEN /<br/>High-Res Wheel & Pinch"]
    end

    subgraph Wire["Versyx Native v2 (TLS 1.3)"]
        VID["0x44 VideoFrame (mon 0..3)<br/>0x10 Lossless LZ4 Polish / Small Dirty"]
        CTL["0x36 RelativeMouse (13 B)<br/>0x37 PenEvent (20 B)<br/>0x38 PinchGesture (18 B)"]
    end

    subgraph Client["VersyxDesk-App + Core"]
        DEC["VideoDecodeWorker<br/>Per-Monitor MF Decoders (<= 4)<br/>Zero-Copy Arc Ping-Pong"]
        RAW["Win32 Subclasses<br/>WM_INPUT + ClipCursor<br/>WM_POINTER* (PT_PEN)"]
        DM["GPUI 0.3 Direct Manipulation<br/>Precision Scroll Accumulator<br/>+ on_pinch"]
        UI["Main Viewport + Side-by-Side<br/>+ Pop-Out MonitorWindowView"]
    end

    DXGI --> HDR --> VP --> MF --> VID --> DEC --> UI
    RAW --> CTL --> INP
    DM --> CTL
```

---

## Proposed Changes

---

### Phase 1: HDR-to-SDR Tone Mapping in DXGI Capture

**Goal:** Eliminate GDI fallback on Windows 11 HDR monitors by capturing `DXGI_FORMAT_R16G16B16A16_FLOAT` (and `DXGI_FORMAT_R10G10B10A2_UNORM`) via `IDXGIOutput5::DuplicateOutput1` and tone-mapping HDR surfaces to accurate sRGB `B8G8R8A8_UNORM` on the GPU (with bit-exact pure-Rust CPU fallback).

#### [NEW] [hdr.rs](../../../crates/versyxdesk-core/src/desktop/hdr.rs)
Pure-Rust HDR tone-mapping core shared across crates and unit-tested deterministically without requiring physical HDR hardware:
- `HdrToneMapOperator` enum (`Aces` [default], `Reinhard`) with serde `snake_case`.
- `HdrSurfaceKind` enum (`SdrBgra8`, `ScRgbFp16`, `Hdr10Pq10`, `Sdr10Bit`).
- `HdrDisplayMetadata`: `{ is_hdr: bool, sdr_white_nits: f32 (80..=480, default 200), max_luminance_nits: f32 (200..=4000, default 1000) }` with clamping & `sdr_white_scale() = (sdr_white_nits / 80.0).clamp(1.0, 6.0)`.
- IEEE-754 binary16 (`u16`) → `f32` conversion backed by a lazy 65,536-entry `OnceLock<Box<[f32; 65536]>>` LUT (`256 KiB`) + linear→sRGB 12-bit LUT (`4096` entries) for fast CPU fallback.
- Exact tone-mapping operators (matching the HLSL compute shader formula):
  - **White-Normalized ACES Filmic:** normalize `rgb / sdr_white_scale`, clamp negatives (scRGB out-of-gamut), map SDR `[0..1]` cleanly onto white-normalized Narkowicz ACES shoulder so `(1.0, 1.0, 1.0)` SDR white stays `#FFFFFF` while HDR `[1.0..peak]` smoothly compresses without harsh clipping.
  - **Luminance-Preserving Extended Reinhard:** compute Rec.709 luminance `L`, apply extended Reinhard `L_out = L * (1 + L / L_white^2) / (1 + L)` (with SDR-linear preservation below `0.85` and smooth shoulder above `0.85`), scale RGB by `L_out / L` to preserve UI/photo hues cleanly.
- `Hdr10Pq10` ST.2084 PQ EOTF + Rec.2020 → Rec.709 gamut matrix for `R10G10B10A2_UNORM` HDR10 outputs.
- `tonemap_scrgb_fp16_rect_to_bgra8(...)` and `tonemap_pq10_rect_to_bgra8(...)` supporting partial dirty rects and arbitrary row pitch.

#### [MODIFY] [mod.rs](../../../crates/versyxdesk-core/src/desktop/mod.rs), [types.rs](../../../crates/versyxdesk-core/src/types.rs), [native_proto.rs](../../../crates/versyxdesk-core/src/desktop/native_proto.rs)
- Export `pub mod hdr;` in `desktop/mod.rs`.
- Add `#[serde(default)] pub hdr: bool` to `MonitorInfo` (`types.rs`).
- Add additive `#[serde(default)]` fields:
  - `VideoCodecConfigPayload`: `pub hdr_tone_map: HdrToneMapOperator` (default `Aces`; sanitized automatically).
  - `VideoCodecStatusPayload`: `pub hdr_active: bool`, `pub hdr_tone_map: HdrToneMapOperator`.

#### [NEW] [hdr_gpu.rs](../../../crates/versyxdesk-host/src/hdr_gpu.rs)
GPU-accelerated D3D11 Compute Shader (`cs_5_0`) HDR→SDR converter on the DXGI `ID3D11Device`:
- Queries Windows SDR white level via `QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS)` + `DisplayConfigGetDeviceInfo(DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL)` matching the monitor's GDI device name (`\\.\DISPLAYx`) and `IDXGIOutput6::GetDesc1()` (`ColorSpace`, `MaxLuminance`).
- Dynamically loads `d3dcompiler_47.dll` (`LoadLibraryW` + `GetProcAddress("D3DCompile")`, cached once in `OnceLock`) to compile a compact HLSL `cs_5_0` shader with a `cbuffer` carrying `(sdr_white_scale, peak_scale, operator_id, surface_kind, width, height)`.
- Converts `ID3D11Texture2D` (`R16G16B16A16_FLOAT` or `R10G10B10A2_UNORM`) directly into an owned GPU `B8G8R8A8_UNORM` texture (`D3D11_BIND_UNORDERED_ACCESS | D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_RENDER_TARGET`) using 16×16 thread groups in `< 0.3 ms` at 4K — **zero FP16 CPU staging readback**, and ready to feed Phase 2's D3D11 Video Processor directly!
- If `d3dcompiler_47.dll` or CS_5_0 UAV creation fails on a basic/WARP adapter, returns `Err` cleanly so `DxgiCapturer` falls back seamlessly to the CPU FP16 staging + `versyxdesk_core::desktop::hdr::tonemap_*` path (still zero GDI fallback!).

#### [MODIFY] [capture.rs](../../../crates/versyxdesk-host/src/capture.rs), [video_encode.rs](../../../crates/versyxdesk-host/src/video_encode.rs), [main.rs](../../../crates/versyxdesk-host/src/main.rs)
- `enumerate_monitors()`: Query `IDXGIOutput6::GetDesc1()` per attached output to populate `MonitorInfo.hdr` (`ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020`).
- `DxgiCapturer::new`:
  - Prefer `output.cast::<IDXGIOutput5>()` → `DuplicateOutput1(&device, 0, &[DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R10G10B10A2_UNORM])`, falling back to `IDXGIOutput1::DuplicateOutput(&device)` if `IDXGIOutput5` is unsupported.
  - Capture `HdrDisplayMetadata` via `hdr_gpu::query_hdr_display_metadata(&output, &target.device_name)`.
  - Ensure `enable_per_monitor_dpi_awareness()` is invoked in `--session-worker` and `--headless` paths before any DXGI call (required by `DuplicateOutput1`).
- In both `DxgiCapturer::capture_frame` and `DxgiCapturer::capture_for_video`:
  - Accept `B8G8R8A8_UNORM`, `R16G16B16A16_FLOAT`, and `R10G10B10A2_UNORM` instead of returning `CaptureError::FallbackToGdi`.
  - When `tex_desc.Format` is `B8G8R8A8_UNORM`: run the exact existing zero-overhead SDR path.
  - When `tex_desc.Format` is `R16G16B16A16_FLOAT` or `R10G10B10A2_UNORM`: lazily initialize `GpuHdrToneMapper` (or CPU FP16/10-bit staging fallback), tone-map to `B8G8R8A8_UNORM` (full or partial dirty rects!), and proceed identically into tile encoding, video encoding, and 750ms lossless LZ4 polish!
  - Propagate `hdr_active` and live `hdr_tone_map` operator updates from `VideoCodecConfigPayload` without tearing down DXGI duplication.

#### [MODIFY] [controls_tab.rs](../../../crates/versyxdesk-app/src/sidebar/controls_tab.rs), [state.rs](../../../crates/versyxdesk-app/src/state.rs)
- When `vstat.hdr_active` is `true`, display a compact `HDR→SDR` pill badge in the Video Codec card and an **ACES / Reinhard** selector pill row (hidden when streaming SDR so SDR UI stays clutter-free).

**Phase 1 Review Gate:** Run `cargo check/clippy/test` → spawn `/review-versyxdesk-pr` subagent → fix all findings → repeat until clean.

---

### Phase 2: Zero-Copy D3D11 Video Pipeline & Multi-Monitor Hardware Video Codec

**Goal:** Eliminate CPU staging readbacks & CPU `BGRA→NV12` conversion on hardware video encoders via `IMFDXGIDeviceManager` + D3D11 Video Processor, and stream hardware H.264/HEVC video to subscribed secondary monitors with per-monitor client decoding.

#### [NEW] [d3d11_video.rs](../../../crates/versyxdesk-host/src/d3d11_video.rs)
Self-contained D3D11 GPU color-converter & MF DXGI device manager wrapper:
- `D3D11VideoContextBundle`:
  - Wraps `ID3D11Device` (created with `D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT` and `ID3D11Multithread::SetMultithreadProtected(true)`), `ID3D11DeviceContext`, `IMFDXGIDeviceManager` (`MFCreateDXGIDeviceManager` + `ResetDevice`), and reset token.
- `D3D11BgraToNv12Processor`:
  - Uses `ID3D11VideoDevice` + `ID3D11VideoContext` (+ `ID3D11VideoContext1` when available) to convert `B8G8R8A8_UNORM` (`DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709`) → `DXGI_FORMAT_NV12` (`DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709`) with auto-processing disabled (`VideoProcessorSetStreamAutoProcessingMode(vp, 0, false)`).
  - Maintains a persistent VRAM `gpu_input_tex` (`B8G8R8A8_UNORM`, `D3D11_USAGE_DEFAULT`) with a pre-created `ID3D11VideoProcessorInputView`, plus a **4-slot ring pool** of `DXGI_FORMAT_NV12` textures (`D3D11_USAGE_DEFAULT`, `D3D11_BIND_RENDER_TARGET`) with pre-created `ID3D11VideoProcessorOutputView`s so async hardware MFTs never race on an in-flight reference surface.
  - Exposes `convert_bgra_texture(&mut self, src_tex: &ID3D11Texture2D) -> Result<ID3D11Texture2D, String>` (`CopyResource` VRAM→VRAM + `VideoProcessorBlt` → returns next NV12 texture in ring, zero CPU stalls!).
  - **Drop-order discipline:** Holds no `MfRuntimeGuard` of its own (owned by `WinMfVideoEncoder` / `DxgiCapturer` strictly *before* `_mf: MfRuntimeGuard`).

#### [MODIFY] [capture.rs](../../../crates/versyxdesk-host/src/capture.rs)
- Request `D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT` in `DxgiCapturer::new` (gracefully retrying `BGRA_SUPPORT` alone if a driver lacks D3D11 Video), and enable `ID3D11Multithread::SetMultithreadProtected(true)`.
- Expose `d3d11_device(&self) -> Option<(ID3D11Device, ID3D11DeviceContext)>`.
- Add `capture_for_video_gpu(...)` (or extend `capture_for_video` with a GPU callback path):
  - When zero-copy GPU encoding is active:
    - If `lossless_text_refinement == false` OR DXGI dirty-rect metadata indicates `> 35%` area / `MoveRect`s / cooldown active: **zero `CopyResource(&staging)` and zero `Map(&staging)`!** Pass the VRAM `B8G8R8A8_UNORM` texture (either `desktop_tex` directly for SDR or Phase 1's `sdr_tex` for HDR) straight into `on_gpu_texture(&src_tex, w, h, is_kf)` and retain a VRAM copy (`last_gpu_sdr_tex`) so `encode_last_frame_lossless_lz4` copies VRAM → staging **only once** after 750ms of idle!
    - If `lossless_text_refinement == true` AND DXGI dirty rects cover `<= 35%` area with no moves: perform partial `CopySubresourceRegion` of ONLY those dirty rects to `staging` and emit strictly lossless LZ4 RGB444 tiles (keeping syntax-highlighted typing/carets crisp without 4:2:0 washout or full-screen staging readback!).
  - If GPU zero-copy is unavailable (GDI fallback, SW H.264, or non-D3D11-aware MFT), transparently use the existing CPU staging path.

#### [MODIFY] [video_encode.rs](../../../crates/versyxdesk-host/src/video_encode.rs)
- Extend `WinMfVideoEncoder::new` with optional `d3d11_device: Option<(ID3D11Device, ID3D11DeviceContext)>`.
- For hardware candidates (`HevcHw` / `H264Hw`), attempt `MFCreateDXGIDeviceManager`, `ResetDevice`, and `transform.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, mgr_ptr)` + `D3D11BgraToNv12Processor::new(...)` before media-type negotiation:
  - On success: set `zero_copy_gpu = true`; `encode_d3d11_texture(...)` converts BGRA→NV12 on GPU, wraps the NV12 texture via `MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, &nv12_tex, 0, false)` + `IMF2DBuffer::GetContiguousLength()` → `SetCurrentLength` → `ProcessInput` (keeping exact async MFT `pending_need_input` accounting!).
  - On failure (e.g. MFT rejects `MFT_MESSAGE_SET_D3D_MANAGER` or lacks `MF_SA_D3D11_AWARE`): drop the DXGI manager cleanly and continue on the existing CPU NV12 path with zero error visible to the user!
- **COM Drop Order:** Declare `d3d11_converter`, `dxgi_manager`, `transform`, `codec_api`, `event_gen`, `cached_out_sample` **strictly before** `_mf: MfRuntimeGuard`, and in `Drop` flush/EOS before detaching `MFT_MESSAGE_SET_D3D_MANAGER(0)`.
- Report `zero_copy_gpu: bool` in `VideoCodecStatusPayload`.

#### [MODIFY] [native_proto.rs](../../../crates/versyxdesk-core/src/desktop/native_proto.rs), [main.rs](../../../crates/versyxdesk-host/src/main.rs), [direct_native.rs](../../../crates/versyxdesk-core/src/desktop/direct_native.rs), [controls_tab.rs](../../../crates/versyxdesk-app/src/sidebar/controls_tab.rs)
- Add capability flags:
  - `ClientAuthPayload`: `#[serde(default)] pub multi_monitor_video_capable: bool`
  - `AuthResultPayload`: `#[serde(default)] pub multi_monitor_video_supported: bool`
  - `VideoCodecStatusPayload`: `#[serde(default)] pub zero_copy_gpu: bool`, `#[serde(default)] pub active_video_monitors: u32`
- **Host Secondary Monitor Video (`versyxdesk-host/src/main.rs`):**
  - Thread `host_video_caps`, `client_video_h264_capable`, `client_video_hevc_capable`, `client_multi_monitor_video_capable`, `video_config_rx`, and `writer_flush_ms` into `reconcile_secondary_captures` → `run_secondary_capture_thread`.
  - When `client_multi_monitor_video_capable` is `true`, give each secondary capture thread its own `HostVideoSession` (with zero-copy GPU pipeline + 750ms lossless LZ4 text polish + independent fallback `HEVC HW → H.264 HW → H.264 SW → Tiles` if GPU HW encoder session caps are reached on monitor 3/4), allowing `target_fps` up to `120`.
  - Track active streaming video monitor count in an `Arc<AtomicU32>` shared with the primary capture thread so `VideoCodecStatusPayload.active_video_monitors` reflects `1..=4` cleanly without secondary threads clobbering primary codec status.
- **Client Multi-Monitor Video Decoding (`versyxdesk-core/src/desktop/direct_native.rs`):**
  - Upgrade `VideoDecodeWorker` to maintain a bounded `HashMap<u32, MonitorDecoderSlot>` (keyed by `monitor_index`, hard-capped at `MAX_SUBSCRIBED_MONITORS = 4`) on the single lazy `"versyxdesk-mf-video-dec"` thread, with a `PruneMonitors(Vec<u32>)` command that immediately drops unsubscribed decoders & DPB memory.
  - Route incoming `NativeMessage::VideoFrame(vf)` with `vf.monitor_index != primary_mon` (when subscribed) through `VideoDecodeWorker` using per-monitor ping-pong `Arc<Vec<u8>>` buffers (zero 33 MB clones/frame) and publish via `DirectNativeEvent::MonitorFrame { monitor_index, frame }`.
  - Track per-monitor decode error counters independently so a transient decode error on monitor 1 requests a keyframe without resetting monitor 0.
- **Client UI (`versyxdesk-app`):**
  - Show `Zero-Copy GPU` pill / suffix and multi-monitor video display count in Controls → Video Codec card.

**Phase 2 Review Gate:** Run `cargo check/clippy/test` → spawn `/review-versyxdesk-pr` subagent → fix all findings → repeat until clean.

---

### Phase 3: Relative Mouse Lock Mode (3D / CAD / Creative Apps)

**Goal:** Enable raw unbounded relative mouse motion (`WM_INPUT` + `ClipCursor` → `0x36 RelativeMouseEvent` → Win32 `SendInput` relative `MOUSEEVENTF_MOVE`) paired with `Grab All Keys` and the configured `Ctrl+Alt+G` escape chord so Blender, CAD suites, Unreal/Unity, and 3D viewports orbit seamlessly.

#### [MODIFY] [native_proto.rs](../../../crates/versyxdesk-core/src/desktop/native_proto.rs), [direct_native.rs](../../../crates/versyxdesk-core/src/desktop/direct_native.rs), [session_manager.rs](../../../crates/versyxdesk-core/src/desktop/session_manager.rs), [types.rs](../../../crates/versyxdesk-core/src/types.rs)
- Capability flags:
  - `ClientAuthPayload`: `#[serde(default)] pub relative_mouse_capable: bool`
  - `AuthResultPayload`: `#[serde(default)] pub relative_mouse_supported: bool`
  - `SessionInfo`: `#[serde(default)] pub relative_mouse_supported: bool`
  - `UiPreferences`: `#[serde(default = "default_relative_mouse_sensitivity_pct")] pub relative_mouse_sensitivity_pct: u16` (`25..=300`, default `100` = `1.0×`).
- Wire tag **`0x36` (`TAG_RELATIVE_MOUSE_EVENT`)** — exact **13-byte** binary frame:
  ```text
  [dx: i32 BE][dy: i32 BE][button_mask: u8][wheel_delta_y: i16 BE][wheel_delta_x: i16 BE]
  ```
  - `button_mask`: `0x01` Left, `0x02` Middle, `0x04` Right, `0x08` X1 (Back), `0x10` X2 (Forward).
  - Strict validation: exact 13-byte body; clamp `dx`/`dy` to `[-32_768..=32_768]`.
- Coalescing in `direct_native.rs` outbound queue: coalesce consecutive pure-motion `RelativeMouse` messages (summing `dx`/`dy` with saturating clamp) when `button_mask` and wheels are unchanged so 1000 Hz mice never build latency queues and never drop button edges.
- `DesktopSession::send_human_relative_mouse(dx, dy, button_mask, wheel_y, wheel_x)`: strictly gated on `is_human_input_mode`, `connected`, `input_allowed`, and `relative_mouse_supported`; triggers human preemption of any active AI input lease.

#### [MODIFY] [input.rs](../../../crates/versyxdesk-host/src/input.rs), [main.rs](../../../crates/versyxdesk-host/src/main.rs)
- Add `InputCommand::RelativeMouse { dx, dy, button_mask, wheel_delta_y, wheel_delta_x }` and `InputThreadHandle::send_relative_mouse(...)`.
- Implement `InputInjector::inject_relative_mouse(...)`:
  - Dispatches Win32 `SendInput` with pure relative `MOUSEEVENTF_MOVE` (no `MOUSEEVENTF_ABSOLUTE` / `MOUSEEVENTF_VIRTUALDESK`).
  - Handles Left/Middle/Right + `MOUSEEVENTF_XDOWN`/`MOUSEEVENTF_XUP` (`XBUTTON1 = 0x0001`, `XBUTTON2 = 0x0002`) + `MOUSEEVENTF_WHEEL`/`MOUSEEVENTF_HWHEEL`.
  - Updates `release_all()` to release `X1`/`X2` alongside L/M/R buttons on disconnect or `allow_input` disable.
- Handle `NativeMessage::RelativeMouseEvent` in `versyxdesk-host/src/main.rs` gated on `client_relative_mouse_capable && scope_perms.allow_input && reader_shared.allow_input.load(Ordering::Relaxed)`.

#### [NEW] [relative_mouse.rs](../../../crates/versyxdesk-app/src/relative_mouse.rs)
Lock-free Win32 Raw Input (`WM_INPUT`) + `ClipCursor` manager composing cleanly with `keyboard_grab.rs`:
- Pure-Rust `RelativeMouseScaler` (unit-testable): applies `sensitivity_pct` (`25..=300`) with fractional remainder accumulation (`rem_x`, `rem_y`) so sub-pixel sensitivity never loses 1-count micro-movements, plus button-mask bit tracking (`RI_MOUSE_*_DOWN/UP`).
- ComCtl32 window subclass (`SetWindowSubclass`, ID `0x5658_524D` `"VXRM"`):
  - **Engage (`lock_window(hwnd, canvas_screen_rect, route)`):**
    1. Registers `RAWINPUTDEVICE { usUsagePage: 0x01, usUsage: 0x02, dwFlags: 0, hwndTarget: hwnd }`.
    2. Calls `ClipCursor(Some(&clip_rect))` constrained inside the live viewport canvas screen rect (re-centering with `SetCursorPos` if pointer approaches rect boundary).
    3. Hides OS cursor via `set_window_os_cursor_hidden(hwnd, true)`.
  - **Fast-path `WM_INPUT`:** reads `GetRawInputData` into a stack buffer (zero heap allocation, zero GPUI borrow!), filters `RIM_TYPEMOUSE` & `(usFlags & MOUSE_MOVE_ABSOLUTE) == 0`, computes deltas/buttons/wheels, and sends directly onto a dedicated `mpsc::UnboundedSender<RelativeMousePacket>` drained directly into `DesktopSession::send_human_relative_mouse` (sub-millisecond latency bypassing GPUI's 60 Hz frame loop!).
  - **Unbreakable Auto-Release:** `WM_KILLFOCUS`, `WM_CANCELMODE`, `WM_ACTIVATE(WA_INACTIVE)`, and `WM_NCDESTROY` immediately call `ClipCursor(None)`, unregister `RIDEV_REMOVE`, restore the OS cursor, send a zero-button release packet, and notify GPUI via channel so the user's mouse can **never** get trapped!

#### [MODIFY] [Cargo.toml](../../../crates/versyxdesk-app/Cargo.toml), [state.rs](../../../crates/versyxdesk-app/src/state.rs), [viewport.rs](../../../crates/versyxdesk-app/src/viewport.rs), [topbar.rs](../../../crates/versyxdesk-app/src/topbar.rs), [controls_tab.rs](../../../crates/versyxdesk-app/src/sidebar/controls_tab.rs), [monitor_window.rs](../../../crates/versyxdesk-app/src/monitor_window.rs)
- Add `Win32_UI_Input` to `crates/versyxdesk-app/Cargo.toml`.
- Pair Relative Mouse Lock with `Grab All Keys`:
  - Toggling Relative Mouse Lock ON automatically engages `Grab All Keys` (unless already enabled); pressing the configured `KeyboardGrabEscapeChord` (`Ctrl+Alt+G` default) immediately unlocks Relative Mouse Lock + releases held buttons + disarms Grab!
  - While locked on a canvas, suppress duplicate absolute GPUI `on_mouse_move`/`on_mouse_down`/`on_mouse_up`/`on_scroll` events and custom cursor rendering (preventing absolute cursor teleportation).
  - Surface toggle + sensitivity preset (`0.5×` / `1.0×` / `1.5×` / `2.0×`) in the Display/Input TopBar popover, Fullscreen Floating Pill (`Rel Mouse` button alongside `Grab`), Controls sidebar, and pop-out `MonitorWindowView`, plus a concise bottom-center lock hint pill (`Relative Mouse Locked · Press Ctrl+Alt+G to release`).

**Phase 3 Review Gate:** Run `cargo check/clippy/test` → spawn `/review-versyxdesk-pr` subagent → fix all findings → repeat until clean.

---

### Phase 4: Pen / Stylus Pressure & High-Precision Trackpad Gestures

**Goal:** Forward Windows stylus hover, pressure, tilt, rotation, barrel, and eraser via `WM_POINTER*` → `InjectSyntheticPointerInput`, and upgrade trackpad scrolling & pinch-to-zoom to smooth sub-pixel precision across main, side-by-side, and pop-out viewports.

#### [MODIFY] [native_proto.rs](../../../crates/versyxdesk-core/src/desktop/native_proto.rs), [direct_native.rs](../../../crates/versyxdesk-core/src/desktop/direct_native.rs), [session_manager.rs](../../../crates/versyxdesk-core/src/desktop/session_manager.rs), [types.rs](../../../crates/versyxdesk-core/src/types.rs)
- Capability flags:
  - `ClientAuthPayload`: `#[serde(default)] pub pen_input_capable: bool`, `#[serde(default)] pub precision_gesture_capable: bool`
  - `AuthResultPayload`: `#[serde(default)] pub pen_input_supported: bool`, `#[serde(default)] pub precision_gesture_supported: bool`
  - `SessionInfo`: `#[serde(default)] pub pen_input_supported: bool`, `#[serde(default)] pub precision_gesture_supported: bool`
  - `UiPreferences`: `#[serde(default)] pub pinch_gesture_mode: PinchGestureMode` (`CtrlWheel` [default] | `TouchPinch`).
- Wire tag **`0x37` (`TAG_PEN_EVENT`)** — exact **20-byte** binary frame (`NativePenEvent`):
  ```text
  [monitor_index: u32 BE][x: i32 BE][y: i32 BE][phase: u8][pen_flags: u8][pressure: u16 BE][tilt_x: i8][tilt_y: i8][rotation: u16 BE]
  ```
  - `PenPhase`: `0=HoverEnter`, `1=HoverMove`, `2=Down`, `3=Move`, `4=Up`, `5=HoverLeave`, `6=Cancel`.
  - `pen_flags`: `0x01=Barrel`, `0x02=Inverted`, `0x04=Eraser`.
  - Validation clamps `pressure` (`0..=1024`), `tilt_x`/`tilt_y` (`-90..=90`), `rotation` (`0..=359`), rejects unknown `phase` > 6.
- Wire tag **`0x38` (`TAG_PINCH_GESTURE_EVENT`)** — exact **18-byte** binary frame (`NativePinchGestureEvent`):
  ```text
  [monitor_index: u32 BE][x: i32 BE][y: i32 BE][phase: u8][flags: u8][scale_delta_ppm: i32 BE]
  ```
  - `PinchPhase`: `0=Start`, `1=Update`, `2=End`, `3=Cancel`.
  - `flags`: `bit 0` = `prefer_touch_pinch` (`0` = smooth `Ctrl + High-Res Wheel`, `1` = 2-finger synthetic `PT_TOUCH` pinch).
  - `scale_delta_ppm`: clamped `[-500_000..=500_000]` (`+100_000` = `+10%` zoom in).
- Add pure-Rust `PrecisionScrollAccumulator` (unit-tested in `versyxdesk-core` or `versyxdesk-app`) handling both `ScrollDelta::Lines` (notched mouse wheel → `±120` per detent) and `ScrollDelta::Pixels` (Direct Manipulation precision touchpad → fractional remainder accumulator emitting fine-grained `i16` wheel deltas without dropping sub-pixel movement or jumping to `±120`, and normalizing horizontal wheel sign cleanly!).

#### [MODIFY] [Cargo.toml](../../../crates/versyxdesk-host/Cargo.toml), [input.rs](../../../crates/versyxdesk-host/src/input.rs), [main.rs](../../../crates/versyxdesk-host/src/main.rs)
- Add `Win32_UI_Controls`, `Win32_UI_Input`, `Win32_UI_Input_Pointer` to `crates/versyxdesk-host/Cargo.toml`.
- On `"versyxdesk-host-input"` thread (`InputInjector`):
  - **Synthetic Pen (`inject_pen`):**
    - Lazily create `HSYNTHETICPOINTERDEVICE` (`CreateSyntheticPointerDevice(PT_PEN, 1, POINTER_FEEDBACK_DEFAULT)`) on first `PenEvent`; destroy via RAII Drop / desktop switch / `release_all()`.
    - Track strict pen state machine (`pen_in_range`, `pen_in_contact`, `last_pen_pos`) so `DOWN` / `UPDATE` / `UP` / `LEAVE` transitions are always legal for Windows Ink even across dropped packets; in `release_all()`, cleanly lift any active pen contact before destroying the device.
    - Populate `POINTER_PEN_INFO` (`ptPixelLocation` in virtual desktop global coords, `pressure`, `tiltX`, `tiltY`, `rotation`, `penFlags`, `penMask`).
    - Automatic graceful fallback to `inject_mouse` if `CreateSyntheticPointerDevice` or `InjectSyntheticPointerInput` fails (e.g. on `Winlogon` UAC / Lock Screen desktop).
  - **Pinch-to-Zoom (`inject_pinch`):**
    - When `prefer_touch_pinch == true`: lazily create `CreateSyntheticPointerDevice(PT_TOUCH, 2, POINTER_FEEDBACK_NONE)` and inject two symmetric touch contacts expanding/contracting around `(gx, gy)` clamped inside monitor bounds, lifting cleanly on `End`/`Cancel`/`release_all()` (falling back to `Ctrl + Wheel` if synthetic touch fails).
    - When `prefer_touch_pinch == false` (default) or on fallback: accumulate `scale_delta_ppm` into smooth high-res `Ctrl + MOUSEEVENTF_WHEEL` deltas (atomically pressing/releasing virtual `Ctrl` around the zoom burst without clobbering user-held physical `Ctrl`, tracked cleanly in `InputInjector` and cleaned up on `End`/`Cancel`/`release_all()`).
- Wire `0x37 PenEvent` and `0x38 PinchGestureEvent` in `versyxdesk-host/src/main.rs` gated on negotiated capabilities + `scope_perms.allow_input && shared.allow_input`.

#### [NEW] [pen_input.rs](../../../crates/versyxdesk-app/src/pen_input.rs)
Lock-free ComCtl32 window subclass (`SetWindowSubclass`, ID `0x5658_504E` `"VXPN"`) capturing Windows Ink `WM_POINTER*` stylus messages on both main and pop-out `HWND`s:
- Intercepts **only** `PT_PEN` (`GetPointerType == PT_PEN`); passes `PT_MOUSE` and `PT_TOUCH` untouched to `DefSubclassProc`.
- Reads `GetPointerPenInfoHistory` (capped at 16 samples/message, oldest→newest) or `GetPointerPenInfo` to preserve full 240 Hz Surface/Wacom stroke fidelity.
- Converts screen coords → client coords → logical pixels via `GetDpiForWindow(hwnd) / 96.0`, hit-tests against the active viewport canvas rect (supports primary, side-by-side panes, and pop-out `MonitorWindowView`!).
- Passes through to GPUI whenever the stylus touches VersyxDesk chrome (TopBar, Sidebar, Modals), Draw Mode, Watch Mode, or a non-pen-capable session; when hitting an interactive remote canvas, emits `NativePenEvent` directly over the low-latency channel and returns `LRESULT(0)` to prevent duplicate synthesized mouse events.
- Tracks active contact pointer ID so drags exiting the canvas terminate cleanly with `Up` / `Cancel` without leaving a stuck remote pen.

#### [MODIFY] [Cargo.toml](../../../crates/versyxdesk-app/Cargo.toml), [viewport.rs](../../../crates/versyxdesk-app/src/viewport.rs), [monitor_window.rs](../../../crates/versyxdesk-app/src/monitor_window.rs), [topbar.rs](../../../crates/versyxdesk-app/src/topbar.rs), [state.rs](../../../crates/versyxdesk-app/src/state.rs)
- Add `Win32_UI_HiDpi` and `Win32_UI_Input_Pointer` to `crates/versyxdesk-app/Cargo.toml`.
- Upgrade `.on_scroll(...)` in `viewport.rs` (primary + side-by-side) and `monitor_window.rs` to use `PrecisionScrollAccumulator` (smooth sub-pixel precision touchpad scrolling + crisp notched wheel detents + correct horizontal sign).
- Wire `.on_pinch(...)` on primary, side-by-side, and pop-out canvases to emit `0x38 PinchGestureEvent` (or legacy smooth `Ctrl + Wheel` fallback on `< v0.1.26` hosts).
- Register/update `pen_input` canvas targets on main window and pop-out `MonitorWindowView`s, cleaning up on close/detach/draw-mode.
- Add compact **Precision Input** controls (`Relative Mouse`, `Sensitivity`, `Pinch Zoom Mode: Ctrl+Wheel / Touch`) inside the TopBar Display/Input popover and Controls sidebar.

**Phase 4 Review Gate:** Run `cargo check/clippy/test` → spawn `/review-versyxdesk-pr` subagent → fix all findings → repeat until clean.

---

### Phase 5: Final Milestone Verification, Docs Sync & Full Final Review

1. Update [docs/ROADMAP.md](../../../docs/ROADMAP.md) (mark Milestone 13 items `[~]` / `[x]` appropriately), [docs/NATIVE-PROTOCOL.md](../../../docs/NATIVE-PROTOCOL.md) (document `0x36`, `0x37`, `0x38`, HDR DXGI, zero-copy GPU video, and multi-monitor video), and [AGENTS.md](../../../AGENTS.md) if any new invariants or files were added.
2. Run full automated test, lint, and locked check suite across all 3 crates.
3. Run an isolated live smoke test (`versyxdesk-host --bind 127.0.0.1 --port 14685 --data-dir %TEMP%\...` + `versyxdesk` with isolated `VERSYXDESK_DATA_DIR` / `VERSYXDESK_PORT`) verifying DXGI video streaming, zero-copy logs, Relative Mouse Lock + `Ctrl+Alt+G` escape, and Sandbox UI layout.
4. Spawn a **final read-only `/review-versyxdesk-pr` subagent** reviewing the complete `main...HEAD` diff across all four phases; resolve any remaining blockers, warnings, suggestions, or nits and re-verify until completely clean.
5. Write `walkthrough.md` summarizing all changes, review rounds, and verification results.

---

## Verification Plan

### Automated Tests

Run from repository root after every phase and after every review-fix cycle:

```powershell
cargo check --locked --workspace
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
```

Targeted unit & integration test coverage added per phase:
- **Phase 1 (`versyxdesk-core/src/desktop/hdr.rs`, `versyxdesk-host/src/capture.rs`):**
  - IEEE-754 FP16→F32 LUT accuracy (`0.0`, `1.0`, `10.0`, `-0.5`, NaN/Inf/subnormals).
  - ACES & Extended Reinhard tone-mapping curves: SDR white preservation (`1.0 * sdr_white_scale -> 255`), monotonic highlight compression (`2.0..10.0` never hard-clips identically or wraps), negative scRGB clamping, PQ10 ST.2084 decoding & Rec.2020→Rec.709 conversion.
  - Row-pitched partial dirty-rect tone-mapping accuracy and `VideoCodecConfigPayload`/`MonitorInfo` backward-compatible JSON deserialization.
- **Phase 2 (`versyxdesk-host/src/video_encode.rs`, `versyxdesk-host/src/main.rs`, `versyxdesk-core/src/desktop/direct_native.rs`, `engine_tests.rs`):**
  - Live Windows D3D11 + `IMFDXGIDeviceManager` + `ID3D11VideoProcessor` BGRA→NV12→HW H.264 encode→decode loopback test verifying BT.709 pixel fidelity (gracefully skipping on headless environments lacking D3D11 Video HW MFTs).
  - Capability negotiation tests proving legacy `<= v0.1.25` clients (`multiMonitorVideoCapable: false`) keep receiving tile frames on secondary monitors while modern clients receive hardware video.
  - Multi-monitor `VideoDecodeWorker` routing, per-monitor DPB isolation, unsubscribe pruning, and independent error recovery tests.
- **Phase 3 (`versyxdesk-core/src/desktop/native_proto.rs`, `versyxdesk-app/src/relative_mouse.rs`, `versyxdesk-host/src/input.rs`):**
  - `0x36 RelativeMouseEvent` round-trip wire encoding/decoding, exact-length rejection, delta clamping, and X1/X2 button mask handling.
  - `RelativeMouseScaler` sensitivity scaling & fractional accumulator drift-free tests (`0.5×`, `1.5×`, `2.0×`) and pure-motion coalescing tests ensuring button edges are never merged/dropped.
  - Legacy host gating (never sending `0x36` when `relative_mouse_supported == false`) and MCP/non-human exclusion verification.
- **Phase 4 (`versyxdesk-core/src/desktop/native_proto.rs`, `versyxdesk-host/src/input.rs`, `versyxdesk-app/src/pen_input.rs`):**
  - `0x37 PenEvent` and `0x38 PinchGestureEvent` wire serialization, malformed length/phase rejection, and bounds clamping (`pressure 0..=1024`, `tilt -90..=90`, `rotation 0..=359`, `scale_delta_ppm`).
  - Host `InputInjector` pen state machine tests (preventing illegal duplicate `DOWN`, orphan `UP`, and ensuring `release_all` lifts active pen contacts and releases virtual `Ctrl` from pinch zoom).
  - `PrecisionScrollAccumulator` unit tests verifying smooth sub-pixel trackpad accumulation, horizontal sign conventions, phase resets, and notched mouse wheel `±120` parity.

### Manual Verification (Live Windows Testing)

1. **HDR Capture:** Enable Windows 11 HDR (`Win+Alt+B`) on a host display (or inspect logs on SDR/HDR monitors) → verify `DxgiCapturer` stays on DXGI (zero GDI fallback), SDR white text matches native brightness, HDR highlights compress cleanly, and toggling ACES ↔ Reinhard updates live.
2. **Zero-Copy GPU Video & Multi-Monitor Video:** Connect to a local loopback `versyxdesk-host` (`--bind 127.0.0.1 --port 14685`) with 2 monitors (Side-by-Side and Pop-Out window) → verify Controls → Video Codec displays `Zero-Copy GPU`, secondary monitors stream smooth hardware video, and unsubscribing / switching to `Tiles` cleanly drops decoders with flat VRAM.
3. **Relative Mouse Lock:** Toggle Relative Mouse Lock on a live session (and in Fullscreen + Pop-Out) → verify raw 360° camera rotation works in a 3D app / viewport, clicking does not teleport the cursor, `Alt+Tab` / `Win` are grabbed, and both `Ctrl+Alt+G` and focus loss (`Alt+Tab` from another monitor / UAC) unconditionally release the cursor lock.
4. **Pen & Precision Trackpad:** Verify smooth two-finger vertical/horizontal trackpad scrolling and pinch-to-zoom (both `Ctrl+Wheel` and `Touch Pinch` modes) on the viewport, and (if a pen/stylus digitizer is present) verify variable stroke pressure, tilt, eraser, and UI chrome click-through in Paint / OneNote / Krita / Blender.
