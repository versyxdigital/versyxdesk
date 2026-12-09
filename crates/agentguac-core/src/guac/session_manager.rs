use crate::guac::bridge::{GuacdEvent, GuacdTcpHandle, connect_guacd};
use crate::guac::direct_rdp::{DirectRdpEvent, DirectRdpHandle, connect_direct_rdp};
use crate::guac::direct_vnc::{DirectVncEvent, DirectVncHandle, connect_direct_vnc};
use crate::guac::framebuffer::{
    GuacFramebuffer, encode_rgba_as_jpeg_thumbnail, encode_rgba_as_png, render_screenshot_from_rgba,
};
use crate::guac::guardrails::check_action_guardrails;
use crate::guac::keysyms::{hotkey_to_key_events, keysym, resolve_keysym, text_to_key_events};
use crate::guac::protocol::{GuacParser, encode_instruction_owned};
use crate::guac::sandbox::{SandboxEvent, SandboxGuacdSession};
use crate::guac::visual_diff::{
    FrameDiffOptions, PartialRegion, compare_frame_samples, extract_region_sample_from_rgba,
    normalize_region, offset_bounds_to_desktop,
};
use crate::store::config::CONFIG_STORE;
use crate::agent::tools::{classify_submit_action, parse_strict_sequence_action};
use crate::types::{
    ActionSequenceResult, ActionSequenceStatus, ActionSequenceStepInput, ActionSequenceStepResult,
    ActionSource, CapturedScreenshot, ControlMode, DesktopAction, HostConfig, HostProtocol,
    HostTransport, McpActivityRecord, McpActivityStatus, McpApprovalMode, MonitorPreset,
    MouseButton, NewlineMode, RecordedAction, RgbaFrame, ScreenRegion, SequenceStepStatus,
    SessionInfo, SessionStreamEvent, TimelineFrame, TransferredFileInfo, TypeMethod,
    VisualWaitMode, VisualWaitOptions, VisualWaitResult,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use chrono::Utc;
use rand::RngCore;
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex, RwLock};
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, mpsc, oneshot, watch};

const MAX_TIMELINE_FRAMES: usize = 120;
const MAX_TRANSFER_BYTES: usize = 25 * 1024 * 1024;

fn random_hex(bytes_len: usize) -> String {
    let mut buf = vec![0u8; bytes_len];
    rand::rng().fill_bytes(&mut buf);
    buf.iter().map(|b| format!("{b:02x}")).collect()
}

type PendingScreenshotMap = Mutex<HashMap<String, oneshot::Sender<Result<Vec<u8>, String>>>>;

#[derive(Clone)]
enum TransportHandle {
    Guacd(GuacdTcpHandle),
    DirectVnc(DirectVncHandle),
    DirectRdp(DirectRdpHandle),
}

impl TransportHandle {
    fn send_mouse(&self, x: i32, y: i32, mask: u32) {
        match self {
            TransportHandle::Guacd(h) => {
                h.send_raw_instruction(encode_instruction_owned(
                    "mouse",
                    [x.to_string(), y.to_string(), mask.to_string()],
                ));
            }
            TransportHandle::DirectVnc(h) => h.send_mouse(x, y, mask),
            TransportHandle::DirectRdp(h) => h.send_mouse(x, y, mask),
        }
    }

    fn send_key(&self, keysym_val: u32, pressed: bool) {
        match self {
            TransportHandle::Guacd(h) => {
                h.send_raw_instruction(encode_instruction_owned(
                    "key",
                    [
                        keysym_val.to_string(),
                        (if pressed { "1" } else { "0" }).to_string(),
                    ],
                ));
            }
            TransportHandle::DirectVnc(h) => h.send_key(keysym_val, pressed),
            TransportHandle::DirectRdp(h) => h.send_key(keysym_val, pressed),
        }
    }

    fn send_clipboard(&self, text: &str) {
        match self {
            TransportHandle::Guacd(h) => h.send_clipboard(text),
            TransportHandle::DirectVnc(h) => h.send_clipboard(text),
            TransportHandle::DirectRdp(h) => h.send_clipboard(text),
        }
    }

    fn send_resize(&self, width: u32, height: u32) {
        match self {
            TransportHandle::Guacd(h) => h.send_size(width, height),
            TransportHandle::DirectVnc(h) => h.send_resize(width, height),
            TransportHandle::DirectRdp(h) => h.send_resize(width, height),
        }
    }

