use crate::theme::{
    ProvidersSubTab, ScaleMode, SidebarTab, data_url_to_render_image, keystroke_to_x11_keysym,
    rgba_to_render_image,
};
use agentguac_core::agent::providers::anthropic::{self, DiscoveredModel};
use agentguac_core::agent::providers::harness::{self, DiscoveredHarness};
use agentguac_core::agent::providers::ollama::{self, OllamaDiscoveryResult};
use agentguac_core::agent::providers::openai_sub::{self, DeviceCodeResponse, OAuthFlowStatus};
use agentguac_core::agent::runner::{AGENT_RUNNER, StartAgentRunInput};
use agentguac_core::guac::bridge::{GuacdProbeResult, probe_guacd};
use agentguac_core::guac::keysyms::{hotkey_to_key_events, keysym, resolve_keysym};
use agentguac_core::guac::session_manager::{GuacSession, SESSION_MANAGER};
use agentguac_core::store::config::{CONFIG_STORE, UpsertHostInput, normalize_ollama_base_url};
use agentguac_core::types::{
    ActionSource, AgentRunState, AutonomyMode, DesktopAction, HarnessMode, HarnessPreset,
    HostProtocol, HostPublicConfig, McpActivityRecord, NewlineMode, OpenAISubMode, ProtectedZone,
    ProviderId, RdpSecurity, RecordedAction, ResizeMethod, SanitizedConfig, SavedRegion,
    SessionInfo, SessionStreamEvent, TimelineFrame, TransferredFileInfo, TypeMethod,
};
use gpui::{
    App, AppContext as _, Bounds, Context, Entity, FocusHandle, KeyDownEvent, KeyUpEvent,
    Modifiers, ModifiersChangedEvent, MouseButton, Pixels, RenderImage, Window,
};
use gpui_component::input::InputState;
use gpui_component::resizable::ResizableState;
use serde_json::json;
use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::broadcast;

#[derive(Debug, Clone)]
pub struct CursorOverlay {
    pub x: i32,
    pub y: i32,
    pub action: String,
    pub label: String,
    pub from_x: Option<i32>,
    pub from_y: Option<i32>,
    pub expires_at: Instant,
}

#[derive(Debug, Clone)]
pub struct HudToast {
    pub text: String,
    pub kind: String,
    pub expires_at: Instant,
}

pub struct HostModalInputs {
    pub name: Entity<InputState>,
    pub hostname: Entity<InputState>,
    pub port: Entity<InputState>,
    pub username: Entity<InputState>,
    pub password: Entity<InputState>,
    pub domain: Entity<InputState>,
    pub width: Entity<InputState>,
    pub height: Entity<InputState>,
    pub dpi: Entity<InputState>,
    pub guacd_host: Entity<InputState>,
    pub guacd_port: Entity<InputState>,
}

pub struct ControlInputs {
    pub type_text: Entity<InputState>,
    pub region_name: Entity<InputState>,
    pub region_x: Entity<InputState>,
    pub region_y: Entity<InputState>,
    pub region_w: Entity<InputState>,
    pub region_h: Entity<InputState>,
    pub zone_name: Entity<InputState>,
    pub zone_x: Entity<InputState>,
    pub zone_y: Entity<InputState>,
    pub zone_w: Entity<InputState>,
    pub zone_h: Entity<InputState>,
    pub blocked_hotkey: Entity<InputState>,
}

pub struct ProviderInputs {
    pub anthropic_key: Entity<InputState>,
    pub anthropic_base_url: Entity<InputState>,
    pub anthropic_model: Entity<InputState>,
    pub anthropic_max_tokens: Entity<InputState>,
    pub anthropic_thinking: Entity<InputState>,

    pub openai_model: Entity<InputState>,
    pub openai_api_key: Entity<InputState>,
    pub openai_base_url: Entity<InputState>,
    pub openai_codex_base_url: Entity<InputState>,

    pub harness_binary: Entity<InputState>,
    pub harness_model: Entity<InputState>,
    pub harness_extra_args: Entity<InputState>,
    pub harness_custom_mins: Entity<InputState>,

    pub ollama_base_url: Entity<InputState>,
    pub ollama_model: Entity<InputState>,
    pub ollama_num_ctx: Entity<InputState>,
    pub ollama_keep_alive: Entity<InputState>,
    pub ollama_pull_model: Entity<InputState>,

    pub guacd_host: Entity<InputState>,
    pub guacd_port: Entity<InputState>,
}

pub struct AgentGuacWorkbench {
    pub tokio_rt: Arc<tokio::runtime::Runtime>,
    pub server_port: u16,

    // Cached snapshots
    pub hosts: Vec<HostPublicConfig>,
    pub sessions: Vec<SessionInfo>,
    pub sanitized_config: SanitizedConfig,
    pub active_session_id: Option<String>,
    pub active_session: Option<Arc<GuacSession>>,
    pub active_run: Option<AgentRunState>,
    pub run_history: Vec<AgentRunState>,
    pub mcp_activities: Vec<McpActivityRecord>,
    pub timeline_frames: Vec<TimelineFrame>,
    pub transferred_files: Vec<TransferredFileInfo>,
    pub recorded_actions: Vec<RecordedAction>,

    // Live framebuffer GPU image
    pub current_render_image: Option<Arc<RenderImage>>,
    pub current_frame_seq: u64,
    pub viewport_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub viewport_focus: FocusHandle,
    pub pressed_mouse_mask: u8,
    pub held_modifier_syms: HashSet<u32>,
    pub prev_mods: Modifiers,

    // View controls
    pub scale_mode: ScaleMode,
    pub show_grid: bool,
    pub show_sidebar: bool,
    pub sidebar_tab: SidebarTab,
    pub providers_subtab: ProvidersSubTab,
    pub sidebar_resizable: Entity<ResizableState>,
    pub clipboard_popover_open: bool,
    pub display_popover_open: bool,
    pub host_switcher_open: bool,

    // Host modal state
    pub host_modal_open: bool,
    pub host_modal_edit_id: Option<String>,
    pub host_modal_protocol: HostProtocol,
    pub host_modal_security: RdpSecurity,
    pub host_modal_resize_method: ResizeMethod,
    pub host_modal_ignore_cert: bool,
    pub host_modal_wallpaper: bool,
    pub host_modal_font_smoothing: bool,
    pub host_modal_audio: bool,
    pub host_modal_inputs: HostModalInputs,

