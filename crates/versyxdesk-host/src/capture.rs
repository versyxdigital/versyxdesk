use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};
use versyxdesk_core::desktop::hdr::{
    HdrDisplayMetadata, HdrSurfaceKind, HdrToneMapOperator, tonemap_r10g10b10a2_rect_to_bgra8,
    tonemap_scrgb_fp16_rect_to_bgra8_ex,
};
use versyxdesk_core::desktop::native_proto::{
    MoveRect, NativeCursorShapeUpdate, NativeFrameUpdate, StandardCursorKind, TileEncodeScratch,
    build_standard_cursor_update, clamp_cursor_rgba_dimensions, decode_dxgi_pointer_shape_to_rgba,
    encode_cursor_shape_rgba, encode_dirty_tile_from_bgra_with_scratch,
};
use versyxdesk_core::types::MonitorInfo;

#[cfg(target_os = "windows")]
use windows::Win32::Foundation::{HMODULE, POINT, RECT};
#[cfg(target_os = "windows")]
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
#[cfg(target_os = "windows")]
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BOX, D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE,
    D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING,
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
};
#[cfg(target_os = "windows")]
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R10G10B10A2_UNORM,
    DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_SAMPLE_DESC,
};
#[cfg(target_os = "windows")]
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_INVALID_CALL, DXGI_ERROR_MORE_DATA,
    DXGI_ERROR_NOT_FOUND, DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO,
    DXGI_OUTDUPL_MOVE_RECT, DXGI_OUTDUPL_POINTER_SHAPE_INFO, IDXGIAdapter, IDXGIFactory1,
    IDXGIOutput, IDXGIOutput1, IDXGIOutput5, IDXGIOutputDuplication, IDXGIResource,
};
#[cfg(target_os = "windows")]
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleBitmap,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits,
    GetObjectW, HBITMAP, HDC, HGDIOBJ, RGBQUAD, ReleaseDC, SRCCOPY, SelectObject,
};
#[cfg(target_os = "windows")]
use windows::Win32::UI::WindowsAndMessaging::{
    CURSOR_SHOWING, CURSORINFO, GetCursorInfo, GetIconInfo, GetSystemMetrics, HCURSOR, ICONINFO,
    IDC_APPSTARTING, IDC_ARROW, IDC_CROSS, IDC_HAND, IDC_HELP, IDC_IBEAM, IDC_NO, IDC_SIZEALL,
    IDC_SIZENESW, IDC_SIZENS, IDC_SIZENWSE, IDC_SIZEWE, IDC_UPARROW, IDC_WAIT, IMAGE_CURSOR,
    LR_DEFAULTSIZE, LR_SHARED, LoadImageW, SM_CXSCREEN, SM_CYSCREEN,
};
#[cfg(target_os = "windows")]
use windows::core::{Interface, PCWSTR};

#[derive(Debug, Default)]
pub struct CaptureOutput {
    pub frame: Option<(NativeFrameUpdate, bool)>,
    pub cursor: Option<NativeCursorShapeUpdate>,
}

/// Frame payload yielded by [`DesktopCapturer::capture_for_video_gpu`].
#[cfg(target_os = "windows")]
pub enum VideoCaptureFrame<'a> {
    /// VRAM `B8G8R8A8_UNORM` texture (zero CPU staging readback). Callback returns `true` when
    /// handled on GPU, or `false` to request an automatic CPU staging fallback for this frame.
    GpuTexture(&'a ID3D11Texture2D),
    /// CPU-mapped BGRA8888 slice (GDI bootstrap, SW H.264, CPU HDR fallback, or GPU step-down).
    CpuBgra { bgra: &'a [u8], row_pitch: usize },
}

#[derive(Debug, Clone)]
pub struct EnumeratedMonitor {
    pub info: MonitorInfo,
    pub device_name: String,
    pub adapter_index: u32,
    pub output_index: u32,
}

#[derive(Debug)]
pub enum CaptureError {
    ReinitRequired(String),
    FallbackToGdi(String),
    /// Shared DXGI owner departed or output geometry changed; follower should immediately drop
    /// its shared lease, resync monitors/desktop, and promote to direct DXGI (or re-follow).
    PromoteToDxgi,
}

/// Collapses multi-line Windows HRESULT descriptions (e.g. `...\r\nEnable the D3D debug layer...`)
/// into a clean single-line diagnostic string so `host.log` stays line-oriented and parseable.
fn collapse_multiline_error(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(target_os = "windows")]
fn format_dxgi_acquire_error(err: &windows::core::Error) -> String {
    if err.code() == DXGI_ERROR_ACCESS_LOST {
        "DXGI_ERROR_ACCESS_LOST".to_string()
    } else if err.code() == DXGI_ERROR_INVALID_CALL {
        "DXGI_ERROR_INVALID_CALL".to_string()
    } else {
        format!("AcquireNextFrame: {}", collapse_multiline_error(&err.to_string()))
    }
}

impl std::fmt::Display for CaptureError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CaptureError::ReinitRequired(s) => write!(f, "Capture reinit required: {s}"),
            CaptureError::FallbackToGdi(s) => write!(f, "Switching to GDI capture: {s}"),
            CaptureError::PromoteToDxgi => write!(f, "Promoting shared DXGI follower to direct DXGI"),
        }
    }
}

/// Process-wide epoch for lock-free millisecond timestamps inside [`SharedOutputSlot`].
static SHARED_DXGI_EPOCH: OnceLock<Instant> = OnceLock::new();

fn shared_dxgi_now_ms() -> u64 {
    let epoch = *SHARED_DXGI_EPOCH.get_or_init(Instant::now);
    epoch.elapsed().as_millis().min(u64::MAX as u128) as u64
}

/// Process-wide per-output DXGI sharing hub so multiple concurrent viewers on the same monitor
/// never collide on Windows' single-`IDXGIOutputDuplication`-per-output limit (`E_INVALIDARG`).
static SHARED_DXGI_HUB: OnceLock<SharedDxgiHub> = OnceLock::new();

fn shared_dxgi_hub() -> &'static SharedDxgiHub {
    SHARED_DXGI_HUB.get_or_init(SharedDxgiHub::new)
}

/// Immutable SDR/tone-mapped BGRA8888 frame published by the active DXGI owner and shared across
/// all concurrent followers on the same `(adapter_index, output_index)` via `Arc`.
struct SharedDxgiFrame {
    seq: u64,
    width: u32,
    height: u32,
    hdr_active: bool,
    bgra: Vec<u8>,
    recycle_pool: Weak<Mutex<Vec<Vec<u8>>>>,
    follower_count_ref: Weak<AtomicUsize>,
}

impl Drop for SharedDxgiFrame {
    fn drop(&mut self) {
        if self.bgra.is_empty() {
            return;
        }
        // Only recycle while followers remain attached; once the last follower leaves, release
        // the 8–33 MiB buffer back to the OS immediately.
        let has_followers = self
            .follower_count_ref
            .upgrade()
            .is_some_and(|c| c.load(Ordering::Relaxed) > 0);
        if !has_followers {
            return;
        }
        if let Some(pool) = self.recycle_pool.upgrade()
            && let Ok(mut guard) = pool.lock()
            && guard.len() < 2
        {
            guard.push(std::mem::take(&mut self.bgra));
        }
    }
}

#[derive(Default)]
struct SharedOutputState {
    has_owner: bool,
    owner_epoch: u64,
    follower_count: usize,
    next_seq: u64,
    latest_frame: Option<Arc<SharedDxgiFrame>>,
}

struct SharedOutputSlot {
    state: Mutex<SharedOutputState>,
    cvar: Condvar,
    /// Fast-path atomic mirror of `state.follower_count` so single-client DXGI owners pay only
    /// a single relaxed atomic load per frame (zero mutex locks, zero VRAM readbacks).
    follower_count_atomic: Arc<AtomicUsize>,
    /// Set when a follower needs an immediate initial frame on an idle desktop.
    snapshot_requested: AtomicBool,
    /// Milliseconds since [`SHARED_DXGI_EPOCH`] of the owner's last capture tick or publish.
    owner_last_tick_ms: AtomicU64,
    /// Up to 2 recycled full-frame BGRA buffers while followers are attached (prevents 60 FPS
    /// `VirtualAlloc`/`VirtualFree` page-fault churn). Never locked while holding `state`.
    recycle_pool: Arc<Mutex<Vec<Vec<u8>>>>,
}

impl SharedOutputSlot {
    fn new() -> Self {
        Self {
            state: Mutex::new(SharedOutputState::default()),
            cvar: Condvar::new(),
            follower_count_atomic: Arc::new(AtomicUsize::new(0)),
            snapshot_requested: AtomicBool::new(false),
            owner_last_tick_ms: AtomicU64::new(0),
            recycle_pool: Arc::new(Mutex::new(Vec::with_capacity(2))),
        }
    }

    fn take_recycled_buffer(&self, expected_len: usize) -> Vec<u8> {
        if let Ok(mut pool) = self.recycle_pool.lock()
            && let Some(mut buf) = pool.pop()
        {
            if buf.capacity() > expected_len.saturating_mul(2) {
                return vec![0u8; expected_len];
            }
            buf.resize(expected_len, 0);
            return buf;
        }
        vec![0u8; expected_len]
    }

    fn clear_recycle_pool(&self) {
        if let Ok(mut pool) = self.recycle_pool.lock() {
            pool.clear();
            pool.shrink_to_fit();
        }
    }
}

struct SharedDxgiHub {
    slots: Mutex<HashMap<(u32, u32), Arc<SharedOutputSlot>>>,
}

enum SlotAcquisition {
    Owner(DxgiOwnerLease),
    Follower(DxgiFollowerLease),
}

enum WaitFrameOutcome {
    Frame(Arc<SharedDxgiFrame>),
    Timeout,
    OwnerDeparted,
}

impl SharedDxgiHub {
    fn new() -> Self {
        Self {
            slots: Mutex::new(HashMap::new()),
        }
    }

    fn acquire_or_follow(&self, key: (u32, u32)) -> SlotAcquisition {
        let slot = {
            let mut map = self.slots.lock().unwrap_or_else(|e| e.into_inner());
            Arc::clone(
                map.entry(key)
                    .or_insert_with(|| Arc::new(SharedOutputSlot::new())),
            )
        };

        let mut state = slot.state.lock().unwrap_or_else(|e| e.into_inner());
        if !state.has_owner {
            state.has_owner = true;
            state.owner_epoch = state.owner_epoch.wrapping_add(1).max(1);
            state.next_seq = 0;
            let old = state.latest_frame.take();
            let owner_epoch = state.owner_epoch;
            slot.owner_last_tick_ms
                .store(shared_dxgi_now_ms(), Ordering::Relaxed);
            if state.follower_count > 0 {
                slot.snapshot_requested.store(true, Ordering::Release);
            }
            drop(state);
            drop(old);
            SlotAcquisition::Owner(DxgiOwnerLease { slot, owner_epoch })
        } else {
            state.follower_count = state.follower_count.saturating_add(1);
            slot.follower_count_atomic
                .store(state.follower_count, Ordering::Release);
            if state.latest_frame.is_none() {
                slot.snapshot_requested.store(true, Ordering::Release);
            }
            let owner_epoch = state.owner_epoch;
            drop(state);
            SlotAcquisition::Follower(DxgiFollowerLease { slot, owner_epoch })
        }
    }
}

/// Exclusive ownership lease for a `(adapter_index, output_index)` DXGI duplication slot.
///
/// **DROP-ORDER INVARIANT:** Must ALWAYS be the **last declared field** of [`DxgiCapturer`] so
/// `IDXGIOutputDuplication` and all D3D11 COM interfaces call `Release()` *before* `Drop` clears
/// `has_owner = false` and wakes waiting followers to promote!
struct DxgiOwnerLease {
    slot: Arc<SharedOutputSlot>,
    owner_epoch: u64,
}

impl DxgiOwnerLease {
    #[inline]
    fn has_followers(&self) -> bool {
        self.slot.follower_count_atomic.load(Ordering::Relaxed) > 0
    }

    #[inline]
    fn touch_tick(&self) {
        self.slot
            .owner_last_tick_ms
            .store(shared_dxgi_now_ms(), Ordering::Relaxed);
    }

    #[inline]
    fn needs_snapshot(&self) -> bool {
        self.has_followers() && self.slot.snapshot_requested.load(Ordering::Acquire)
    }

    fn publish_bgra(&self, bgra: &[u8], row_pitch: usize, width: u32, height: u32, hdr_active: bool) {
        self.touch_tick();
        if !self.has_followers() {
            return;
        }
        let Some(compact_stride) = (width as usize).checked_mul(4) else {
            return;
        };
        let Some(expected) = compact_stride.checked_mul(height as usize) else {
            return;
        };
        if width == 0 || height == 0 || row_pitch < compact_stride {
            return;
        }
        let Some(src_need) = (height as usize - 1)
            .checked_mul(row_pitch)
            .and_then(|v| v.checked_add(compact_stride))
        else {
            return;
        };
        if bgra.len() < src_need {
            return;
        }

        // Allocate/copy outside `slot.state` lock so followers never stall behind memcpy.
        let mut compact = self.slot.take_recycled_buffer(expected);
        if row_pitch == compact_stride {
            compact.copy_from_slice(&bgra[..expected]);
        } else {
            for y in 0..height as usize {
                let so = y * row_pitch;
                let doff = y * compact_stride;
                compact[doff..doff + compact_stride].copy_from_slice(&bgra[so..so + compact_stride]);
            }
        }

        let old_frame = {
            let mut state = self.slot.state.lock().unwrap_or_else(|e| e.into_inner());
            if !state.has_owner || state.owner_epoch != self.owner_epoch || state.follower_count == 0
            {
                drop(state);
                return;
            }
            state.next_seq = state.next_seq.wrapping_add(1).max(1);
            let seq = state.next_seq;
            let frame = Arc::new(SharedDxgiFrame {
                seq,
                width,
                height,
                hdr_active,
                bgra: compact,
                recycle_pool: Arc::downgrade(&self.slot.recycle_pool),
                follower_count_ref: Arc::downgrade(&self.slot.follower_count_atomic),
            });
            self.slot.snapshot_requested.store(false, Ordering::Release);
            let prev = state.latest_frame.replace(frame);
            self.slot.cvar.notify_all();
            prev
        };
        // Drop previous frame AFTER releasing `slot.state` so recycling never nests locks.
        drop(old_frame);
    }
}

impl Drop for DxgiOwnerLease {
    fn drop(&mut self) {
        let old_frame = {
            let mut state = self.slot.state.lock().unwrap_or_else(|e| e.into_inner());
            if state.has_owner && state.owner_epoch == self.owner_epoch {
                state.has_owner = false;
                self.slot.snapshot_requested.store(false, Ordering::Release);
                let prev = state.latest_frame.take();
                self.slot.cvar.notify_all();
                prev
            } else {
                None
            }
        };
        drop(old_frame);
        self.slot.clear_recycle_pool();
    }
}

struct DxgiFollowerLease {
    slot: Arc<SharedOutputSlot>,
    owner_epoch: u64,
}

impl DxgiFollowerLease {
    fn request_snapshot(&self) {
        self.slot.snapshot_requested.store(true, Ordering::Release);
    }

    fn owner_idle_duration(&self) -> Duration {
        let last = self.slot.owner_last_tick_ms.load(Ordering::Relaxed);
        let now = shared_dxgi_now_ms();
        Duration::from_millis(now.saturating_sub(last))
    }

    fn peek_latest_frame(&self) -> Result<Option<Arc<SharedDxgiFrame>>, ()> {
        let state = self.slot.state.lock().unwrap_or_else(|e| e.into_inner());
        if !state.has_owner || state.owner_epoch != self.owner_epoch {
            return Err(());
        }
        Ok(state.latest_frame.as_ref().map(Arc::clone))
    }

    fn wait_for_frame(&self, after_seq: u64, timeout: Duration) -> WaitFrameOutcome {
        let deadline = Instant::now() + timeout;
        let mut state = self.slot.state.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if !state.has_owner || state.owner_epoch != self.owner_epoch {
                return WaitFrameOutcome::OwnerDeparted;
            }
            if let Some(ref frame) = state.latest_frame
                && frame.seq > after_seq
            {
                return WaitFrameOutcome::Frame(Arc::clone(frame));
            }
            let now = Instant::now();
            if now >= deadline {
                return WaitFrameOutcome::Timeout;
            }
            let remaining = deadline - now;
            let (next_state, wait_res) = self
                .slot
                .cvar
                .wait_timeout(state, remaining)
                .unwrap_or_else(|e| e.into_inner());
            state = next_state;
            if wait_res.timed_out() {
                if !state.has_owner || state.owner_epoch != self.owner_epoch {
                    return WaitFrameOutcome::OwnerDeparted;
                }
                if let Some(ref frame) = state.latest_frame
                    && frame.seq > after_seq
                {
                    return WaitFrameOutcome::Frame(Arc::clone(frame));
                }
                return WaitFrameOutcome::Timeout;
            }
        }
    }
}

impl Drop for DxgiFollowerLease {
    fn drop(&mut self) {
        let (old_frame, became_zero) = {
            let mut state = self.slot.state.lock().unwrap_or_else(|e| e.into_inner());
            state.follower_count = state.follower_count.saturating_sub(1);
            let remaining = state.follower_count;
            self.slot
                .follower_count_atomic
                .store(remaining, Ordering::Release);
            if remaining == 0 {
                self.slot.snapshot_requested.store(false, Ordering::Release);
                (state.latest_frame.take(), true)
            } else {
                (None, false)
            }
        };
        drop(old_frame);
        if became_zero {
            self.slot.clear_recycle_pool();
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
                        let device_name_len = desc
                            .DeviceName
                            .iter()
                            .position(|&c| c == 0)
                            .unwrap_or(desc.DeviceName.len());
                        let device_name = String::from_utf16_lossy(&desc.DeviceName[..device_name_len]);
                        let hdr = crate::hdr_gpu::is_dxgi_output_hdr(&output);
                        monitors.push(EnumeratedMonitor {
                            info: MonitorInfo {
                                index: monitors.len() as u32,
                                name,
                                width: w,
                                height: h,
                                x: r.left,
                                y: r.top,
                                primary,
                                hdr,
                            },
                            device_name,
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
                hdr: false,
            },
            device_name: r"\\.\DISPLAY1".into(),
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
                hdr: false,
            },
            device_name: r"\\.\DISPLAY1".into(),
            adapter_index: 0,
            output_index: 0,
        }]
    }
}

pub enum DesktopCapturer {
    #[cfg(target_os = "windows")]
    Dxgi(Box<DxgiCapturer>),
    SharedDxgi(Box<SharedDxgiCapturer>),
    Gdi(Box<GdiCapturer>),
}

impl DesktopCapturer {
    pub fn open(target: &EnumeratedMonitor) -> Self {
        Self::open_inner(target, true)
    }

    pub fn open_gdi(target: &EnumeratedMonitor) -> Self {
        DesktopCapturer::Gdi(Box::new(GdiCapturer::new(target.info.clone())))
    }

    pub fn open_quiet(target: &EnumeratedMonitor) -> Self {
        Self::open_inner(target, false)
    }