    fn send_raw_guac_instruction(&self, raw: &str) {
        match self {
            TransportHandle::Guacd(h) => h.send_raw_instruction(raw.to_string()),
            TransportHandle::DirectVnc(_) | TransportHandle::DirectRdp(_) => {
                let mut parser = GuacParser::new();
                for instr in parser.receive(raw) {
                    match instr.opcode.as_str() {
                        "mouse" => {
                            let x = instr.args.first().and_then(|s| s.parse::<i32>().ok()).unwrap_or(0);
                            let y = instr.args.get(1).and_then(|s| s.parse::<i32>().ok()).unwrap_or(0);
                            let m = instr.args.get(2).and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
                            self.send_mouse(x, y, m);
                        }
                        "key" => {
                            let ks = instr.args.first().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
                            let p = instr.args.get(1).map(|s| s == "1").unwrap_or(false);
                            self.send_key(ks, p);
                        }
                        "size" => {
                            let w = instr.args.first().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
                            let h = instr.args.get(1).and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
                            if w >= 320 && h >= 240 {
                                self.send_resize(w, h);
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    fn send_keepalive(&self) {
        if let TransportHandle::Guacd(h) = self {
            h.send_raw_instruction(encode_instruction_owned("nop", [""; 0]));
        }
    }

    fn close(&self) {
        match self {
            TransportHandle::Guacd(h) => h.close(),
            TransportHandle::DirectVnc(h) => h.close(),
            TransportHandle::DirectRdp(h) => h.close(),
        }
    }
}

pub struct GuacSession {
    pub id: String,
    pub host: HostConfig,
    pub created_at: String,

    state: Mutex<SessionMutableState>,
    sandbox: Option<Arc<Mutex<SandboxGuacdSession>>>,
    framebuffer: Arc<Mutex<GuacFramebuffer>>,
    transport_handle: Mutex<Option<TransportHandle>>,

    pending_screenshots: PendingScreenshotMap,
    pending_mcp_approvals: Mutex<HashMap<String, oneshot::Sender<bool>>>,

    browser_guac_tx: Mutex<Option<mpsc::UnboundedSender<String>>>,
    browser_attached_count: AtomicUsize,
    event_tx: broadcast::Sender<SessionStreamEvent>,
    frame_tx: watch::Sender<Arc<RgbaFrame>>,
    has_frame: AtomicBool,
    width_atomic: AtomicU32,
    height_atomic: AtomicU32,
    control_mode_atomic: AtomicU8,
    last_activity_ms: AtomicI64,
    active_conn_id: AtomicU64,
    disposed: AtomicBool,
}

fn control_mode_to_u8(m: ControlMode) -> u8 {
    match m {
        ControlMode::Human => 0,
        ControlMode::Copilot => 1,
        ControlMode::Autonomous => 2,
        ControlMode::Watch => 3,
    }
}

fn control_mode_from_u8(v: u8) -> ControlMode {
    match v {
        1 => ControlMode::Copilot,
        2 => ControlMode::Autonomous,
        3 => ControlMode::Watch,
        _ => ControlMode::Human,
    }
}

struct SessionMutableState {
    pub last_activity_at: String,
    pub width: u32,
    pub height: u32,
    pub connected: bool,
    pub connecting: bool,
    pub last_error: Option<String>,
    pub control_mode: ControlMode,
    pub mcp_approval_mode: McpApprovalMode,
    pub monitor_preset: MonitorPreset,
    pub clipboard_text: String,
    pub recorded_actions: Vec<RecordedAction>,
    pub mcp_activities: Vec<McpActivityRecord>,
    pub timeline_frames: Vec<TimelineFrame>,
    pub last_mouse_x: i32,
    pub last_mouse_y: i32,
    pub last_timeline_capture_at: Option<Instant>,
}

impl GuacSession {
    pub fn new(host: HostConfig, width: Option<u32>, height: Option<u32>) -> Arc<Self> {
        let id = format!("sess-{}", random_hex(4));
        let w = width.or(host.width).unwrap_or(1280).max(1);
        let h = height.or(host.height).unwrap_or(720).max(1);
        let monitor_preset = host.monitor_preset.unwrap_or(MonitorPreset::Primary);
        let now = Utc::now().to_rfc3339();

        let framebuffer = Arc::new(Mutex::new(GuacFramebuffer::new(w, h)));
        let (event_tx, _) = broadcast::channel(512);

        let is_sandbox = host.protocol == HostProtocol::Sandbox;
        let sandbox = if is_sandbox {
            Some(Arc::new(Mutex::new(SandboxGuacdSession::new(w, h))))
        } else {
            None
        };

        let initial_frame = if let Some(ref sb) = sandbox {
            sb.lock().unwrap().latest_rgba_frame()
        } else {
            framebuffer.lock().unwrap().latest_rgba_frame()
        };
        let (frame_tx, _) = watch::channel(initial_frame);

        let session = Arc::new(Self {
            id,
            host: host.clone(),
            created_at: now.clone(),
            state: Mutex::new(SessionMutableState {
                last_activity_at: now,
                width: w,
                height: h,
                connected: is_sandbox,
                connecting: !is_sandbox,
                last_error: None,
                control_mode: ControlMode::Human,
                mcp_approval_mode: McpApprovalMode::Auto,
                monitor_preset,
                clipboard_text: String::new(),
                recorded_actions: Vec::new(),
                mcp_activities: Vec::new(),
                timeline_frames: Vec::new(),
                last_mouse_x: 0,
                last_mouse_y: 0,
                last_timeline_capture_at: None,
            }),
            sandbox,
            framebuffer,
            transport_handle: Mutex::new(None),
            pending_screenshots: Mutex::new(HashMap::new()),
            pending_mcp_approvals: Mutex::new(HashMap::new()),
            browser_guac_tx: Mutex::new(None),
            browser_attached_count: AtomicUsize::new(0),
            event_tx,
            frame_tx,
            has_frame: AtomicBool::new(is_sandbox),
            width_atomic: AtomicU32::new(w),
            height_atomic: AtomicU32::new(h),
            control_mode_atomic: AtomicU8::new(control_mode_to_u8(ControlMode::Human)),
            last_activity_ms: AtomicI64::new(Utc::now().timestamp_millis()),
            active_conn_id: AtomicU64::new(0),
            disposed: AtomicBool::new(false),
        });

        session.start_keepalive_loop();
        if is_sandbox {
            session.wire_sandbox_events();
        } else {
            session.ensure_remote_connection();
        }

        session
    }

    pub fn subscribe_events(&self) -> broadcast::Receiver<SessionStreamEvent> {
        self.event_tx.subscribe()
    }

    pub fn subscribe_frames(&self) -> watch::Receiver<Arc<RgbaFrame>> {
        self.frame_tx.subscribe()
    }

    /// Wait-free read of the latest rendered RGBA frame (never stalls GPUI behind `framebuffer.lock()`!).
    pub fn latest_rgba_frame(&self) -> Arc<RgbaFrame> {
        self.frame_tx.borrow().clone()
    }

    pub fn get_info(&self) -> SessionInfo {
        let st = self.state.lock().unwrap();
        let fb_ready = self.has_frame.load(Ordering::Relaxed);
        let last_ms = self.last_activity_ms.load(Ordering::Relaxed);
        let last_activity_at = chrono::DateTime::from_timestamp_millis(last_ms)
            .map(|dt| dt.to_rfc3339())
            .unwrap_or_else(|| st.last_activity_at.clone());
        SessionInfo {
            id: self.id.clone(),
            host_id: self.host.id.clone(),
            host_name: self.host.name.clone(),
            protocol: self.host.protocol,
            transport: self.host.effective_transport(),
            width: st.width,
            height: st.height,
            connected: st.connected,
            browser_attached: self.browser_attached_count.load(Ordering::Relaxed) > 0,
            headless_ready: self.sandbox.is_some() || fb_ready,
            control_mode: st.control_mode,
            mcp_approval_mode: st.mcp_approval_mode,
            monitor_preset: st.monitor_preset,
            created_at: self.created_at.clone(),
            last_activity_at,
            clipboard_text: st.clipboard_text.clone(),
            recorded_action_count: st.recorded_actions.len(),
            timeline_count: st.timeline_frames.len(),
        }
    }

    pub fn dimensions(&self) -> (u32, u32) {
        (
            self.width_atomic.load(Ordering::Relaxed).max(1),
            self.height_atomic.load(Ordering::Relaxed).max(1),
        )
    }

    pub fn last_error(&self) -> Option<String> {
        self.state.lock().unwrap().last_error.clone()
    }

    pub fn is_connecting(&self) -> bool {
        self.state.lock().unwrap().connecting
    }

    pub fn reconnect(self: &Arc<Self>) {
        if self.sandbox.is_some() {
            let mut st = self.state.lock().unwrap();
            st.connected = true;
            st.connecting = false;
            st.last_error = None;
            drop(st);
            if let Some(ref sb) = self.sandbox {
                sb.lock().unwrap().start();
            }
            self.broadcast_event(SessionStreamEvent::SessionUpdate {
                session: self.get_info(),
            });
            return;
        }
        if let Some(prev) = self.transport_handle.lock().unwrap().take() {
            prev.close();
        }
        {
            let mut st = self.state.lock().unwrap();
            st.connected = false;
            st.connecting = true;
            st.last_error = None;
        }
        self.broadcast_event(SessionStreamEvent::SessionUpdate {
            session: self.get_info(),
        });
        self.ensure_remote_connection();
    }

    pub fn clipboard_text(&self) -> String {
        self.state.lock().unwrap().clipboard_text.clone()
    }

    pub fn recorded_actions(&self) -> Vec<RecordedAction> {
        self.state.lock().unwrap().recorded_actions.clone()
    }

    pub fn clear_recorded_actions(&self) {
        self.state.lock().unwrap().recorded_actions.clear();
    }

    pub fn mcp_activities(&self) -> Vec<McpActivityRecord> {
        self.state.lock().unwrap().mcp_activities.clone()
    }

    pub fn timeline_frames(&self) -> Vec<TimelineFrame> {
        self.state.lock().unwrap().timeline_frames.clone()
    }

    pub fn set_control_mode(&self, mode: ControlMode) {
        self.control_mode_atomic
            .store(control_mode_to_u8(mode), Ordering::Relaxed);
        self.state.lock().unwrap().control_mode = mode;
        self.broadcast_event(SessionStreamEvent::SessionUpdate {
            session: self.get_info(),
        });
    }

    pub fn set_mcp_approval_mode(&self, mode: McpApprovalMode) {
        self.state.lock().unwrap().mcp_approval_mode = mode;
        self.broadcast_event(SessionStreamEvent::SessionUpdate {
            session: self.get_info(),
        });
    }

    pub fn set_monitor_preset(&self, preset: MonitorPreset) {
        self.state.lock().unwrap().monitor_preset = preset;
        CONFIG_STORE.set_host_monitor_preset(&self.host.id, preset);
        self.broadcast_event(SessionStreamEvent::AgentHud {
            text: format!("Display target: {}", serde_json::to_string(&preset).unwrap_or_default().trim_matches('"')),
            kind: "info".into(),
            timestamp: Utc::now().timestamp_millis(),
        });
        self.broadcast_event(SessionStreamEvent::SessionUpdate {
            session: self.get_info(),
        });
    }

    pub fn request_resize(&self, width: u32, height: u32) -> (u32, u32) {
        let next_w = width.clamp(640, 3840);
        let next_h = height.clamp(480, 2160);
        self.width_atomic.store(next_w, Ordering::Relaxed);
        self.height_atomic.store(next_h, Ordering::Relaxed);
        {
            let mut st = self.state.lock().unwrap();
            st.width = next_w;
            st.height = next_h;
        }
        if let Some(ref sb) = self.sandbox {
            sb.lock().unwrap().receive_from_client(&encode_instruction_owned(
                "size",
                [next_w.to_string(), next_h.to_string()],
            ));
        } else if let Some(ref handle) = *self.transport_handle.lock().unwrap() {
            handle.send_resize(next_w, next_h);
        }
        self.broadcast_event(SessionStreamEvent::AgentHud {
            text: format!("Display resize requested: {next_w}×{next_h}"),
            kind: "info".into(),
            timestamp: Utc::now().timestamp_millis(),
        });
        self.broadcast_event(SessionStreamEvent::SessionUpdate {
            session: self.get_info(),
        });
        (next_w, next_h)
    }

    pub fn broadcast_event(&self, event: SessionStreamEvent) {
        let _ = self.event_tx.send(event);
    }

    pub fn send_to_browser(&self, raw: &str) {
        if let Some(ref tx) = *self.browser_guac_tx.lock().unwrap() {
            let _ = tx.send(raw.to_string());
        }
    }

    fn start_keepalive_loop(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            let start = tokio::time::Instant::now() + Duration::from_secs(5);
            let mut interval = tokio::time::interval_at(start, Duration::from_secs(5));
            loop {
                interval.tick().await;
                let Some(sess) = weak.upgrade() else {
                    break;
                };
                if sess.disposed.load(Ordering::Relaxed) {
                    break;
                }
                if let Some(ref tx) = *sess.browser_guac_tx.lock().unwrap() {
                    let _ = tx.send(encode_instruction_owned("nop", [""; 0]));
                }
                if let Some(ref handle) = *sess.transport_handle.lock().unwrap() {
                    handle.send_keepalive();
                }
            }
        });
    }

    fn wire_sandbox_events(self: &Arc<Self>) {
        let Some(ref sb) = self.sandbox else {
            return;
        };
        let mut frame_rx = sb.lock().unwrap().subscribe_frames();
        let mut ev_rx = sb.lock().unwrap().subscribe_events();
        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            while frame_rx.changed().await.is_ok() {
                let Some(sess) = weak.upgrade() else {
                    break;
                };
                if sess.disposed.load(Ordering::Relaxed) {
                    break;
                }
                let frame = frame_rx.borrow().clone();
                sess.frame_tx.send_replace(frame);
            }
        });
        let weak2 = Arc::downgrade(self);
        tokio::spawn(async move {
            loop {
                match ev_rx.recv().await {
                    Ok(SandboxEvent::Instruction(raw)) => {
                        let Some(sess) = weak2.upgrade() else { break };
                        if let Some(ref tx) = *sess.browser_guac_tx.lock().unwrap() {
                            let _ = tx.send(raw);
                        }
                    }
                    Ok(SandboxEvent::Clipboard(text)) => {
                        let Some(sess) = weak2.upgrade() else { break };
                        sess.state.lock().unwrap().clipboard_text = text.clone();
                        sess.broadcast_event(SessionStreamEvent::ClipboardUpdate { text });
                    }
                    Ok(SandboxEvent::Closed) | Err(broadcast::error::RecvError::Closed) => {
                        if let Some(sess) = weak2.upgrade() {
                            sess.state.lock().unwrap().connected = false;
                            sess.broadcast_event(SessionStreamEvent::SessionUpdate {
                                session: sess.get_info(),
                            });
                        }
                        break;
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                }
            }
        });
    }

    fn ensure_remote_connection(self: &Arc<Self>) {
        if self.disposed.load(Ordering::Relaxed) {
            return;
        }
        if self.transport_handle.lock().unwrap().is_some() {
            return;
        }
        match self.host.effective_transport() {
            HostTransport::Direct => match self.host.protocol {
                HostProtocol::Vnc => self.connect_direct_vnc_transport(),
                HostProtocol::Rdp => self.connect_direct_rdp_transport(),
                HostProtocol::Sandbox => {}
            },
            HostTransport::Guacd => self.connect_guacd_transport(),
        }
    }

    fn push_direct_frame_to_browser(&self) {
        if self.browser_attached_count.load(Ordering::Relaxed) == 0 {
            return;
        }
        let fb_res = {
            let mut fb = self.framebuffer.lock().unwrap();
            if fb.has_frame {
                Some(fb.emit_initial_sync_instructions(None))
            } else {
                None
            }
        };
        if let Some(Ok(instrs)) = fb_res
            && let Some(ref tx) = *self.browser_guac_tx.lock().unwrap()
        {
            for raw in instrs {
                let _ = tx.send(raw);
            }
        }
    }

    fn connect_direct_vnc_transport(self: &Arc<Self>) {
        let conn_id = self.active_conn_id.fetch_add(1, Ordering::SeqCst) + 1;
        let (handle, mut ev_rx) = connect_direct_vnc(self.host.clone());
        *self.transport_handle.lock().unwrap() = Some(TransportHandle::DirectVnc(handle));

        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            let mut last_browser_push = Instant::now() - Duration::from_secs(1);
            while let Some(ev) = ev_rx.recv().await {
                let Some(sess) = weak.upgrade() else { break };
                if sess.disposed.load(Ordering::Relaxed)
                    || sess.active_conn_id.load(Ordering::SeqCst) != conn_id
                {
                    break;
                }
                match ev {
                    DirectVncEvent::Ready { width, height, .. } => {
                        sess.width_atomic.store(width, Ordering::Relaxed);
                        sess.height_atomic.store(height, Ordering::Relaxed);
                        {
                            let mut st = sess.state.lock().unwrap();
                            st.width = width;
                            st.height = height;
                            st.connected = true;
                            st.connecting = false;
                            st.last_error = None;
                        }
                        sess.broadcast_event(SessionStreamEvent::SessionUpdate {
                            session: sess.get_info(),
                        });
                    }
                    DirectVncEvent::Frame(frame) => {
                        let first = !sess.has_frame.swap(true, Ordering::Relaxed);
                        sess.width_atomic.store(frame.width, Ordering::Relaxed);
                        sess.height_atomic.store(frame.height, Ordering::Relaxed);
                        {
                            let mut fb = sess.framebuffer.lock().unwrap();
                            fb.set_direct_frame(frame.clone());
                        }
                        sess.frame_tx.send_replace(frame);
                        if first {
                            sess.broadcast_event(SessionStreamEvent::SessionUpdate {
                                session: sess.get_info(),
                            });
                        }
                        if last_browser_push.elapsed() >= Duration::from_millis(66) {
                            last_browser_push = Instant::now();
                            sess.push_direct_frame_to_browser();
                        }
                    }
                    DirectVncEvent::Resize { width, height } => {
                        sess.width_atomic.store(width, Ordering::Relaxed);
                        sess.height_atomic.store(height, Ordering::Relaxed);
                        {
                            let mut st = sess.state.lock().unwrap();
                            st.width = width;
                            st.height = height;
                        }
                        sess.broadcast_event(SessionStreamEvent::SessionUpdate {
                            session: sess.get_info(),
                        });
                    }
                    DirectVncEvent::Clipboard(text) => {
                        sess.state.lock().unwrap().clipboard_text = text.clone();
                        sess.broadcast_event(SessionStreamEvent::ClipboardUpdate { text });
                    }
                    DirectVncEvent::Error(err) => {
                        tracing::warn!("Direct VNC session {} error: {err}", sess.id);
                        {
                            let mut st = sess.state.lock().unwrap();
                            st.connected = false;
                            st.connecting = false;
                            st.last_error = Some(err);
                        }
                        sess.broadcast_event(SessionStreamEvent::SessionUpdate {
                            session: sess.get_info(),
                        });
                    }
                    DirectVncEvent::Closed => {
                        *sess.transport_handle.lock().unwrap() = None;
                        {
                            let mut st = sess.state.lock().unwrap();
                            st.connected = false;
                            st.connecting = false;
                        }
                        *sess.browser_guac_tx.lock().unwrap() = None;
                        sess.broadcast_event(SessionStreamEvent::SessionUpdate {
                            session: sess.get_info(),
                        });
                        break;
                    }
                }
            }
        });
    }

    fn connect_direct_rdp_transport(self: &Arc<Self>) {
        let conn_id = self.active_conn_id.fetch_add(1, Ordering::SeqCst) + 1;
        let mut rdp_host = self.host.clone();
        let (w, h) = self.dimensions();
        rdp_host.width = Some(w);
        rdp_host.height = Some(h);
        let (handle, mut ev_rx) = connect_direct_rdp(rdp_host);
        *self.transport_handle.lock().unwrap() = Some(TransportHandle::DirectRdp(handle));

        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            let mut last_browser_push = Instant::now() - Duration::from_secs(1);
            while let Some(ev) = ev_rx.recv().await {
                let Some(sess) = weak.upgrade() else { break };
                if sess.disposed.load(Ordering::Relaxed)
                    || sess.active_conn_id.load(Ordering::SeqCst) != conn_id
                {
                    break;
                }
                match ev {
                    DirectRdpEvent::Ready { width, height, .. } => {
                        sess.width_atomic.store(width, Ordering::Relaxed);
                        sess.height_atomic.store(height, Ordering::Relaxed);
                        {
                            let mut st = sess.state.lock().unwrap();
                            st.width = width;
                            st.height = height;
                            st.connected = true;
                            st.connecting = false;
                            st.last_error = None;
                        }
                        sess.broadcast_event(SessionStreamEvent::SessionUpdate {
                            session: sess.get_info(),
                        });
                    }
                    DirectRdpEvent::Frame(frame) => {
                        let first = !sess.has_frame.swap(true, Ordering::Relaxed);
                        sess.width_atomic.store(frame.width, Ordering::Relaxed);
                        sess.height_atomic.store(frame.height, Ordering::Relaxed);
                        {
                            let mut fb = sess.framebuffer.lock().unwrap();
                            fb.set_direct_frame(frame.clone());
                        }
                        sess.frame_tx.send_replace(frame);
                        if first {
                            sess.broadcast_event(SessionStreamEvent::SessionUpdate {
                                session: sess.get_info(),
                            });
                        }
                        if last_browser_push.elapsed() >= Duration::from_millis(66) {
                            last_browser_push = Instant::now();
                            sess.push_direct_frame_to_browser();
                        }
                    }
                    DirectRdpEvent::Resize { width, height } => {
                        sess.width_atomic.store(width, Ordering::Relaxed);
                        sess.height_atomic.store(height, Ordering::Relaxed);
                        {
                            let mut st = sess.state.lock().unwrap();
                            st.width = width;
                            st.height = height;
                        }
                        sess.broadcast_event(SessionStreamEvent::SessionUpdate {
                            session: sess.get_info(),
                        });
                    }
                    DirectRdpEvent::Clipboard(text) => {
                        sess.state.lock().unwrap().clipboard_text = text.clone();
                        sess.broadcast_event(SessionStreamEvent::ClipboardUpdate { text });
                    }
                    DirectRdpEvent::Error(err) => {
                        tracing::warn!("Direct RDP session {} error: {err}", sess.id);
                        {
                            let mut st = sess.state.lock().unwrap();
                            st.connected = false;
                            st.connecting = false;
                            st.last_error = Some(err);
                        }
                        sess.broadcast_event(SessionStreamEvent::SessionUpdate {
                            session: sess.get_info(),
                        });
                    }
                    DirectRdpEvent::Closed => {
                        *sess.transport_handle.lock().unwrap() = None;
                        {
                            let mut st = sess.state.lock().unwrap();
                            st.connected = false;
                            st.connecting = false;
                        }
                        *sess.browser_guac_tx.lock().unwrap() = None;
                        sess.broadcast_event(SessionStreamEvent::SessionUpdate {
                            session: sess.get_info(),
                        });
                        break;
                    }
                }
            }
        });
    }