    // Topbar inputs
    pub clipboard_input: Entity<InputState>,
    pub resize_w_input: Entity<InputState>,
    pub resize_h_input: Entity<InputState>,

    // Overlays
    pub agent_cursor: Option<CursorOverlay>,
    pub hud_toast: Option<HudToast>,

    // Agent tab state
    pub agent_goal_input: Entity<InputState>,
    pub agent_autonomy_mode: AutonomyMode,
    pub agent_max_steps: u32,
    pub agent_grid_overlay: bool,

    // DVR state
    pub dvr_selected_index: Option<usize>,
    pub dvr_playing: bool,
    pub dvr_last_tick: Instant,
    pub dvr_preview_id: Option<String>,
    pub dvr_preview_image: Option<Arc<RenderImage>>,

    // Controls tab state
    pub control_submit_enter: bool,
    pub control_restore_clipboard: bool,
    pub control_inputs: ControlInputs,

    // Providers tab & telemetry state
    pub provider_inputs: ProviderInputs,
    pub openai_mode_draft: OpenAISubMode,
    pub harness_preset_draft: HarnessPreset,
    pub harness_mode_draft: HarnessMode,
    pub harness_timeout_ms_draft: u64,
    pub guacd_probe: Option<GuacdProbeResult>,
    pub discovered_harnesses: Vec<DiscoveredHarness>,
    pub anthropic_models: Vec<DiscoveredModel>,
    pub openai_models: Vec<DiscoveredModel>,
    pub ollama_discovery: Option<OllamaDiscoveryResult>,
    pub oauth_status: OAuthFlowStatus,
    pub device_code: Option<DeviceCodeResponse>,
    pub host_test_results: std::collections::HashMap<String, String>,

    // Event subscriber & ticker
    event_rx: Option<broadcast::Receiver<SessionStreamEvent>>,
}

fn single_input(
    placeholder: &str,
    initial: &str,
    window: &mut Window,
    cx: &mut App,
) -> Entity<InputState> {
    cx.new(|cx| {
        let mut s = InputState::new(window, cx).placeholder(placeholder.to_string());
        if !initial.is_empty() {
            s.set_value(initial.to_string(), window, cx);
        }
        s
    })
}

fn multi_input(
    placeholder: &str,
    rows: usize,
    window: &mut Window,
    cx: &mut App,
) -> Entity<InputState> {
    cx.new(|cx| {
        InputState::new(window, cx)
            .auto_grow(rows, rows + 3)
            .placeholder(placeholder.to_string())
    })
}