    fn open_inner(target: &EnumeratedMonitor, log_events: bool) -> Self {
        #[cfg(target_os = "windows")]
        {
            match shared_dxgi_hub().acquire_or_follow((target.adapter_index, target.output_index)) {
                SlotAcquisition::Owner(owner_lease) => {
                    match DxgiCapturer::new(target, owner_lease) {
                        Ok(dxgi) => {
                            if log_events {
                                if dxgi.is_hdr_active() {
                                    tracing::info!(
                                        "DXGI Desktop Duplication active on {} ({}×{}, HDR→SDR enabled; SDR white={:.0} nits, peak={:.0} nits)",
                                        target.info.name,
                                        target.info.width,
                                        target.info.height,
                                        dxgi.hdr_meta.sdr_white_nits,
                                        dxgi.hdr_meta.max_luminance_nits,
                                    );
                                } else {
                                    tracing::info!(
                                        "DXGI Desktop Duplication active on {} ({}×{})",
                                        target.info.name,
                                        target.info.width,
                                        target.info.height
                                    );
                                }
                            }
                            return DesktopCapturer::Dxgi(Box::new(dxgi));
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
                SlotAcquisition::Follower(follower_lease) => {
                    if log_events {
                        tracing::info!(
                            "Shared DXGI capture active on {} ({}×{}) — sharing active DXGI duplication",
                            target.info.name,
                            target.info.width,
                            target.info.height
                        );
                    }
                    return DesktopCapturer::SharedDxgi(Box::new(SharedDxgiCapturer::new(
                        target.info.clone(),
                        follower_lease,
                    )));
                }
            }
        }
        DesktopCapturer::Gdi(Box::new(GdiCapturer::new(target.info.clone())))
    }

    pub fn backend_name(&self) -> &'static str {
        match self {
            #[cfg(target_os = "windows")]
            DesktopCapturer::Dxgi(_) => "DXGI",
            DesktopCapturer::SharedDxgi(_) => "DXGI (Shared)",
            DesktopCapturer::Gdi(_) => "GDI",
        }
    }

    pub fn is_dxgi(&self) -> bool {
        match self {
            #[cfg(target_os = "windows")]
            DesktopCapturer::Dxgi(_) => true,
            DesktopCapturer::SharedDxgi(_) => true,
            DesktopCapturer::Gdi(_) => false,
        }
    }

    #[cfg(target_os = "windows")]
    pub fn d3d11_device(&self) -> Option<(ID3D11Device, ID3D11DeviceContext)> {
        match self {
            DesktopCapturer::Dxgi(d) => d.d3d11_device(),
            DesktopCapturer::SharedDxgi(_) | DesktopCapturer::Gdi(_) => None,
        }
    }

    pub fn is_hdr_active(&self) -> bool {
        match self {
            #[cfg(target_os = "windows")]
            DesktopCapturer::Dxgi(d) => d.is_hdr_active(),
            DesktopCapturer::SharedDxgi(s) => s.is_hdr_active(),
            DesktopCapturer::Gdi(_) => false,
        }
    }

    /// Updates the active HDR-to-SDR tone-mapping operator. Returns `true` if the operator changed
    /// while streaming an HDR monitor (caller should force a fresh keyframe).
    pub fn set_hdr_tone_map(&mut self, op: HdrToneMapOperator) -> bool {
        match self {
            #[cfg(target_os = "windows")]
            DesktopCapturer::Dxgi(d) => d.set_hdr_tone_map(op),
            DesktopCapturer::SharedDxgi(_) | DesktopCapturer::Gdi(_) => false,
        }
    }

    pub fn invalidate_cursor_cache(&mut self) {
        match self {
            #[cfg(target_os = "windows")]
            DesktopCapturer::Dxgi(d) => d.cursor_tracker.invalidate(),
            DesktopCapturer::SharedDxgi(s) => s.cursor_tracker.invalidate(),
            DesktopCapturer::Gdi(g) => g.cursor_tracker.invalidate(),
        }
    }

    pub fn capture_frame(
        &mut self,
        seq: u64,
        timeout_ms: u32,
        quality: u8,
        force_keyframe: bool,
        want_cursor: bool,
    ) -> Result<CaptureOutput, CaptureError> {
        match self {
            #[cfg(target_os = "windows")]
            DesktopCapturer::Dxgi(d) => {
                d.capture_frame(seq, timeout_ms, quality, force_keyframe, want_cursor)
            }
            DesktopCapturer::SharedDxgi(s) => {
                s.capture_frame(seq, timeout_ms, quality, force_keyframe, want_cursor)
            }
            DesktopCapturer::Gdi(g) => {
                g.capture_frame(seq, timeout_ms, quality, force_keyframe, want_cursor)
            }
        }
    }

    /// Captures the next changed desktop frame as raw BGRA8888 for Media Foundation H.264/HEVC
    /// encoding without intermediate full-frame heap copies. Skips `on_bgra` when no desktop
    /// pixels changed (preserving zero-overhead idle ticks and triggering 750ms lossless polish).
    ///
    /// When `lossless_dirty_seq` is `Some(seq)`, the capturer runs a fast `64×64` RGB-only
    /// content diff against the previous captured frame (ignoring coarse DXGI bounding boxes,
    /// `move_bytes`, and alpha noise). When `<= 35%` of screen area actually changed (and encoded
    /// lossless LZ4 is `<= 512 KiB`), only the changed blocks are encoded as strictly lossless
    /// LZ4 RGB444 tiles *without* invoking `on_bgra`, so 4:2:0 video never washes out static
    /// syntax-highlighted text or colored UI icons elsewhere on screen.
    #[cfg(not(target_os = "windows"))]
    #[allow(clippy::too_many_arguments)]
    pub fn capture_for_video<F>(
        &mut self,
        timeout_ms: u32,
        force_keyframe: bool,
        want_cursor: bool,
        lossless_dirty_seq: Option<u64>,
        track_hybrid_baseline: bool,
        small_dirty_max_wire_bytes: usize,
        on_bgra: F,
    ) -> Result<(Option<NativeCursorShapeUpdate>, Option<NativeFrameUpdate>), CaptureError>
    where
        F: FnMut(&[u8], usize, u32, u32, bool),
    {
        match self {
            #[cfg(target_os = "windows")]
            DesktopCapturer::Dxgi(d) => d.capture_for_video(
                timeout_ms,
                force_keyframe,
                want_cursor,
                lossless_dirty_seq,
                track_hybrid_baseline,
                small_dirty_max_wire_bytes,
                on_bgra,
            ),
            DesktopCapturer::SharedDxgi(s) => s.capture_for_video(
                timeout_ms,
                force_keyframe,
                want_cursor,
                lossless_dirty_seq,
                track_hybrid_baseline,
                small_dirty_max_wire_bytes,
                on_bgra,
            ),
            DesktopCapturer::Gdi(g) => g.capture_for_video(
                timeout_ms,
                force_keyframe,
                want_cursor,
                lossless_dirty_seq,
                track_hybrid_baseline,
                small_dirty_max_wire_bytes,
                on_bgra,
            ),
        }
    }

    /// Zero-copy GPU variant of [`Self::capture_for_video`]. When `try_zero_copy_gpu` is `true`
    /// and DXGI owns a video-capable D3D11 device, full-motion frames stay entirely in VRAM
    /// (bypassing CPU staging `CopyResource` + `Map`) and invoke
    /// `on_frame(VideoCaptureFrame::GpuTexture(tex), w, h, is_kf)`. If `on_frame` returns `false`
    /// (e.g. hardware encoder declined D3D11 or fell back to CPU / Tiles), the exact same frame is
    /// seamlessly staged to CPU and passed to `on_frame(VideoCaptureFrame::CpuBgra { .. }, ...)`.
    #[cfg(target_os = "windows")]
    #[allow(clippy::too_many_arguments)]
    pub fn capture_for_video_gpu<F>(
        &mut self,
        timeout_ms: u32,
        force_keyframe: bool,
        want_cursor: bool,
        lossless_dirty_seq: Option<u64>,
        track_hybrid_baseline: bool,
        small_dirty_max_wire_bytes: usize,
        try_zero_copy_gpu: bool,
        mut on_frame: F,
    ) -> Result<(Option<NativeCursorShapeUpdate>, Option<NativeFrameUpdate>), CaptureError>
    where
        F: FnMut(VideoCaptureFrame<'_>, u32, u32, bool) -> bool,
    {
        match self {
            DesktopCapturer::Dxgi(d) => d.capture_for_video_gpu(
                timeout_ms,
                force_keyframe,
                want_cursor,
                lossless_dirty_seq,
                track_hybrid_baseline,
                small_dirty_max_wire_bytes,
                try_zero_copy_gpu,
                on_frame,
            ),
            DesktopCapturer::SharedDxgi(s) => s.capture_for_video(
                timeout_ms,
                force_keyframe,
                want_cursor,
                lossless_dirty_seq,
                track_hybrid_baseline,
                small_dirty_max_wire_bytes,
                |bgra, row_pitch, w, h, is_kf| {
                    let _ = on_frame(VideoCaptureFrame::CpuBgra { bgra, row_pitch }, w, h, is_kf);
                },
            ),
            DesktopCapturer::Gdi(g) => g.capture_for_video(
                timeout_ms,
                force_keyframe,
                want_cursor,
                lossless_dirty_seq,
                track_hybrid_baseline,
                small_dirty_max_wire_bytes,
                |bgra, row_pitch, w, h, is_kf| {
                    let _ = on_frame(VideoCaptureFrame::CpuBgra { bgra, row_pitch }, w, h, is_kf);
                },
            ),
        }
    }

    /// Encodes the most recently captured full BGRA frame as a 100% lossless LZ4 RGB444
    /// `NativeFrameUpdate` (`jpeg_quality = 100`) capped to `max_wire_bytes` for post-motion
    /// lossless text refinement.
    pub fn encode_last_frame_lossless_lz4(
        &mut self,
        seq: u64,
        max_wire_bytes: usize,
    ) -> Option<NativeFrameUpdate> {
        match self {
            #[cfg(target_os = "windows")]
            DesktopCapturer::Dxgi(d) => d.encode_last_frame_lossless_lz4(seq, max_wire_bytes),
            DesktopCapturer::SharedDxgi(s) => s.encode_last_frame_lossless_lz4(seq, max_wire_bytes),
            DesktopCapturer::Gdi(g) => g.encode_last_frame_lossless_lz4(seq, max_wire_bytes),
        }
    }
}

#[cfg(target_os = "windows")]
struct IconInfoGuard(ICONINFO);

#[cfg(target_os = "windows")]
impl Drop for IconInfoGuard {
    fn drop(&mut self) {
        unsafe {
            if !self.0.hbmMask.is_invalid() {
                let _ = DeleteObject(self.0.hbmMask.into());
            }
            if !self.0.hbmColor.is_invalid() {
                let _ = DeleteObject(self.0.hbmColor.into());
            }
        }
    }
}

#[cfg(target_os = "windows")]
struct ScreenDcGuard(HDC);

#[cfg(target_os = "windows")]
impl Drop for ScreenDcGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = ReleaseDC(None, self.0);
            }
        }
    }
}

#[cfg(target_os = "windows")]
struct MemDcGuard(HDC);

#[cfg(target_os = "windows")]
impl Drop for MemDcGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = DeleteDC(self.0);
            }
        }
    }
}

/// Properly aligned `BITMAPINFO` + 2-color monochrome palette for 1-bpp `GetDIBits` reads.
#[cfg(target_os = "windows")]
#[repr(C)]
struct MonoBitmapInfo {
    header: BITMAPINFOHEADER,
    colors: [RGBQUAD; 2],
}

#[cfg(target_os = "windows")]
fn read_1bpp_bitmap_top_down(
    mem_dc: HDC,
    hbm: HBITMAP,
    expected_w: Option<u32>,
    min_h: u32,
    max_h: u32,
) -> Option<(u32, u32, u32, Vec<u8>)> {
    if hbm.is_invalid() {
        return None;
    }
    unsafe {
        let mut bmp = BITMAP::default();
        let got = GetObjectW(
            hbm.into(),
            std::mem::size_of::<BITMAP>() as i32,
            Some((&mut bmp as *mut BITMAP).cast()),
        );
        if got <= 0 || bmp.bmWidth <= 0 || bmp.bmHeight <= 0 {
            return None;
        }
        let w = bmp.bmWidth as u32;
        let h = bmp.bmHeight as u32;
        if w > 512 || h < min_h || h > max_h {
            return None;
        }
        if let Some(exp_w) = expected_w
            && w != exp_w
        {
            return None;
        }
        let stride = w.div_ceil(32).checked_mul(4)?;
        let out_h = if expected_w.is_some() { min_h } else { h };
        // Always read all `h` scanlines from the source DDB first: Win32 `GetDIBits` measures
        // `start = 0` from the bottom of the bitmap regardless of negative `biHeight`, so reading
        // fewer than `h` lines on a double-height color `hbmMask` would return the bottom half
        // instead of the top AND mask. Truncating after a top-down full read always keeps rows 0..out_h.
        let full_len = (stride as usize).checked_mul(h as usize)?;
        let mut bits = vec![0u8; full_len];
        let mut mbmi = MonoBitmapInfo {
            header: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(h as i32),
                biPlanes: 1,
                biBitCount: 1,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            colors: [
                RGBQUAD {
                    rgbBlue: 0,
                    rgbGreen: 0,
                    rgbRed: 0,
                    rgbReserved: 0,
                },
                RGBQUAD {
                    rgbBlue: 255,
                    rgbGreen: 255,
                    rgbRed: 255,
                    rgbReserved: 0,
                },
            ],
        };
        let lines = GetDIBits(
            mem_dc,
            hbm,
            0,
            h,
            Some(bits.as_mut_ptr().cast()),
            (&mut mbmi as *mut MonoBitmapInfo).cast::<BITMAPINFO>(),
            DIB_RGB_COLORS,
        );
        if lines as u32 != h {
            return None;
        }
        let out_len = (stride as usize).checked_mul(out_h as usize)?;
        bits.truncate(out_len);
        Some((w, out_h, stride, bits))
    }
}

#[cfg(target_os = "windows")]
fn point_on_monitor(pt: POINT, mon: &MonitorInfo) -> bool {
    let right = mon.x.saturating_add(mon.width as i32);
    let bottom = mon.y.saturating_add(mon.height as i32);
    pt.x >= mon.x && pt.x < right && pt.y >= mon.y && pt.y < bottom
}

#[cfg(target_os = "windows")]
fn load_shared_system_cursors() -> Vec<(isize, StandardCursorKind)> {
    let defs: [(PCWSTR, StandardCursorKind); 14] = [
        (IDC_ARROW, StandardCursorKind::Arrow),
        (IDC_IBEAM, StandardCursorKind::IBeam),
        (IDC_HAND, StandardCursorKind::PointingHand),
        (IDC_CROSS, StandardCursorKind::Crosshair),
        (IDC_SIZEWE, StandardCursorKind::ResizeWe),
        (IDC_SIZENS, StandardCursorKind::ResizeNs),
        (IDC_NO, StandardCursorKind::NotAllowed),
        (IDC_SIZENWSE, StandardCursorKind::ResizeNwse),
        (IDC_SIZENESW, StandardCursorKind::ResizeNesw),
        (IDC_SIZEALL, StandardCursorKind::ResizeAll),
        (IDC_WAIT, StandardCursorKind::Wait),
        (IDC_APPSTARTING, StandardCursorKind::AppStarting),
        (IDC_HELP, StandardCursorKind::Help),
        (IDC_UPARROW, StandardCursorKind::UpArrow),
    ];
    let mut table = Vec::with_capacity(defs.len());
    for (id, kind) in defs {
        if let Ok(handle) =
            unsafe { LoadImageW(None, id, IMAGE_CURSOR, 0, 0, LR_DEFAULTSIZE | LR_SHARED) }
            && !handle.is_invalid()
        {
            table.push((handle.0 as isize, kind));
        }
    }
    table
}