    fn connect_guacd_transport(self: &Arc<Self>) {
        let global = CONFIG_STORE.get_guacd_config();
        let guacd_host = self.host.guacd_host.clone().unwrap_or(global.host);
        let guacd_port = self.host.guacd_port.unwrap_or(global.port);
        let drive_path = if self.host.protocol == HostProtocol::Rdp {
            Some(CONFIG_STORE.get_transfers_dir(&self.host.id).to_string_lossy().to_string())
        } else {
            None
        };
        let (w, h) = self.dimensions();
        let dpi = self.host.dpi.unwrap_or(96);
        let conn_id = self.active_conn_id.fetch_add(1, Ordering::SeqCst) + 1;
        let (handle, mut ev_rx) = connect_guacd(
            guacd_host,
            guacd_port,
            self.host.clone(),
            w,
            h,
            dpi,
            drive_path,
        );
        *self.transport_handle.lock().unwrap() = Some(TransportHandle::Guacd(handle.clone()));

        let weak2 = Arc::downgrade(self);
        tokio::spawn(async move {
            let mut last_published_seq = 0u64;
            while let Some(ev) = ev_rx.recv().await {
                let Some(sess) = weak2.upgrade() else { break };
                if sess.disposed.load(Ordering::Relaxed)
                    || sess.active_conn_id.load(Ordering::SeqCst) != conn_id
                {
                    break;
                }
                match ev {
                    GuacdEvent::Ready(_) => {
                        {
                            let mut st = sess.state.lock().unwrap();
                            st.connected = true;
                            st.connecting = false;
                            st.last_error = None;
                        }
                        sess.broadcast_event(SessionStreamEvent::SessionUpdate {
                            session: sess.get_info(),
                        });
                    }
                    GuacdEvent::ParsedInstruction(instr) => {
                        let has_browser = sess.browser_attached_count.load(Ordering::Relaxed) > 0;
                        if has_browser
                            && let Some(ref tx) = *sess.browser_guac_tx.lock().unwrap()
                        {
                            let _ = tx.send(instr.raw.clone());
                        }
                        let (had_frame, now_frame, next_frame) = {
                            let mut fb = sess.framebuffer.lock().unwrap();
                            let before = fb.has_frame;
                            fb.apply_instruction(&instr);
                            let latest = fb.latest_rgba_frame();
                            let maybe_next = if latest.seq != last_published_seq {
                                last_published_seq = latest.seq;
                                Some(latest)
                            } else {
                                None
                            };
                            (before, fb.has_frame, maybe_next)
                        };
                        if let Some(frame) = next_frame {
                            sess.frame_tx.send_replace(frame);
                        }
                        if now_frame {
                            sess.has_frame.store(true, Ordering::Relaxed);
                        }
                        if instr.opcode == "sync" {
                            if !had_frame && now_frame {
                                sess.broadcast_event(SessionStreamEvent::SessionUpdate {
                                    session: sess.get_info(),
                                });
                            }
                            if !has_browser {
                                let sync_ts = instr
                                    .args
                                    .first()
                                    .cloned()
                                    .unwrap_or_else(|| Utc::now().timestamp_millis().to_string());
                                handle.send_raw_instruction(encode_instruction_owned("sync", [sync_ts]));
                            }
                        }
                    }
                    GuacdEvent::Resize { width, height } => {
                        sess.width_atomic.store(width, Ordering::Relaxed);
                        sess.height_atomic.store(height, Ordering::Relaxed);
                        {
                            let mut st = sess.state.lock().unwrap();
                            st.width = width;
                            st.height = height;
                        }
                        sess.broadcast_event(SessionStreamEvent::SessionUpdate {
                            session: sess.get_info(),
                        });
                    }
                    GuacdEvent::Clipboard(text) => {
                        sess.state.lock().unwrap().clipboard_text = text.clone();
                        sess.broadcast_event(SessionStreamEvent::ClipboardUpdate { text });
                    }
                    GuacdEvent::Error(err) => {
                        if sess.browser_attached_count.load(Ordering::Relaxed) > 0
                            && let Some(ref tx) = *sess.browser_guac_tx.lock().unwrap()
                        {
                            let _ = tx.send(encode_instruction_owned("error", [&err, "519"]));
                        }
                        {
                            let mut st = sess.state.lock().unwrap();
                            st.connected = false;
                            st.connecting = false;
                            st.last_error = Some(err);
                        }
                        sess.broadcast_event(SessionStreamEvent::SessionUpdate {
                            session: sess.get_info(),
                        });
                    }
                    GuacdEvent::Closed => {
                        *sess.transport_handle.lock().unwrap() = None;
                        {
                            let mut st = sess.state.lock().unwrap();
                            st.connected = false;
                            st.connecting = false;
                        }
                        *sess.browser_guac_tx.lock().unwrap() = None;
                        sess.broadcast_event(SessionStreamEvent::SessionUpdate {
                            session: sess.get_info(),
                        });
                        break;
                    }
                }
            }
        });
    }