impl AgentGuacWorkbench {
    pub fn new(
        tokio_rt: Arc<tokio::runtime::Runtime>,
        server_port: u16,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let cfg = CONFIG_STORE.get_config();
        let sanitized = CONFIG_STORE.get_sanitized_config();
        let hosts = CONFIG_STORE.list_public_hosts();
        let sessions = SESSION_MANAGER.list_sessions();

        let host_modal_inputs = HostModalInputs {
            name: single_input("Windows Workstation", "", window, cx),
            hostname: single_input("192.168.1.50", "", window, cx),
            port: single_input("3389", "3389", window, cx),
            username: single_input("Administrator", "", window, cx),
            password: single_input("Password (leave blank to keep)", "", window, cx),
            domain: single_input("Optional domain", "", window, cx),
            width: single_input("1920", "1920", window, cx),
            height: single_input("1080", "1080", window, cx),
            dpi: single_input("96", "96", window, cx),
            guacd_host: single_input("Optional guacd host", "", window, cx),
            guacd_port: single_input("4822", "", window, cx),
        };

        let control_inputs = ControlInputs {
            type_text: multi_input("Type or paste text to inject into the remote desktop...", 2, window, cx),
            region_name: single_input("e.g. chat_input", "", window, cx),
            region_x: single_input("X", "0", window, cx),
            region_y: single_input("Y", "0", window, cx),
            region_w: single_input("W", "400", window, cx),
            region_h: single_input("H", "200", window, cx),
            zone_name: single_input("e.g. Power Menu", "", window, cx),
            zone_x: single_input("X", "0", window, cx),
            zone_y: single_input("Y", "0", window, cx),
            zone_w: single_input("W", "200", window, cx),
            zone_h: single_input("H", "100", window, cx),
            blocked_hotkey: single_input("e.g. win+l or ctrl+alt+del", "", window, cx),
        };

        let p = &cfg.providers;
        let provider_inputs = ProviderInputs {
            anthropic_key: single_input("sk-ant-... (leave blank if unchanged)", "", window, cx),
            anthropic_base_url: single_input("https://api.anthropic.com", &p.anthropic.base_url, window, cx),
            anthropic_model: single_input("Model ID", &p.anthropic.model, window, cx),
            anthropic_max_tokens: single_input("4096", &p.anthropic.max_tokens.to_string(), window, cx),
            anthropic_thinking: single_input(
                "0 (off)",
                &p.anthropic.thinking_budget.unwrap_or(0).to_string(),
                window,
                cx,
            ),
            openai_model: single_input("Model ID", &p.openai_sub.model, window, cx),
            openai_api_key: single_input("sk-... (API Key mode)", "", window, cx),
            openai_base_url: single_input("https://api.openai.com/v1", &p.openai_sub.base_url, window, cx),
            openai_codex_base_url: single_input(
                "https://chatgpt.com/backend-api",
                &p.openai_sub.codex_base_url,
                window,
                cx,
            ),
            harness_binary: single_input("Optional explicit binary path", &p.local_harness.binary_path, window, cx),
            harness_model: single_input("Optional model override", &p.local_harness.model, window, cx),
            harness_extra_args: single_input("Optional extra CLI flags", &p.local_harness.extra_args, window, cx),
            harness_custom_mins: single_input(
                "Custom mins (0=Unlimited)",
                &(p.local_harness.timeout_ms / 60_000).to_string(),
                window,
                cx,
            ),
            ollama_base_url: single_input("http://127.0.0.1:11434", &p.ollama.base_url, window, cx),
            ollama_model: single_input("e.g. qwen3-vl:8b", &p.ollama.model, window, cx),
            ollama_num_ctx: single_input("16384", &p.ollama.num_ctx.to_string(), window, cx),
            ollama_keep_alive: single_input("15m", &p.ollama.keep_alive, window, cx),
            ollama_pull_model: single_input("Pull model tag (e.g. qwen2.5vl:7b)", "", window, cx),
            guacd_host: single_input("127.0.0.1", &cfg.guacd.host, window, cx),
            guacd_port: single_input("4822", &cfg.guacd.port.to_string(), window, cx),
        };

        let clipboard_input = multi_input("Remote Windows clipboard contents...", 3, window, cx);
        let resize_w_input = single_input("Width", "1280", window, cx);
        let resize_h_input = single_input("Height", "720", window, cx);
        let agent_goal_input = multi_input(
            "Describe a Windows desktop task for AgentGuac (e.g. Open Notepad, write release notes, and save)...",
            2,
            window,
            cx,
        );

        let viewport_focus = cx.focus_handle();
        let sidebar_resizable = cx.new(|_| ResizableState::default());

        // Start background UI refresh / frame loop & initial infrastructure discovery
        Self::start_background_loops(&tokio_rt, window, cx);

        let mut wb = Self {
            tokio_rt,
            server_port,
            hosts,
            sessions,
            sanitized_config: sanitized,
            active_session_id: None,
            active_session: None,
            active_run: AGENT_RUNNER.get_active_run(),
            run_history: AGENT_RUNNER.get_run_history(),
            mcp_activities: Vec::new(),
            timeline_frames: Vec::new(),
            transferred_files: Vec::new(),
            recorded_actions: Vec::new(),
            current_render_image: None,
            current_frame_seq: 0,
            viewport_bounds: Rc::new(Cell::new(None)),
            viewport_focus,
            pressed_mouse_mask: 0,
            held_modifier_syms: HashSet::new(),
            prev_mods: Modifiers::default(),
            scale_mode: ScaleMode::Fit,
            show_grid: false,
            show_sidebar: true,
            sidebar_tab: SidebarTab::Agent,
            providers_subtab: ProvidersSubTab::Anthropic,
            sidebar_resizable,
            clipboard_popover_open: false,
            display_popover_open: false,
            host_switcher_open: false,
            host_modal_open: false,
            host_modal_edit_id: None,
            host_modal_protocol: HostProtocol::Rdp,
            host_modal_security: RdpSecurity::Any,
            host_modal_resize_method: ResizeMethod::DisplayUpdate,
            host_modal_ignore_cert: true,
            host_modal_wallpaper: true,
            host_modal_font_smoothing: true,
            host_modal_audio: false,
            host_modal_inputs,
            clipboard_input,
            resize_w_input,
            resize_h_input,
            agent_cursor: None,
            hud_toast: None,
            agent_goal_input,
            agent_autonomy_mode: cfg.agent.autonomy_mode,
            agent_max_steps: cfg.agent.max_steps,
            agent_grid_overlay: cfg.agent.grid_overlay_for_vision,
            dvr_selected_index: None,
            dvr_playing: false,
            dvr_last_tick: Instant::now(),
            dvr_preview_id: None,
            dvr_preview_image: None,
            control_submit_enter: false,
            control_restore_clipboard: true,
            control_inputs,
            provider_inputs,
            openai_mode_draft: p.openai_sub.mode,
            harness_preset_draft: p.local_harness.harness,
            harness_mode_draft: p.local_harness.mode,
            harness_timeout_ms_draft: p.local_harness.timeout_ms,
            guacd_probe: None,
            discovered_harnesses: Vec::new(),
            anthropic_models: Vec::new(),
            openai_models: Vec::new(),
            ollama_discovery: None,
            oauth_status: openai_sub::get_openai_oauth_flow_status(),
            device_code: None,
            host_test_results: std::collections::HashMap::new(),
            event_rx: None,
        };

        // Release held remote modifiers if user Alt+Tabs away from window (critical invariant!)
        cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                this.release_held_modifiers(cx);
            }
        })
        .detach();

        wb.trigger_discovery(cx);
        wb
    }

    fn start_background_loops(
        _rt: &Arc<tokio::runtime::Runtime>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |weak, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(33)).await;
                let res = weak.update(cx, |this, cx| {
                    this.background_tick(cx);
                });
                if res.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn background_tick(&mut self, cx: &mut Context<Self>) {
        // Need window handle to drop old RenderImage GPU textures cleanly on swap:
        // Actual GPU image swap + drop happens inside `sync_textures_before_render(window)` in `render()`.
        let mut changed = false;

        let next_sessions = SESSION_MANAGER.list_sessions();
        if next_sessions.len() != self.sessions.len()
            || next_sessions
                .iter()
                .zip(self.sessions.iter())
                .any(|(a, b)| {
                    a.id != b.id
                        || a.control_mode != b.control_mode
                        || a.mcp_approval_mode != b.mcp_approval_mode
                        || a.width != b.width
                        || a.height != b.height
                        || a.connected != b.connected
                        || a.timeline_count != b.timeline_count
                })
        {
            self.sessions = next_sessions;
            changed = true;
        }

        if let Some(ref rx) = self.event_rx {
            let _ = rx;
        }

        // Drain session broadcast events cleanly
        let mut collected = Vec::new();
        if let Some(ref mut rx) = self.event_rx {
            while let Ok(evt) = rx.try_recv() {
                collected.push(evt);
            }
        }
        for evt in collected {
            changed = true;
            match evt {
                SessionStreamEvent::AgentCursor {
                    x,
                    y,
                    action,
                    label,
                    from_x,
                    from_y,
                    ..
                } => {
                    self.agent_cursor = Some(CursorOverlay {
                        x,
                        y,
                        action,
                        label: label.unwrap_or_default(),
                        from_x,
                        from_y,
                        expires_at: Instant::now() + Duration::from_millis(2400),
                    });
                }
                SessionStreamEvent::AgentHud { text, kind, .. } => {
                    self.hud_toast = Some(HudToast {
                        text,
                        kind,
                        expires_at: Instant::now() + Duration::from_millis(3200),
                    });
                }
                SessionStreamEvent::AgentRunUpdate { run } => {
                    self.active_run = Some(run);
                    self.run_history = AGENT_RUNNER.get_run_history();
                }
                SessionStreamEvent::AgentStepUpdate { .. } => {
                    self.active_run = AGENT_RUNNER.get_active_run();
                }
                SessionStreamEvent::McpActivity { .. } => {
                    if let Some(ref s) = self.active_session {
                        self.mcp_activities = s.mcp_activities();
                    }
                }
                SessionStreamEvent::TimelineFrame { .. } => {
                    if let Some(ref s) = self.active_session {
                        self.timeline_frames = s.timeline_frames();
                    }
                }
                SessionStreamEvent::RecordedAction { .. } => {
                    if let Some(ref s) = self.active_session {
                        self.recorded_actions = s.recorded_actions();
                    }
                }
                SessionStreamEvent::FileTransferred { .. } => {
                    if let Some(ref s) = self.active_session {
                        self.transferred_files = s.list_transferred_files();
                    }
                }
                SessionStreamEvent::SessionUpdate { .. } | SessionStreamEvent::ClipboardUpdate { .. } => {
                    if let Some(ref s) = self.active_session {
                        self.timeline_frames = s.timeline_frames();
                        self.mcp_activities = s.mcp_activities();
                    }
                }
            }
        }

        if let Some(ref s) = self.active_session {
            let latest_seq = s.latest_rgba_frame().seq;
            if latest_seq != self.current_frame_seq {
                changed = true;
            }
        }

        let now = Instant::now();
        if let Some(ref c) = self.agent_cursor
            && now >= c.expires_at {
                self.agent_cursor = None;
                changed = true;
            }
        if let Some(ref h) = self.hud_toast
            && now >= h.expires_at {
                self.hud_toast = None;
                changed = true;
            }

        if self.dvr_playing && now.duration_since(self.dvr_last_tick) >= Duration::from_millis(650) {
            self.dvr_last_tick = now;
            if !self.timeline_frames.is_empty() {
                let next = match self.dvr_selected_index {
                    Some(i) if i + 1 < self.timeline_frames.len() => i + 1,
                    _ => 0,
                };
                self.dvr_selected_index = Some(next);
                changed = true;
            } else {
                self.dvr_playing = false;
            }
        }

        if self.oauth_status.state == "pending" {
            let next_oauth = openai_sub::get_openai_oauth_flow_status();
            if next_oauth.state != self.oauth_status.state {
                self.oauth_status = next_oauth;
                self.sanitized_config = CONFIG_STORE.get_sanitized_config();
                changed = true;
            }
        }

        if changed {
            cx.notify();
        }
    }

    /// Swaps GPU `RenderImage` frames before painting and explicitly calls `window.drop_image(...)`
    /// to prevent GPU sprite atlas VRAM leaks on long sessions!
    pub fn sync_gpu_images(&mut self, window: &mut Window) {
        if let Some(ref s) = self.active_session {
            let frame = s.latest_rgba_frame();
            if (frame.seq != self.current_frame_seq || self.current_render_image.is_none())
                && let Some(next_img) = rgba_to_render_image(&frame) {
                    if let Some(prev) = self.current_render_image.replace(next_img) {
                        let _ = window.drop_image(prev);
                    }
                    self.current_frame_seq = frame.seq;
                }
        } else if let Some(prev) = self.current_render_image.take() {
            let _ = window.drop_image(prev);
            self.current_frame_seq = 0;
        }

        // Sync DVR selected frame image cleanly
        let target_frame = self
            .dvr_selected_index
            .and_then(|ix| self.timeline_frames.get(ix))
            .or_else(|| self.timeline_frames.last());
        let desired_id = target_frame.map(|f| f.id.clone());
        if desired_id != self.dvr_preview_id {
            if let Some(prev) = self.dvr_preview_image.take() {
                let _ = window.drop_image(prev);
            }
            if let Some(tf) = target_frame {
                self.dvr_preview_image = data_url_to_render_image(&tf.thumbnail_data_url);
                self.dvr_preview_id = Some(tf.id.clone());
            } else {
                self.dvr_preview_id = None;
            }
        }
    }

    pub fn show_toast(&mut self, text: impl Into<String>, kind: &str, cx: &mut Context<Self>) {
        self.hud_toast = Some(HudToast {
            text: text.into(),
            kind: kind.to_string(),
            expires_at: Instant::now() + Duration::from_millis(3200),
        });
        cx.notify();
    }

    pub fn refresh_all_snapshots(&mut self, cx: &mut Context<Self>) {
        self.hosts = CONFIG_STORE.list_public_hosts();
        self.sessions = SESSION_MANAGER.list_sessions();
        self.sanitized_config = CONFIG_STORE.get_sanitized_config();
        self.active_run = AGENT_RUNNER.get_active_run();
        self.run_history = AGENT_RUNNER.get_run_history();
        if let Some(ref s) = self.active_session {
            self.mcp_activities = s.mcp_activities();
            self.timeline_frames = s.timeline_frames();
            self.transferred_files = s.list_transferred_files();
            self.recorded_actions = s.recorded_actions();
        }
        cx.notify();
    }

    pub fn launch_host(&mut self, host_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let existing = SESSION_MANAGER
            .list_sessions()
            .into_iter()
            .find(|s| s.host_id == host_id);
        let session_res = if let Some(ex) = existing {
            SESSION_MANAGER
                .get_session(&ex.id)
                .ok_or_else(|| "Existing session vanished".to_string())
        } else {
            SESSION_MANAGER.create_session(host_id, None, None)
        };

        match session_res {
            Ok(sess) => self.attach_session(sess, window, cx),
            Err(e) => self.show_toast(e, "warning", cx),
        }
    }

    pub fn attach_session(&mut self, sess: Arc<GuacSession>, window: &mut Window, cx: &mut Context<Self>) {
        self.active_session_id = Some(sess.id.clone());
        self.event_rx = Some(sess.subscribe_events());
        self.mcp_activities = sess.mcp_activities();
        self.timeline_frames = sess.timeline_frames();
        self.transferred_files = sess.list_transferred_files();
        self.recorded_actions = sess.recorded_actions();
        let (w, h) = sess.dimensions();
        self.resize_w_input
            .update(cx, |s, cx| s.set_value(w.to_string(), window, cx));
        self.resize_h_input
            .update(cx, |s, cx| s.set_value(h.to_string(), window, cx));
        let clip = sess.clipboard_text();
        self.clipboard_input
            .update(cx, |s, cx| s.set_value(clip, window, cx));
        self.active_session = Some(sess);
        self.current_frame_seq = 0;
        self.refresh_all_snapshots(cx);
        window.focus(&self.viewport_focus);
    }

    pub fn detach_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.release_held_modifiers(cx);
        self.active_session_id = None;
        self.active_session = None;
        self.event_rx = None;
        self.current_frame_seq = 0;
        if let Some(prev) = self.current_render_image.take() {
            let _ = window.drop_image(prev);
        }
        self.clipboard_popover_open = false;
        self.display_popover_open = false;
        self.host_switcher_open = false;
        self.refresh_all_snapshots(cx);
    }

    pub fn end_session(&mut self, session_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let is_active = self.active_session_id.as_deref() == Some(session_id);
        SESSION_MANAGER.delete_session(session_id);
        if is_active {
            self.detach_session(window, cx);
        } else {
            self.refresh_all_snapshots(cx);
        }
    }

    pub fn focus_viewport(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.viewport_focus);
        self.clipboard_popover_open = false;
        self.display_popover_open = false;
        self.host_switcher_open = false;
        cx.notify();
    }

    pub fn send_human_hotkey(&mut self, keys: &[&str], cx: &mut Context<Self>) {
        let Some(ref s) = self.active_session else {
            return;
        };
        for step in hotkey_to_key_events(keys) {
            s.send_human_key(step.pressed == 1, step.keysym);
        }
        self.show_toast(format!("Sent {}", keys.join("+")), "key", cx);
    }

    pub fn handle_viewport_key_down(&mut self, event: &KeyDownEvent, _cx: &mut Context<Self>) {
        let Some(ref s) = self.active_session else {
            return;
        };
        if let Some(sym) = keystroke_to_x11_keysym(&event.keystroke) {
            s.send_human_key(true, sym);
        }
    }

    pub fn handle_viewport_key_up(&mut self, event: &KeyUpEvent, _cx: &mut Context<Self>) {
        let Some(ref s) = self.active_session else {
            return;
        };
        if let Some(sym) = keystroke_to_x11_keysym(&event.keystroke) {
            s.send_human_key(false, sym);
        }
    }

    pub fn handle_modifiers_changed(&mut self, event: &ModifiersChangedEvent, _cx: &mut Context<Self>) {
        let next = event.modifiers;
        let checks = [
            (self.prev_mods.control, next.control, keysym::CTRL),
            (self.prev_mods.alt, next.alt, keysym::ALT),
            (self.prev_mods.shift, next.shift, keysym::SHIFT),
            (self.prev_mods.platform, next.platform, keysym::WIN),
        ];
        if let Some(ref s) = self.active_session {
            for (was, is_now, sym) in checks {
                if was != is_now {
                    s.send_human_key(is_now, sym);
                    if is_now {
                        self.held_modifier_syms.insert(sym);
                    } else {
                        self.held_modifier_syms.remove(&sym);
                    }
                }
            }
        }
        self.prev_mods = next;
    }

    pub fn release_held_modifiers(&mut self, cx: &mut Context<Self>) {
        if let Some(ref s) = self.active_session {
            for &sym in &self.held_modifier_syms {
                s.send_human_key(false, sym);
            }
            if self.pressed_mouse_mask != 0 {
                self.pressed_mouse_mask = 0;
            }
        }
        self.held_modifier_syms.clear();
        self.prev_mods = Modifiers::default();
        cx.notify();
    }

    pub fn mouse_button_bit(btn: MouseButton) -> u8 {
        match btn {
            MouseButton::Left => 1,
            MouseButton::Middle => 2,
            MouseButton::Right => 4,
            MouseButton::Navigate(_) => 0,
        }
    }

    pub fn open_new_host_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.host_modal_edit_id = None;
        self.host_modal_protocol = HostProtocol::Rdp;
        self.host_modal_security = RdpSecurity::Any;
        self.host_modal_resize_method = ResizeMethod::DisplayUpdate;
        self.host_modal_ignore_cert = true;
        self.host_modal_wallpaper = true;
        self.host_modal_font_smoothing = true;
        self.host_modal_audio = false;

        let set = |ent: &Entity<InputState>, v: &str, w: &mut Window, cx: &mut Context<Self>| {
            ent.update(cx, |s, cx| s.set_value(v.to_string(), w, cx));
        };
        set(&self.host_modal_inputs.name, "", window, cx);
        set(&self.host_modal_inputs.hostname, "", window, cx);
        set(&self.host_modal_inputs.port, "3389", window, cx);
        set(&self.host_modal_inputs.username, "", window, cx);
        set(&self.host_modal_inputs.password, "", window, cx);
        set(&self.host_modal_inputs.domain, "", window, cx);
        set(&self.host_modal_inputs.width, "1920", window, cx);
        set(&self.host_modal_inputs.height, "1080", window, cx);
        set(&self.host_modal_inputs.dpi, "96", window, cx);
        set(&self.host_modal_inputs.guacd_host, "", window, cx);
        set(&self.host_modal_inputs.guacd_port, "", window, cx);

        self.host_modal_open = true;
        cx.notify();
    }

    pub fn open_edit_host_modal(&mut self, host_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(h) = CONFIG_STORE.get_host(host_id) else {
            return;
        };
        self.host_modal_edit_id = Some(h.id.clone());
        self.host_modal_protocol = h.protocol;
        self.host_modal_security = h.security.unwrap_or(RdpSecurity::Any);
        self.host_modal_resize_method = h.resize_method.unwrap_or(ResizeMethod::DisplayUpdate);
        self.host_modal_ignore_cert = h.ignore_cert.unwrap_or(true);
        self.host_modal_wallpaper = h.enable_wallpaper.unwrap_or(true);
        self.host_modal_font_smoothing = h.enable_font_smoothing.unwrap_or(true);
        self.host_modal_audio = h.enable_audio.unwrap_or(false);

        let set = |ent: &Entity<InputState>, v: String, w: &mut Window, cx: &mut Context<Self>| {
            ent.update(cx, |s, cx| s.set_value(v, w, cx));
        };
        set(&self.host_modal_inputs.name, h.name, window, cx);
        set(&self.host_modal_inputs.hostname, h.hostname, window, cx);
        set(&self.host_modal_inputs.port, h.port.to_string(), window, cx);
        set(&self.host_modal_inputs.username, h.username.unwrap_or_default(), window, cx);
        set(&self.host_modal_inputs.password, String::new(), window, cx);
        set(&self.host_modal_inputs.domain, h.domain.unwrap_or_default(), window, cx);
        set(&self.host_modal_inputs.width, h.width.unwrap_or(1920).to_string(), window, cx);
        set(&self.host_modal_inputs.height, h.height.unwrap_or(1080).to_string(), window, cx);
        set(&self.host_modal_inputs.dpi, h.dpi.unwrap_or(96).to_string(), window, cx);
        set(&self.host_modal_inputs.guacd_host, h.guacd_host.unwrap_or_default(), window, cx);
        set(
            &self.host_modal_inputs.guacd_port,
            h.guacd_port.map(|p| p.to_string()).unwrap_or_default(),
            window,
            cx,
        );

        self.host_modal_open = true;
        cx.notify();
    }

    pub fn save_host_modal(&mut self, cx: &mut Context<Self>) {
        let get = |ent: &Entity<InputState>, cx: &App| ent.read(cx).value().to_string();
        let name = get(&self.host_modal_inputs.name, cx).trim().to_string();
        let hostname = get(&self.host_modal_inputs.hostname, cx).trim().to_string();
        if name.is_empty() || hostname.is_empty() {
            self.show_toast("Name and hostname are required.", "warning", cx);
            return;
        }
        let port = get(&self.host_modal_inputs.port, cx)
            .trim()
            .parse::<u16>()
            .ok();
        let username = {
            let u = get(&self.host_modal_inputs.username, cx).trim().to_string();
            if u.is_empty() { None } else { Some(u) }
        };
        let password = {
            let p = get(&self.host_modal_inputs.password, cx);
            if p.is_empty() && self.host_modal_edit_id.is_some() {
                Some("__UNCHANGED__".to_string())
            } else if p.is_empty() {
                None
            } else {
                Some(p)
            }
        };
        let domain = {
            let d = get(&self.host_modal_inputs.domain, cx).trim().to_string();
            if d.is_empty() { None } else { Some(d) }
        };
        let width = get(&self.host_modal_inputs.width, cx).trim().parse::<u32>().ok();
        let height = get(&self.host_modal_inputs.height, cx).trim().parse::<u32>().ok();
        let dpi = get(&self.host_modal_inputs.dpi, cx).trim().parse::<u32>().ok();
        let guacd_host = {
            let gh = get(&self.host_modal_inputs.guacd_host, cx).trim().to_string();
            if gh.is_empty() { None } else { Some(gh) }
        };
        let guacd_port = get(&self.host_modal_inputs.guacd_port, cx)
            .trim()
            .parse::<u16>()
            .ok();

        let saved = CONFIG_STORE.upsert_host(UpsertHostInput {
            id: self.host_modal_edit_id.clone(),
            name,
            description: None,
            protocol: Some(self.host_modal_protocol),
            hostname,
            port,
            username,
            password,
            domain,
            security: Some(self.host_modal_security),
            ignore_cert: Some(self.host_modal_ignore_cert),
            width,
            height,
            dpi,
            resize_method: Some(self.host_modal_resize_method),
            monitor_preset: None,
            enable_wallpaper: Some(self.host_modal_wallpaper),
            enable_font_smoothing: Some(self.host_modal_font_smoothing),
            enable_desktop_composition: Some(true),
            enable_audio: Some(self.host_modal_audio),
            color_depth: Some(24),
            guacd_host,
            guacd_port,
            tags: None,
        });

        self.host_modal_open = false;
        self.refresh_all_snapshots(cx);
        self.show_toast(format!("Saved host \"{}\"", saved.name), "info", cx);
    }

    pub fn start_agent_run(&mut self, cx: &mut Context<Self>) {
        let Some(ref sess_id) = self.active_session_id else {
            return;
        };
        let goal = self.agent_goal_input.read(cx).value().to_string();
        let _ = CONFIG_STORE.update_agent_defaults(json!({
            "autonomyMode": self.agent_autonomy_mode,
            "maxSteps": self.agent_max_steps,
            "gridOverlayForVision": self.agent_grid_overlay,
        }));
        match AGENT_RUNNER.start_run(StartAgentRunInput {
            session_id: sess_id.clone(),
            goal,
            provider: None,
            autonomy_mode: Some(self.agent_autonomy_mode),
            max_steps: Some(self.agent_max_steps),
            grid_overlay: Some(self.agent_grid_overlay),
        }) {
            Ok(run) => {
                self.active_run = Some(run);
                self.agent_goal_input.update(cx, |s, _cx| {
                    let _ = s;
                });
                cx.notify();
            }
            Err(e) => self.show_toast(e, "warning", cx),
        }
    }

    pub fn inject_text(&mut self, as_paste: bool, cx: &mut Context<Self>) {
        let Some(sess) = self.active_session.clone() else {
            return;
        };
        let text = self.control_inputs.type_text.read(cx).value().to_string();
        if text.is_empty() {
            return;
        }
        let submit = self.control_submit_enter;
        let restore = self.control_restore_clipboard;
        let action = DesktopAction::TypeText {
            text,
            submit: Some(submit),
            newline_mode: Some(NewlineMode::ShiftEnter),
            method: Some(if as_paste {
                TypeMethod::Paste
            } else {
                TypeMethod::Keys
            }),
            restore_clipboard: Some(restore),
        };
        let rt = self.tokio_rt.clone();
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let res = rt
                .spawn(async move { sess.execute_action(action, ActionSource::Human).await })
                .await
                .unwrap_or_else(|e| Err(e.to_string()));
            let _ = weak.update(cx, |this, cx| {
                match res {
                    Ok(lbl) => this.show_toast(lbl, "type", cx),
                    Err(e) => this.show_toast(e, "warning", cx),
                }
                this.refresh_all_snapshots(cx);
            });
        })
        .detach();
    }

    pub fn sync_clipboard_to_remote(&mut self, cx: &mut Context<Self>) {
        let text = self.clipboard_input.read(cx).value().to_string();
        if let Some(ref s) = self.active_session {
            s.set_clipboard(&text);
            self.clipboard_popover_open = false;
            self.show_toast("Clipboard sent to Windows PC", "info", cx);
        }
    }

    pub fn pull_remote_clipboard_to_local(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ref s) = self.active_session else {
            return;
        };
        let clip = s.clipboard_text();
        self.clipboard_input
            .update(cx, |st, cx| st.set_value(clip.clone(), window, cx));
        if let Ok(mut cb) = arboard::Clipboard::new() {
            let _ = cb.set_text(clip);
        }
        self.show_toast("Copied remote clipboard to local Windows clipboard", "info", cx);
    }

    pub fn paste_from_local_clipboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Ok(mut cb) = arboard::Clipboard::new()
            && let Ok(txt) = cb.get_text() {
                self.clipboard_input
                    .update(cx, |st, cx| st.set_value(txt.clone(), window, cx));
                if let Some(ref s) = self.active_session {
                    s.set_clipboard(&txt);
                }
                self.show_toast("Pasted local Windows clipboard to remote session", "info", cx);
                return;
            }
        self.show_toast("Local Windows clipboard is empty or unavailable", "warning", cx);
    }

    pub fn save_png_snapshot(&mut self, cx: &mut Context<Self>) {
        let Some(sess) = self.active_session.clone() else {
            return;
        };
        let rt = self.tokio_rt.clone();
        let host_name = sess.host.name.clone();
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let shot_res = rt
                .spawn(async move { sess.capture_screenshot(false, None, None, None, None).await })
                .await
                .unwrap_or_else(|e| Err(e.to_string()));
            let Ok(shot) = shot_res else {
                let _ = weak.update(cx, |this, cx| {
                    this.show_toast("Failed capturing PNG snapshot", "warning", cx);
                });
                return;
            };
            let default_name = format!(
                "{}-{}.png",
                host_name.to_lowercase().replace(' ', "-"),
                chrono::Utc::now().format("%Y%m%d-%H%M%S")
            );
            let picked = cx
                .background_executor()
                .spawn(async move {
                    rfd::FileDialog::new()
                        .set_file_name(&default_name)
                        .add_filter("PNG Image", &["png"])
                        .save_file()
                })
                .await;
            if let Some(path) = picked {
                let res = std::fs::write(&path, &shot.buffer);
                let _ = weak.update(cx, |this, cx| match res {
                    Ok(()) => this.show_toast(format!("Saved PNG snapshot to {}", path.display()), "info", cx),
                    Err(e) => this.show_toast(format!("Save failed: {e}"), "warning", cx),
                });
            }
        })
        .detach();
    }

    pub fn pick_and_upload_file(&mut self, cx: &mut Context<Self>) {
        let Some(sess) = self.active_session.clone() else {
            return;
        };
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let picked = cx
                .background_executor()
                .spawn(async move { rfd::FileDialog::new().pick_file() })
                .await;
            let Some(path) = picked else {
                return;
            };
            let fname = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("upload.bin")
                .to_string();
            let res = std::fs::read(&path)
                .map_err(|e| format!("Read failed: {e}"))
                .and_then(|bytes| sess.save_transferred_file(&fname, &bytes));
            let _ = weak.update(cx, |this, cx| {
                match res {
                    Ok(info) => this.show_toast(format!("Uploaded {} ({} bytes)", info.name, info.size), "info", cx),
                    Err(e) => this.show_toast(e, "warning", cx),
                }
                this.refresh_all_snapshots(cx);
            });
        })
        .detach();
    }

    pub fn stage_dropped_files(&mut self, paths: &[std::path::PathBuf], cx: &mut Context<Self>) {
        let Some(ref sess) = self.active_session else {
            return;
        };
        let mut count = 0usize;
        for p in paths {
            if !p.is_file() {
                continue;
            }
            let fname = p
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("dropped.bin");
            if let Ok(bytes) = std::fs::read(p)
                && sess.save_transferred_file(fname, &bytes).is_ok() {
                    count += 1;
                }
        }
        if count > 0 {
            self.refresh_all_snapshots(cx);
            self.show_toast(format!("Transferred {count} file(s) to host folder"), "info", cx);
        }
    }

    pub fn trigger_discovery(&mut self, cx: &mut Context<Self>) {
        let rt = self.tokio_rt.clone();
        let weak = cx.entity().downgrade();
        let g_cfg = CONFIG_STORE.get_guacd_config();
        let ol_url = CONFIG_STORE.get_config().providers.ollama.base_url;
        cx.spawn(async move |_, cx| {
            let (probe, harnesses, anth, oai, ollama_res) = rt
                .spawn(async move {
                    tokio::join!(
                        probe_guacd(&g_cfg.host, g_cfg.port, 1500),
                        harness::scan_local_harnesses(),
                        anthropic::fetch_anthropic_models(),
                        openai_sub::fetch_openai_sub_models(),
                        ollama::fetch_ollama_models(Some(&ol_url)),
                    )
                })
                .await
                .unwrap();
            let _ = weak.update(cx, |this, cx| {
                this.guacd_probe = Some(probe);
                this.discovered_harnesses = harnesses;
                this.anthropic_models = anth.0;
                this.openai_models = oai.0;
                this.ollama_discovery = Some(ollama_res);
                this.sanitized_config = CONFIG_STORE.get_sanitized_config();
                cx.notify();
            });
        })
        .detach();
    }

    pub fn test_host_connection(&mut self, host_id: String, cx: &mut Context<Self>) {
        let Some(host) = CONFIG_STORE.get_host(&host_id) else {
            return;
        };
        let rt = self.tokio_rt.clone();
        let g_cfg = CONFIG_STORE.get_guacd_config();
        let weak = cx.entity().downgrade();
        self.host_test_results
            .insert(host_id.clone(), "Probing...".into());
        cx.notify();

        cx.spawn(async move |_, cx| {
            let msg = rt
                .spawn(async move {
                    if host.protocol == HostProtocol::Sandbox {
                        return "Sandbox Ready (In-process)".to_string();
                    }
                    let gh = host.guacd_host.clone().unwrap_or(g_cfg.host);
                    let gp = host.guacd_port.unwrap_or(g_cfg.port);
                    let gp_res = probe_guacd(&gh, gp, 2000).await;
                    let target_res = tokio::time::timeout(
                        Duration::from_millis(2000),
                        tokio::net::TcpStream::connect(format!("{}:{}", host.hostname, host.port)),
                    )
                    .await;
                    let target_ok = matches!(target_res, Ok(Ok(_)));
                    format!(
                        "guacd({}:{}): {} | target({}:{}): {}",
                        gh,
                        gp,
                        if gp_res.reachable { "OK" } else { "DOWN" },
                        host.hostname,
                        host.port,
                        if target_ok { "OK" } else { "UNREACHABLE" }
                    )
                })
                .await
                .unwrap_or_else(|e| e.to_string());

            let _ = weak.update(cx, |this, cx| {
                this.host_test_results.insert(host_id, msg);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn add_saved_region(&mut self, cx: &mut Context<Self>) {
        let Some(ref s) = self.active_session else {
            return;
        };
        let get = |ent: &Entity<InputState>| ent.read(cx).value().to_string();
        let name = get(&self.control_inputs.region_name).trim().to_string();
        let Ok(x) = get(&self.control_inputs.region_x).trim().parse::<u32>() else { return };
        let Ok(y) = get(&self.control_inputs.region_y).trim().parse::<u32>() else { return };
        let Ok(width) = get(&self.control_inputs.region_w).trim().parse::<u32>() else { return };
        let Ok(height) = get(&self.control_inputs.region_h).trim().parse::<u32>() else { return };
        match CONFIG_STORE.upsert_host_region(
            &s.host.id,
            SavedRegion {
                name: name.clone(),
                description: None,
                x,
                y,
                width,
                height,
            },
        ) {
            Ok(_) => {
                self.refresh_all_snapshots(cx);
                self.show_toast(format!("Saved region \"{name}\""), "info", cx);
            }
            Err(e) => self.show_toast(e, "warning", cx),
        }
    }

    pub fn add_protected_zone(&mut self, cx: &mut Context<Self>) {
        let Some(ref s) = self.active_session else {
            return;
        };
        let get = |ent: &Entity<InputState>| ent.read(cx).value().to_string();
        let name = get(&self.control_inputs.zone_name).trim().to_string();
        let Ok(x) = get(&self.control_inputs.zone_x).trim().parse::<i32>() else { return };
        let Ok(y) = get(&self.control_inputs.zone_y).trim().parse::<i32>() else { return };
        let Ok(width) = get(&self.control_inputs.zone_w).trim().parse::<u32>() else { return };
        let Ok(height) = get(&self.control_inputs.zone_h).trim().parse::<u32>() else { return };
        let mut current = CONFIG_STORE
            .get_host(&s.host.id)
            .and_then(|h| h.guardrails)
            .unwrap_or_default();
        current.protected_zones.push(ProtectedZone {
            name: name.clone(),
            x,
            y,
            width,
            height,
        });
        let _ = CONFIG_STORE.update_host_guardrails(&s.host.id, None, Some(current.protected_zones));
        self.refresh_all_snapshots(cx);
        self.show_toast(format!("Added protected zone \"{name}\""), "info", cx);
    }

    pub fn add_blocked_hotkey(&mut self, cx: &mut Context<Self>) {
        let Some(ref s) = self.active_session else {
            return;
        };
        let hk = self
            .control_inputs
            .blocked_hotkey
            .read(cx)
            .value()
            .trim()
            .to_string();
        if hk.is_empty() {
            return;
        }
        let mut current = CONFIG_STORE
            .get_host(&s.host.id)
            .and_then(|h| h.guardrails)
            .unwrap_or_default();
        current.blocked_hotkeys.push(hk.clone());
        let _ = CONFIG_STORE.update_host_guardrails(&s.host.id, Some(current.blocked_hotkeys), None);
        self.refresh_all_snapshots(cx);
        self.show_toast(format!("Blocked hotkey \"{hk}\""), "info", cx);
    }

    pub fn save_provider_settings(&mut self, cx: &mut Context<Self>) {
        let get = |ent: &Entity<InputState>| ent.read(cx).value().to_string();

        match self.providers_subtab {
            ProvidersSubTab::Anthropic => {
                let key = get(&self.provider_inputs.anthropic_key).trim().to_string();
                let mut patch = json!({
                    "baseUrl": get(&self.provider_inputs.anthropic_base_url).trim(),
                    "model": get(&self.provider_inputs.anthropic_model).trim(),
                    "maxTokens": get(&self.provider_inputs.anthropic_max_tokens).trim().parse::<u32>().unwrap_or(4096),
                    "thinkingBudget": get(&self.provider_inputs.anthropic_thinking).trim().parse::<u32>().unwrap_or(0),
                });
                if !key.is_empty() {
                    patch["apiKey"] = json!(key);
                }
                let _ = CONFIG_STORE.update_provider_config(ProviderId::Anthropic, patch);
                let _ = CONFIG_STORE.update_agent_defaults(json!({ "activeProvider": ProviderId::Anthropic }));
            }
            ProvidersSubTab::OpenAISub => {
                let key = get(&self.provider_inputs.openai_api_key).trim().to_string();
                let mut patch = json!({
                    "mode": self.openai_mode_draft,
                    "model": get(&self.provider_inputs.openai_model).trim(),
                    "baseUrl": get(&self.provider_inputs.openai_base_url).trim(),
                    "codexBaseUrl": get(&self.provider_inputs.openai_codex_base_url).trim(),
                });
                if !key.is_empty() {
                    patch["apiKey"] = json!(key);
                }
                let _ = CONFIG_STORE.update_provider_config(ProviderId::OpenAISub, patch);
                let _ = CONFIG_STORE.update_agent_defaults(json!({ "activeProvider": ProviderId::OpenAISub }));
            }
            ProvidersSubTab::LocalHarness => {
                let patch = json!({
                    "harness": self.harness_preset_draft,
                    "mode": self.harness_mode_draft,
                    "binaryPath": get(&self.provider_inputs.harness_binary).trim(),
                    "model": get(&self.provider_inputs.harness_model).trim(),
                    "extraArgs": get(&self.provider_inputs.harness_extra_args).trim(),
                    "timeoutMs": self.harness_timeout_ms_draft,
                });
                let _ = CONFIG_STORE.update_provider_config(ProviderId::LocalHarness, patch);
                let _ = CONFIG_STORE.update_agent_defaults(json!({ "activeProvider": ProviderId::LocalHarness }));
            }
            ProvidersSubTab::Ollama => {
                let raw_url = get(&self.provider_inputs.ollama_base_url);
                let normalized = normalize_ollama_base_url(Some(&raw_url));
                let patch = json!({
                    "baseUrl": normalized,
                    "model": get(&self.provider_inputs.ollama_model).trim(),
                    "numCtx": get(&self.provider_inputs.ollama_num_ctx).trim().parse::<u32>().unwrap_or(16384),
                    "keepAlive": get(&self.provider_inputs.ollama_keep_alive).trim(),
                });
                let _ = CONFIG_STORE.update_provider_config(ProviderId::Ollama, patch);
                let _ = CONFIG_STORE.update_agent_defaults(json!({ "activeProvider": ProviderId::Ollama }));
            }
        }

        let gh = get(&self.provider_inputs.guacd_host).trim().to_string();
        let gp = get(&self.provider_inputs.guacd_port).trim().parse::<u16>().ok();
        CONFIG_STORE.update_guacd_config(if gh.is_empty() { None } else { Some(gh) }, gp);

        self.refresh_all_snapshots(cx);
        self.trigger_discovery(cx);
        self.show_toast("Saved provider configuration", "info", cx);
    }

    pub fn open_system_url(&self, url: &str) {
        #[cfg(target_os = "windows")]
        {
            let _ = std::process::Command::new("cmd.exe")
                .args(["/c", "start", "", url])
                .spawn();
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = std::process::Command::new("xdg-open").arg(url).spawn();
        }
    }
}

#[allow(dead_code)]
fn _keep_resolve_import() -> Option<u32> {
    resolve_keysym("enter")
}