#[cfg(target_os = "windows")]
fn extract_hcursor_rgba(hcursor: HCURSOR) -> Option<(u16, u16, u16, u16, Vec<u8>)> {
    if hcursor.is_invalid() {
        return None;
    }
    unsafe {
        let mut info = ICONINFO::default();
        GetIconInfo(hcursor.into(), &mut info).ok()?;
        let guard = IconInfoGuard(info);
        let hx = guard.0.xHotspot;
        let hy = guard.0.yHotspot;

        let screen_dc = ScreenDcGuard(GetDC(None));
        if screen_dc.0.is_invalid() {
            return None;
        }
        let mem_dc = MemDcGuard(CreateCompatibleDC(Some(screen_dc.0)));
        if mem_dc.0.is_invalid() {
            return None;
        }

        if !guard.0.hbmColor.is_invalid() {
            let mut bmp = BITMAP::default();
            let got = GetObjectW(
                guard.0.hbmColor.into(),
                std::mem::size_of::<BITMAP>() as i32,
                Some((&mut bmp as *mut BITMAP).cast()),
            );
            if got <= 0 || bmp.bmWidth <= 0 || bmp.bmHeight <= 0 {
                return None;
            }
            let w = bmp.bmWidth as u32;
            let h = bmp.bmHeight as u32;
            if w > 512 || h > 512 {
                return None;
            }
            let byte_len = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;
            let mut bgra = vec![0u8; byte_len];
            let mut bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w as i32,
                    biHeight: -(h as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let lines = GetDIBits(
                mem_dc.0,
                guard.0.hbmColor,
                0,
                h,
                Some(bgra.as_mut_ptr().cast()),
                &mut bmi,
                DIB_RGB_COLORS,
            );
            if lines as u32 != h {
                return None;
            }
            let has_alpha = bgra.as_chunks::<4>().0.iter().any(|p| p[3] != 0);
            let mut rgba = vec![0u8; byte_len];
            if has_alpha {
                for (dst, src) in rgba
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip(bgra.as_chunks::<4>().0.iter())
                {
                    dst[0] = src[2];
                    dst[1] = src[1];
                    dst[2] = src[0];
                    dst[3] = src[3];
                }
            } else {
                // Legacy 24-bit color + AND mask cursor: require validated matching hbmMask
                // so a 100%-transparent 32-bit cursor with no valid mask never turns into a black box!
                let (_, _, mask_stride_u32, mask_bits) =
                    read_1bpp_bitmap_top_down(mem_dc.0, guard.0.hbmMask, Some(w), h, 1024)?;
                let mask_stride = mask_stride_u32 as usize;
                let mut xor_mask = vec![false; (w as usize).checked_mul(h as usize)?];
                for y in 0..h as usize {
                    for x in 0..w as usize {
                        let px_i = y * (w as usize) + x;
                        let idx = px_i * 4;
                        let b = bgra[idx];
                        let g = bgra[idx + 1];
                        let r = bgra[idx + 2];
                        let and_bit = (mask_bits[y * mask_stride + (x / 8)] >> (7 - (x & 7))) & 1;
                        if and_bit == 0 {
                            rgba[idx..idx + 4].copy_from_slice(&[r, g, b, 255]);
                        } else if r != 0 || g != 0 || b != 0 {
                            rgba[idx..idx + 4].copy_from_slice(&[r, g, b, 235]);
                            xor_mask[px_i] = true;
                        }
                    }
                }
                versyxdesk_core::desktop::native_proto::apply_xor_contrast_halo(
                    &mut rgba,
                    &xor_mask,
                    w as usize,
                    h as usize,
                );
            }
            clamp_cursor_rgba_dimensions(w, h, hx, hy, rgba)
        } else if !guard.0.hbmMask.is_invalid() {
            // Monochrome cursor: hbmMask contains AND mask (top half) + XOR mask (bottom half).
            let (w, h, stride, mask_bits) =
                read_1bpp_bitmap_top_down(mem_dc.0, guard.0.hbmMask, None, 2, 1024)?;
            if !h.is_multiple_of(2) {
                return None;
            }
            decode_dxgi_pointer_shape_to_rgba(
                versyxdesk_core::desktop::native_proto::DXGI_POINTER_SHAPE_MONOCHROME,
                w,
                h,
                stride,
                &mask_bits,
                hx,
                hy,
            )
        } else {
            None
        }
    }
}

struct CursorShapeTracker {
    #[cfg(target_os = "windows")]
    system_cursors: Vec<(isize, StandardCursorKind)>,
    #[cfg(target_os = "windows")]
    dxgi_buf: Vec<u8>,
    last_sent_shape_id: Option<u64>,
    last_hcursor: Option<(isize, bool)>,
    /// Preserves the last DXGI `PointerPosition.Visible` state across `DXGI_ERROR_WAIT_TIMEOUT`
    /// ticks so DXGI-hidden cursors (e.g. fullscreen media players/games) never flicker!
    last_dxgi_pointer_visible: Option<bool>,
}

impl CursorShapeTracker {
    fn new() -> Self {
        Self {
            #[cfg(target_os = "windows")]
            system_cursors: load_shared_system_cursors(),
            #[cfg(target_os = "windows")]
            dxgi_buf: Vec::new(),
            last_sent_shape_id: None,
            last_hcursor: None,
            last_dxgi_pointer_visible: None,
        }
    }

    fn invalidate(&mut self) {
        self.last_sent_shape_id = None;
        self.last_hcursor = None;
        self.last_dxgi_pointer_visible = None;
    }

    fn has_sent_once(&self) -> bool {
        self.last_sent_shape_id.is_some()
    }

    fn update_dxgi_visibility(
        &mut self,
        dxgi_mouse_updated: bool,
        dxgi_visible: Option<bool>,
    ) -> Option<bool> {
        if dxgi_mouse_updated
            && let Some(v) = dxgi_visible
        {
            self.last_dxgi_pointer_visible = Some(v);
        }
        self.last_dxgi_pointer_visible
    }

    #[cfg(target_os = "windows")]
    fn classify_hcursor(&self, hcursor: HCURSOR) -> StandardCursorKind {
        let raw = hcursor.0 as isize;
        for &(known, kind) in &self.system_cursors {
            if known == raw {
                return kind;
            }
        }
        StandardCursorKind::Custom
    }

    fn emit_if_changed(&mut self, upd: NativeCursorShapeUpdate) -> Option<NativeCursorShapeUpdate> {
        if self.last_sent_shape_id == Some(upd.shape_id) {
            return None;
        }
        self.last_sent_shape_id = Some(upd.shape_id);
        Some(upd)
    }

    #[cfg(target_os = "windows")]
    fn poll_cursor_win32(
        &mut self,
        monitor: &MonitorInfo,
        dxgi_duplication: Option<(&IDXGIOutputDuplication, &DXGI_OUTDUPL_FRAME_INFO)>,
        force: bool,
    ) -> Option<NativeCursorShapeUpdate> {
        let mut ci = CURSORINFO {
            cbSize: std::mem::size_of::<CURSORINFO>() as u32,
            ..Default::default()
        };
        let ci_ok = unsafe { GetCursorInfo(&mut ci) }.is_ok();
        let dxgi_shape_bytes = dxgi_duplication
            .map(|(_, info)| info.PointerShapeBufferSize)
            .unwrap_or(0);
        let dxgi_mouse_updated = dxgi_duplication
            .map(|(_, info)| info.LastMouseUpdateTime != 0)
            .unwrap_or(false);
        let remembered_dxgi_visible = self.update_dxgi_visibility(
            dxgi_mouse_updated,
            dxgi_duplication.map(|(_, info)| info.PointerPosition.Visible.as_bool()),
        );

        let global_visible = if ci_ok {
            (ci.flags.0 & CURSOR_SHOWING.0) != 0
        } else {
            remembered_dxgi_visible.unwrap_or(true)
        };

        // Determine if cursor is hidden on THIS monitor (preserving remembered DXGI hidden state
        // across `DXGI_ERROR_WAIT_TIMEOUT` ticks without hiding the client's cursor when the remote
        // physical pointer merely resides on a sibling monitor!).
        let hidden_on_this_monitor = !global_visible
            || (remembered_dxgi_visible == Some(false)
                && (!ci_ok || point_on_monitor(ci.ptScreenPos, monitor)));

        if hidden_on_this_monitor {
            self.last_hcursor = Some((0, false));
            return self.emit_if_changed(build_standard_cursor_update(
                false,
                StandardCursorKind::Hidden,
            ));
        }

        let hcursor = if ci_ok { ci.hCursor } else { HCURSOR::default() };
        let hcur_key = hcursor.0 as isize;
        let standard = if ci_ok && !hcursor.is_invalid() {
            self.classify_hcursor(hcursor)
        } else {
            StandardCursorKind::Custom
        };

        // Fast zero-bitmap path for the 7 standard system cursors mapped natively by GPUI on Windows
        // (zero lag, native client DPI, ~19-byte wire packet).
        if standard.has_native_os_mapping() {
            self.last_hcursor = Some((hcur_key, true));
            return self.emit_if_changed(build_standard_cursor_update(true, standard));
        }

        // Skip re-extracting bitmap on steady-state frames when neither HCURSOR nor DXGI shape changed.
        if !force
            && dxgi_shape_bytes == 0
            && !dxgi_mouse_updated
            && self.last_hcursor == Some((hcur_key, true))
            && self.last_sent_shape_id.is_some()
        {
            return None;
        }

        // 1. Prefer DXGI GetFramePointerShape when Windows delivered an updated pointer shape buffer.
        if let Some((dup, _)) = dxgi_duplication
            && dxgi_shape_bytes > 0
            && dxgi_shape_bytes <= 4 * 1024 * 1024
        {
            let mut needed = dxgi_shape_bytes;
            if self.dxgi_buf.len() < needed as usize {
                self.dxgi_buf.resize(needed as usize, 0);
            }
            let mut shape_info = DXGI_OUTDUPL_POINTER_SHAPE_INFO::default();
            let mut res = unsafe {
                dup.GetFramePointerShape(
                    self.dxgi_buf.len() as u32,
                    self.dxgi_buf.as_mut_ptr().cast(),
                    &mut needed,
                    &mut shape_info,
                )
            };
            if let Err(ref e) = res
                && e.code() == DXGI_ERROR_MORE_DATA
                && needed > 0
                && needed <= 4 * 1024 * 1024
            {
                self.dxgi_buf.resize(needed as usize, 0);
                res = unsafe {
                    dup.GetFramePointerShape(
                        self.dxgi_buf.len() as u32,
                        self.dxgi_buf.as_mut_ptr().cast(),
                        &mut needed,
                        &mut shape_info,
                    )
                };
            }
            if res.is_ok() {
                let valid_len = (needed as usize).min(self.dxgi_buf.len());
                if let Some((w, h, hx, hy, rgba)) = decode_dxgi_pointer_shape_to_rgba(
                    shape_info.Type,
                    shape_info.Width,
                    shape_info.Height,
                    shape_info.Pitch,
                    &self.dxgi_buf[..valid_len],
                    shape_info.HotSpot.x.max(0) as u32,
                    shape_info.HotSpot.y.max(0) as u32,
                ) && let Ok(upd) = encode_cursor_shape_rgba(standard, w, h, hx, hy, &rgba)
                {
                    self.last_hcursor = Some((hcur_key, true));
                    return self.emit_if_changed(upd);
                }
            }
        }

        // 2. Fallback / initial-frame / GDI path: extract exact RGBA directly from the live HCURSOR.
        if !force
            && self.last_hcursor == Some((hcur_key, true))
            && self.last_sent_shape_id.is_some()
        {
            return None;
        }
        self.last_hcursor = Some((hcur_key, true));
        if let Some((w, h, hx, hy, rgba)) = extract_hcursor_rgba(hcursor)
            && let Ok(upd) = encode_cursor_shape_rgba(standard, w, h, hx, hy, &rgba)
        {
            return self.emit_if_changed(upd);
        }

        // Final fallback if cursor handle cannot be rasterized (e.g. restricted desktop): send Arrow.
        let fallback_kind = if standard == StandardCursorKind::Custom {
            StandardCursorKind::Arrow
        } else {
            standard
        };
        self.emit_if_changed(build_standard_cursor_update(true, fallback_kind))
    }

    #[cfg(not(target_os = "windows"))]
    fn poll_cursor_non_windows(&mut self) -> Option<NativeCursorShapeUpdate> {
        self.emit_if_changed(build_standard_cursor_update(
            true,
            StandardCursorKind::Arrow,
        ))
    }
}

#[cfg(target_os = "windows")]
struct FrameReleaseGuard(IDXGIOutputDuplication);

#[cfg(target_os = "windows")]
impl Drop for FrameReleaseGuard {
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
        for (i, &(ax, ay, aw, ah)) in rects.iter().enumerate() {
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
fn collect_dxgi_dirty_rects<F>(
    duplication: &IDXGIOutputDuplication,
    metadata_buf_bytes: u32,
    w: u32,
    h: u32,
    dirty_buf: &mut Vec<RECT>,
    max_rects: Option<usize>,
    mut on_rect: F,
) -> bool
where
    F: FnMut(u32, u32, u32, u32),
{
    let mut dirty_bytes = 0u32;
    let dirty_item_sz = std::mem::size_of::<RECT>();
    let dirty_cap = (metadata_buf_bytes as usize / dirty_item_sz).max(1);
    if dirty_buf.len() < dirty_cap {
        dirty_buf.resize(dirty_cap, RECT::default());
    }
    let mut dirty_res = unsafe {
        duplication.GetFrameDirtyRects(
            (dirty_buf.len() * dirty_item_sz) as u32,
            dirty_buf.as_mut_ptr(),
            &mut dirty_bytes,
        )
    };
    if let Err(ref e) = dirty_res
        && e.code() == DXGI_ERROR_MORE_DATA
        && dirty_bytes > 0
    {
        let needed = (dirty_bytes as usize).div_ceil(dirty_item_sz);
        dirty_buf.resize(needed, RECT::default());
        dirty_res = unsafe {
            duplication.GetFrameDirtyRects(
                (dirty_buf.len() * dirty_item_sz) as u32,
                dirty_buf.as_mut_ptr(),
                &mut dirty_bytes,
            )
        };
    }
    if dirty_res.is_err() {
        return false;
    }
    let count = (dirty_bytes as usize) / dirty_item_sz;
    if let Some(limit) = max_rects
        && count > limit
    {
        return false;
    }
    for r in &dirty_buf[..count.min(dirty_buf.len())] {
        let x = r.left.clamp(0, w as i32) as u32;
        let y = r.top.clamp(0, h as i32) as u32;
        let right = r.right.clamp(0, w as i32) as u32;
        let bottom = r.bottom.clamp(0, h as i32) as u32;
        let rw = right.saturating_sub(x);
        let rh = bottom.saturating_sub(y);
        if rw > 0 && rh > 0 {
            on_rect(x, y, rw, rh);
        }
    }
    true
}

#[cfg(target_os = "windows")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StagingSource {
    None,
    DxgiStaging,
    CpuHdrBuffer,
    GpuVideoTexture,
}

#[cfg(target_os = "windows")]
pub struct DxgiCapturer {
    pub monitor: MonitorInfo,
    device_name: String,
    output: IDXGIOutput,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    video_support_enabled: bool,
    duplication: IDXGIOutputDuplication,
    staging: ID3D11Texture2D,
    /// Persistent VRAM copy of the latest full BGRA8 SDR frame captured on the zero-copy GPU
    /// video path so 750 ms post-motion lossless LZ4 polish reads back from VRAM lazily once!
    last_gpu_video_tex: Option<ID3D11Texture2D>,
    hdr_meta: HdrDisplayMetadata,
    last_hdr_meta_refresh: Instant,
    last_tex_format: Option<DXGI_FORMAT>,
    hdr_tone_map: HdrToneMapOperator,
    hdr_active: bool,
    gpu_hdr: Option<crate::hdr_gpu::GpuHdrToneMapper>,
    gpu_hdr_failed: bool,
    cpu_hdr_staging: Option<(DXGI_FORMAT, HdrSurfaceKind, ID3D11Texture2D)>,
    cpu_hdr_has_full_src: bool,
    cpu_hdr_bgra: Vec<u8>,
    staging_source: StagingSource,
    move_buf: Vec<DXGI_OUTDUPL_MOVE_RECT>,
    dirty_buf: Vec<RECT>,
    encode_scratch: TileEncodeScratch,
    cursor_tracker: CursorShapeTracker,
    last_cursor_fallback_poll: Instant,
    has_captured_once: bool,
    has_dxgi_present: bool,
    has_full_staging: bool,
    last_gdi_bootstrap_bgra: Option<Vec<u8>>,
    hybrid_prev_bgra: Vec<u8>,
    hybrid_baseline_stale: bool,
    hybrid_diff_cooldown_until: Option<Instant>,
    hybrid_cooldown_streak: u8,
    need_keyframe: bool,
    empty_present_skips: u32,
    /// **MUST REMAIN THE LAST FIELD** so `duplication`, `device`, `context`, `staging`,
    /// `last_gpu_video_tex`, `gpu_hdr`, and `cpu_hdr_staging` all call `IUnknown::Release()`
    /// *before* `owner_lease` drops and wakes waiting followers to promote!
    owner_lease: DxgiOwnerLease,
}

#[cfg(target_os = "windows")]
impl DxgiCapturer {
    fn new(target: &EnumeratedMonitor, owner_lease: DxgiOwnerLease) -> Result<Self, String> {
        unsafe {
            let factory = CreateDXGIFactory1::<IDXGIFactory1>()
                .map_err(|e| format!("CreateDXGIFactory1 failed: {e}"))?;
            let adapter = factory
                .EnumAdapters1(target.adapter_index)
                .map_err(|e| format!("EnumAdapters1({}) failed: {e}", target.adapter_index))?;
            let output = adapter
                .EnumOutputs(target.output_index)
                .map_err(|e| format!("EnumOutputs({}) failed: {e}", target.output_index))?;
            let hdr_meta = crate::hdr_gpu::query_hdr_display_metadata(&output, &target.device_name);
            let adapter_base: IDXGIAdapter = adapter
                .cast()
                .map_err(|e| format!("QI IDXGIAdapter failed: {e}"))?;

            let mut device_opt: Option<ID3D11Device> = None;
            let mut context_opt: Option<ID3D11DeviceContext> = None;
            let mut video_support_enabled = true;
            if D3D11CreateDevice(
                Some(&adapter_base),
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device_opt),
                None,
                Some(&mut context_opt),
            )
            .is_err()
            {
                video_support_enabled = false;
                device_opt = None;
                context_opt = None;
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
            }

            let device = device_opt.ok_or("D3D11CreateDevice returned null device")?;
            let context = context_opt.ok_or("D3D11CreateDevice returned null context")?;
            if video_support_enabled {
                crate::d3d11_video::enable_d3d11_multithread(&device, &context);
            }

            // Prefer `IDXGIOutput5::DuplicateOutput1` with FP16 scRGB + BGRA8 + 10-bit formats
            // so Windows 11 HDR monitors duplicate natively via DXGI without falling back to GDI.
            let supported_formats = [
                DXGI_FORMAT_R16G16B16A16_FLOAT,
                DXGI_FORMAT_B8G8R8A8_UNORM,
                DXGI_FORMAT_R10G10B10A2_UNORM,
            ];
            let duplication = if let Ok(output5) = output.cast::<IDXGIOutput5>() {
                match output5.DuplicateOutput1(&device, 0, &supported_formats) {
                    Ok(dup) => dup,
                    Err(e5) => {
                        tracing::debug!(
                            "IDXGIOutput5::DuplicateOutput1 failed ({e5}); falling back to IDXGIOutput1::DuplicateOutput"
                        );
                        let output1: IDXGIOutput1 = output
                            .cast()
                            .map_err(|e| format!("QI IDXGIOutput1 failed: {e}"))?;
                        output1
                            .DuplicateOutput(&device)
                            .map_err(|e| format!("DuplicateOutput failed: {e}"))?
                    }
                }
            } else {
                let output1: IDXGIOutput1 = output
                    .cast()
                    .map_err(|e| format!("QI IDXGIOutput1 failed: {e}"))?;
                output1
                    .DuplicateOutput(&device)
                    .map_err(|e| format!("DuplicateOutput failed: {e}"))?
            };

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
                device_name: target.device_name.clone(),
                output,
                device,
                context,
                video_support_enabled,
                duplication,
                staging,
                last_gpu_video_tex: None,
                hdr_meta,
                last_hdr_meta_refresh: Instant::now(),
                last_tex_format: None,
                hdr_tone_map: HdrToneMapOperator::default(),
                hdr_active: hdr_meta.is_hdr,
                gpu_hdr: None,
                gpu_hdr_failed: false,
                cpu_hdr_staging: None,
                cpu_hdr_has_full_src: false,
                cpu_hdr_bgra: Vec::new(),
                staging_source: StagingSource::None,
                move_buf: Vec::with_capacity(16),
                dirty_buf: Vec::with_capacity(64),
                encode_scratch: TileEncodeScratch::default(),
                cursor_tracker: CursorShapeTracker::new(),
                last_cursor_fallback_poll: Instant::now(),
                has_captured_once: false,
                has_dxgi_present: false,
                has_full_staging: false,
                last_gdi_bootstrap_bgra: None,
                hybrid_prev_bgra: Vec::new(),
                hybrid_baseline_stale: false,
                hybrid_diff_cooldown_until: None,
                hybrid_cooldown_streak: 0,
                need_keyframe: true,
                empty_present_skips: 0,
                owner_lease,
            })
        }
    }

    #[inline]
    fn maybe_publish_bgra_slice_to_followers(
        &self,
        bgra: &[u8],
        row_pitch: usize,
        w: u32,
        h: u32,
    ) {
        self.owner_lease
            .publish_bgra(bgra, row_pitch, w, h, self.hdr_active);
    }

    /// Copies a VRAM BGRA8 texture into `self.staging` and publishes it to attached shared-DXGI
    /// followers. Returns `true` if copied & published (meaning `self.staging` now holds a full
    /// up-to-date frame); returns `false` on the zero-overhead single-client path (`has_followers == false`).
    fn maybe_publish_gpu_tex_to_followers(
        &mut self,
        gpu_tex: &ID3D11Texture2D,
        w: u32,
        h: u32,
    ) -> bool {
        self.owner_lease.touch_tick();
        if !self.owner_lease.has_followers() {
            return false;
        }
        unsafe {
            self.context.CopyResource(&self.staging, gpu_tex);
        }
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        if unsafe {
            self.context
                .Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
        }
        .is_err()
        {
            return false;
        }
        let _unmap = StagingUnmapGuard {
            ctx: &self.context,
            tex: &self.staging,
        };
        let compact_stride = (w as usize).saturating_mul(4);
        let row_pitch = mapped.RowPitch as usize;
        if mapped.pData.is_null() || row_pitch < compact_stride {
            return false;
        }
        let Some(total_mapped) = row_pitch.checked_mul(h as usize) else {
            return false;
        };
        let bgra_slice =
            unsafe { std::slice::from_raw_parts(mapped.pData as *const u8, total_mapped) };
        self.owner_lease
            .publish_bgra(bgra_slice, row_pitch, w, h, self.hdr_active);
        true
    }

    /// Fulfills a newly attached follower's snapshot request while the desktop is completely idle
    /// (zero DXGI Presents or cursor-only frames). Costs one relaxed atomic store + one relaxed
    /// atomic load on single-client ticks (zero mutex locks, zero GPU work).
    fn maybe_fulfill_follower_snapshot_on_idle(&mut self) {
        self.owner_lease.touch_tick();
        if !self.owner_lease.needs_snapshot() {
            return;
        }
        let w = self.monitor.width;
        let h = self.monitor.height;
        let compact_stride = (w as usize).saturating_mul(4);
        let expected_len = compact_stride.saturating_mul(h as usize);

        if self.has_full_staging {
            match self.staging_source {
                StagingSource::CpuHdrBuffer => {
                    if self.cpu_hdr_bgra.len() >= expected_len {
                        self.owner_lease.publish_bgra(
                            &self.cpu_hdr_bgra,
                            compact_stride,
                            w,
                            h,
                            self.hdr_active,
                        );
                        return;
                    }
                }
                StagingSource::GpuVideoTexture => {
                    if let Some(gpu_tex) = self.last_gpu_video_tex.clone()
                        && self.maybe_publish_gpu_tex_to_followers(&gpu_tex, w, h)
                    {
                        self.staging_source = StagingSource::DxgiStaging;
                        return;
                    }
                }
                StagingSource::DxgiStaging => {
                    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                    if unsafe {
                        self.context
                            .Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                    }
                    .is_ok()
                    {
                        let _unmap = StagingUnmapGuard {
                            ctx: &self.context,
                            tex: &self.staging,
                        };
                        let rp = mapped.RowPitch as usize;
                        if !mapped.pData.is_null()
                            && rp >= compact_stride
                            && let Some(total) = rp.checked_mul(h as usize)
                        {
                            let bgra_slice = unsafe {
                                std::slice::from_raw_parts(mapped.pData as *const u8, total)
                            };
                            self.owner_lease.publish_bgra(
                                bgra_slice,
                                rp,
                                w,
                                h,
                                self.hdr_active,
                            );
                            return;
                        }
                    }
                }
                StagingSource::None => {}
            }
        }

        if let Some(ref bgra) = self.last_gdi_bootstrap_bgra
            && bgra.len() >= expected_len
        {
            self.owner_lease
                .publish_bgra(bgra, compact_stride, w, h, self.hdr_active);
            return;
        }

        if self.hdr_active
            && let Some(src) = self.retonemap_cached_full_hdr()
        {
            match src {
                StagingSource::CpuHdrBuffer => {
                    if self.cpu_hdr_bgra.len() >= expected_len {
                        self.owner_lease.publish_bgra(
                            &self.cpu_hdr_bgra,
                            compact_stride,
                            w,
                            h,
                            self.hdr_active,
                        );
                        return;
                    }
                }
                StagingSource::DxgiStaging => {
                    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                    if unsafe {
                        self.context
                            .Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                    }
                    .is_ok()
                    {
                        let _unmap = StagingUnmapGuard {
                            ctx: &self.context,
                            tex: &self.staging,
                        };
                        let rp = mapped.RowPitch as usize;
                        if !mapped.pData.is_null()
                            && rp >= compact_stride
                            && let Some(total) = rp.checked_mul(h as usize)
                        {
                            let bgra_slice = unsafe {
                                std::slice::from_raw_parts(mapped.pData as *const u8, total)
                            };
                            self.owner_lease.publish_bgra(
                                bgra_slice,
                                rp,
                                w,
                                h,
                                self.hdr_active,
                            );
                            return;
                        }
                    }
                }
                StagingSource::GpuVideoTexture | StagingSource::None => {}
            }
        }

        if let Ok(bgra) = capture_gdi_bgra(&self.monitor)
            && bgra.len() >= expected_len
        {
            self.owner_lease
                .publish_bgra(&bgra, compact_stride, w, h, self.hdr_active);
        }
    }

    pub fn is_hdr_active(&self) -> bool {
        self.hdr_active
    }

    pub fn d3d11_device(&self) -> Option<(ID3D11Device, ID3D11DeviceContext)> {
        self.video_support_enabled
            .then(|| (self.device.clone(), self.context.clone()))
    }

    fn copy_to_last_gpu_video_tex(
        &mut self,
        src_tex: &ID3D11Texture2D,
        partial_rects: Option<&[(u32, u32, u32, u32)]>,
    ) -> bool {
        let w = self.monitor.width;
        let h = self.monitor.height;
        if self.last_gpu_video_tex.is_none() {
            // Cannot initialize a new full-screen VRAM cache from partial rects alone.
            if partial_rects.is_some() {
                return false;
            }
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
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: 0,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let mut tex_opt = None;
            if unsafe { self.device.CreateTexture2D(&desc, None, Some(&mut tex_opt)) }.is_err() {
                return false;
            }
            self.last_gpu_video_tex = tex_opt;
        }
        let Some(ref dst_tex) = self.last_gpu_video_tex else {
            return false;
        };
        if let Some(rects) = partial_rects {
            Self::copy_clamped_rects(&self.context, dst_tex, src_tex, w, h, rects);
        } else {
            unsafe {
                self.context.CopyResource(dst_tex, src_tex);
            }
        }
        true
    }

    pub fn set_hdr_tone_map(&mut self, op: HdrToneMapOperator) -> bool {
        if self.hdr_tone_map == op {
            return false;
        }
        self.hdr_tone_map = op;
        if self.hdr_active {
            self.need_keyframe = true;
            true
        } else {
            false
        }
    }

    fn refresh_hdr_metadata_if_due(&mut self, tex_format: DXGI_FORMAT) -> bool {
        let format_changed = self.last_tex_format != Some(tex_format);
        let periodic_due = (self.hdr_active || tex_format != DXGI_FORMAT_B8G8R8A8_UNORM)
            && self.last_hdr_meta_refresh.elapsed() >= Duration::from_secs(3);
        if !format_changed && !periodic_due {
            return false;
        }
        self.last_tex_format = Some(tex_format);
        self.last_hdr_meta_refresh = Instant::now();
        let next = crate::hdr_gpu::query_hdr_display_metadata(&self.output, &self.device_name);
        let changed = next.is_hdr != self.hdr_meta.is_hdr
            || (next.sdr_white_nits - self.hdr_meta.sdr_white_nits).abs() > 0.5
            || (next.max_luminance_nits - self.hdr_meta.max_luminance_nits).abs() > 1.0;
        if changed {
            self.hdr_meta = next;
            self.need_keyframe = true;
            return true;
        }
        false
    }

    fn copy_clamped_rects(
        context: &ID3D11DeviceContext,
        dst: &ID3D11Texture2D,
        src: &ID3D11Texture2D,
        w: u32,
        h: u32,
        rects: &[(u32, u32, u32, u32)],
    ) {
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
                context.CopySubresourceRegion(dst, 0, left, top, 0, src, 0, Some(&src_box));
            }
        }
    }

    /// Re-tone-maps the cached full HDR frame (GPU VRAM copy or CPU HDR staging) using the
    /// latest `self.hdr_tone_map` / `self.hdr_meta` so toggling ACES ↔ Reinhard on a completely
    /// static HDR desktop updates instantaneously without ever falling back to clipped GDI!
    fn retonemap_cached_full_hdr(&mut self) -> Option<StagingSource> {
        let w = self.monitor.width;
        let h = self.monitor.height;
        if let Some(ref mapper) = self.gpu_hdr
            && let Some(sdr_tex) =
                mapper.rerender_cached_full(&self.context, self.hdr_meta, self.hdr_tone_map)
        {
            unsafe {
                self.context.CopyResource(&self.staging, sdr_tex);
            }
            self.has_full_staging = true;
            self.staging_source = StagingSource::DxgiStaging;
            return Some(StagingSource::DxgiStaging);
        }
        if !self.cpu_hdr_has_full_src {
            return None;
        }
        let (_, surface_kind, hdr_staging) = self.cpu_hdr_staging.as_ref()?;
        let surface_kind = *surface_kind;
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            self.context
                .Map(hdr_staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .ok()?;
        }
        let _unmap_guard = StagingUnmapGuard {
            ctx: &self.context,
            tex: hdr_staging,
        };
        let bpp = if matches!(
            surface_kind,
            HdrSurfaceKind::ScRgbFp16 | HdrSurfaceKind::ScRgbSdr
        ) {
            8usize
        } else {
            4usize
        };
        let src_pitch = mapped.RowPitch as usize;
        let min_src_pitch = (w as usize).saturating_mul(bpp);
        if mapped.pData.is_null() || src_pitch < min_src_pitch {
            return None;
        }
        let total_src = src_pitch.checked_mul(h as usize)?;
        let src_slice =
            unsafe { std::slice::from_raw_parts(mapped.pData as *const u8, total_src) };
        let dst_pitch = (w as usize).checked_mul(4)?;
        let dst_len = dst_pitch.checked_mul(h as usize)?;
        if self.cpu_hdr_bgra.len() != dst_len {
            self.cpu_hdr_bgra.resize(dst_len, 0);
        }
        let res = match surface_kind {
            HdrSurfaceKind::ScRgbFp16 | HdrSurfaceKind::ScRgbSdr => {
                tonemap_scrgb_fp16_rect_to_bgra8_ex(
                    src_slice,
                    src_pitch,
                    &mut self.cpu_hdr_bgra,
                    dst_pitch,
                    0,
                    0,
                    w,
                    h,
                    surface_kind == HdrSurfaceKind::ScRgbFp16,
                    self.hdr_meta,
                    self.hdr_tone_map,
                )
            }
            HdrSurfaceKind::Hdr10Pq10 | HdrSurfaceKind::Sdr10Bit => {
                tonemap_r10g10b10a2_rect_to_bgra8(
                    src_slice,
                    src_pitch,
                    &mut self.cpu_hdr_bgra,
                    dst_pitch,
                    0,
                    0,
                    w,
                    h,
                    surface_kind == HdrSurfaceKind::Hdr10Pq10,
                    self.hdr_meta,
                    self.hdr_tone_map,
                )
            }
            HdrSurfaceKind::SdrBgra8 => return None,
        };
        if res.is_err() {
            return None;
        }
        self.has_full_staging = true;
        self.staging_source = StagingSource::CpuHdrBuffer;
        Some(StagingSource::CpuHdrBuffer)
    }

    /// Transfers `desktop_tex` (BGRA8 SDR, scRGB FP16 HDR/ACM, or 10-bit PQ/SDR) into either the
    /// GPU `self.staging` BGRA8 texture or the CPU tone-mapped `self.cpu_hdr_bgra` buffer.
    fn stage_desktop_surface_to_sdr(
        &mut self,
        desktop_tex: &ID3D11Texture2D,
        tex_format: DXGI_FORMAT,
        partial_rects: Option<&[(u32, u32, u32, u32)]>,
    ) -> Result<StagingSource, CaptureError> {
        let meta_changed = self.refresh_hdr_metadata_if_due(tex_format);
        // If SDR white level or HDR metadata just changed, force a full-frame conversion so partial
        // dirty rects cannot create mismatched brightness patches!
        let partial_rects = if meta_changed { None } else { partial_rects };

        let Some(surface_kind) =
            crate::hdr_gpu::classify_dxgi_surface_format(tex_format, self.hdr_meta)
        else {
            return Err(CaptureError::FallbackToGdi(format!(
                "DXGI output surface format {:?} is unsupported; using GDI capture",
                tex_format
            )));
        };

        let w = self.monitor.width;
        let h = self.monitor.height;

        if surface_kind == HdrSurfaceKind::SdrBgra8 {
            self.hdr_active = false;
            if let Some(rects) = partial_rects {
                self.has_full_staging = false;
                Self::copy_clamped_rects(&self.context, &self.staging, desktop_tex, w, h, rects);
            } else {
                unsafe {
                    self.context.CopyResource(&self.staging, desktop_tex);
                }
                self.has_full_staging = true;
            }
            self.staging_source = StagingSource::DxgiStaging;
            return Ok(StagingSource::DxgiStaging);
        }

        self.hdr_active = surface_kind.is_hdr_tonemapped();

        // Fast GPU HDR->SDR / 10-bit / ACM-scRGB pixel shader pass (zero FP16 CPU staging readback!)
        if !self.gpu_hdr_failed {
            let need_init = self
                .gpu_hdr
                .as_ref()
                .is_none_or(|g| g.dimensions() != (w, h));
            if need_init {
                match crate::hdr_gpu::GpuHdrToneMapper::new(&self.device, w, h) {
                    Ok(mapper) => {
                        if surface_kind.is_hdr_tonemapped() {
                            tracing::info!(
                                "Initialized GPU D3D11 HDR→SDR tone mapper ({:?}, {}×{}, SDR white={:.0} nits, peak={:.0} nits)",
                                surface_kind,
                                w,
                                h,
                                self.hdr_meta.sdr_white_nits,
                                self.hdr_meta.max_luminance_nits,
                            );
                        } else {
                            tracing::info!(
                                "Initialized GPU D3D11 wide-color SDR converter ({:?}, {}×{})",
                                surface_kind,
                                w,
                                h,
                            );
                        }
                        self.gpu_hdr = Some(mapper);
                    }
                    Err(err) => {
                        tracing::warn!(
                            "GPU D3D11 HDR/wide-color shader unavailable ({err}); using pure-Rust CPU fallback"
                        );
                        self.gpu_hdr = None;
                        self.gpu_hdr_failed = true;
                    }
                }
            }
            if let Some(ref mut mapper) = self.gpu_hdr {
                match mapper.render(
                    &self.device,
                    &self.context,
                    desktop_tex,
                    tex_format,
                    surface_kind,
                    self.hdr_meta,
                    self.hdr_tone_map,
                    partial_rects,
                ) {
                    Ok(sdr_tex) => {
                        if let Some(rects) = partial_rects {
                            self.has_full_staging = false;
                            Self::copy_clamped_rects(
                                &self.context,
                                &self.staging,
                                sdr_tex,
                                w,
                                h,
                                rects,
                            );
                        } else {
                            unsafe {
                                self.context.CopyResource(&self.staging, sdr_tex);
                            }
                            self.has_full_staging = true;
                        }
                        self.staging_source = StagingSource::DxgiStaging;
                        return Ok(StagingSource::DxgiStaging);
                    }
                    Err(err) => {
                        tracing::warn!(
                            "GPU D3D11 HDR/wide-color pass failed ({err}); switching to CPU fallback"
                        );
                        self.gpu_hdr = None;
                        self.gpu_hdr_failed = true;
                    }
                }
            }
        }

        // Pure-Rust CPU fallback (bit-exact LUT parity, still zero GDI fallback)
        let need_cpu_staging = self
            .cpu_hdr_staging
            .as_ref()
            .is_none_or(|(fmt, _, _)| *fmt != tex_format);
        if need_cpu_staging {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: w,
                Height: h,
                MipLevels: 1,
                ArraySize: 1,
                Format: tex_format,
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
                self.device
                    .CreateTexture2D(&desc, None, Some(&mut st_opt))
                    .map_err(|e| {
                        CaptureError::ReinitRequired(format!(
                            "CreateTexture2D(CPU HDR staging) failed: {e}"
                        ))
                    })?;
            }
            let st_tex = st_opt.ok_or_else(|| {
                CaptureError::ReinitRequired("CPU HDR staging texture null".into())
            })?;
            self.cpu_hdr_staging = Some((tex_format, surface_kind, st_tex));
            self.cpu_hdr_has_full_src = false;
        } else if let Some((_, ref mut kind, _)) = self.cpu_hdr_staging {
            *kind = surface_kind;
        }

        let Some((_, _, ref hdr_staging)) = self.cpu_hdr_staging else {
            return Err(CaptureError::ReinitRequired(
                "CPU HDR staging texture missing".into(),
            ));
        };

        if let Some(rects) = partial_rects {
            self.has_full_staging = false;
            // Preserve `cpu_hdr_has_full_src` when patching dirty rects into an already-full
            // matching `hdr_staging` texture (format/dimension changes above already cleared it).
            Self::copy_clamped_rects(&self.context, hdr_staging, desktop_tex, w, h, rects);
        } else {
            unsafe {
                self.context.CopyResource(hdr_staging, desktop_tex);
            }
        }

        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            self.context
                .Map(hdr_staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .map_err(|e| {
                    CaptureError::ReinitRequired(format!("CPU HDR staging Map failed: {e}"))
                })?;
        }
        let _unmap_guard = StagingUnmapGuard {
            ctx: &self.context,
            tex: hdr_staging,
        };

        let bpp = if matches!(
            surface_kind,
            HdrSurfaceKind::ScRgbFp16 | HdrSurfaceKind::ScRgbSdr
        ) {
            8usize
        } else {
            4usize
        };
        let src_pitch = mapped.RowPitch as usize;
        let min_src_pitch = (w as usize).saturating_mul(bpp);
        if mapped.pData.is_null() || src_pitch < min_src_pitch {
            return Err(CaptureError::ReinitRequired(
                "Invalid CPU HDR staging map".into(),
            ));
        }
        let Some(total_src) = src_pitch.checked_mul(h as usize) else {
            return Err(CaptureError::ReinitRequired(
                "CPU HDR staging buffer size overflow".into(),
            ));
        };
        let src_slice =
            unsafe { std::slice::from_raw_parts(mapped.pData as *const u8, total_src) };

        let dst_pitch = (w as usize)
            .checked_mul(4)
            .ok_or_else(|| CaptureError::ReinitRequired("HDR BGRA stride overflow".into()))?;
        let dst_len = dst_pitch
            .checked_mul(h as usize)
            .ok_or_else(|| CaptureError::ReinitRequired("HDR BGRA size overflow".into()))?;
        if self.cpu_hdr_bgra.len() != dst_len {
            self.cpu_hdr_bgra.resize(dst_len, 0);
        }

        let full_rect = [(0u32, 0u32, w, h)];
        let target_rects = partial_rects.unwrap_or(&full_rect);
        for &(rx, ry, rw, rh) in target_rects {
            let left = rx.min(w);
            let top = ry.min(h);
            let cw = rx.saturating_add(rw).min(w).saturating_sub(left);
            let ch = ry.saturating_add(rh).min(h).saturating_sub(top);
            if cw == 0 || ch == 0 {
                continue;
            }
            let res = match surface_kind {
                HdrSurfaceKind::ScRgbFp16 | HdrSurfaceKind::ScRgbSdr => {
                    tonemap_scrgb_fp16_rect_to_bgra8_ex(
                        src_slice,
                        src_pitch,
                        &mut self.cpu_hdr_bgra,
                        dst_pitch,
                        left,
                        top,
                        cw,
                        ch,
                        surface_kind == HdrSurfaceKind::ScRgbFp16,
                        self.hdr_meta,
                        self.hdr_tone_map,
                    )
                }
                HdrSurfaceKind::Hdr10Pq10 | HdrSurfaceKind::Sdr10Bit => {
                    tonemap_r10g10b10a2_rect_to_bgra8(
                        src_slice,
                        src_pitch,
                        &mut self.cpu_hdr_bgra,
                        dst_pitch,
                        left,
                        top,
                        cw,
                        ch,
                        surface_kind == HdrSurfaceKind::Hdr10Pq10,
                        self.hdr_meta,
                        self.hdr_tone_map,
                    )
                }
                HdrSurfaceKind::SdrBgra8 => Ok(()),
            };
            res.map_err(CaptureError::ReinitRequired)?;
        }

        if partial_rects.is_none() {
            self.has_full_staging = true;
            self.cpu_hdr_has_full_src = true;
        }
        self.staging_source = StagingSource::CpuHdrBuffer;
        Ok(StagingSource::CpuHdrBuffer)
    }

    pub fn capture_frame(
        &mut self,
        seq: u64,
        timeout_ms: u32,
        quality: u8,
        force_keyframe: bool,
        want_cursor: bool,
    ) -> Result<CaptureOutput, CaptureError> {
        // Reclaim 8–33 MB hybrid video baseline & VRAM polish copy immediately in Tile mode.
        if self.last_gpu_video_tex.is_some() {
            self.last_gpu_video_tex = None;
            if self.staging_source == StagingSource::GpuVideoTexture {
                self.staging_source = StagingSource::None;
                self.has_full_staging = false;
            }
        }
        if !self.hybrid_prev_bgra.is_empty() {
            self.hybrid_prev_bgra = Vec::new();
            self.hybrid_baseline_stale = false;
            self.hybrid_diff_cooldown_until = None;
        }
        let mut frame_info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut desktop_resource: Option<IDXGIResource> = None;

        let acq = unsafe {
            self.duplication
                .AcquireNextFrame(timeout_ms, &mut frame_info, &mut desktop_resource)
        };

        if let Err(err) = acq {
            if err.code() == DXGI_ERROR_WAIT_TIMEOUT {
                let cursor = if want_cursor {
                    self.cursor_tracker.poll_cursor_win32(
                        &self.monitor,
                        None,
                        !self.cursor_tracker.has_sent_once() || force_keyframe,
                    )
                } else {
                    None
                };
                // If an HDR monitor already captured at least once and needs a forced keyframe on
                // WAIT_TIMEOUT (e.g. toggling ACES <-> Reinhard on a static desktop), re-tone-map
                // the cached HDR source instead of overwriting with clipped Win32 GDI BitBlt!
                if self.hdr_active && self.has_captured_once && force_keyframe {
                    let w = self.monitor.width;
                    let h = self.monitor.height;
                    if let Some(src) = self.retonemap_cached_full_hdr() {
                        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                        let _unmap = if src == StagingSource::DxgiStaging {
                            unsafe {
                                self.context
                                    .Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                                    .ok()
                                    .map(|()| StagingUnmapGuard {
                                        ctx: &self.context,
                                        tex: &self.staging,
                                    })
                            }
                        } else {
                            None
                        };
                        let compact_stride = (w as usize) * 4;
                        let bgra_opt: Option<(&[u8], usize)> = if src == StagingSource::DxgiStaging
                        {
                            let rp = mapped.RowPitch as usize;
                            if _unmap.is_some() && !mapped.pData.is_null() && rp >= compact_stride {
                                rp.checked_mul(h as usize).map(|len| {
                                    (
                                        unsafe {
                                            std::slice::from_raw_parts(
                                                mapped.pData as *const u8,
                                                len,
                                            )
                                        },
                                        rp,
                                    )
                                })
                            } else {
                                None
                            }
                        } else {
                            Some((self.cpu_hdr_bgra.as_slice(), compact_stride))
                        };
                        if let Some((bgra_slice, rp)) = bgra_opt {
                            self.maybe_publish_bgra_slice_to_followers(bgra_slice, rp, w, h);
                            if let Some(tile) = encode_dirty_tile_from_bgra_with_scratch(
                                bgra_slice,
                                rp,
                                w,
                                h,
                                0,
                                0,
                                w,
                                h,
                                quality,
                                &mut self.encode_scratch,
                            ) {
                                self.need_keyframe = false;
                                return Ok(CaptureOutput {
                                    frame: Some((
                                        NativeFrameUpdate {
                                            seq,
                                            width: w,
                                            height: h,
                                            monitor_index: self.monitor.index,
                                            moves: Vec::new(),
                                            tiles: vec![tile],
                                        },
                                        true,
                                    )),
                                    cursor,
                                });
                            }
                        }
                    }
                    // No cached full HDR source yet; keep `need_keyframe = true` for next DXGI Present.
                    self.need_keyframe = true;
                    self.maybe_fulfill_follower_snapshot_on_idle();
                    return Ok(CaptureOutput { frame: None, cursor });
                }
                // If we need an initial or requested keyframe on a completely static desktop, grab
                // a one-shot GDI snapshot so the client never waits on a black screen.
                if (force_keyframe || !self.has_captured_once)
                    && let Ok(bgra) = capture_gdi_bgra(&self.monitor)
                {
                    let w = self.monitor.width;
                    let h = self.monitor.height;
                    self.maybe_publish_bgra_slice_to_followers(&bgra, (w as usize) * 4, w, h);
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
                        return Ok(CaptureOutput { frame: None, cursor });
                    };
                    self.has_captured_once = true;
                    // On HDR monitors, keep `need_keyframe = true` so the first real DXGI Present
                    // replaces this one-shot GDI bootstrap with a full GPU-tone-mapped HDR frame!
                    if !self.hdr_active {
                        self.need_keyframe = false;
                    }
                    return Ok(CaptureOutput {
                        frame: Some((
                            NativeFrameUpdate {
                                seq,
                                width: w,
                                height: h,
                                monitor_index: self.monitor.index,
                                moves: Vec::new(),
                                tiles: vec![tile],
                            },
                            true,
                        )),
                        cursor,
                    });
                }
                self.maybe_fulfill_follower_snapshot_on_idle();
                return Ok(CaptureOutput { frame: None, cursor });
            }
            return Err(CaptureError::ReinitRequired(format_dxgi_acquire_error(&err)));
        }

        let _release_guard = FrameReleaseGuard(self.duplication.clone());
        let fallback_poll_due =
            self.last_cursor_fallback_poll.elapsed() >= Duration::from_millis(80);
        let cursor = if want_cursor
            && (frame_info.PointerShapeBufferSize > 0
                || frame_info.LastMouseUpdateTime != 0
                || !self.cursor_tracker.has_sent_once()
                || force_keyframe
                || fallback_poll_due)
        {
            self.last_cursor_fallback_poll = Instant::now();
            self.cursor_tracker.poll_cursor_win32(
                &self.monitor,
                Some((&self.duplication, &frame_info)),
                !self.cursor_tracker.has_sent_once() || force_keyframe,
            )
        } else {
            None
        };
        let Some(resource) = desktop_resource else {
            return Ok(CaptureOutput { frame: None, cursor });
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

            if !send_keyframe
                && !collect_dxgi_dirty_rects(
                    &self.duplication,
                    frame_info.TotalMetadataBufferSize,
                    w,
                    h,
                    &mut self.dirty_buf,
                    None,
                    |x, y, rw, rh| dirty_rects.push((x, y, rw, rh)),
                )
            {
                send_keyframe = true;
            }

            if send_keyframe {
                move_rects.clear();
                dirty_rects.clear();
            }
        }

        // Skip video encoding on pure cursor-shape/position updates or empty-rect presents when no
        // desktop pixels changed, while still emitting any captured cursor shape update!
        if !send_keyframe
            && dirty_rects.is_empty()
            && move_rects.is_empty()
            && (frame_info.LastPresentTime == 0
                || frame_info.AccumulatedFrames == 0
                || frame_info.TotalMetadataBufferSize > 0)
        {
            drop(_release_guard);
            self.maybe_fulfill_follower_snapshot_on_idle();
            return Ok(CaptureOutput { frame: None, cursor });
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
            {
                self.maybe_publish_bgra_slice_to_followers(&bgra, (w as usize) * 4, w, h);
                if let Some(tile) = encode_dirty_tile_from_bgra_with_scratch(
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
                ) {
                    self.has_captured_once = true;
                    // Keep need_keyframe=true so the first real DXGI Present refreshes cleanly
                    return Ok(CaptureOutput {
                        frame: Some((
                            NativeFrameUpdate {
                                seq,
                                width: w,
                                height: h,
                                monitor_index: self.monitor.index,
                                moves: Vec::new(),
                                tiles: vec![tile],
                            },
                            true,
                        )),
                        cursor,
                    });
                }
            }
            self.maybe_fulfill_follower_snapshot_on_idle();
            return Ok(CaptureOutput { frame: None, cursor });
        }

        // Fast-path: pure GPU move-rect frame (e.g. smooth scrolling) requires ZERO GPU->CPU
        // readback when no shared followers are attached. When followers are attached, fall
        // through to copy the full frame so followers receive the scrolled surface cleanly.
        if !self.owner_lease.has_followers()
            && !send_keyframe
            && dirty_rects.is_empty()
            && !move_rects.is_empty()
        {
            self.owner_lease.touch_tick();
            self.has_captured_once = true;
            self.has_full_staging = false;
            self.need_keyframe = false;
            return Ok(CaptureOutput {
                frame: Some((
                    NativeFrameUpdate {
                        seq,
                        width: w,
                        height: h,
                        monitor_index: self.monitor.index,
                        moves: move_rects,
                        tiles: Vec::new(),
                    },
                    false,
                )),
                cursor,
            });
        }

        let desktop_tex: ID3D11Texture2D = resource
            .cast()
            .map_err(|e| CaptureError::ReinitRequired(format!("Cast ID3D11Texture2D failed: {e}")))?;

        let mut tex_desc = D3D11_TEXTURE2D_DESC::default();
        unsafe {
            desktop_tex.GetDesc(&mut tex_desc);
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
        let has_followers = self.owner_lease.has_followers();
        let use_partial_copy = !has_followers
            && !send_keyframe
            && rects_to_encode.len() <= 24
            && copy_area * 100 / screen_area < 30;

        let stage_src = self.stage_desktop_surface_to_sdr(
            &desktop_tex,
            tex_desc.Format,
            if use_partial_copy {
                Some(&rects_to_encode)
            } else {
                None
            },
        )?;

        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        let _unmap_guard = if stage_src == StagingSource::DxgiStaging {
            unsafe {
                self.context
                    .Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                    .map_err(|e| CaptureError::ReinitRequired(format!("Staging Map failed: {e}")))?;
            }
            Some(StagingUnmapGuard {
                ctx: &self.context,
                tex: &self.staging,
            })
        } else {
            None
        };

        let compact_stride = (w as usize) * 4;
        let (bgra_slice, row_pitch): (&[u8], usize) = if stage_src == StagingSource::DxgiStaging {
            let rp = mapped.RowPitch as usize;
            if mapped.pData.is_null() || rp < compact_stride {
                return Err(CaptureError::ReinitRequired(format!(
                    "Invalid DXGI staging map (null={}, pitch={}, stride={})",
                    mapped.pData.is_null(),
                    rp,
                    compact_stride
                )));
            }
            let Some(total_mapped) = rp.checked_mul(h as usize) else {
                return Err(CaptureError::ReinitRequired(
                    "DXGI mapped buffer size overflow".into(),
                ));
            };
            (
                unsafe { std::slice::from_raw_parts(mapped.pData as *const u8, total_mapped) },
                rp,
            )
        } else {
            (self.cpu_hdr_bgra.as_slice(), compact_stride)
        };

        if self.need_keyframe {
            send_keyframe = true;
        }
        self.has_captured_once = true;
        self.need_keyframe = false;
        if !use_partial_copy {
            self.maybe_publish_bgra_slice_to_followers(bgra_slice, row_pitch, w, h);
        } else {
            self.owner_lease.touch_tick();
        }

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
                return Ok(CaptureOutput { frame: None, cursor });
            };
            return Ok(CaptureOutput {
                frame: Some((
                    NativeFrameUpdate {
                        seq,
                        width: w,
                        height: h,
                        monitor_index: self.monitor.index,
                        moves: Vec::new(),
                        tiles: vec![tile],
                    },
                    true,
                )),
                cursor,
            });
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
            return Ok(CaptureOutput { frame: None, cursor });
        }

        Ok(CaptureOutput {
            frame: Some((
                NativeFrameUpdate {
                    seq,
                    width: w,
                    height: h,
                    monitor_index: self.monitor.index,
                    moves: move_rects,
                    tiles: dirty_tiles,
                },
                false,
            )),
            cursor,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn capture_for_video<F>(
        &mut self,
        timeout_ms: u32,
        force_keyframe: bool,
        want_cursor: bool,
        lossless_dirty_seq: Option<u64>,
        track_hybrid_baseline: bool,
        small_dirty_max_wire_bytes: usize,
        mut on_bgra: F,
    ) -> Result<(Option<NativeCursorShapeUpdate>, Option<NativeFrameUpdate>), CaptureError>
    where
        F: FnMut(&[u8], usize, u32, u32, bool),
    {
        self.encode_scratch.shrink_for_video_mode();
        let mut frame_info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut desktop_resource: Option<IDXGIResource> = None;

        let acq = unsafe {
            self.duplication
                .AcquireNextFrame(timeout_ms, &mut frame_info, &mut desktop_resource)
        };
        if let Err(e) = acq {
            if e.code() == DXGI_ERROR_WAIT_TIMEOUT {
                let cursor = if want_cursor {
                    self.cursor_tracker.poll_cursor_win32(
                        &self.monitor,
                        None,
                        !self.cursor_tracker.has_sent_once() || force_keyframe,
                    )
                } else {
                    None
                };
                if self.hdr_active && self.has_captured_once && force_keyframe {
                    let w = self.monitor.width;
                    let h = self.monitor.height;
                    if let Some(src) = self.retonemap_cached_full_hdr() {
                        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                        let _unmap = if src == StagingSource::DxgiStaging {
                            unsafe {
                                self.context
                                    .Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                                    .ok()
                                    .map(|()| StagingUnmapGuard {
                                        ctx: &self.context,
                                        tex: &self.staging,
                                    })
                            }
                        } else {
                            None
                        };
                        let compact_stride = (w as usize) * 4;
                        let bgra_opt: Option<(&[u8], usize)> = if src == StagingSource::DxgiStaging
                        {
                            let rp = mapped.RowPitch as usize;
                            if _unmap.is_some() && !mapped.pData.is_null() && rp >= compact_stride {
                                rp.checked_mul(h as usize).map(|len| {
                                    (
                                        unsafe {
                                            std::slice::from_raw_parts(
                                                mapped.pData as *const u8,
                                                len,
                                            )
                                        },
                                        rp,
                                    )
                                })
                            } else {
                                None
                            }
                        } else {
                            Some((self.cpu_hdr_bgra.as_slice(), compact_stride))
                        };
                        if let Some((bgra_slice, rp)) = bgra_opt {
                            self.need_keyframe = false;
                            self.last_gdi_bootstrap_bgra = None;
                            self.hybrid_diff_cooldown_until = None;
                            self.hybrid_baseline_stale = false;
                            self.maybe_publish_bgra_slice_to_followers(bgra_slice, rp, w, h);
                            if track_hybrid_baseline {
                                copy_bgra_compact(&mut self.hybrid_prev_bgra, bgra_slice, rp, w, h);
                            } else {
                                self.hybrid_prev_bgra = Vec::new();
                            }
                            on_bgra(bgra_slice, rp, w, h, true);
                            return Ok((cursor, None));
                        }
                    }
                    self.need_keyframe = true;
                    self.maybe_fulfill_follower_snapshot_on_idle();
                    return Ok((cursor, None));
                }
                if !self.has_captured_once || force_keyframe {
                    let w = self.monitor.width;
                    let h = self.monitor.height;
                    if let Ok(bgra) = capture_gdi_bgra(&self.monitor) {
                        self.has_captured_once = true;
                        // Preserve `need_keyframe = true` on HDR displays so the first real DXGI
                        // Present replaces the one-shot GDI bootstrap cleanly!
                        if !self.hdr_active {
                            self.need_keyframe = false;
                        }
                        self.hybrid_diff_cooldown_until = None;
                        self.hybrid_baseline_stale = false;
                        self.maybe_publish_bgra_slice_to_followers(&bgra, (w as usize) * 4, w, h);
                        if track_hybrid_baseline {
                            copy_bgra_compact(&mut self.hybrid_prev_bgra, &bgra, (w as usize) * 4, w, h);
                        } else {
                            self.hybrid_prev_bgra = Vec::new();
                        }
                        on_bgra(&bgra, (w as usize) * 4, w, h, true);
                        // Staging does not hold this GDI frame; save exact snapshot for 750ms polish.
                        self.has_full_staging = false;
                        self.last_gdi_bootstrap_bgra = Some(bgra);
                        return Ok((cursor, None));
                    }
                }
                self.maybe_fulfill_follower_snapshot_on_idle();
                return Ok((cursor, None));
            }
            return Err(CaptureError::ReinitRequired(format_dxgi_acquire_error(&e)));
        }

        let _release_guard = FrameReleaseGuard(self.duplication.clone());
        let fallback_poll_due =
            self.last_cursor_fallback_poll.elapsed() >= Duration::from_millis(80);
        let cursor = if want_cursor
            && (frame_info.PointerShapeBufferSize > 0
                || frame_info.LastMouseUpdateTime != 0
                || !self.cursor_tracker.has_sent_once()
                || force_keyframe
                || fallback_poll_due)
        {
            self.last_cursor_fallback_poll = Instant::now();
            self.cursor_tracker.poll_cursor_win32(
                &self.monitor,
                Some((&self.duplication, &frame_info)),
                !self.cursor_tracker.has_sent_once() || force_keyframe,
            )
        } else {
            None
        };

        let Some(resource) = desktop_resource else {
            return Ok((cursor, None));
        };

        let w = self.monitor.width;
        let h = self.monitor.height;
        let send_keyframe = force_keyframe || self.need_keyframe || !self.has_captured_once;

        if !send_keyframe
            && (frame_info.LastPresentTime == 0 || frame_info.AccumulatedFrames == 0)
        {
            drop(_release_guard);
            self.maybe_fulfill_follower_snapshot_on_idle();
            return Ok((cursor, None));
        }

        // Never CopyResource an unpresented DXGI texture (LastPresentTime == 0 before any DXGI
        // present produces an all-black surface on mouse-only updates); bootstrap via GDI instead.
        if frame_info.LastPresentTime == 0 && !self.has_dxgi_present {
            drop(_release_guard);
            self.empty_present_skips = self.empty_present_skips.saturating_add(1);
            if (force_keyframe || self.empty_present_skips >= 3)
                && let Ok(bgra) = capture_gdi_bgra(&self.monitor)
            {
                self.has_captured_once = true;
                if !self.hdr_active {
                    self.need_keyframe = false;
                }
                self.hybrid_diff_cooldown_until = None;
                self.hybrid_baseline_stale = false;
                self.maybe_publish_bgra_slice_to_followers(&bgra, (w as usize) * 4, w, h);
                if track_hybrid_baseline {
                    copy_bgra_compact(&mut self.hybrid_prev_bgra, &bgra, (w as usize) * 4, w, h);
                } else {
                    self.hybrid_prev_bgra = Vec::new();
                }
                on_bgra(&bgra, (w as usize) * 4, w, h, true);
                self.has_full_staging = false;
                self.last_gdi_bootstrap_bgra = Some(bgra);
                return Ok((cursor, None));
            }
            self.maybe_fulfill_follower_snapshot_on_idle();
            return Ok((cursor, None));
        }
        if frame_info.LastPresentTime != 0 {
            self.has_dxgi_present = true;
        }

        // DXGI dirty-rect metadata is intentionally ignored on the hybrid video/lossless path:
        // Electron/Chromium apps and floating telemetry overlays routinely report broad bounding
        // rects or move rects even when < 1% of pixels changed, which would otherwise overwrite
        // crisp RGB444 text with a full-screen 4:2:0 video frame followed by a 750ms polish flash.
        let desktop_tex: ID3D11Texture2D = resource
            .cast()
            .map_err(|e| CaptureError::ReinitRequired(format!("Cast ID3D11Texture2D failed: {e}")))?;

        let mut tex_desc = D3D11_TEXTURE2D_DESC::default();
        unsafe {
            desktop_tex.GetDesc(&mut tex_desc);
        }
        if tex_desc.Width != w || tex_desc.Height != h {
            return Err(CaptureError::ReinitRequired(format!(
                "DXGI desktop size changed ({}×{} -> {}×{})",
                w, h, tex_desc.Width, tex_desc.Height
            )));
        }

        let stage_src = self.stage_desktop_surface_to_sdr(&desktop_tex, tex_desc.Format, None)?;
        self.last_gdi_bootstrap_bgra = None;

        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        let _unmap_guard = if stage_src == StagingSource::DxgiStaging {
            unsafe {
                self.context
                    .Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                    .map_err(|e| CaptureError::ReinitRequired(format!("Staging Map failed: {e}")))?;
            }
            Some(StagingUnmapGuard {
                ctx: &self.context,
                tex: &self.staging,
            })
        } else {
            None
        };

        let compact_stride = (w as usize) * 4;
        let (bgra_slice, row_pitch): (&[u8], usize) = if stage_src == StagingSource::DxgiStaging {
            let rp = mapped.RowPitch as usize;
            if mapped.pData.is_null() || rp < compact_stride {
                return Err(CaptureError::ReinitRequired(format!(
                    "Invalid DXGI staging map (null={}, pitch={}, stride={})",
                    mapped.pData.is_null(),
                    rp,
                    compact_stride
                )));
            }
            let Some(total_mapped) = rp.checked_mul(h as usize) else {
                return Err(CaptureError::ReinitRequired(
                    "DXGI mapped buffer size overflow".into(),
                ));
            };
            (
                unsafe { std::slice::from_raw_parts(mapped.pData as *const u8, total_mapped) },
                rp,
            )
        } else {
            (self.cpu_hdr_bgra.as_slice(), compact_stride)
        };

        let send_keyframe = send_keyframe || self.need_keyframe;
        self.has_captured_once = true;
        self.need_keyframe = false;

        if !track_hybrid_baseline {
            self.hybrid_diff_cooldown_until = None;
            self.hybrid_cooldown_streak = 0;
            self.hybrid_baseline_stale = false;
            if !self.hybrid_prev_bgra.is_empty() {
                // Reclaim the 8–33 MB baseline buffer immediately when lossless text polish is off.
                self.hybrid_prev_bgra = Vec::new();
            }
        } else if send_keyframe {
            self.hybrid_diff_cooldown_until = None;
            self.hybrid_cooldown_streak = 0;
            self.hybrid_baseline_stale = false;
            copy_bgra_compact(&mut self.hybrid_prev_bgra, bgra_slice, row_pitch, w, h);
        } else if let Some(seq) = lossless_dirty_seq {
            let in_cooldown = self
                .hybrid_diff_cooldown_until
                .is_some_and(|until| Instant::now() < until);
            if in_cooldown {
                // Mark baseline stale without copying 33 MB during sustained motion.
                self.hybrid_baseline_stale = true;
            } else if self.hybrid_baseline_stale {
                // Never diff against a stale pre-cooldown baseline; re-seed from this frame first.
                copy_bgra_compact(&mut self.hybrid_prev_bgra, bgra_slice, row_pitch, w, h);
                self.hybrid_baseline_stale = false;
            } else {
                match diff_changed_blocks_rgb_64_impl(
                    &mut self.hybrid_prev_bgra,
                    bgra_slice,
                    row_pitch,
                    w,
                    h,
                    false,
                ) {
                    DiffBlocksOutcome::Identical => {
                        if self.owner_lease.needs_snapshot() {
                            self.maybe_publish_bgra_slice_to_followers(bgra_slice, row_pitch, w, h);
                        } else {
                            self.owner_lease.touch_tick();
                        }
                        return Ok((cursor, None));
                    }
                    DiffBlocksOutcome::Small(rects) => {
                        self.maybe_publish_bgra_slice_to_followers(bgra_slice, row_pitch, w, h);
                        if let Some(update) = try_encode_small_dirty_lossless_lz4(
                            seq,
                            self.monitor.index,
                            bgra_slice,
                            row_pitch,
                            w,
                            h,
                            &rects,
                            small_dirty_max_wire_bytes,
                            &mut self.encode_scratch,
                        ) {
                            self.hybrid_cooldown_streak = 0;
                            return Ok((cursor, Some(update)));
                        }
                        // Small noisy area (e.g. windowed video playback <= 35% area) exceeded the
                        // ABR LZ4 cap; arm exponential cooldown so sustained video stays zero-diff.
                        self.hybrid_baseline_stale = true;
                        let cd = hybrid_cooldown_duration(self.hybrid_cooldown_streak);
                        self.hybrid_cooldown_streak = self.hybrid_cooldown_streak.saturating_add(1);
                        self.hybrid_diff_cooldown_until = Some(Instant::now() + cd);
                    }
                    DiffBlocksOutcome::Large => {
                        // Skip copying 33 MB on Large motion; mark baseline stale across cooldown.
                        self.hybrid_baseline_stale = true;
                        let cd = hybrid_cooldown_duration(self.hybrid_cooldown_streak);
                        self.hybrid_cooldown_streak = self.hybrid_cooldown_streak.saturating_add(1);
                        self.hybrid_diff_cooldown_until = Some(Instant::now() + cd);
                    }
                    DiffBlocksOutcome::BaselineInitialized => {}
                }
            }
        } else {
            // Forced keyframe or initial frame before `has_emitted_full_frame`: seed baseline so
            // the very first post-connect / post-polish caret blink hits the lossless fast path.
            self.hybrid_diff_cooldown_until = None;
            self.hybrid_cooldown_streak = 0;
            self.hybrid_baseline_stale = false;
            copy_bgra_compact(&mut self.hybrid_prev_bgra, bgra_slice, row_pitch, w, h);
        }

        self.maybe_publish_bgra_slice_to_followers(bgra_slice, row_pitch, w, h);
        on_bgra(bgra_slice, row_pitch, w, h, send_keyframe);
        Ok((cursor, None))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn capture_for_video_gpu<F>(
        &mut self,
        timeout_ms: u32,
        force_keyframe: bool,
        want_cursor: bool,
        lossless_dirty_seq: Option<u64>,
        track_hybrid_baseline: bool,
        small_dirty_max_wire_bytes: usize,
        try_zero_copy_gpu: bool,
        mut on_frame: F,
    ) -> Result<(Option<NativeCursorShapeUpdate>, Option<NativeFrameUpdate>), CaptureError>
    where
        F: FnMut(VideoCaptureFrame<'_>, u32, u32, bool) -> bool,
    {
        if !try_zero_copy_gpu || !self.video_support_enabled {
            if self.last_gpu_video_tex.is_some() {
                self.last_gpu_video_tex = None;
                if self.staging_source == StagingSource::GpuVideoTexture {
                    self.staging_source = StagingSource::None;
                    self.has_full_staging = false;
                }
            }
            return self.capture_for_video(
                timeout_ms,
                force_keyframe,
                want_cursor,
                lossless_dirty_seq,
                track_hybrid_baseline,
                small_dirty_max_wire_bytes,
                |bgra, row_pitch, w, h, is_kf| {
                    let _ = on_frame(VideoCaptureFrame::CpuBgra { bgra, row_pitch }, w, h, is_kf);
                },
            );
        }

        self.encode_scratch.shrink_for_video_mode();
        if !track_hybrid_baseline {
            self.hybrid_diff_cooldown_until = None;
            self.hybrid_cooldown_streak = 0;
            self.hybrid_baseline_stale = false;
            if !self.hybrid_prev_bgra.is_empty() {
                self.hybrid_prev_bgra = Vec::new();
            }
            if self.last_gpu_video_tex.is_some() {
                self.last_gpu_video_tex = None;
                if self.staging_source == StagingSource::GpuVideoTexture {
                    self.staging_source = StagingSource::None;
                    self.has_full_staging = false;
                }
            }
        }

        let mut frame_info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut desktop_resource: Option<IDXGIResource> = None;

        let acq = unsafe {
            self.duplication
                .AcquireNextFrame(timeout_ms, &mut frame_info, &mut desktop_resource)
        };
        if let Err(e) = acq {
            if e.code() == DXGI_ERROR_WAIT_TIMEOUT {
                let cursor = if want_cursor {
                    self.cursor_tracker.poll_cursor_win32(
                        &self.monitor,
                        None,
                        !self.cursor_tracker.has_sent_once() || force_keyframe,
                    )
                } else {
                    None
                };
                if self.hdr_active && self.has_captured_once && force_keyframe {
                    let w = self.monitor.width;
                    let h = self.monitor.height;
                    // Fast zero-copy GPU re-tonemap on static HDR ACES <-> Reinhard switches!
                    let rerendered_tex = self.gpu_hdr.as_ref().and_then(|mapper| {
                        mapper
                            .rerender_cached_full(&self.context, self.hdr_meta, self.hdr_tone_map)
                            .cloned()
                    });
                    if let Some(sdr_tex) = rerendered_tex
                        && on_frame(VideoCaptureFrame::GpuTexture(&sdr_tex), w, h, true)
                    {
                        self.need_keyframe = false;
                        self.last_gdi_bootstrap_bgra = None;
                        self.hybrid_diff_cooldown_until = None;
                        self.hybrid_baseline_stale = false;
                        if self.maybe_publish_gpu_tex_to_followers(&sdr_tex, w, h) {
                            self.has_full_staging = true;
                            self.staging_source = StagingSource::DxgiStaging;
                        } else if track_hybrid_baseline
                            && self.copy_to_last_gpu_video_tex(&sdr_tex, None)
                        {
                            self.has_full_staging = true;
                            self.staging_source = StagingSource::GpuVideoTexture;
                        } else {
                            self.has_full_staging = false;
                            self.staging_source = StagingSource::None;
                        }
                        return Ok((cursor, None));
                    }
                    // Fallback to CPU staging if GPU encoder declined or CPU HDR path is active.
                    if let Some(src) = self.retonemap_cached_full_hdr() {
                        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                        let _unmap = if src == StagingSource::DxgiStaging {
                            unsafe {
                                self.context
                                    .Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                                    .ok()
                                    .map(|()| StagingUnmapGuard {
                                        ctx: &self.context,
                                        tex: &self.staging,
                                    })
                            }
                        } else {
                            None
                        };
                        let compact_stride = (w as usize) * 4;
                        let bgra_opt: Option<(&[u8], usize)> = if src == StagingSource::DxgiStaging
                        {
                            let rp = mapped.RowPitch as usize;
                            if _unmap.is_some() && !mapped.pData.is_null() && rp >= compact_stride {
                                rp.checked_mul(h as usize).map(|len| {
                                    (
                                        unsafe {
                                            std::slice::from_raw_parts(
                                                mapped.pData as *const u8,
                                                len,
                                            )
                                        },
                                        rp,
                                    )
                                })
                            } else {
                                None
                            }
                        } else {
                            Some((self.cpu_hdr_bgra.as_slice(), compact_stride))
                        };
                        if let Some((bgra_slice, rp)) = bgra_opt {
                            self.need_keyframe = false;
                            self.last_gdi_bootstrap_bgra = None;
                            self.hybrid_diff_cooldown_until = None;
                            self.hybrid_baseline_stale = false;
                            self.maybe_publish_bgra_slice_to_followers(bgra_slice, rp, w, h);
                            let _ = on_frame(
                                VideoCaptureFrame::CpuBgra {
                                    bgra: bgra_slice,
                                    row_pitch: rp,
                                },
                                w,
                                h,
                                true,
                            );
                            return Ok((cursor, None));
                        }
                    }
                    self.need_keyframe = true;
                    self.maybe_fulfill_follower_snapshot_on_idle();
                    return Ok((cursor, None));
                }
                if !self.has_captured_once || force_keyframe {
                    let w = self.monitor.width;
                    let h = self.monitor.height;
                    // Fast zero-copy VRAM re-encode on idle SDR keyframe requests (avoids a
                    // 10-15 ms GDI BitBlt + CPU readback stall when the desktop is static!).
                    if !self.hdr_active
                        && self.has_captured_once
                        && let Some(cached_tex) = self.last_gpu_video_tex.clone()
                        && on_frame(VideoCaptureFrame::GpuTexture(&cached_tex), w, h, true)
                    {
                        self.need_keyframe = false;
                        self.hybrid_diff_cooldown_until = None;
                        self.hybrid_cooldown_streak = 0;
                        self.hybrid_baseline_stale = false;
                        return Ok((cursor, None));
                    }
                    if let Ok(bgra) = capture_gdi_bgra(&self.monitor) {
                        self.has_captured_once = true;
                        if !self.hdr_active {
                            self.need_keyframe = false;
                        }
                        self.hybrid_diff_cooldown_until = None;
                        self.hybrid_cooldown_streak = 0;
                        self.hybrid_baseline_stale = false;
                        self.maybe_publish_bgra_slice_to_followers(&bgra, (w as usize) * 4, w, h);
                        let _ = on_frame(
                            VideoCaptureFrame::CpuBgra {
                                bgra: &bgra,
                                row_pitch: (w as usize) * 4,
                            },
                            w,
                            h,
                            true,
                        );
                        self.has_full_staging = false;
                        self.staging_source = StagingSource::None;
                        self.last_gdi_bootstrap_bgra = Some(bgra);
                        return Ok((cursor, None));
                    }
                }
                self.maybe_fulfill_follower_snapshot_on_idle();
                return Ok((cursor, None));
            }
            return Err(CaptureError::ReinitRequired(format_dxgi_acquire_error(&e)));
        }

        let _release_guard = FrameReleaseGuard(self.duplication.clone());
        let fallback_poll_due =
            self.last_cursor_fallback_poll.elapsed() >= Duration::from_millis(80);
        let cursor = if want_cursor
            && (frame_info.PointerShapeBufferSize > 0
                || frame_info.LastMouseUpdateTime != 0
                || !self.cursor_tracker.has_sent_once()
                || force_keyframe
                || fallback_poll_due)
        {
            self.last_cursor_fallback_poll = Instant::now();
            self.cursor_tracker.poll_cursor_win32(
                &self.monitor,
                Some((&self.duplication, &frame_info)),
                !self.cursor_tracker.has_sent_once() || force_keyframe,
            )
        } else {
            None
        };

        let Some(resource) = desktop_resource else {
            return Ok((cursor, None));
        };

        let w = self.monitor.width;
        let h = self.monitor.height;
        let mut send_keyframe = force_keyframe || self.need_keyframe || !self.has_captured_once;

        if !send_keyframe
            && (frame_info.LastPresentTime == 0 || frame_info.AccumulatedFrames == 0)
        {
            drop(_release_guard);
            self.maybe_fulfill_follower_snapshot_on_idle();
            return Ok((cursor, None));
        }

        if frame_info.LastPresentTime == 0 && !self.has_dxgi_present {
            drop(_release_guard);
            self.empty_present_skips = self.empty_present_skips.saturating_add(1);
            if (force_keyframe || self.empty_present_skips >= 3)
                && let Ok(bgra) = capture_gdi_bgra(&self.monitor)
            {
                self.has_captured_once = true;
                if !self.hdr_active {
                    self.need_keyframe = false;
                }
                self.hybrid_diff_cooldown_until = None;
                self.hybrid_baseline_stale = false;
                self.maybe_publish_bgra_slice_to_followers(&bgra, (w as usize) * 4, w, h);
                let _ = on_frame(
                    VideoCaptureFrame::CpuBgra {
                        bgra: &bgra,
                        row_pitch: (w as usize) * 4,
                    },
                    w,
                    h,
                    true,
                );
                self.has_full_staging = false;
                self.staging_source = StagingSource::None;
                self.last_gdi_bootstrap_bgra = Some(bgra);
                return Ok((cursor, None));
            }
            self.maybe_fulfill_follower_snapshot_on_idle();
            return Ok((cursor, None));
        }
        if frame_info.LastPresentTime != 0 {
            self.has_dxgi_present = true;
        }

        // Inspect DXGI metadata BEFORE any GPU->CPU staging copy:
        // - If `lossless_text_refinement` is enabled and DXGI reports 0 moves + small dirty rects
        //   (<= 35% screen area) outside cooldown, we only stage those small rects via partial
        //   `CopySubresourceRegion` and emit lossless LZ4 RGB444 tiles!
        // - Otherwise (large motion, MoveRects, cooldown, keyframe, or refinement disabled), we
        //   skip `CopyResource(&staging)` and `Map(&staging)` completely (true zero-copy GPU!).
        let mut small_dirty_rects: Option<Vec<(u32, u32, u32, u32)>> = None;
        let in_cooldown = self
            .hybrid_diff_cooldown_until
            .is_some_and(|until| Instant::now() < until);
        if track_hybrid_baseline
            && lossless_dirty_seq.is_some()
            && !send_keyframe
            && !in_cooldown
            && frame_info.TotalMetadataBufferSize > 0
        {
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
            if let Err(ref err) = move_res
                && err.code() == DXGI_ERROR_MORE_DATA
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
            let move_count = if move_res.is_ok() {
                (move_bytes as usize) / move_item_sz
            } else {
                1
            };
            if move_count == 0 {
                let mut raw_dirty = Vec::new();
                if collect_dxgi_dirty_rects(
                    &self.duplication,
                    frame_info.TotalMetadataBufferSize,
                    w,
                    h,
                    &mut self.dirty_buf,
                    None,
                    |x, y, rw, rh| raw_dirty.push((x, y, rw, rh)),
                ) {
                    if raw_dirty.is_empty() {
                        // Pure empty-rect Present (zero pixels changed) -> zero GPU work!
                        drop(_release_guard);
                        self.maybe_fulfill_follower_snapshot_on_idle();
                        return Ok((cursor, None));
                    }
                    let coalesced =
                        coalesce_dirty_rects(raw_dirty, HYBRID_SMALL_DIRTY_MAX_RECTS, w, h);
                    let screen_area = (w as u64).saturating_mul(h as u64).max(1);
                    let dirty_area: u64 = coalesced
                        .iter()
                        .map(|&(_, _, rw, rh)| (rw as u64).saturating_mul(rh as u64))
                        .sum();
                    if dirty_area * 100 / screen_area <= HYBRID_SMALL_DIRTY_MAX_AREA_PCT {
                        small_dirty_rects = Some(coalesced);
                    } else {
                        let cd = hybrid_cooldown_duration(self.hybrid_cooldown_streak);
                        self.hybrid_cooldown_streak = self.hybrid_cooldown_streak.saturating_add(1);
                        self.hybrid_diff_cooldown_until = Some(Instant::now() + cd);
                    }
                }
            } else {
                // Smooth window scrolling / drag (MoveRects present) -> zero-copy GPU video!
                let cd = hybrid_cooldown_duration(self.hybrid_cooldown_streak);
                self.hybrid_cooldown_streak = self.hybrid_cooldown_streak.saturating_add(1);
                self.hybrid_diff_cooldown_until = Some(Instant::now() + cd);
            }
        }

        let desktop_tex: ID3D11Texture2D = resource
            .cast()
            .map_err(|e| CaptureError::ReinitRequired(format!("Cast ID3D11Texture2D failed: {e}")))?;

        let mut tex_desc = D3D11_TEXTURE2D_DESC::default();
        unsafe {
            desktop_tex.GetDesc(&mut tex_desc);
        }
        if tex_desc.Width != w || tex_desc.Height != h {
            return Err(CaptureError::ReinitRequired(format!(
                "DXGI desktop size changed ({}×{} -> {}×{})",
                w, h, tex_desc.Width, tex_desc.Height
            )));
        }

        let meta_changed = self.refresh_hdr_metadata_if_due(tex_desc.Format);
        if meta_changed {
            send_keyframe = true;
            small_dirty_rects = None;
        }

        let Some(surface_kind) =
            crate::hdr_gpu::classify_dxgi_surface_format(tex_desc.Format, self.hdr_meta)
        else {
            return Err(CaptureError::FallbackToGdi(format!(
                "DXGI output surface format {:?} is unsupported; using GDI capture",
                tex_desc.Format
            )));
        };

        // Resolve the VRAM BGRA8 texture (zero CPU staging readback for both SDR and GPU-HDR!).
        let gpu_bgra_tex: Option<ID3D11Texture2D> = if surface_kind == HdrSurfaceKind::SdrBgra8 {
            self.hdr_active = false;
            Some(desktop_tex.clone())
        } else {
            self.hdr_active = surface_kind.is_hdr_tonemapped();
            if !self.gpu_hdr_failed {
                let need_init = self
                    .gpu_hdr
                    .as_ref()
                    .is_none_or(|g| g.dimensions() != (w, h));
                if need_init {
                    match crate::hdr_gpu::GpuHdrToneMapper::new(&self.device, w, h) {
                        Ok(mapper) => {
                            if surface_kind.is_hdr_tonemapped() {
                                tracing::info!(
                                    "Initialized GPU D3D11 HDR→SDR tone mapper ({:?}, {}×{}, SDR white={:.0} nits, peak={:.0} nits)",
                                    surface_kind,
                                    w,
                                    h,
                                    self.hdr_meta.sdr_white_nits,
                                    self.hdr_meta.max_luminance_nits,
                                );
                            } else {
                                tracing::info!(
                                    "Initialized GPU D3D11 wide-color SDR converter ({:?}, {}×{})",
                                    surface_kind,
                                    w,
                                    h,
                                );
                            }
                            self.gpu_hdr = Some(mapper);
                        }
                        Err(err) => {
                            tracing::warn!(
                                "GPU D3D11 HDR/wide-color shader unavailable ({err}); using pure-Rust CPU fallback"
                            );
                            self.gpu_hdr = None;
                            self.gpu_hdr_failed = true;
                        }
                    }
                }
                if let Some(ref mut mapper) = self.gpu_hdr {
                    match mapper.render(
                        &self.device,
                        &self.context,
                        &desktop_tex,
                        tex_desc.Format,
                        surface_kind,
                        self.hdr_meta,
                        self.hdr_tone_map,
                        None,
                    ) {
                        Ok(sdr_tex) => Some(sdr_tex.clone()),
                        Err(err) => {
                            tracing::warn!(
                                "GPU D3D11 HDR/wide-color pass failed ({err}); switching to CPU fallback"
                            );
                            self.gpu_hdr = None;
                            self.gpu_hdr_failed = true;
                            None
                        }
                    }
                } else {
                    None
                }
            } else {
                None
            }
        };

        // If GPU HDR tone-mapping failed on this adapter, fall back cleanly to CPU HDR staging.
        let Some(gpu_tex) = gpu_bgra_tex else {
            let stage_src = self.stage_desktop_surface_to_sdr(&desktop_tex, tex_desc.Format, None)?;
            self.last_gdi_bootstrap_bgra = None;
            let compact_stride = (w as usize) * 4;
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            let _unmap = if stage_src == StagingSource::DxgiStaging {
                unsafe {
                    self.context
                        .Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                        .map_err(|e| CaptureError::ReinitRequired(format!("Staging Map failed: {e}")))?;
                }
                Some(StagingUnmapGuard {
                    ctx: &self.context,
                    tex: &self.staging,
                })
            } else {
                None
            };
            let (bgra_slice, row_pitch): (&[u8], usize) = if stage_src == StagingSource::DxgiStaging
            {
                let rp = mapped.RowPitch as usize;
                if mapped.pData.is_null() || rp < compact_stride {
                    return Err(CaptureError::ReinitRequired("Invalid DXGI staging map".into()));
                }
                let total = rp
                    .checked_mul(h as usize)
                    .ok_or_else(|| CaptureError::ReinitRequired("DXGI map overflow".into()))?;
                (
                    unsafe { std::slice::from_raw_parts(mapped.pData as *const u8, total) },
                    rp,
                )
            } else {
                (self.cpu_hdr_bgra.as_slice(), compact_stride)
            };
            let kf = send_keyframe || self.need_keyframe;
            self.has_captured_once = true;
            self.need_keyframe = false;
            self.maybe_publish_bgra_slice_to_followers(bgra_slice, row_pitch, w, h);
            let _ = on_frame(
                VideoCaptureFrame::CpuBgra {
                    bgra: bgra_slice,
                    row_pitch,
                },
                w,
                h,
                kf,
            );
            return Ok((cursor, None));
        };

        // Small lossless dirty-rect fast path: partial GPU->CPU `CopySubresourceRegion` of ONLY
        // the small changed rects (no full-screen readback!), preserving razor-sharp 4:4:4 text.
        if let (Some(rects), Some(seq)) = (small_dirty_rects, lossless_dirty_seq)
            && !send_keyframe
        {
            Self::copy_clamped_rects(&self.context, &self.staging, &gpu_tex, w, h, &rects);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            unsafe {
                self.context
                    .Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                    .map_err(|e| {
                        CaptureError::ReinitRequired(format!("Partial staging Map failed: {e}"))
                    })?;
            }
            let _unmap_guard = StagingUnmapGuard {
                ctx: &self.context,
                tex: &self.staging,
            };
            let compact_stride = (w as usize) * 4;
            let row_pitch = mapped.RowPitch as usize;
            if !mapped.pData.is_null()
                && row_pitch >= compact_stride
                && let Some(total_mapped) = row_pitch.checked_mul(h as usize)
            {
                let bgra_slice =
                    unsafe { std::slice::from_raw_parts(mapped.pData as *const u8, total_mapped) };
                if let Some(update) = try_encode_small_dirty_lossless_lz4(
                    seq,
                    self.monitor.index,
                    bgra_slice,
                    row_pitch,
                    w,
                    h,
                    &rects,
                    small_dirty_max_wire_bytes,
                    &mut self.encode_scratch,
                ) {
                    drop(_unmap_guard);
                    self.has_captured_once = true;
                    self.need_keyframe = false;
                    self.hybrid_cooldown_streak = 0;
                    self.last_gdi_bootstrap_bgra = None;
                    // Publish full VRAM texture to attached followers (copies to `self.staging`
                    // only when `has_followers()` is true), otherwise keep VRAM polish cache up
                    // to date in pure VRAM (< 0.05 ms) so single-client zero-copy stays untouched.
                    if self.maybe_publish_gpu_tex_to_followers(&gpu_tex, w, h) {
                        self.has_full_staging = true;
                        self.staging_source = StagingSource::DxgiStaging;
                    } else if track_hybrid_baseline
                        && self.copy_to_last_gpu_video_tex(&gpu_tex, None)
                    {
                        self.has_full_staging = true;
                        self.staging_source = StagingSource::GpuVideoTexture;
                    } else {
                        self.has_full_staging = false;
                        self.staging_source = StagingSource::None;
                    }
                    return Ok((cursor, Some(update)));
                }
            }
            drop(_unmap_guard);
            // Small noisy area exceeded ABR LZ4 cap; arm exponential cooldown and encode zero-copy GPU!
            let cd = hybrid_cooldown_duration(self.hybrid_cooldown_streak);
            self.hybrid_cooldown_streak = self.hybrid_cooldown_streak.saturating_add(1);
            self.hybrid_diff_cooldown_until = Some(Instant::now() + cd);
        }

        // True Zero-Copy GPU Video Path: ZERO `CopyResource(&staging)` and ZERO `Map(&staging)`!
        let kf = send_keyframe || self.need_keyframe;
        self.has_captured_once = true;
        self.need_keyframe = false;
        self.last_gdi_bootstrap_bgra = None;
        if !self.hybrid_prev_bgra.is_empty() {
            self.hybrid_prev_bgra = Vec::new();
        }

        if on_frame(VideoCaptureFrame::GpuTexture(&gpu_tex), w, h, kf) {
            if self.maybe_publish_gpu_tex_to_followers(&gpu_tex, w, h) {
                self.has_full_staging = true;
                self.staging_source = StagingSource::DxgiStaging;
            } else if self.copy_to_last_gpu_video_tex(&gpu_tex, None) {
                // Keep VRAM snapshot up to date in pure VRAM (<0.05 ms) for both post-motion
                // lossless polish AND zero-copy idle SDR keyframe re-encodes!
                self.has_full_staging = track_hybrid_baseline;
                self.staging_source = if track_hybrid_baseline {
                    StagingSource::GpuVideoTexture
                } else {
                    StagingSource::None
                };
            } else {
                self.has_full_staging = false;
                self.staging_source = StagingSource::None;
            }
            return Ok((cursor, None));
        }

        // Fallback for this exact frame if GPU encoder declined D3D11 or stepped down to CPU/Tiles.
        unsafe {
            self.context.CopyResource(&self.staging, &gpu_tex);
        }
        self.has_full_staging = true;
        self.staging_source = StagingSource::DxgiStaging;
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
        let compact_stride = (w as usize) * 4;
        let row_pitch = mapped.RowPitch as usize;
        if mapped.pData.is_null() || row_pitch < compact_stride {
            return Err(CaptureError::ReinitRequired("Invalid DXGI staging map".into()));
        }
        let total_mapped = row_pitch
            .checked_mul(h as usize)
            .ok_or_else(|| CaptureError::ReinitRequired("DXGI map overflow".into()))?;
        let bgra_slice =
            unsafe { std::slice::from_raw_parts(mapped.pData as *const u8, total_mapped) };
        self.maybe_publish_bgra_slice_to_followers(bgra_slice, row_pitch, w, h);
        if track_hybrid_baseline {
            copy_bgra_compact(&mut self.hybrid_prev_bgra, bgra_slice, row_pitch, w, h);
            self.hybrid_baseline_stale = false;
        }
        let _ = on_frame(
            VideoCaptureFrame::CpuBgra {
                bgra: bgra_slice,
                row_pitch,
            },
            w,
            h,
            kf,
        );
        Ok((cursor, None))
    }

    pub fn encode_last_frame_lossless_lz4(
        &mut self,
        seq: u64,
        max_wire_bytes: usize,
    ) -> Option<NativeFrameUpdate> {
        let w = self.monitor.width;
        let h = self.monitor.height;
        if !self.has_full_staging {
            let bgra = self.last_gdi_bootstrap_bgra.as_ref()?;
            let stride = (w as usize) * 4;
            if bgra.len() < stride.saturating_mul(h as usize) {
                return None;
            }
            if self.hybrid_baseline_stale {
                copy_bgra_compact(&mut self.hybrid_prev_bgra, bgra, stride, w, h);
                self.hybrid_baseline_stale = false;
                self.hybrid_diff_cooldown_until = None;
                self.hybrid_cooldown_streak = 0;
            }
            return encode_lossless_lz4_strips(
                seq,
                self.monitor.index,
                bgra,
                stride,
                w,
                h,
                max_wire_bytes,
                &mut self.encode_scratch,
            );
        }
        if self.staging_source == StagingSource::CpuHdrBuffer {
            let stride = (w as usize) * 4;
            if self.cpu_hdr_bgra.len() < stride.saturating_mul(h as usize) {
                return None;
            }
            if self.hybrid_baseline_stale {
                copy_bgra_compact(&mut self.hybrid_prev_bgra, &self.cpu_hdr_bgra, stride, w, h);
                self.hybrid_baseline_stale = false;
                self.hybrid_diff_cooldown_until = None;
                self.hybrid_cooldown_streak = 0;
            }
            return encode_lossless_lz4_strips(
                seq,
                self.monitor.index,
                &self.cpu_hdr_bgra,
                stride,
                w,
                h,
                max_wire_bytes,
                &mut self.encode_scratch,
            );
        }
        if self.staging_source == StagingSource::GpuVideoTexture {
            let gpu_tex = self.last_gpu_video_tex.as_ref()?;
            // Single lazy VRAM -> CPU staging transfer ONLY after 750 ms of motion idle!
            unsafe {
                self.context.CopyResource(&self.staging, gpu_tex);
            }
            self.staging_source = StagingSource::DxgiStaging;
        }
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            self.context
                .Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .ok()?;
        }
        let _unmap_guard = StagingUnmapGuard {
            ctx: &self.context,
            tex: &self.staging,
        };
        let row_pitch = mapped.RowPitch as usize;
        let compact_stride = (w as usize) * 4;
        if mapped.pData.is_null() || row_pitch < compact_stride {
            return None;
        }
        let total_mapped = row_pitch.checked_mul(h as usize)?;
        let bgra_slice =
            unsafe { std::slice::from_raw_parts(mapped.pData as *const u8, total_mapped) };
        // Resync stale hybrid baseline from the exact staging frame being polished so the first
        // post-polish caret blink never diffs against an outdated pre-cooldown frame.
        if self.hybrid_baseline_stale {
            copy_bgra_compact(&mut self.hybrid_prev_bgra, bgra_slice, row_pitch, w, h);
            self.hybrid_baseline_stale = false;
            self.hybrid_diff_cooldown_until = None;
            self.hybrid_cooldown_streak = 0;
        }
        encode_lossless_lz4_strips(
            seq,
            self.monitor.index,
            bgra_slice,
            row_pitch,
            w,
            h,
            max_wire_bytes,
            &mut self.encode_scratch,
        )
    }
}

/// Follower capturer that consumes SDR/tone-mapped BGRA8888 frames published by the active
/// [`DxgiCapturer`] owning the same `(adapter_index, output_index)` DXGI duplication slot.
///
/// Eliminates `E_INVALIDARG (0x80070057)` GDI fallbacks when multiple viewers watch the same
/// monitor concurrently, and wakes immediately via [`CaptureError::PromoteToDxgi`] when the
/// primary owner disconnects or switches monitors.
pub struct SharedDxgiCapturer {
    pub monitor: MonitorInfo,
    /// **DROP-ORDER:** Declared BEFORE `last_frame` so when the final follower disconnects,
    /// `follower_count_atomic` reaches 0 before `last_frame` drops (releasing the BGRA buffer
    /// straight back to the OS instead of recycling it into an idle pool).
    follower_lease: DxgiFollowerLease,
    last_seen_seq: u64,
    last_frame: Option<Arc<SharedDxgiFrame>>,
    last_hdr_active: bool,
    has_captured_once: bool,
    need_keyframe: bool,
    prev_bgra: Vec<u8>,
    hybrid_baseline_stale: bool,
    hybrid_diff_cooldown_until: Option<Instant>,
    hybrid_cooldown_streak: u8,
    encode_scratch: TileEncodeScratch,
    cursor_tracker: CursorShapeTracker,
    last_cursor_poll: Instant,
}

impl SharedDxgiCapturer {
    const OWNER_STALL_GDI_FALLBACK: Duration = Duration::from_millis(1500);

    fn new(monitor: MonitorInfo, follower_lease: DxgiFollowerLease) -> Self {
        let last_hdr_active = monitor.hdr;
        Self {
            monitor,
            follower_lease,
            last_seen_seq: 0,
            last_frame: None,
            last_hdr_active,
            has_captured_once: false,
            need_keyframe: true,
            prev_bgra: Vec::new(),
            hybrid_baseline_stale: false,
            hybrid_diff_cooldown_until: None,
            hybrid_cooldown_streak: 0,
            encode_scratch: TileEncodeScratch::default(),
            cursor_tracker: CursorShapeTracker::new(),
            last_cursor_poll: Instant::now() - Duration::from_secs(1),
        }
    }

    pub fn is_hdr_active(&self) -> bool {
        self.last_hdr_active
    }

    fn poll_cursor(&mut self, want_cursor: bool, force: bool) -> Option<NativeCursorShapeUpdate> {
        if !want_cursor {
            return None;
        }
        let due = !self.cursor_tracker.has_sent_once()
            || force
            || self.last_cursor_poll.elapsed() >= Duration::from_millis(80);
        if !due {
            return None;
        }
        self.last_cursor_poll = Instant::now();
        #[cfg(target_os = "windows")]
        {
            self.cursor_tracker.poll_cursor_win32(
                &self.monitor,
                None,
                !self.cursor_tracker.has_sent_once() || force,
            )
        }
        #[cfg(not(target_os = "windows"))]
        {
            self.cursor_tracker.poll_cursor_non_windows()
        }
    }

    /// Waits for or reuses a shared DXGI frame. Returns:
    /// - `Ok(Some((frame, from_owner)))` when a frame is ready (`from_owner == false` only for
    ///   one-shot GDI bootstrap when the owner has been stalled > 1.5s),
    /// - `Ok(None)` on idle timeout,
    /// - `Err(CaptureError::PromoteToDxgi)` when the DXGI owner departed or output geometry changed.
    fn acquire_shared_frame(
        &mut self,
        timeout_ms: u32,
        force_keyframe: bool,
    ) -> Result<Option<(Arc<SharedDxgiFrame>, bool)>, CaptureError> {
        let timeout = Duration::from_millis(timeout_ms.clamp(8, 100) as u64);

        if force_keyframe {
            match self.follower_lease.peek_latest_frame() {
                Err(()) => return Err(CaptureError::PromoteToDxgi),
                Ok(Some(frame)) => {
                    if frame.width != self.monitor.width || frame.height != self.monitor.height {
                        return Err(CaptureError::PromoteToDxgi);
                    }
                    return Ok(Some((frame, true)));
                }
                Ok(None) => {
                    self.follower_lease.request_snapshot();
                }
            }
        }

        match self.follower_lease.wait_for_frame(self.last_seen_seq, timeout) {
            WaitFrameOutcome::OwnerDeparted => Err(CaptureError::PromoteToDxgi),
            WaitFrameOutcome::Frame(frame) => {
                if frame.width != self.monitor.width || frame.height != self.monitor.height {
                    return Err(CaptureError::PromoteToDxgi);
                }
                Ok(Some((frame, true)))
            }
            WaitFrameOutcome::Timeout => {
                // If the primary owner is stalled on slow network backpressure (> 1.5s) and we
                // still have no initial/requested keyframe, grab a one-shot GDI snapshot so this
                // follower never waits on a blank screen.
                if (force_keyframe || !self.has_captured_once)
                    && self.follower_lease.owner_idle_duration() >= Self::OWNER_STALL_GDI_FALLBACK
                    && let Ok(bgra) = capture_gdi_bgra(&self.monitor)
                {
                    let w = self.monitor.width;
                    let h = self.monitor.height;
                    let expected = (w as usize).saturating_mul(h as usize).saturating_mul(4);
                    if bgra.len() >= expected {
                        let fallback = Arc::new(SharedDxgiFrame {
                            seq: 0,
                            width: w,
                            height: h,
                            hdr_active: self.last_hdr_active,
                            bgra,
                            recycle_pool: Weak::new(),
                            follower_count_ref: Weak::new(),
                        });
                        return Ok(Some((fallback, false)));
                    }
                }
                Ok(None)
            }
        }
    }

    pub fn capture_frame(
        &mut self,
        seq: u64,
        timeout_ms: u32,
        quality: u8,
        force_keyframe: bool,
        want_cursor: bool,
    ) -> Result<CaptureOutput, CaptureError> {
        self.hybrid_baseline_stale = false;
        self.hybrid_diff_cooldown_until = None;
        if force_keyframe {
            self.need_keyframe = true;
        }
        let want_kf = self.need_keyframe || !self.has_captured_once;

        let frame_opt = self.acquire_shared_frame(timeout_ms, want_kf)?;
        let cursor = self.poll_cursor(want_cursor, want_kf);
        let Some((frame, from_owner)) = frame_opt else {
            return Ok(CaptureOutput { frame: None, cursor });
        };

        let w = frame.width;
        let h = frame.height;
        let stride = (w as usize).saturating_mul(4);
        let expected = stride.saturating_mul(h as usize);
        if frame.bgra.len() < expected {
            return Ok(CaptureOutput { frame: None, cursor });
        }
        if from_owner {
            self.last_seen_seq = frame.seq;
            self.last_hdr_active = frame.hdr_active;
        }
        self.last_frame = Some(Arc::clone(&frame));

        let bgra_slice = &frame.bgra[..expected];
        let send_keyframe = want_kf || self.prev_bgra.len() != expected;
        if send_keyframe {
            let Some(tile) = encode_dirty_tile_from_bgra_with_scratch(
                bgra_slice,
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
                return Ok(CaptureOutput { frame: None, cursor });
            };
            self.prev_bgra.resize(expected, 0);
            self.prev_bgra.copy_from_slice(bgra_slice);
            self.has_captured_once = true;
            self.need_keyframe = false;
            return Ok(CaptureOutput {
                frame: Some((
                    NativeFrameUpdate {
                        seq,
                        width: w,
                        height: h,
                        monitor_index: self.monitor.index,
                        moves: Vec::new(),
                        tiles: vec![tile],
                    },
                    true,
                )),
                cursor,
            });
        }

        // Diff in 64×64 blocks against `prev_bgra` so Tile-mode followers still receive compact
        // incremental dirty rects instead of full-frame re-encodes.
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
                    if bgra_slice[off..off + len] != self.prev_bgra[off..off + len] {
                        block_changed = true;
                        break;
                    }
                }
                if block_changed {
                    for row in by..(by + bh) {
                        let off = (row as usize) * stride + (bx as usize) * 4;
                        let len = (bw as usize) * 4;
                        self.prev_bgra[off..off + len]
                            .copy_from_slice(&bgra_slice[off..off + len]);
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
            return Ok(CaptureOutput { frame: None, cursor });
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
                bgra_slice,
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
            return Ok(CaptureOutput { frame: None, cursor });
        }
        self.has_captured_once = true;
        Ok(CaptureOutput {
            frame: Some((
                NativeFrameUpdate {
                    seq,
                    width: w,
                    height: h,
                    monitor_index: self.monitor.index,
                    moves: Vec::new(),
                    tiles: dirty_tiles,
                },
                false,
            )),
            cursor,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn capture_for_video<F>(
        &mut self,
        timeout_ms: u32,
        force_keyframe: bool,
        want_cursor: bool,
        lossless_dirty_seq: Option<u64>,
        track_hybrid_baseline: bool,
        small_dirty_max_wire_bytes: usize,
        mut on_bgra: F,
    ) -> Result<(Option<NativeCursorShapeUpdate>, Option<NativeFrameUpdate>), CaptureError>
    where
        F: FnMut(&[u8], usize, u32, u32, bool),
    {
        self.encode_scratch.shrink_for_video_mode();
        if force_keyframe {
            self.need_keyframe = true;
        }
        let want_kf = self.need_keyframe || !self.has_captured_once;
        let frame_opt = self.acquire_shared_frame(timeout_ms, want_kf)?;
        let cursor = self.poll_cursor(want_cursor, want_kf);
        let Some((frame, from_owner)) = frame_opt else {
            return Ok((cursor, None));
        };

        let w = frame.width;
        let h = frame.height;
        let stride = (w as usize).saturating_mul(4);
        let expected = stride.saturating_mul(h as usize);
        if frame.bgra.len() < expected {
            return Ok((cursor, None));
        }
        if from_owner {
            self.last_seen_seq = frame.seq;
            self.last_hdr_active = frame.hdr_active;
        }
        let send_keyframe = want_kf;
        self.has_captured_once = true;
        self.need_keyframe = false;
        self.last_frame = Some(Arc::clone(&frame));

        let bgra_slice = &frame.bgra[..expected];
        if !track_hybrid_baseline {
            self.hybrid_diff_cooldown_until = None;
            self.hybrid_cooldown_streak = 0;
            self.hybrid_baseline_stale = false;
            if !self.prev_bgra.is_empty() {
                self.prev_bgra = Vec::new();
            }
        } else if send_keyframe {
            self.hybrid_diff_cooldown_until = None;
            self.hybrid_cooldown_streak = 0;
            self.hybrid_baseline_stale = false;
            copy_bgra_compact(&mut self.prev_bgra, bgra_slice, stride, w, h);
        } else if let Some(seq) = lossless_dirty_seq {
            let in_cooldown = self
                .hybrid_diff_cooldown_until
                .is_some_and(|until| Instant::now() < until);
            if in_cooldown {
                self.hybrid_baseline_stale = true;
            } else if self.hybrid_baseline_stale {
                copy_bgra_compact(&mut self.prev_bgra, bgra_slice, stride, w, h);
                self.hybrid_baseline_stale = false;
            } else {
                match diff_changed_blocks_rgb_64_impl(
                    &mut self.prev_bgra,
                    bgra_slice,
                    stride,
                    w,
                    h,
                    false,
                ) {
                    DiffBlocksOutcome::Identical => {
                        return Ok((cursor, None));
                    }
                    DiffBlocksOutcome::Small(rects) => {
                        if let Some(update) = try_encode_small_dirty_lossless_lz4(
                            seq,
                            self.monitor.index,
                            bgra_slice,
                            stride,
                            w,
                            h,
                            &rects,
                            small_dirty_max_wire_bytes,
                            &mut self.encode_scratch,
                        ) {
                            self.hybrid_cooldown_streak = 0;
                            return Ok((cursor, Some(update)));
                        }
                        self.hybrid_baseline_stale = true;
                        let cd = hybrid_cooldown_duration(self.hybrid_cooldown_streak);
                        self.hybrid_cooldown_streak = self.hybrid_cooldown_streak.saturating_add(1);
                        self.hybrid_diff_cooldown_until = Some(Instant::now() + cd);
                    }
                    DiffBlocksOutcome::Large => {
                        self.hybrid_baseline_stale = true;
                        let cd = hybrid_cooldown_duration(self.hybrid_cooldown_streak);
                        self.hybrid_cooldown_streak = self.hybrid_cooldown_streak.saturating_add(1);
                        self.hybrid_diff_cooldown_until = Some(Instant::now() + cd);
                    }
                    DiffBlocksOutcome::BaselineInitialized => {}
                }
            }
        } else {
            self.hybrid_diff_cooldown_until = None;
            self.hybrid_cooldown_streak = 0;
            self.hybrid_baseline_stale = false;
            copy_bgra_compact(&mut self.prev_bgra, bgra_slice, stride, w, h);
        }

        on_bgra(bgra_slice, stride, w, h, send_keyframe);
        Ok((cursor, None))
    }

    pub fn encode_last_frame_lossless_lz4(
        &mut self,
        seq: u64,
        max_wire_bytes: usize,
    ) -> Option<NativeFrameUpdate> {
        let frame = self.last_frame.as_ref()?;
        let w = self.monitor.width;
        let h = self.monitor.height;
        if frame.width != w || frame.height != h {
            return None;
        }
        let stride = (w as usize).saturating_mul(4);
        let expected = stride.saturating_mul(h as usize);
        if frame.bgra.len() < expected || expected == 0 {
            return None;
        }
        let bgra = &frame.bgra[..expected];
        if self.hybrid_baseline_stale {
            copy_bgra_compact(&mut self.prev_bgra, bgra, stride, w, h);
            self.hybrid_baseline_stale = false;
            self.hybrid_diff_cooldown_until = None;
            self.hybrid_cooldown_streak = 0;
        }
        encode_lossless_lz4_strips(
            seq,
            self.monitor.index,
            bgra,
            stride,
            w,
            h,
            max_wire_bytes,
            &mut self.encode_scratch,
        )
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
    cursor_tracker: CursorShapeTracker,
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
            cursor_tracker: CursorShapeTracker::new(),
            last_capture: None,
        }
    }

    pub fn capture_frame(
        &mut self,
        seq: u64,
        timeout_ms: u32,
        quality: u8,
        force_keyframe: bool,
        want_cursor: bool,
    ) -> Result<CaptureOutput, CaptureError> {
        let min_interval = std::time::Duration::from_millis(timeout_ms.clamp(16, 100) as u64);
        if let Some(prev) = self.last_capture {
            let elapsed = prev.elapsed();
            if elapsed < min_interval && !force_keyframe {
                std::thread::sleep(min_interval - elapsed);
            }
        }
        self.last_capture = Some(Instant::now());

        let cursor = if want_cursor {
            #[cfg(target_os = "windows")]
            {
                self.cursor_tracker.poll_cursor_win32(
                    &self.monitor,
                    None,
                    !self.cursor_tracker.has_sent_once() || force_keyframe,
                )
            }
            #[cfg(not(target_os = "windows"))]
            {
                self.cursor_tracker.poll_cursor_non_windows()
            }
        } else {
            None
        };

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
                return Ok(CaptureOutput { frame: None, cursor });
            };
            self.prev_bgra.resize(bgra_guard_slice.len(), 0);
            self.prev_bgra.copy_from_slice(bgra_guard_slice);
            return Ok(CaptureOutput {
                frame: Some((
                    NativeFrameUpdate {
                        seq,
                        width: w,
                        height: h,
                        monitor_index: self.monitor.index,
                        moves: Vec::new(),
                        tiles: vec![tile],
                    },
                    true,
                )),
                cursor,
            });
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
            return Ok(CaptureOutput { frame: None, cursor });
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
            return Ok(CaptureOutput { frame: None, cursor });
        }

        Ok(CaptureOutput {
            frame: Some((
                NativeFrameUpdate {
                    seq,
                    width: w,
                    height: h,
                    monitor_index: self.monitor.index,
                    moves: Vec::new(),
                    tiles: dirty_tiles,
                },
                false,
            )),
            cursor,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn capture_for_video<F>(
        &mut self,
        timeout_ms: u32,
        force_keyframe: bool,
        want_cursor: bool,
        lossless_dirty_seq: Option<u64>,
        _track_hybrid_baseline: bool,
        small_dirty_max_wire_bytes: usize,
        mut on_bgra: F,
    ) -> Result<(Option<NativeCursorShapeUpdate>, Option<NativeFrameUpdate>), CaptureError>
    where
        F: FnMut(&[u8], usize, u32, u32, bool),
    {
        self.encode_scratch.shrink_for_video_mode();
        let min_interval = std::time::Duration::from_millis(timeout_ms.clamp(16, 100) as u64);
        if let Some(prev) = self.last_capture {
            let elapsed = prev.elapsed();
            if elapsed < min_interval && !force_keyframe {
                std::thread::sleep(min_interval - elapsed);
            }
        }
        self.last_capture = Some(Instant::now());

        let cursor = if want_cursor {
            self.cursor_tracker.poll_cursor_win32(
                &self.monitor,
                None,
                !self.cursor_tracker.has_sent_once() || force_keyframe,
            )
        } else {
            None
        };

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

        let had_prev = self.prev_bgra.len() == bgra_guard_slice.len() && !self.prev_bgra.is_empty();
        if !force_keyframe && had_prev {
            if let Some(seq) = lossless_dirty_seq {
                match diff_changed_blocks_rgb_64(
                    &mut self.prev_bgra,
                    bgra_guard_slice,
                    stride,
                    w,
                    h,
                ) {
                    DiffBlocksOutcome::Identical => {
                        return Ok((cursor, None));
                    }
                    DiffBlocksOutcome::Small(rects) => {
                        if let Some(update) = try_encode_small_dirty_lossless_lz4(
                            seq,
                            self.monitor.index,
                            &self.prev_bgra,
                            stride,
                            w,
                            h,
                            &rects,
                            small_dirty_max_wire_bytes,
                            &mut self.encode_scratch,
                        ) {
                            return Ok((cursor, Some(update)));
                        }
                    }
                    DiffBlocksOutcome::BaselineInitialized | DiffBlocksOutcome::Large => {}
                }
                on_bgra(&self.prev_bgra, stride, w, h, false);
                return Ok((cursor, None));
            }
            if self.prev_bgra.as_slice() == bgra_guard_slice {
                return Ok((cursor, None));
            }
        }
        self.prev_bgra.resize(bgra_guard_slice.len(), 0);
        self.prev_bgra.copy_from_slice(bgra_guard_slice);
        on_bgra(bgra_guard_slice, stride, w, h, force_keyframe);
        Ok((cursor, None))
    }

    pub fn encode_last_frame_lossless_lz4(
        &mut self,
        seq: u64,
        max_wire_bytes: usize,
    ) -> Option<NativeFrameUpdate> {
        let w = self.monitor.width;
        let h = self.monitor.height;
        let stride = (w as usize) * 4;
        if self.prev_bgra.len() < stride.saturating_mul(h as usize) || self.prev_bgra.is_empty() {
            return None;
        }
        encode_lossless_lz4_strips(
            seq,
            self.monitor.index,
            &self.prev_bgra,
            stride,
            w,
            h,
            max_wire_bytes,
            &mut self.encode_scratch,
        )
    }
}

/// Maximum fraction of screen area (35% ≈ 725k px on 1080p) eligible for hybrid lossless LZ4
/// content-diff updates while Media Foundation video mode is active with lossless text refinement.
const HYBRID_SMALL_DIRTY_MAX_AREA_PCT: u64 = 35;
/// Maximum number of coalesced dirty rects handled on the hybrid lossless LZ4 fast path.
const HYBRID_SMALL_DIRTY_MAX_RECTS: usize = 24;
/// Maximum encoded LZ4 wire size (512 KiB) for a hybrid lossless update; scaled down dynamically
/// from live ABR bitrate so slow links never queue multi-frame LZ4 bursts.
const HYBRID_SMALL_DIRTY_MAX_WIRE_BYTES: usize = 512 * 1024;
/// Maximum full-screen lossless polish wire size (18 MiB on high-bandwidth LAN); scaled down
/// dynamically from live ABR bitrate and skipped entirely on constrained / low-bandwidth links.
const MAX_POLISH_WIRE_BYTES: usize = 18 * 1024 * 1024;

/// Exponential backoff cooldown for consecutive `Large` / noisy frames during sustained video or
/// gaming playback (`250 ms → 500 ms → 1 s → 2 s`) so high-motion sessions stay zero-diff.
fn hybrid_cooldown_duration(streak: u8) -> Duration {
    match streak {
        0 => Duration::from_millis(250),
        1 => Duration::from_millis(500),
        2 => Duration::from_secs(1),
        _ => Duration::from_secs(2),
    }
}

/// Computes the ABR-bounded wire byte budget for a single post-motion full-screen lossless LZ4
/// polish frame (~0.5 s of link budget), or `None` when full-screen polish should be skipped
/// (low-bandwidth/mobile data profile or congested link `< 2 Mbps`).
pub fn polish_max_wire_bytes(target_bitrate_kbps: u32, low_bandwidth_profile: bool) -> Option<usize> {
    if low_bandwidth_profile || target_bitrate_kbps < 2_000 {
        return None;
    }
    Some(
        ((target_bitrate_kbps as usize).saturating_mul(125) / 2)
            .clamp(256 * 1024, MAX_POLISH_WIRE_BYTES),
    )
}

/// Computes the ABR-bounded wire byte budget for a hybrid small-dirty lossless LZ4 update
/// (~1 frame at 15 FPS of live link budget, clamped `[32 KiB, 512 KiB]`).
pub fn small_dirty_max_wire_bytes(target_bitrate_kbps: u32) -> usize {
    if target_bitrate_kbps == 0 {
        return HYBRID_SMALL_DIRTY_MAX_WIRE_BYTES;
    }
    ((target_bitrate_kbps as usize).saturating_mul(125) / 15)
        .clamp(32 * 1024, HYBRID_SMALL_DIRTY_MAX_WIRE_BYTES)
}

/// Attempts to encode small dirty UI updates (caret blink, typed line, hover, telemetry pill,
/// spinner, small popup) as strictly lossless LZ4 RGBA (`jpeg_quality = 100`) so YUV 4:2:0 video
/// never washes out static syntax-highlighted text or colored UI icons elsewhere on screen.
/// Returns `None` if area > 35%, `rects` is empty / > 24, or encoded wire bytes exceed `max_wire_bytes`.
#[allow(clippy::too_many_arguments)]
fn try_encode_small_dirty_lossless_lz4(
    seq: u64,
    monitor_index: u32,
    bgra: &[u8],
    row_pitch: usize,
    w: u32,
    h: u32,
    rects: &[(u32, u32, u32, u32)],
    max_wire_bytes: usize,
    scratch: &mut TileEncodeScratch,
) -> Option<NativeFrameUpdate> {
    let wire_cap = max_wire_bytes.min(HYBRID_SMALL_DIRTY_MAX_WIRE_BYTES);
    if w == 0 || h == 0 || wire_cap == 0 || rects.is_empty() || rects.len() > HYBRID_SMALL_DIRTY_MAX_RECTS {
        return None;
    }
    let total_area = (w as u64).checked_mul(h as u64)?;
    let max_area = (total_area.saturating_mul(HYBRID_SMALL_DIRTY_MAX_AREA_PCT)) / 100;
    if max_area == 0 {
        return None;
    }

    let mut dirty_area = 0u64;
    for &(rx, ry, rw, rh) in rects {
        if rx >= w || ry >= h || rw == 0 || rh == 0 {
            continue;
        }
        let cw = rw.min(w - rx) as u64;
        let ch = rh.min(h - ry) as u64;
        dirty_area = dirty_area.saturating_add(cw.saturating_mul(ch));
        if dirty_area > max_area {
            return None;
        }
    }
    if dirty_area == 0 {
        return None;
    }

    let mut tiles = Vec::with_capacity(rects.len());
    let mut wire_bytes = 0usize;
    for &(rx, ry, rw, rh) in rects {
        if rx >= w || ry >= h || rw == 0 || rh == 0 {
            continue;
        }
        let cw = rw.min(w - rx);
        let ch = rh.min(h - ry);
        let tile = encode_dirty_tile_from_bgra_with_scratch(
            bgra,
            row_pitch,
            w,
            h,
            rx,
            ry,
            cw,
            ch,
            100, // 100 = strictly lossless LZ4 RGBA (never JPEG!)
            scratch,
        )?;
        wire_bytes = wire_bytes.saturating_add(tile.payload.len() + 32);
        if wire_bytes > wire_cap {
            return None;
        }
        tiles.push(tile);
    }
    if tiles.is_empty() {
        return None;
    }
    Some(NativeFrameUpdate {
        seq,
        width: w,
        height: h,
        monitor_index,
        moves: Vec::new(),
        tiles,
    })
}

/// Result of a `64×64` RGB-only content block diff against the previous captured frame.
#[derive(Debug, PartialEq, Eq)]
enum DiffBlocksOutcome {
    /// `prev` was uninitialized or resized; it has now been populated from `curr`.
    BaselineInitialized,
    /// Zero visible RGB pixels changed (invisible alpha-byte noise is ignored).
    Identical,
    /// Changed blocks cover `<= HYBRID_SMALL_DIRTY_MAX_AREA_PCT`; `prev` is updated in place.
    Small(Vec<(u32, u32, u32, u32)>),
    /// Changed blocks exceed `HYBRID_SMALL_DIRTY_MAX_AREA_PCT`; `prev` is updated to match `curr`.
    Large,
}

/// Copies a possibly row-padded BGRA8888 surface into a tightly-packed `w * h * 4` buffer.
fn copy_bgra_compact(dst: &mut Vec<u8>, src: &[u8], src_stride: usize, w: u32, h: u32) {
    let Some(compact_stride) = (w as usize).checked_mul(4) else {
        return;
    };
    let Some(expected) = compact_stride.checked_mul(h as usize) else {
        return;
    };
    if w == 0 || h == 0 || src_stride < compact_stride {
        return;
    }
    let Some(src_need) = (h as usize - 1)
        .checked_mul(src_stride)
        .and_then(|v| v.checked_add(compact_stride))
    else {
        return;
    };
    if src.len() < src_need {
        return;
    }
    dst.resize(expected, 0);
    if src_stride == compact_stride {
        dst.copy_from_slice(&src[..expected]);
    } else {
        for y in 0..h as usize {
            let so = y * src_stride;
            let doff = y * compact_stride;
            dst[doff..doff + compact_stride].copy_from_slice(&src[so..so + compact_stride]);
        }
    }
}

/// Runs a fast `64×64` RGB-only content diff between a tightly-packed `prev` buffer and a
/// (potentially row-padded) `curr` BGRA8888 surface. Scans each 64-row strip in cache-friendly
/// row-major order using masked `u32` XOR/AND (`0x00FF_FFFF` ignores DWM/Chromium alpha-byte
/// noise without hitting a scalar fallback). When `update_on_large` is `false`, `Large` outcomes
/// skip copying all 8–33 MB into `prev` so the caller can mark its baseline stale across cooldown.
fn diff_changed_blocks_rgb_64_impl(
    prev: &mut Vec<u8>,
    curr: &[u8],
    curr_stride: usize,
    w: u32,
    h: u32,
    update_on_large: bool,
) -> DiffBlocksOutcome {
    let Some(compact_stride) = (w as usize).checked_mul(4) else {
        return DiffBlocksOutcome::Large;
    };
    let Some(expected) = compact_stride.checked_mul(h as usize) else {
        return DiffBlocksOutcome::Large;
    };
    if w == 0 || h == 0 || curr_stride < compact_stride {
        return DiffBlocksOutcome::Large;
    }
    let Some(curr_need) = (h as usize - 1)
        .checked_mul(curr_stride)
        .and_then(|v| v.checked_add(compact_stride))
    else {
        return DiffBlocksOutcome::Large;
    };
    if curr.len() < curr_need {
        return DiffBlocksOutcome::Large;
    }
    if prev.len() != expected {
        copy_bgra_compact(prev, curr, curr_stride, w, h);
        return DiffBlocksOutcome::BaselineInitialized;
    }

    const BLOCK: u32 = 64;
    let screen_area = (w as u64).saturating_mul(h as u64).max(1);
    let max_area = (screen_area.saturating_mul(HYBRID_SMALL_DIRTY_MAX_AREA_PCT)) / 100;
    let block_cols = w.div_ceil(BLOCK) as usize;
    let mut row_changed_blocks = vec![false; block_cols];
    let mut changed_area = 0u64;
    let mut dirty_rects: Vec<(u32, u32, u32, u32)> = Vec::new();
    let mut exceeded = false;

    let mut by = 0u32;
    'outer: while by < h {
        let bh = BLOCK.min(h - by);
        row_changed_blocks.fill(false);

        // Scan row-major across the 64-row strip so DXGI staging reads sequentially in cache.
        for row in by..(by + bh) {
            let p_row_base = (row as usize) * compact_stride;
            let c_row_base = (row as usize) * curr_stride;
            for (col_idx, changed_flag) in row_changed_blocks.iter_mut().enumerate() {
                if *changed_flag {
                    continue;
                }
                let bx = (col_idx as u32) * BLOCK;
                let bw = BLOCK.min(w - bx);
                let byte_off = (bx as usize) * 4;
                let row_len = (bw as usize) * 4;
                let pr = &prev[p_row_base + byte_off..p_row_base + byte_off + row_len];
                let cr = &curr[c_row_base + byte_off..c_row_base + byte_off + row_len];
                if pr != cr
                    && pr
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .zip(cr.as_chunks::<4>().0.iter())
                        .any(|(p, c)| {
                            ((u32::from_le_bytes(*p) ^ u32::from_le_bytes(*c)) & 0x00FF_FFFF) != 0
                        })
                {
                    *changed_flag = true;
                }
            }
        }

        let mut run_start: Option<u32> = None;
        for (col_idx, &block_changed) in row_changed_blocks.iter().enumerate() {
            let bx = (col_idx as u32) * BLOCK;
            let bw = BLOCK.min(w - bx);
            if block_changed {
                changed_area = changed_area.saturating_add((bw as u64) * (bh as u64));
                if changed_area > max_area {
                    exceeded = true;
                    break 'outer;
                }
                if run_start.is_none() {
                    run_start = Some(bx);
                }
            } else if let Some(sx) = run_start.take() {
                push_or_extend_vertical(&mut dirty_rects, sx, by, bx - sx, bh);
            }
        }
        if let Some(sx) = run_start {
            push_or_extend_vertical(&mut dirty_rects, sx, by, w - sx, bh);
        }
        by += bh;
    }

    if exceeded {
        if update_on_large {
            copy_bgra_compact(prev, curr, curr_stride, w, h);
        }
        return DiffBlocksOutcome::Large;
    }
    if dirty_rects.is_empty() {
        DiffBlocksOutcome::Identical
    } else {
        // Update `prev` ONLY after confirming total changed area <= 35% so `Large` motion never
        // wastes up to 11.5 MB of memory writes or leaves `prev` half-updated on early break.
        for &(rx, ry, rw, rh) in &dirty_rects {
            let byte_off = (rx as usize) * 4;
            let row_len = (rw as usize) * 4;
            for row in ry..(ry + rh) {
                let p_off = (row as usize) * compact_stride + byte_off;
                let c_off = (row as usize) * curr_stride + byte_off;
                prev[p_off..p_off + row_len].copy_from_slice(&curr[c_off..c_off + row_len]);
            }
        }
        DiffBlocksOutcome::Small(coalesce_dirty_rects(
            dirty_rects,
            HYBRID_SMALL_DIRTY_MAX_RECTS,
            w,
            h,
        ))
    }
}

fn diff_changed_blocks_rgb_64(
    prev: &mut Vec<u8>,
    curr: &[u8],
    curr_stride: usize,
    w: u32,
    h: u32,
) -> DiffBlocksOutcome {
    diff_changed_blocks_rgb_64_impl(prev, curr, curr_stride, w, h, true)
}

/// Encodes a full BGRA surface as 100% lossless LZ4 RGBA strips (`quality = 100`) capped safely
/// below `max_wire_bytes` (and `MAX_POLISH_WIRE_BYTES`) so post-motion text polish never floods
/// constrained links or triggers wire-limit errors.
#[allow(clippy::too_many_arguments)]
fn encode_lossless_lz4_strips(
    seq: u64,
    monitor_index: u32,
    bgra: &[u8],
    row_pitch: usize,
    w: u32,
    h: u32,
    max_wire_bytes: usize,
    scratch: &mut TileEncodeScratch,
) -> Option<NativeFrameUpdate> {
    const STRIP_H: u32 = 256;
    let wire_cap = max_wire_bytes.min(MAX_POLISH_WIRE_BYTES);
    if wire_cap == 0 {
        return None;
    }
    let mut tiles = Vec::with_capacity((h.div_ceil(STRIP_H)) as usize);
    let mut total_bytes = 0usize;
    let mut y = 0u32;
    while y < h {
        let sh = STRIP_H.min(h - y);
        let tile = encode_dirty_tile_from_bgra_with_scratch(
            bgra,
            row_pitch,
            w,
            h,
            0,
            y,
            w,
            sh,
            100, // 100 = strictly lossless LZ4 RGBA (never JPEG!)
            scratch,
        )?;
        total_bytes = total_bytes.saturating_add(tile.payload.len() + 32);
        if total_bytes > wire_cap {
            return None;
        }
        tiles.push(tile);
        y += sh;
    }
    if tiles.is_empty() {
        return None;
    }
    Some(NativeFrameUpdate {
        seq,
        width: w,
        height: h,
        monitor_index,
        moves: Vec::new(),
        tiles,
    })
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_tracker_dedupes_invalidates_and_preserves_dxgi_hidden_state() {
        let mut tracker = CursorShapeTracker::new();
        assert!(!tracker.has_sent_once());

        let arrow = build_standard_cursor_update(true, StandardCursorKind::Arrow);
        assert!(tracker.emit_if_changed(arrow.clone()).is_some());
        assert!(tracker.has_sent_once());
        // Identical shape is suppressed
        assert!(tracker.emit_if_changed(arrow.clone()).is_none());

        // DXGI hidden visibility persists across WAIT_TIMEOUT (dxgi_mouse_updated=false)
        assert_eq!(tracker.update_dxgi_visibility(true, Some(false)), Some(false));
        assert_eq!(tracker.update_dxgi_visibility(false, None), Some(false));
        assert_eq!(tracker.update_dxgi_visibility(true, Some(true)), Some(true));

        // invalidate() clears both dedupe cache and remembered DXGI visibility
        tracker.invalidate();
        assert!(!tracker.has_sent_once());
        assert_eq!(tracker.update_dxgi_visibility(false, None), None);
        assert!(tracker.emit_if_changed(arrow).is_some());
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn point_on_monitor_handles_negative_multimonitor_origin() {
        let left_mon = MonitorInfo {
            index: 1,
            name: "Display 2".into(),
            width: 1920,
            height: 1080,
            x: -1920,
            y: -120,
            primary: false,
            hdr: false,
        };
        assert!(point_on_monitor(POINT { x: -1920, y: -120 }, &left_mon));
        assert!(point_on_monitor(POINT { x: -1, y: 959 }, &left_mon));
        assert!(!point_on_monitor(POINT { x: 0, y: 0 }, &left_mon));
        assert!(!point_on_monitor(POINT { x: -1921, y: 0 }, &left_mon));
    }

    #[test]
    fn hybrid_small_dirty_lossless_lz4_handles_caret_rejects_large_and_noisy_rects() {
        use versyxdesk_core::desktop::native_proto::TileEncoding;

        let w = 320u32;
        let h = 200u32;
        let stride = (w as usize) * 4;
        let mut bgra = vec![0x1Eu8; stride * (h as usize)];
        // Paint a vivid VS Code keyword teal pixel block in a 4×18 caret rect
        for y in 40..58usize {
            for x in 60..64usize {
                let o = y * stride + x * 4;
                bgra[o] = 0xB0; // B
                bgra[o + 1] = 0xC9; // G
                bgra[o + 2] = 0x4E; // R
                bgra[o + 3] = 0xFF;
            }
        }
        let mut scratch = TileEncodeScratch::default();

        // Small caret rect encodes strictly lossless LZ4 RGBA with exact R/G/B preserved
        let upd = try_encode_small_dirty_lossless_lz4(
            7,
            0,
            &bgra,
            stride,
            w,
            h,
            &[(60, 40, 4, 18)],
            HYBRID_SMALL_DIRTY_MAX_WIRE_BYTES,
            &mut scratch,
        )
        .expect("caret rect should take hybrid lossless LZ4 fast path");
        assert_eq!(upd.seq, 7);
        assert_eq!(upd.tiles.len(), 1);
        assert!(matches!(
            upd.tiles[0].encoding,
            TileEncoding::Lz4Rgba | TileEncoding::RawRgba
        ));

        // > 35% area (200×130 = 26,000 > 22,400) must fall through to H.264/HEVC (None)
        assert!(
            try_encode_small_dirty_lossless_lz4(
                8,
                0,
                &bgra,
                stride,
                w,
                h,
                &[(0, 0, 200, 130)],
                HYBRID_SMALL_DIRTY_MAX_WIRE_BYTES,
                &mut scratch,
            )
            .is_none()
        );

        // > 24 rects must fall through
        let many_rects: Vec<(u32, u32, u32, u32)> = (0..25).map(|i| (i * 2, 0, 1, 1)).collect();
        assert!(
            try_encode_small_dirty_lossless_lz4(
                9,
                0,
                &bgra,
                stride,
                w,
                h,
                &many_rects,
                HYBRID_SMALL_DIRTY_MAX_WIRE_BYTES,
                &mut scratch,
            )
            .is_none()
        );

        // Empty rects must return None
        assert!(
            try_encode_small_dirty_lossless_lz4(
                10,
                0,
                &bgra,
                stride,
                w,
                h,
                &[],
                HYBRID_SMALL_DIRTY_MAX_WIRE_BYTES,
                &mut scratch,
            )
            .is_none()
        );

        // 64×64 RGB-only content diff: baseline -> identical -> alpha-only ignored -> scattered
        // opposite-corner small rects stay discrete (never collapse into a 100% bbox!) -> large
        let mut prev_blocks = Vec::new();
        assert_eq!(
            diff_changed_blocks_rgb_64(&mut prev_blocks, &bgra, stride, w, h),
            DiffBlocksOutcome::BaselineInitialized
        );
        assert_eq!(
            diff_changed_blocks_rgb_64(&mut prev_blocks, &bgra, stride, w, h),
            DiffBlocksOutcome::Identical
        );

        // Alpha-only differences must be ignored
        let mut alpha_only = bgra.clone();
        let o = (45 * stride) + (62 * 4);
        alpha_only[o + 3] = 0x00;
        assert_eq!(
            diff_changed_blocks_rgb_64(&mut prev_blocks, &alpha_only, stride, w, h),
            DiffBlocksOutcome::Identical
        );

        // Opposite-corner 1px changes on 1920×1080 produce 2 small 64×64 blocks (~0.4%), NOT 100%!
        let hd_w = 1920u32;
        let hd_h = 1080u32;
        let hd_stride = (hd_w as usize) * 4;
        let hd_bgra = vec![0x1Eu8; hd_stride * (hd_h as usize)];
        let mut hd_prev = hd_bgra.clone();
        let mut hd_scattered = hd_bgra.clone();
        hd_scattered[10 * hd_stride + 10 * 4] = 0xFF; // top-left block
        hd_scattered[1040 * hd_stride + 1880 * 4] = 0xFF; // bottom-right block
        match diff_changed_blocks_rgb_64(&mut hd_prev, &hd_scattered, hd_stride, hd_w, hd_h) {
            DiffBlocksOutcome::Small(rects) => {
                assert_eq!(rects.len(), 2, "opposite corners must stay discrete");
                let total_px: u64 = rects.iter().map(|&(_, _, rw, rh)| rw as u64 * rh as u64).sum();
                assert!(total_px < 10_000, "scattered corners should be ~8k px, got {total_px}");
            }
            other => panic!("expected Small(2 rects), got {other:?}"),
        }
        assert_eq!(
            diff_changed_blocks_rgb_64(&mut hd_prev, &hd_scattered, hd_stride, hd_w, hd_h),
            DiffBlocksOutcome::Identical,
            "prev must stay synced after Small update"
        );

        // Row-padded DXGI stride works cleanly & >35% changed triggers Large while syncing prev
        let padded_stride = stride + 64;
        let mut padded_big = vec![0x1Eu8; padded_stride * (h as usize)];
        for y in 0..h as usize {
            for x in 0..160usize {
                padded_big[y * padded_stride + x * 4] = 0xAA;
            }
        }
        let mut small_prev = bgra.clone();
        assert_eq!(
            diff_changed_blocks_rgb_64(&mut small_prev, &padded_big, padded_stride, w, h),
            DiffBlocksOutcome::Large
        );
        assert_eq!(
            diff_changed_blocks_rgb_64(&mut small_prev, &padded_big, padded_stride, w, h),
            DiffBlocksOutcome::Identical,
            "prev must stay synced after Large update"
        );

        // `update_on_large = false` skips the expensive full-frame memcpy on Large motion so the
        // caller can mark `hybrid_baseline_stale = true` and re-seed after cooldown expires.
        let mut stale_prev = bgra.clone();
        let before_large = stale_prev.clone();
        assert_eq!(
            diff_changed_blocks_rgb_64_impl(&mut stale_prev, &padded_big, padded_stride, w, h, false),
            DiffBlocksOutcome::Large
        );
        assert_eq!(
            stale_prev, before_large,
            "update_on_large=false must skip copying 33 MB into prev on Large motion"
        );

        // Incompressible 512×320 patch on 1920×1080 (~7.9% area <= 35%, ~640 KiB > 512 KiB wire cap)
        // must reject the lossless LZ4 fast path and fall through to H.264/HEVC.
        let mut hd_noisy = hd_bgra;
        let mut rng: u32 = 0xA341_316C;
        for y in 100..420usize {
            for x in 100..612usize {
                rng ^= rng << 13;
                rng ^= rng >> 17;
                rng ^= rng << 5;
                let off = y * hd_stride + x * 4;
                hd_noisy[off] = rng as u8;
                hd_noisy[off + 1] = (rng >> 8) as u8;
                hd_noisy[off + 2] = (rng >> 16) as u8;
                hd_noisy[off + 3] = 0xFF;
            }
        }
        assert!(
            try_encode_small_dirty_lossless_lz4(
                11,
                0,
                &hd_noisy,
                hd_stride,
                hd_w,
                hd_h,
                &[(100, 100, 512, 320)],
                HYBRID_SMALL_DIRTY_MAX_WIRE_BYTES,
                &mut scratch,
            )
            .is_none(),
            "incompressible 512x320 patch (~640 KiB) should exceed 512 KiB wire cap"
        );

        // ABR wire-budget helpers disable full-screen polish under low-bandwidth or <2 Mbps
        // and scale small-dirty caps smoothly across cellular/LAN bitrates.
        assert_eq!(polish_max_wire_bytes(10_000, true), None);
        assert_eq!(polish_max_wire_bytes(1_500, false), None);
        assert_eq!(polish_max_wire_bytes(8_000, false), Some(500_000));
        assert_eq!(small_dirty_max_wire_bytes(600), 32 * 1024);
        assert_eq!(small_dirty_max_wire_bytes(15_000), 125_000);
        assert_eq!(
            small_dirty_max_wire_bytes(100_000),
            HYBRID_SMALL_DIRTY_MAX_WIRE_BYTES
        );
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn extract_hcursor_rgba_extracts_system_color_and_monochrome_cursors() {
        for id in [IDC_SIZENWSE, IDC_IBEAM, IDC_ARROW] {
            let h = unsafe { LoadImageW(None, id, IMAGE_CURSOR, 0, 0, LR_DEFAULTSIZE | LR_SHARED) }
                .expect("load system cursor");
            let extracted =
                extract_hcursor_rgba(HCURSOR(h.0)).expect("extract system cursor RGBA");
            let (w, h_px, hx, hy, rgba) = extracted;
            assert!(w > 0 && w <= 128 && h_px > 0 && h_px <= 128);
            assert!(hx < w && hy < h_px);
            assert_eq!(rgba.len(), (w as usize) * (h_px as usize) * 4);
            assert!(
                rgba.as_chunks::<4>().0.iter().any(|p| p[3] > 0),
                "extracted cursor should contain visible pixels"
            );
        }
    }

    #[test]
    fn collapse_multiline_error_normalizes_win32_hresult_text_to_single_line() {
        let raw = "The application made a call that is invalid.\r\nEnable the D3D debug layer   in order to see details. (0x887A0001)\n";
        let collapsed = collapse_multiline_error(raw);
        assert!(!collapsed.contains('\n') && !collapsed.contains('\r'));
        assert_eq!(
            collapsed,
            "The application made a call that is invalid. Enable the D3D debug layer in order to see details. (0x887A0001)"
        );
        #[cfg(target_os = "windows")]
        {
            let access_lost = windows::core::Error::from_hresult(DXGI_ERROR_ACCESS_LOST);
            assert_eq!(format_dxgi_acquire_error(&access_lost), "DXGI_ERROR_ACCESS_LOST");
            let invalid_call = windows::core::Error::from_hresult(DXGI_ERROR_INVALID_CALL);
            assert_eq!(format_dxgi_acquire_error(&invalid_call), "DXGI_ERROR_INVALID_CALL");
        }
    }

    #[test]
    fn shared_dxgi_hub_fans_out_single_arc_promotes_on_owner_drop_and_reclaims_memory() {
        let hub = SharedDxgiHub::new();

        // 1. First client acquires Owner lease with zero followers (single-client fast path).
        let owner = match hub.acquire_or_follow((0, 0)) {
            SlotAcquisition::Owner(o) => o,
            SlotAcquisition::Follower(_) => panic!("first acquirer must become owner"),
        };
        assert!(!owner.has_followers());
        assert!(!owner.needs_snapshot());

        // Publishing with 0 followers is a no-op (no frame allocated or retained).
        let w = 128u32;
        let h = 64u32;
        let stride = (w as usize) * 4;
        let mut frame1 = vec![0x11u8; stride * (h as usize)];
        owner.publish_bgra(&frame1, stride, w, h, false);
        assert!(owner.slot.state.lock().unwrap().latest_frame.is_none());

        // 2. Second & third clients on the same (adapter, output) become Followers and request a snapshot.
        let follower_a = match hub.acquire_or_follow((0, 0)) {
            SlotAcquisition::Follower(f) => f,
            SlotAcquisition::Owner(_) => panic!("second acquirer must follow"),
        };
        let follower_b = match hub.acquire_or_follow((0, 0)) {
            SlotAcquisition::Follower(f) => f,
            SlotAcquisition::Owner(_) => panic!("third acquirer must follow"),
        };
        assert!(owner.has_followers());
        assert!(owner.needs_snapshot());

        // 3. Owner publishes a row-padded HDR frame -> both followers share the EXACT same Arc!
        let padded_stride = stride + 32;
        let mut padded_frame = vec![0x00u8; padded_stride * (h as usize)];
        for y in 0..h as usize {
            let so = y * padded_stride;
            padded_frame[so..so + stride].fill(0x2A);
        }
        owner.publish_bgra(&padded_frame, padded_stride, w, h, true);
        assert!(!owner.needs_snapshot());

        let arc_a = match follower_a.wait_for_frame(0, Duration::from_millis(50)) {
            WaitFrameOutcome::Frame(f) => f,
            other => panic!("follower A expected frame, got {}", matches!(other, WaitFrameOutcome::OwnerDeparted)),
        };
        let arc_b = match follower_b.wait_for_frame(0, Duration::from_millis(50)) {
            WaitFrameOutcome::Frame(f) => f,
            _ => panic!("follower B expected frame"),
        };
        assert!(Arc::ptr_eq(&arc_a, &arc_b), "followers must share the same Arc<SharedDxgiFrame>");
        assert_eq!(arc_a.seq, 1);
        assert_eq!(arc_a.width, w);
        assert_eq!(arc_a.height, h);
        assert!(arc_a.hdr_active);
        assert_eq!(arc_a.bgra.len(), stride * (h as usize));
        assert!(arc_a.bgra.iter().all(|&b| b == 0x2A));

        // 4. Subsequent wait at same seq times out cleanly while owner stays alive.
        assert!(matches!(
            follower_a.wait_for_frame(1, Duration::from_millis(15)),
            WaitFrameOutcome::Timeout
        ));

        // 5. Dropping all followers releases cached frame & recycle pool back to OS (0 retained RAM).
        drop(arc_a);
        drop(arc_b);
        let slot_ref = Arc::clone(&owner.slot);
        drop(follower_a);
        drop(follower_b);
        assert!(!owner.has_followers());
        assert!(slot_ref.state.lock().unwrap().latest_frame.is_none());
        assert!(slot_ref.recycle_pool.lock().unwrap().is_empty());

        // 6. Re-attach a follower and drop Owner -> blocking wait wakes immediately with OwnerDeparted
        //    and the follower promotes cleanly to a new Owner epoch!
        let follower_c = match hub.acquire_or_follow((0, 0)) {
            SlotAcquisition::Follower(f) => f,
            SlotAcquisition::Owner(_) => panic!("re-attached client must follow active owner"),
        };
        let prev_epoch = owner.owner_epoch;
        let waiter = std::thread::spawn(move || {
            let outcome = follower_c.wait_for_frame(0, Duration::from_secs(2));
            (matches!(outcome, WaitFrameOutcome::OwnerDeparted), follower_c)
        });
        std::thread::sleep(Duration::from_millis(20));
        drop(owner);
        let (departed, follower_c) = waiter.join().expect("waiter thread should not panic");
        assert!(departed, "follower must wake immediately with OwnerDeparted when owner drops");
        drop(follower_c);

        let promoted = match hub.acquire_or_follow((0, 0)) {
            SlotAcquisition::Owner(o) => o,
            SlotAcquisition::Follower(_) => panic!("former follower must promote to Owner"),
        };
        assert_ne!(promoted.owner_epoch, prev_epoch);
        frame1[0] = 0x55;
        promoted.publish_bgra(&frame1, stride, w, h, false);
        drop(promoted);
    }

    #[test]
    fn shared_dxgi_capturer_handles_video_tile_lossless_polish_and_promotion() {
        let hub = SharedDxgiHub::new();
        let owner = match hub.acquire_or_follow((1, 2)) {
            SlotAcquisition::Owner(o) => o,
            SlotAcquisition::Follower(_) => panic!("expected owner"),
        };
        let follower = match hub.acquire_or_follow((1, 2)) {
            SlotAcquisition::Follower(f) => f,
            SlotAcquisition::Owner(_) => panic!("expected follower"),
        };
        let mon = MonitorInfo {
            index: 0,
            name: "Display 1 (Primary)".into(),
            width: 320,
            height: 200,
            x: 0,
            y: 0,
            primary: true,
            hdr: false,
        };
        let mut cap = SharedDxgiCapturer::new(mon, follower);
        let stride = 320usize * 4;
        let mut bgra = vec![0x20u8; stride * 200];

        // A timed-out force_keyframe before the owner publishes Frame #1 must stay latched in
        // `need_keyframe` so the subsequent non-forced tick still emits a keyframe!
        let mut called_before_publish = false;
        let (_, small_pre) = cap
            .capture_for_video(10, true, false, None, true, 512 * 1024, |_, _, _, _, _| {
                called_before_publish = true;
            })
            .expect("initial wait timeout before owner publishes");
        assert!(!called_before_publish);
        assert!(small_pre.is_none());

        owner.publish_bgra(&bgra, stride, 320, 200, true);

        // Next tick with force_keyframe=false still delivers the latched keyframe + HDR flag.
        let mut got_kf = false;
        let (_, small) = cap
            .capture_for_video(50, false, false, None, true, 512 * 1024, |slice, rp, w, h, is_kf| {
                assert_eq!(w, 320);
                assert_eq!(h, 200);
                assert_eq!(rp, stride);
                assert!(is_kf);
                assert_eq!(slice.len(), bgra.len());
                got_kf = true;
            })
            .expect("video keyframe capture");
        assert!(got_kf);
        assert!(small.is_none());
        assert!(cap.is_hdr_active());

        // Small single-pixel edit (one 64×64 block = 6.4% <= 35%) takes the hybrid lossless LZ4
        // fast path without calling on_bgra.
        bgra[10 * stride + 10 * 4] = 0xFE;
        owner.publish_bgra(&bgra, stride, 320, 200, true);
        let mut called_video = false;
        let (_, small_upd) = cap
            .capture_for_video(50, false, false, Some(2), true, 512 * 1024, |_, _, _, _, _| {
                called_video = true;
            })
            .expect("small lossless dirty update");
        assert!(!called_video, "small UI change should use lossless LZ4 fast path");
        assert!(small_upd.is_some());

        // Lossless post-motion polish encodes cleanly from cached Arc frame.
        let polish = cap
            .encode_last_frame_lossless_lz4(3, 4 * 1024 * 1024)
            .expect("lossless polish from cached shared frame");
        assert_eq!(polish.seq, 3);
        assert!(!polish.tiles.is_empty());

        // Tile mode incremental diff works cleanly.
        bgra[20 * stride + 20 * 4] = 0x99;
        owner.publish_bgra(&bgra, stride, 320, 200, false);
        let out = cap
            .capture_frame(4, 50, 80, false, false)
            .expect("tile incremental frame");
        let (upd, is_kf) = out.frame.expect("expected tile frame update");
        assert!(!is_kf);
        assert!(!upd.tiles.is_empty());
        assert!(!cap.is_hdr_active());

        // Dimension change on published frame forces PromoteToDxgi (resyncs geometry).
        let resized = vec![0x33u8; 160 * 4 * 120];
        owner.publish_bgra(&resized, 160 * 4, 160, 120, false);
        assert!(matches!(
            cap.capture_frame(5, 50, 80, false, false),
            Err(CaptureError::PromoteToDxgi)
        ));

        // Dropping owner immediately yields PromoteToDxgi on next call.
        drop(owner);
        assert!(matches!(
            cap.capture_for_video(50, true, false, None, false, 512 * 1024, |_, _, _, _, _| {}),
            Err(CaptureError::PromoteToDxgi)
        ));
    }
}