    pub fn forward_raw_to_target(&self, raw: &str) {
        if let Some(ref sb) = self.sandbox {
            sb.lock().unwrap().receive_from_client(raw);
        } else if let Some(ref handle) = *self.transport_handle.lock().unwrap() {
            handle.send_raw_guac_instruction(raw);
        }
    }

    /// Lock-free (on `self.state`) human mouse forwarding for GPUI viewport (respects Watch/Autonomous lock).
    pub fn send_human_mouse(&self, x: i32, y: i32, mask: i32) {
        self.last_activity_ms
            .store(Utc::now().timestamp_millis(), Ordering::Relaxed);
        let mode = control_mode_from_u8(self.control_mode_atomic.load(Ordering::Relaxed));
        if matches!(mode, ControlMode::Watch | ControlMode::Autonomous) {
            return;
        }
        let (w, h) = self.dimensions();
        let cx = x.clamp(0, w as i32 - 1);
        let cy = y.clamp(0, h as i32 - 1);
        if let Some(ref sb) = self.sandbox {
            sb.lock().unwrap().receive_from_client(&encode_instruction_owned(
                "mouse",
                [cx.to_string(), cy.to_string(), mask.to_string()],
            ));
        } else if let Some(ref handle) = *self.transport_handle.lock().unwrap() {
            handle.send_mouse(cx, cy, mask.max(0) as u32);
        }
    }

    /// Lock-free (on `self.state`) human key forwarding for GPUI viewport (respects Watch/Autonomous lock).
    pub fn send_human_key(&self, pressed: bool, keysym_val: u32) {
        self.last_activity_ms
            .store(Utc::now().timestamp_millis(), Ordering::Relaxed);
        let mode = control_mode_from_u8(self.control_mode_atomic.load(Ordering::Relaxed));
        if matches!(mode, ControlMode::Watch | ControlMode::Autonomous) {
            return;
        }
        if let Some(ref sb) = self.sandbox {
            sb.lock().unwrap().receive_from_client(&encode_instruction_owned(
                "key",
                [keysym_val.to_string(), (if pressed { "1" } else { "0" }).to_string()],
            ));
        } else if let Some(ref handle) = *self.transport_handle.lock().unwrap() {
            handle.send_key(keysym_val, pressed);
        }
    }

    pub fn attach_guac_tunnel(
        self: &Arc<Self>,
    ) -> (mpsc::UnboundedReceiver<String>, mpsc::UnboundedSender<String>, GuacTunnelDropGuard) {
        let (out_tx, out_rx) = mpsc::unbounded_channel::<String>();
        let (in_tx, mut in_rx) = mpsc::unbounded_channel::<String>();

        *self.browser_guac_tx.lock().unwrap() = Some(out_tx.clone());
        self.browser_attached_count.fetch_add(1, Ordering::Relaxed);

        let _ = out_tx.send(encode_instruction_owned("", [self.id.as_str()]));

        if let Some(ref sb) = self.sandbox {
            self.state.lock().unwrap().connected = true;
            self.broadcast_event(SessionStreamEvent::SessionUpdate {
                session: self.get_info(),
            });
            sb.lock().unwrap().start();
        } else {
            let already_connected = self.transport_handle.lock().unwrap().is_some();
            self.ensure_remote_connection();
            if already_connected {
                let fb_res = {
                    let mut fb = self.framebuffer.lock().unwrap();
                    if fb.has_frame {
                        Some(fb.emit_initial_sync_instructions(Some(&self.host.name)))
                    } else {
                        None
                    }
                };
                if let Some(Ok(instrs)) = fb_res {
                    for raw in instrs {
                        let _ = out_tx.send(raw);
                    }
                }
            }
        }

        self.broadcast_event(SessionStreamEvent::SessionUpdate {
            session: self.get_info(),
        });

        let weak = Arc::downgrade(self);
        let out_tx_clone = out_tx.clone();
        tokio::spawn(async move {
            let mut parser = GuacParser::new();
            while let Some(raw) = in_rx.recv().await {
                let Some(sess) = weak.upgrade() else { break };
                sess.state.lock().unwrap().last_activity_at = Utc::now().to_rfc3339();
                for instr in parser.receive(&raw) {
                    if instr.opcode.is_empty() {
                        if instr.args.first().map(|s| s.as_str()) == Some("ping") {
                            let ts = instr
                                .args
                                .get(1)
                                .cloned()
                                .unwrap_or_else(|| Utc::now().timestamp_millis().to_string());
                            let _ = out_tx_clone.send(encode_instruction_owned("", ["ping", &ts]));
                        }
                        continue;
                    }
                    let is_human_input = instr.opcode == "mouse" || instr.opcode == "key";
                    let mode = sess.state.lock().unwrap().control_mode;
                    if is_human_input && matches!(mode, ControlMode::Watch | ControlMode::Autonomous) {
                        continue;
                    }
                    if instr.opcode == "size"
                        && let (Some(Ok(w)), Some(Ok(h))) = (
                            instr.args.first().map(|s| s.parse::<u32>()),
                            instr.args.get(1).map(|s| s.parse::<u32>()),
                        )
                            && w >= 640 && h >= 480 {
                                let mut st = sess.state.lock().unwrap();
                                st.width = w;
                                st.height = h;
                            }
                    sess.forward_raw_to_target(&instr.raw);
                }
            }
        });

        let guard = GuacTunnelDropGuard {
            session: Arc::downgrade(self),
        };
        (out_rx, in_tx, guard)
    }

    pub fn handle_event_client_message(&self, msg: &serde_json::Value) {
        let Some(kind) = msg.get("type").and_then(|v| v.as_str()) else {
            return;
        };
        match kind {
            "screenshot_response" => {
                if let Some(req_id) = msg.get("requestId").and_then(|v| v.as_str())
                    && let Some(tx) = self.pending_screenshots.lock().unwrap().remove(req_id) {
                        if let Some(data_url) = msg.get("dataUrl").and_then(|v| v.as_str())
                            && let Some((_, b64)) = data_url.split_once(',')
                                && let Ok(bytes) = STANDARD.decode(b64) {
                                    let _ = tx.send(Ok(bytes));
                                    return;
                                }
                        let _ = tx.send(Err("Invalid screenshot payload from browser".into()));
                    }
            }
            "set_control_mode" => {
                if let Some(mode_val) = msg.get("mode")
                    && let Ok(mode) = serde_json::from_value::<ControlMode>(mode_val.clone()) {
                        self.set_control_mode(mode);
                    }
            }
            "set_mcp_approval_mode" => {
                if let Some(mode_val) = msg.get("mode")
                    && let Ok(mode) = serde_json::from_value::<McpApprovalMode>(mode_val.clone()) {
                        self.set_mcp_approval_mode(mode);
                    }
            }
            _ => {}
        }
    }

    // ==================== Programmatic Agent Control ====================

    pub fn resolve_region(
        &self,
        region: Option<ScreenRegion>,
        region_name: Option<&str>,
    ) -> Result<Option<ScreenRegion>, String> {
        if let Some(r) = region {
            return Ok(Some(r));
        }
        let Some(name) = region_name.map(|s| s.trim()).filter(|s| !s.is_empty()) else {
            return Ok(None);
        };
        let latest_host = CONFIG_STORE
            .get_host(&self.host.id)
            .unwrap_or_else(|| self.host.clone());
        let saved = latest_host.saved_regions.unwrap_or_default();
        if let Some(m) = saved.iter().find(|r| r.name.eq_ignore_ascii_case(name)) {
            return Ok(Some(ScreenRegion {
                x: m.x,
                y: m.y,
                width: m.width,
                height: m.height,
            }));
        }
        let avail: Vec<String> = saved.into_iter().map(|r| r.name).collect();
        let hint = if avail.is_empty() {
            " Save a region first via desktop_regions or Controls.".to_string()
        } else {
            format!(" Available: {}", avail.join(", "))
        };
        Err(format!(
            "Saved region \"{name}\" not found on host \"{}\".{hint}",
            latest_host.name
        ))
    }

    pub async fn capture_raw_rgba(&self) -> Result<Arc<RgbaFrame>, String> {
        if let Some(ref sb) = self.sandbox {
            return Ok(sb.lock().unwrap().latest_rgba_frame());
        }
        {
            let fb = self.framebuffer.lock().unwrap();
            if fb.has_frame {
                return Ok(fb.latest_rgba_frame());
            }
        }
        if self.transport_handle.lock().unwrap().is_some() {
            let deadline = Instant::now() + Duration::from_millis(3500);
            while Instant::now() < deadline && !self.disposed.load(Ordering::Relaxed) {
                tokio::time::sleep(Duration::from_millis(100)).await;
                let fb = self.framebuffer.lock().unwrap();
                if fb.has_frame {
                    return Ok(fb.latest_rgba_frame());
                }
            }
        }
        Err("No live framebuffer available yet for this session.".to_string())
    }

    pub async fn capture_raw_png(&self) -> Result<Vec<u8>, String> {
        let frame = self.capture_raw_rgba().await?;
        encode_rgba_as_png(frame.width, frame.height, &frame.data)
    }

    pub async fn capture_screenshot(
        &self,
        with_grid: bool,
        max_width: Option<u32>,
        region: Option<ScreenRegion>,
        region_name: Option<&str>,
        grid_step: Option<u32>,
    ) -> Result<CapturedScreenshot, String> {
        let resolved_region = self.resolve_region(region, region_name)?;
        let frame = self.capture_raw_rgba().await?;
        let (dw, dh) = self.dimensions();
        render_screenshot_from_rgba(
            &frame,
            dw,
            dh,
            resolved_region,
            with_grid,
            max_width,
            grid_step,
        )
    }

    pub async fn wait_for_visual_change(
        &self,
        opts: VisualWaitOptions,
    ) -> Result<VisualWaitResult, String> {
        let mode = opts.mode.unwrap_or(VisualWaitMode::Change);
        let (dw, dh) = self.dimensions();
        let resolved_region = self.resolve_region(opts.region, opts.region_name.as_deref())?;
        let watch_region = match resolved_region {
            Some(r) => normalize_region(
                PartialRegion {
                    x: r.x as f64,
                    y: r.y as f64,
                    width: r.width as f64,
                    height: r.height as f64,
                },
                dw,
                dh,
            )?,
            None => ScreenRegion {
                x: 0,
                y: 0,
                width: dw,
                height: dh,
            },
        };

        let timeout_ms = opts.timeout_ms.unwrap_or(15_000).clamp(500, 60_000);
        let settle_ms = opts.settle_ms.unwrap_or(1_500).clamp(200, 15_000);
        let poll_interval_ms = opts.poll_interval_ms.unwrap_or(400).clamp(150, 2_000);
        let with_grid = opts.with_grid.unwrap_or(true);
        let screenshot_scope = opts.screenshot_scope.unwrap_or(if resolved_region.is_some() {
            crate::types::ScreenshotScope::Region
        } else {
            crate::types::ScreenshotScope::Full
        });

        let diff_opts = FrameDiffOptions {
            pixel_delta_threshold: opts.pixel_delta_threshold.unwrap_or(18),
            min_changed_pixels: opts.min_changed_pixels.unwrap_or(80),
            min_change_percent: opts.min_change_percent.unwrap_or(0.05),
            ignore_caret: opts.ignore_caret.unwrap_or(true),
        };

        let started_at = Instant::now();
        let mut latest_frame = self.capture_raw_rgba().await?;
        let baseline_sample = extract_region_sample_from_rgba(&latest_frame, dw, dh, watch_region);
        let mut prev_sample = baseline_sample.clone();

        let mut status = "timeout";
        let mut changed = false;
        let mut settled = false;
        let mut stable_since = Instant::now();
        let mut frames_checked: u32 = 0;
        let mut peak_change_percent = 0.0_f64;
        let mut last_change_percent = 0.0_f64;
        let mut last_changed_pixels = 0_u64;
        let mut last_changed_bounds: Option<ScreenRegion> = None;

        loop {
            let elapsed = started_at.elapsed().as_millis() as u64;
            if elapsed >= timeout_ms {
                break;
            }
            let remaining = timeout_ms - elapsed;
            tokio::time::sleep(Duration::from_millis(poll_interval_ms.min(remaining))).await;

            if !self.state.lock().unwrap().connected && self.sandbox.is_none() {
                return Err("Session disconnected while waiting for visual change.".into());
            }

            latest_frame = self.capture_raw_rgba().await?;
            let current_sample = extract_region_sample_from_rgba(&latest_frame, dw, dh, watch_region);
            frames_checked += 1;

            let diff_from_baseline =
                compare_frame_samples(&baseline_sample, &current_sample, &diff_opts);
            let diff_from_prev = compare_frame_samples(&prev_sample, &current_sample, &diff_opts);
            prev_sample = current_sample;

            if diff_from_baseline.changed_percent > peak_change_percent {
                peak_change_percent = diff_from_baseline.changed_percent;
            }
            last_change_percent = diff_from_baseline.changed_percent;
            last_changed_pixels = diff_from_baseline.changed_pixels;
            last_changed_bounds =
                offset_bounds_to_desktop(diff_from_baseline.changed_bounds, watch_region);

            if mode == VisualWaitMode::Change {
                if diff_from_baseline.significant {
                    changed = true;
                    status = "changed";
                    break;
                }
            } else if !changed {
                if diff_from_baseline.significant {
                    changed = true;
                    stable_since = Instant::now();
                }
            } else if diff_from_prev.significant {
                stable_since = Instant::now();
            } else if stable_since.elapsed().as_millis() as u64 >= settle_ms {
                settled = true;
                status = "settled";
                break;
            }
        }

        let screenshot_region = match screenshot_scope {
            crate::types::ScreenshotScope::Region => Some(watch_region),
            crate::types::ScreenshotScope::Full => None,
        };
        let default_mw = if screenshot_region.is_some() { None } else { Some(1280) };
        let screenshot = render_screenshot_from_rgba(
            &latest_frame,
            dw,
            dh,
            screenshot_region,
            with_grid,
            opts.max_width.or(default_mw),
            None,
        )?;

        Ok(VisualWaitResult {
            status,
            mode,
            changed,
            settled,
            elapsed_ms: started_at.elapsed().as_millis() as u64,
            frames_checked,
            peak_change_percent,
            last_change_percent,
            changed_pixels: last_changed_pixels,
            changed_bounds: last_changed_bounds,
            region: watch_region,
            desktop_width: dw,
            desktop_height: dh,
            screenshot,
        })
    }

    pub async fn execute_action_sequence(
        &self,
        steps: Vec<ActionSequenceStepInput>,
        source: ActionSource,
        pause_before_submit: bool,
        settle_ms: Option<u64>,
        checkpoint_with_grid: bool,
        checkpoint_region: Option<ScreenRegion>,
        checkpoint_region_name: Option<&str>,
        checkpoint_max_width: Option<u32>,
        use_mcp_approver: bool,
    ) -> Result<ActionSequenceResult, String> {
        if steps.is_empty() {
            return Err("Action sequence requires at least 1 step.".into());
        }
        if steps.len() > 8 {
            return Err("Action sequence supports at most 8 steps per call.".into());
        }

        let (dw, dh) = self.dimensions();
        let settle = settle_ms.unwrap_or(200).min(5_000);
        let resolved_cp_region = self.resolve_region(checkpoint_region, checkpoint_region_name)?;
        let cp_region = match resolved_cp_region {
            Some(r) => Some(normalize_region(
                PartialRegion {
                    x: r.x as f64,
                    y: r.y as f64,
                    width: r.width as f64,
                    height: r.height as f64,
                },
                dw,
                dh,
            )?),
            None => None,
        };

        let mut results = Vec::with_capacity(steps.len());
        let mut completed_steps = 0usize;
        let mut paused_before_submit = false;
        let mut failed = false;

        let mark_remaining_skipped = |results: &mut Vec<ActionSequenceStepResult>, from_idx: usize, reason: &str, all_steps: &[ActionSequenceStepInput]| {
            for (j, s) in all_steps.iter().enumerate().skip(from_idx) {
                results.push(ActionSequenceStepResult {
                    index: j,
                    requested_action: s.action.clone(),
                    status: SequenceStepStatus::Skipped,
                    label: format!("Skipped ({})", s.action),
                    duration_ms: 0,
                    note: Some(reason.to_string()),
                    error: None,
                });
            }
        };

        for (i, raw_step) in steps.iter().enumerate() {
            let requested_action = if raw_step.action.trim().is_empty() {
                raw_step.tool.clone().unwrap_or_default()
            } else {
                raw_step.action.clone()
            };
            let step_args_val = if let Some(ref map) = raw_step.args {
                serde_json::to_value(map).unwrap_or(serde_json::Value::Null)
            } else if let Some(ref map) = raw_step.arguments {
                serde_json::to_value(map).unwrap_or(serde_json::Value::Null)
            } else {
                serde_json::to_value(&raw_step.extra).unwrap_or(serde_json::Value::Null)
            };

            let step_start = Instant::now();
            let action = match parse_strict_sequence_action(&requested_action, &step_args_val, dw, dh) {
                Ok(a) => a,
                Err(msg) => {
                    failed = true;
                    results.push(ActionSequenceStepResult {
                        index: i,
                        requested_action: requested_action.clone(),
                        status: SequenceStepStatus::Error,
                        label: format!("Invalid step: {requested_action}"),
                        duration_ms: step_start.elapsed().as_millis() as u64,
                        note: None,
                        error: Some(msg),
                    });
                    mark_remaining_skipped(&mut results, i + 1, &format!("Stopped after error at step {}", i + 1), &steps);
                    break;
                }
            };

            let submit_kind = classify_submit_action(&action);
            if pause_before_submit
                && matches!(
                    submit_kind,
                    Some(crate::agent::tools::SubmitKind::KeySubmit | crate::agent::tools::SubmitKind::HotkeySubmit)
                )
            {
                paused_before_submit = true;
                results.push(ActionSequenceStepResult {
                    index: i,
                    requested_action,
                    status: SequenceStepStatus::PausedBeforeSubmit,
                    label: format_action_label(&action),
                    duration_ms: step_start.elapsed().as_millis() as u64,
                    note: Some("Paused before submit key so you can inspect the checkpoint screenshot first.".into()),
                    error: None,
                });
                mark_remaining_skipped(&mut results, i + 1, "Paused before submit for visual checkpoint", &steps);
                break;
            }

            let action_to_run = if pause_before_submit
                && submit_kind == Some(crate::agent::tools::SubmitKind::TypeSubmit)
            {
                match action {
                    DesktopAction::TypeText {
                        text,
                        newline_mode,
                        method,
                        restore_clipboard,
                        ..
                    } => DesktopAction::TypeText {
                        text,
                        submit: Some(false),
                        newline_mode,
                        method,
                        restore_clipboard,
                    },
                    other => other,
                }
            } else {
                action
            };

            if use_mcp_approver && self.needs_mcp_approval(Some(&action_to_run), true) {
                let mut act = McpActivityRecord {
                    id: format!("mcp-{}", random_hex(4)),
                    tool: "desktop_action_sequence".into(),
                    label: format!("Step {}: {}", i + 1, format_action_label(&action_to_run)),
                    args_summary: serde_json::to_string(&action_to_run)
                        .unwrap_or_default()
                        .chars()
                        .take(120)
                        .collect(),
                    status: McpActivityStatus::AwaitingApproval,
                    timestamp: Utc::now().to_rfc3339(),
                    duration_ms: None,
                    error: None,
                };
                let approved = self
                    .request_mcp_human_approval(&mut act, Some(&action_to_run))
                    .await;
                act.status = if approved {
                    McpActivityStatus::Completed
                } else {
                    McpActivityStatus::Denied
                };
                if !approved {
                    act.error = Some("Denied by human operator".into());
                }
                self.upsert_mcp_activity(act);
                if !approved {
                    failed = true;
                    results.push(ActionSequenceStepResult {
                        index: i,
                        requested_action,
                        status: SequenceStepStatus::Denied,
                        label: format_action_label(&action_to_run),
                        duration_ms: step_start.elapsed().as_millis() as u64,
                        note: None,
                        error: Some("Step denied by approval policy.".into()),
                    });
                    mark_remaining_skipped(&mut results, i + 1, &format!("Stopped after step {} was denied", i + 1), &steps);
                    break;
                }
            }

            match self.execute_action(action_to_run.clone(), source).await {
                Ok(label) => {
                    completed_steps += 1;
                    if pause_before_submit
                        && submit_kind == Some(crate::agent::tools::SubmitKind::TypeSubmit)
                    {
                        paused_before_submit = true;
                        results.push(ActionSequenceStepResult {
                            index: i,
                            requested_action,
                            status: SequenceStepStatus::PausedBeforeSubmit,
                            label,
                            duration_ms: step_start.elapsed().as_millis() as u64,
                            note: Some("Typed draft text without pressing Enter (pauseBeforeSubmit=true). Inspect the checkpoint screenshot before submitting.".into()),
                            error: None,
                        });
                        mark_remaining_skipped(&mut results, i + 1, "Paused before submit for visual checkpoint", &steps);
                        break;
                    }
                    results.push(ActionSequenceStepResult {
                        index: i,
                        requested_action,
                        status: SequenceStepStatus::Ok,
                        label,
                        duration_ms: step_start.elapsed().as_millis() as u64,
                        note: None,
                        error: None,
                    });
                    if i + 1 < steps.len() {
                        let delay_ms = raw_step.delay_after_ms.unwrap_or(120).min(5_000);
                        if delay_ms > 0 {
                            tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                        }
                    }
                }
                Err(msg) => {
                    failed = true;
                    results.push(ActionSequenceStepResult {
                        index: i,
                        requested_action,
                        status: SequenceStepStatus::Error,
                        label: format_action_label(&action_to_run),
                        duration_ms: step_start.elapsed().as_millis() as u64,
                        note: None,
                        error: Some(msg),
                    });
                    mark_remaining_skipped(&mut results, i + 1, &format!("Stopped after error at step {}", i + 1), &steps);
                    break;
                }
            }
        }

        if completed_steps > 0 && settle > 0 {
            tokio::time::sleep(Duration::from_millis(settle)).await;
        }

        let default_mw = if cp_region.is_some() { None } else { Some(1280) };
        let (checkpoint, checkpoint_error) = match self
            .capture_screenshot(
                checkpoint_with_grid,
                checkpoint_max_width.or(default_mw),
                cp_region,
                None,
                None,
            )
            .await
        {
            Ok(shot) => (Some(shot), None),
            Err(e) => (None, Some(e)),
        };

        let status = if failed {
            ActionSequenceStatus::Error
        } else if paused_before_submit {
            ActionSequenceStatus::PausedBeforeSubmit
        } else {
            ActionSequenceStatus::Completed
        };

        let status_label = match status {
            ActionSequenceStatus::Completed => "completed",
            ActionSequenceStatus::PausedBeforeSubmit => "paused_before_submit",
            ActionSequenceStatus::Error => "error",
        };
        let _ = self
            .record_timeline_snapshot(
                source,
                "sequence",
                &format!("Sequence ({completed_steps}/{} steps, {status_label})", steps.len()),
                true,
            )
            .await;

        Ok(ActionSequenceResult {
            ok: !failed,
            status,
            paused_before_submit,
            completed_steps,
            total_steps: steps.len(),
            steps: results,
            checkpoint,
            checkpoint_error,
        })
    }

    pub async fn execute_action(
        &self,
        action: DesktopAction,
        source: ActionSource,
    ) -> Result<String, String> {
        let now_iso = Utc::now().to_rfc3339();
        let (dw, dh) = {
            let mut st = self.state.lock().unwrap();
            st.last_activity_at = now_iso.clone();
            (st.width, st.height)
        };
        let label = format_action_label(&action);

        if source != ActionSource::Human {
            let latest_host = CONFIG_STORE
                .get_host(&self.host.id)
                .unwrap_or_else(|| self.host.clone());
            if let Some(violation) = check_action_guardrails(&action, latest_host.guardrails.as_ref()) {
                self.broadcast_event(SessionStreamEvent::AgentHud {
                    text: violation.clone(),
                    kind: "warning".into(),
                    timestamp: Utc::now().timestamp_millis(),
                });
                return Err(violation);
            }
        }

        let clamp_x = |n: i32| n.clamp(0, dw as i32 - 1);
        let clamp_y = |n: i32| n.clamp(0, dh as i32 - 1);

        match &action {
            DesktopAction::MoveMouse { x, y } => {
                let cx = clamp_x(*x);
                let cy = clamp_y(*y);
                {
                    let mut st = self.state.lock().unwrap();
                    st.last_mouse_x = cx;
                    st.last_mouse_y = cy;
                }
                self.broadcast_cursor(cx, cy, "move", &label);
                self.forward_raw_to_target(&encode_instruction_owned(
                    "mouse",
                    [cx.to_string(), cy.to_string(), "0".to_string()],
                ));
            }
            DesktopAction::Click { x, y, button } => {
                let cx = clamp_x(*x);
                let cy = clamp_y(*y);
                let mask = match button {
                    Some(MouseButton::Right) => 4,
                    Some(MouseButton::Middle) => 2,
                    _ => 1,
                };
                {
                    let mut st = self.state.lock().unwrap();
                    st.last_mouse_x = cx;
                    st.last_mouse_y = cy;
                }
                self.broadcast_cursor(
                    cx,
                    cy,
                    if mask == 4 { "right_click" } else { "click" },
                    &label,
                );
                self.forward_raw_to_target(&encode_instruction_owned(
                    "mouse",
                    [cx.to_string(), cy.to_string(), "0".to_string()],
                ));
                tokio::time::sleep(Duration::from_millis(30)).await;
                self.forward_raw_to_target(&encode_instruction_owned(
                    "mouse",
                    [cx.to_string(), cy.to_string(), mask.to_string()],
                ));
                tokio::time::sleep(Duration::from_millis(45)).await;
                self.forward_raw_to_target(&encode_instruction_owned(
                    "mouse",
                    [cx.to_string(), cy.to_string(), "0".to_string()],
                ));
            }
            DesktopAction::DoubleClick { x, y } => {
                let cx = clamp_x(*x);
                let cy = clamp_y(*y);
                {
                    let mut st = self.state.lock().unwrap();
                    st.last_mouse_x = cx;
                    st.last_mouse_y = cy;
                }
                self.broadcast_cursor(cx, cy, "double_click", &label);
                self.forward_raw_to_target(&encode_instruction_owned(
                    "mouse",
                    [cx.to_string(), cy.to_string(), "0".to_string()],
                ));
                tokio::time::sleep(Duration::from_millis(25)).await;
                self.forward_raw_to_target(&encode_instruction_owned(
                    "mouse",
                    [cx.to_string(), cy.to_string(), "1".to_string()],
                ));
                tokio::time::sleep(Duration::from_millis(35)).await;
                self.forward_raw_to_target(&encode_instruction_owned(
                    "mouse",
                    [cx.to_string(), cy.to_string(), "0".to_string()],
                ));
                tokio::time::sleep(Duration::from_millis(75)).await;
                self.forward_raw_to_target(&encode_instruction_owned(
                    "mouse",
                    [cx.to_string(), cy.to_string(), "1".to_string()],
                ));
                tokio::time::sleep(Duration::from_millis(35)).await;
                self.forward_raw_to_target(&encode_instruction_owned(
                    "mouse",
                    [cx.to_string(), cy.to_string(), "0".to_string()],
                ));
            }
            DesktopAction::RightClick { x, y } => {
                let cx = clamp_x(*x);
                let cy = clamp_y(*y);
                {
                    let mut st = self.state.lock().unwrap();
                    st.last_mouse_x = cx;
                    st.last_mouse_y = cy;
                }
                self.broadcast_cursor(cx, cy, "right_click", &label);
                self.forward_raw_to_target(&encode_instruction_owned(
                    "mouse",
                    [cx.to_string(), cy.to_string(), "0".to_string()],
                ));
                tokio::time::sleep(Duration::from_millis(25)).await;
                self.forward_raw_to_target(&encode_instruction_owned(
                    "mouse",
                    [cx.to_string(), cy.to_string(), "4".to_string()],
                ));
                tokio::time::sleep(Duration::from_millis(45)).await;
                self.forward_raw_to_target(&encode_instruction_owned(
                    "mouse",
                    [cx.to_string(), cy.to_string(), "0".to_string()],
                ));
            }
            DesktopAction::Drag {
                from_x,
                from_y,
                to_x,
                to_y,
            } => {
                let fx = clamp_x(*from_x);
                let fy = clamp_y(*from_y);
                let tx = clamp_x(*to_x);
                let ty = clamp_y(*to_y);
                self.broadcast_event(SessionStreamEvent::AgentCursor {
                    x: tx,
                    y: ty,
                    action: "drag".into(),
                    label: Some(label.clone()),
                    from_x: Some(fx),
                    from_y: Some(fy),
                    timestamp: Utc::now().timestamp_millis(),
                });
                self.forward_raw_to_target(&encode_instruction_owned(
                    "mouse",
                    [fx.to_string(), fy.to_string(), "0".to_string()],
                ));
                tokio::time::sleep(Duration::from_millis(30)).await;
                self.forward_raw_to_target(&encode_instruction_owned(
                    "mouse",
                    [fx.to_string(), fy.to_string(), "1".to_string()],
                ));
                for i in 1..=10 {
                    let ix = fx + ((tx - fx) * i) / 10;
                    let iy = fy + ((ty - fy) * i) / 10;
                    self.forward_raw_to_target(&encode_instruction_owned(
                        "mouse",
                        [ix.to_string(), iy.to_string(), "1".to_string()],
                    ));
                    tokio::time::sleep(Duration::from_millis(18)).await;
                }
                self.forward_raw_to_target(&encode_instruction_owned(
                    "mouse",
                    [tx.to_string(), ty.to_string(), "0".to_string()],
                ));
                let mut st = self.state.lock().unwrap();
                st.last_mouse_x = tx;
                st.last_mouse_y = ty;
            }
            DesktopAction::Scroll { x, y, delta_y } => {
                let cx = clamp_x(*x);
                let cy = clamp_y(*y);
                let mask = if *delta_y < 0 { "8" } else { "16" };
                let raw_ticks = (delta_y.abs() as f64 / 100.0).round() as u32;
                let ticks = if raw_ticks == 0 { 3 } else { raw_ticks }.clamp(1, 10);
                self.broadcast_cursor(cx, cy, "scroll", &label);
                for _ in 0..ticks {
                    self.forward_raw_to_target(&encode_instruction_owned(
                        "mouse",
                        [cx.to_string(), cy.to_string(), mask.to_string()],
                    ));
                    tokio::time::sleep(Duration::from_millis(25)).await;
                    self.forward_raw_to_target(&encode_instruction_owned(
                        "mouse",
                        [cx.to_string(), cy.to_string(), "0".to_string()],
                    ));
                    tokio::time::sleep(Duration::from_millis(25)).await;
                }
            }
            DesktopAction::TypeText {
                text,
                submit,
                newline_mode,
                method,
                restore_clipboard,
            } => {
                if *method == Some(TypeMethod::Paste) {
                    let prev_clip = self.clipboard_text();
                    self.broadcast_event(SessionStreamEvent::AgentHud {
                        text: format!(
                            "Paste ({} chars){}",
                            text.chars().count(),
                            if submit.unwrap_or(false) { " + Enter" } else { "" }
                        ),
                        kind: "type".into(),
                        timestamp: Utc::now().timestamp_millis(),
                    });
                    self.set_clipboard(text);
                    tokio::time::sleep(Duration::from_millis(90)).await;
                    for ev in hotkey_to_key_events(&["ctrl", "v"]) {
                        self.forward_raw_to_target(&encode_instruction_owned(
                            "key",
                            [ev.keysym.to_string(), ev.pressed.to_string()],
                        ));
                        tokio::time::sleep(Duration::from_millis(25)).await;
                    }
                    if submit.unwrap_or(false) {
                        tokio::time::sleep(Duration::from_millis(70)).await;
                        self.forward_raw_to_target(&encode_instruction_owned(
                            "key",
                            [keysym::ENTER.to_string(), "1".to_string()],
                        ));
                        tokio::time::sleep(Duration::from_millis(25)).await;
                        self.forward_raw_to_target(&encode_instruction_owned(
                            "key",
                            [keysym::ENTER.to_string(), "0".to_string()],
                        ));
                    }
                    if restore_clipboard.unwrap_or(false) {
                        tokio::time::sleep(Duration::from_millis(160)).await;
                        self.set_clipboard(&prev_clip);
                    }
                } else {
                    let preview = text.replace("\r\n", "↵").replace('\n', "↵");
                    let short: String = preview.chars().take(48).collect();
                    let ellipsis = if preview.chars().count() > 48 { "…" } else { "" };
                    self.broadcast_event(SessionStreamEvent::AgentHud {
                        text: format!("Type: {short}{ellipsis}"),
                        kind: "type".into(),
                        timestamp: Utc::now().timestamp_millis(),
                    });
                    let events = text_to_key_events(text, newline_mode.unwrap_or(NewlineMode::ShiftEnter));
                    for ev in events {
                        self.forward_raw_to_target(&encode_instruction_owned(
                            "key",
                            [ev.keysym.to_string(), ev.pressed.to_string()],
                        ));
                        let delay = if ev.keysym == keysym::ENTER { 20 } else { 10 };
                        tokio::time::sleep(Duration::from_millis(delay)).await;
                    }
                    if submit.unwrap_or(false) {
                        self.forward_raw_to_target(&encode_instruction_owned(
                            "key",
                            [keysym::ENTER.to_string(), "1".to_string()],
                        ));
                        tokio::time::sleep(Duration::from_millis(25)).await;
                        self.forward_raw_to_target(&encode_instruction_owned(
                            "key",
                            [keysym::ENTER.to_string(), "0".to_string()],
                        ));
                    }
                }
            }
            DesktopAction::PressKey { key } => {
                let ks = resolve_keysym(key)
                    .ok_or_else(|| format!("Unknown key name: \"{key}\""))?;
                self.broadcast_event(SessionStreamEvent::AgentHud {
                    text: format!("Key: {key}"),
                    kind: "key".into(),
                    timestamp: Utc::now().timestamp_millis(),
                });
                self.forward_raw_to_target(&encode_instruction_owned(
                    "key",
                    [ks.to_string(), "1".to_string()],
                ));
                tokio::time::sleep(Duration::from_millis(35)).await;
                self.forward_raw_to_target(&encode_instruction_owned(
                    "key",
                    [ks.to_string(), "0".to_string()],
                ));
            }
            DesktopAction::Hotkey { keys } => {
                let events = hotkey_to_key_events(keys);
                if events.is_empty() {
                    return Err(format!("No valid keys in hotkey: {}", keys.join("+")));
                }
                self.broadcast_event(SessionStreamEvent::AgentHud {
                    text: format!("Hotkey: {}", keys.join(" + ")),
                    kind: "key".into(),
                    timestamp: Utc::now().timestamp_millis(),
                });
                for ev in events {
                    self.forward_raw_to_target(&encode_instruction_owned(
                        "key",
                        [ev.keysym.to_string(), ev.pressed.to_string()],
                    ));
                    tokio::time::sleep(Duration::from_millis(30)).await;
                }
            }
            DesktopAction::ClipboardSet { text } => {
                self.set_clipboard(text);
                self.broadcast_event(SessionStreamEvent::AgentHud {
                    text: format!("Clipboard synced ({} chars)", text.chars().count()),
                    kind: "info".into(),
                    timestamp: Utc::now().timestamp_millis(),
                });
            }
            DesktopAction::Wait { ms } => {
                let dur = (*ms).clamp(100, 10_000);
                tokio::time::sleep(Duration::from_millis(dur)).await;
            }
            DesktopAction::Screenshot | DesktopAction::Finish { .. } => {}
        }

        if !matches!(action, DesktopAction::Screenshot | DesktopAction::Finish { .. }) {
            let record = RecordedAction {
                id: format!("act-{}", random_hex(4)),
                timestamp: Utc::now().to_rfc3339(),
                source,
                action: action.clone(),
                label: label.clone(),
            };
            {
                let mut st = self.state.lock().unwrap();
                st.recorded_actions.push(record.clone());
                if st.recorded_actions.len() > 500 {
                    let drain = st.recorded_actions.len() - 500;
                    st.recorded_actions.drain(0..drain);
                }
            }
            self.broadcast_event(SessionStreamEvent::RecordedAction { record });
            if !matches!(action, DesktopAction::Wait { .. } | DesktopAction::MoveMouse { .. }) {
                let action_type = serde_json::to_value(&action)
                    .ok()
                    .and_then(|v| v.get("type").and_then(|t| t.as_str()).map(String::from))
                    .unwrap_or_else(|| "action".into());
                let _ = self
                    .record_timeline_snapshot(source, &action_type, &label, false)
                    .await;
            }
        }

        Ok(label)
    }

    // ==================== Live MCP Feed & Co-Pilot Approval Gate ====================

    fn upsert_mcp_activity(&self, activity: McpActivityRecord) {
        {
            let mut st = self.state.lock().unwrap();
            if let Some(existing) = st.mcp_activities.iter_mut().find(|a| a.id == activity.id) {
                *existing = activity.clone();
            } else {
                st.mcp_activities.push(activity.clone());
                if st.mcp_activities.len() > 100 {
                    let drain = st.mcp_activities.len() - 100;
                    st.mcp_activities.drain(0..drain);
                }
            }
        }
        self.broadcast_event(SessionStreamEvent::McpActivity { activity });
    }

    pub fn resolve_mcp_approval(&self, activity_id: &str, approved: bool) -> bool {
        if let Some(tx) = self.pending_mcp_approvals.lock().unwrap().remove(activity_id) {
            let _ = tx.send(approved);
            true
        } else {
            false
        }
    }

    async fn request_mcp_human_approval(
        &self,
        activity: &mut McpActivityRecord,
        action: Option<&DesktopAction>,
    ) -> bool {
        activity.status = McpActivityStatus::AwaitingApproval;
        self.upsert_mcp_activity(activity.clone());

        if let Some(
            DesktopAction::Click { x, y, .. }
            | DesktopAction::DoubleClick { x, y }
            | DesktopAction::RightClick { x, y }
            | DesktopAction::MoveMouse { x, y }
            | DesktopAction::Scroll { x, y, .. },
        ) = action
        {
            self.broadcast_cursor(*x, *y, "preview", &format!("Approve MCP: {}", activity.label));
        }

        self.broadcast_event(SessionStreamEvent::AgentHud {
            text: format!("MCP approval needed: {}", activity.label),
            kind: "warning".into(),
            timestamp: Utc::now().timestamp_millis(),
        });

        let (tx, rx) = oneshot::channel();
        self.pending_mcp_approvals
            .lock()
            .unwrap()
            .insert(activity.id.clone(), tx);

        match tokio::time::timeout(Duration::from_secs(300), rx).await {
            Ok(Ok(approved)) => approved,
            _ => {
                self.pending_mcp_approvals
                    .lock()
                    .unwrap()
                    .remove(&activity.id);
                false
            }
        }
    }

    pub fn needs_mcp_approval(&self, action: Option<&DesktopAction>, is_mutating: bool) -> bool {
        if !is_mutating {
            return false;
        }
        let mode = self.state.lock().unwrap().mcp_approval_mode;
        match mode {
            McpApprovalMode::Auto => false,
            McpApprovalMode::ConfirmAll => true,
            McpApprovalMode::ConfirmSubmit => {
                action.and_then(classify_submit_action).is_some()
            }
        }
    }

    pub async fn track_mcp_call<T, F, Fut>(
        &self,
        tool: &str,
        label: &str,
        args_summary: &str,
        action: Option<&DesktopAction>,
        mutating: bool,
        run: F,
    ) -> Result<T, String>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = Result<T, String>>,
    {
        let started = Instant::now();
        let mut activity = McpActivityRecord {
            id: format!("mcp-{}", random_hex(4)),
            tool: tool.to_string(),
            label: label.to_string(),
            args_summary: args_summary.to_string(),
            status: McpActivityStatus::Running,
            timestamp: Utc::now().to_rfc3339(),
            duration_ms: None,
            error: None,
        };

        if self.needs_mcp_approval(action, mutating) {
            let approved = self.request_mcp_human_approval(&mut activity, action).await;
            if !approved {
                activity.status = McpActivityStatus::Denied;
                activity.duration_ms = Some(started.elapsed().as_millis() as u64);
                let err = "Denied by human operator in AgentGuac MCP Co-Pilot gate.".to_string();
                activity.error = Some(err.clone());
                self.upsert_mcp_activity(activity);
                return Err(err);
            }
            activity.status = McpActivityStatus::Running;
        }

        self.upsert_mcp_activity(activity.clone());
        match run().await {
            Ok(val) => {
                activity.status = McpActivityStatus::Completed;
                activity.duration_ms = Some(started.elapsed().as_millis() as u64);
                self.upsert_mcp_activity(activity);
                Ok(val)
            }
            Err(err) => {
                activity.status = McpActivityStatus::Error;
                activity.duration_ms = Some(started.elapsed().as_millis() as u64);
                activity.error = Some(err.clone());
                self.upsert_mcp_activity(activity);
                Err(err)
            }
        }
    }

    // ==================== Session DVR / Visual Timeline ====================

    pub async fn record_timeline_snapshot(
        &self,
        source: ActionSource,
        action_type: &str,
        label: &str,
        force: bool,
    ) -> Option<TimelineFrame> {
        if self.disposed.load(Ordering::Relaxed) {
            return None;
        }
        {
            let mut st = self.state.lock().unwrap();
            let now = Instant::now();
            if !force
                && let Some(prev) = st.last_timeline_capture_at
                    && now.duration_since(prev).as_millis() < 1200 {
                        return None;
                    }
            st.last_timeline_capture_at = Some(now);
        }

        let frame_rgba = self.capture_raw_rgba().await.ok()?;
        let jpeg = encode_rgba_as_jpeg_thumbnail(&frame_rgba, 440, 68).ok()?;
        let frame = TimelineFrame {
            id: format!("dvr-{}", random_hex(4)),
            timestamp: Utc::now().to_rfc3339(),
            source,
            action_type: action_type.to_string(),
            label: label.to_string(),
            thumbnail_data_url: format!("data:image/jpeg;base64,{}", STANDARD.encode(jpeg)),
        };

        {
            let mut st = self.state.lock().unwrap();
            st.timeline_frames.push(frame.clone());
            if st.timeline_frames.len() > MAX_TIMELINE_FRAMES {
                let drain = st.timeline_frames.len() - MAX_TIMELINE_FRAMES;
                st.timeline_frames.drain(0..drain);
            }
        }
        self.broadcast_event(SessionStreamEvent::TimelineFrame {
            frame: frame.clone(),
        });
        self.broadcast_event(SessionStreamEvent::SessionUpdate {
            session: self.get_info(),
        });
        Some(frame)
    }

    pub fn clear_timeline(&self) {
        self.state.lock().unwrap().timeline_frames.clear();
        self.broadcast_event(SessionStreamEvent::SessionUpdate {
            session: self.get_info(),
        });
    }

    // ==================== Drag-and-Drop File Transfer ====================

    pub fn get_transfers_dir(&self) -> PathBuf {
        CONFIG_STORE.get_transfers_dir(&self.host.id)
    }

    pub fn save_transferred_file(
        &self,
        raw_filename: &str,
        content: &[u8],
    ) -> Result<TransferredFileInfo, String> {
        if content.len() > MAX_TRANSFER_BYTES {
            return Err(format!(
                "File exceeds maximum transfer size of {} MB.",
                MAX_TRANSFER_BYTES / (1024 * 1024)
            ));
        }
        let file_name_part = std::path::Path::new(raw_filename)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("");
        let clean: String = file_name_part
            .chars()
            .map(|c| {
                if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
                    || (c as u32) < 0x20
                {
                    '_'
                } else {
                    c
                }
            })
            .collect::<String>()
            .trim()
            .to_string();

        if clean.is_empty() || clean == "." || clean == ".." {
            return Err("Invalid filename.".into());
        }

        let dir = self.get_transfers_dir();
        let target_path = dir.join(&clean);
        fs::write(&target_path, content).map_err(|e| format!("Failed writing file: {e}"))?;
        let meta = fs::metadata(&target_path).map_err(|e| format!("Stat failed: {e}"))?;
        let modified: chrono::DateTime<Utc> = meta
            .modified()
            .unwrap_or_else(|_| std::time::SystemTime::now())
            .into();

        let info = TransferredFileInfo {
            name: clean.clone(),
            size: meta.len(),
            updated_at: modified.to_rfc3339(),
            path: target_path.to_string_lossy().to_string(),
        };
        self.broadcast_event(SessionStreamEvent::FileTransferred { file: info.clone() });
        self.broadcast_event(SessionStreamEvent::AgentHud {
            text: format!(
                "File transferred: {} ({} KB)",
                clean,
                (meta.len() / 1024).max(1)
            ),
            kind: "info".into(),
            timestamp: Utc::now().timestamp_millis(),
        });
        Ok(info)
    }

    pub fn list_transferred_files(&self) -> Vec<TransferredFileInfo> {
        let dir = self.get_transfers_dir();
        let Ok(entries) = fs::read_dir(&dir) else {
            return vec![];
        };
        let mut out = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file()
                && let Ok(meta) = fs::metadata(&path) {
                    let modified: chrono::DateTime<Utc> = meta
                        .modified()
                        .unwrap_or_else(|_| std::time::SystemTime::now())
                        .into();
                    out.push(TransferredFileInfo {
                        name: entry.file_name().to_string_lossy().to_string(),
                        size: meta.len(),
                        updated_at: modified.to_rfc3339(),
                        path: path.to_string_lossy().to_string(),
                    });
                }
        }
        out.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
        out
    }

    pub fn get_transferred_file_path(&self, raw_filename: &str) -> Option<PathBuf> {
        let base = std::path::Path::new(raw_filename)
            .file_name()
            .and_then(|s| s.to_str())?;
        if base.is_empty() || base != raw_filename || base == "." || base == ".." {
            return None;
        }
        let full = self.get_transfers_dir().join(base);
        if full.is_file() {
            Some(full)
        } else {
            None
        }
    }

    pub fn set_clipboard(&self, text: &str) {
        self.state.lock().unwrap().clipboard_text = text.to_string();
        if let Some(ref sb) = self.sandbox {
            let mut guard = sb.lock().unwrap();
            guard.receive_from_client(&encode_instruction_owned("clipboard", ["900", "text/plain"]));
            guard.receive_from_client(&encode_instruction_owned(
                "blob",
                ["900", &STANDARD.encode(text.as_bytes())],
            ));
            guard.receive_from_client(&encode_instruction_owned("end", ["900"]));
        } else if let Some(ref handle) = *self.transport_handle.lock().unwrap() {
            handle.send_clipboard(text);
        }
        self.broadcast_event(SessionStreamEvent::ClipboardUpdate {
            text: text.to_string(),
        });
    }

    fn broadcast_cursor(&self, x: i32, y: i32, action: &str, label: &str) {
        self.broadcast_event(SessionStreamEvent::AgentCursor {
            x,
            y,
            action: action.to_string(),
            label: Some(label.to_string()),
            from_x: None,
            from_y: None,
            timestamp: Utc::now().timestamp_millis(),
        });
    }

    pub fn dispose(&self) {
        self.disposed.store(true, Ordering::SeqCst);
        for (_, tx) in self.pending_screenshots.lock().unwrap().drain() {
            let _ = tx.send(Err("Session disposed".into()));
        }
        for (_, tx) in self.pending_mcp_approvals.lock().unwrap().drain() {
            let _ = tx.send(false);
        }
        self.framebuffer.lock().unwrap().dispose();
        if let Some(ref sb) = self.sandbox {
            sb.lock().unwrap().close();
        }
        if let Some(handle) = self.transport_handle.lock().unwrap().take() {
            handle.close();
        }
        *self.browser_guac_tx.lock().unwrap() = None;
        self.state.lock().unwrap().connected = false;
    }
}

pub struct GuacTunnelDropGuard {
    session: std::sync::Weak<GuacSession>,
}

impl Drop for GuacTunnelDropGuard {
    fn drop(&mut self) {
        if let Some(sess) = self.session.upgrade() {
            sess.browser_attached_count.fetch_sub(1, Ordering::Relaxed);
            *sess.browser_guac_tx.lock().unwrap() = None;
            sess.broadcast_event(SessionStreamEvent::SessionUpdate {
                session: sess.get_info(),
            });
        }
    }
}

pub fn format_action_label(action: &DesktopAction) -> String {
    match action {
        DesktopAction::Click { x, y, button } => {
            let verb = if *button == Some(MouseButton::Right) {
                "Right-click"
            } else {
                "Click"
            };
            format!("{verb} ({x}, {y})")
        }
        DesktopAction::DoubleClick { x, y } => format!("Double-click ({x}, {y})"),
        DesktopAction::RightClick { x, y } => format!("Right-click ({x}, {y})"),
        DesktopAction::MoveMouse { x, y } => format!("Move cursor ({x}, {y})"),
        DesktopAction::Drag {
            from_x,
            from_y,
            to_x,
            to_y,
        } => format!("Drag ({from_x}, {from_y}) -> ({to_x}, {to_y})"),
        DesktopAction::Scroll { x, y, delta_y } => format!(
            "Scroll {} at ({x}, {y})",
            if *delta_y < 0 { "up" } else { "down" }
        ),
        DesktopAction::TypeText {
            text,
            submit,
            method,
            ..
        } => {
            let preview = text.replace("\r\n", "↵").replace('\n', "↵");
            let verb = if *method == Some(TypeMethod::Paste) {
                "Paste"
            } else {
                "Type"
            };
            let short: String = preview.chars().take(32).collect();
            let ell = if preview.chars().count() > 32 { "…" } else { "" };
            let ent = if submit.unwrap_or(false) { " + Enter" } else { "" };
            format!("{verb} \"{short}{ell}\"{ent}")
        }
        DesktopAction::PressKey { key } => format!("Press {key}"),
        DesktopAction::Hotkey { keys } => format!("Hotkey {}", keys.join(" + ")),
        DesktopAction::ClipboardSet { text } => format!("Set clipboard ({} chars)", text.chars().count()),
        DesktopAction::Wait { ms } => format!("Wait {ms}ms"),
        DesktopAction::Screenshot => "Inspect screen".into(),
        DesktopAction::Finish { summary, .. } => {
            let short: String = summary.chars().take(60).collect();
            format!("Done: {short}")
        }
    }
}

pub struct SessionManager {
    sessions: RwLock<HashMap<String, Arc<GuacSession>>>,
    latest_session_id: RwLock<Option<String>>,
}

impl Default for SessionManager {
    fn default() -> Self {
        Self::new()
    }
}

impl SessionManager {
    pub fn new() -> Self {
        Self {
            sessions: RwLock::new(HashMap::new()),
            latest_session_id: RwLock::new(None),
        }
    }

    pub fn create_session(
        &self,
        host_id: &str,
        width: Option<u32>,
        height: Option<u32>,
    ) -> Result<Arc<GuacSession>, String> {
        let host = CONFIG_STORE
            .get_host(host_id)
            .ok_or_else(|| format!("Host not found: {host_id}"))?;
        let session = GuacSession::new(host, width, height);
        let id = session.id.clone();
        self.sessions
            .write()
            .unwrap()
            .insert(id.clone(), session.clone());
        *self.latest_session_id.write().unwrap() = Some(id);
        Ok(session)
    }

    pub fn get_session(&self, id: &str) -> Option<Arc<GuacSession>> {
        self.sessions.read().unwrap().get(id).cloned()
    }

    pub fn get_active_session(&self) -> Option<Arc<GuacSession>> {
        let map = self.sessions.read().unwrap();
        if let Some(ref latest) = *self.latest_session_id.read().unwrap()
            && let Some(s) = map.get(latest) {
                return Some(s.clone());
            }
        map.values().next().cloned()
    }

    pub fn list_sessions(&self) -> Vec<SessionInfo> {
        let mut list: Vec<SessionInfo> = self
            .sessions
            .read()
            .unwrap()
            .values()
            .map(|s| s.get_info())
            .collect();
        list.sort_by(|a, b| a.created_at.cmp(&b.created_at));
        list
    }

    pub fn delete_session(&self, id: &str) -> bool {
        let removed = self.sessions.write().unwrap().remove(id);
        if let Some(sess) = removed {
            sess.dispose();
            let mut latest = self.latest_session_id.write().unwrap();
            if latest.as_deref() == Some(id) {
                *latest = self
                    .sessions
                    .read()
                    .unwrap()
                    .keys()
                    .next()
                    .cloned();
            }
            true
        } else {
            false
        }
    }
}

pub static SESSION_MANAGER: LazyLock<SessionManager> = LazyLock::new(SessionManager::new);
