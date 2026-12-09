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
use agentguac_core::guac::keysyms::{hotkey_to_key_events, keysym};
use agentguac_core::guac::session_manager::{GuacSession, SESSION_MANAGER};
use agentguac_core::store::config::{CONFIG_STORE, UpsertHostInput, normalize_ollama_base_url};
use agentguac_core::types::{
    ActionSource, AgentRunState, AutonomyMode, DesktopAction, HarnessMode, HarnessPreset,
    HostProtocol, HostPublicConfig, HostTransport, McpActivityRecord, NewlineMode, OpenAISubMode,
    ProtectedZone, ProviderId, RdpSecurity, RecordedAction, ResizeMethod, SanitizedConfig,
    SavedRegion, SessionInfo, SessionStreamEvent, TimelineFrame, TransferredFileInfo, TypeMethod,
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
    pub description: Entity<InputState>,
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
    pub openai_oauth_token: Entity<InputState>,
    pub openai_base_url: Entity<InputState>,
    pub openai_codex_base_url: Entity<InputState>,

    pub harness_binary: Entity<InputState>,
    pub harness_model: Entity<InputState>,
    pub harness_extra_args: Entity<InputState>,
    pub harness_custom_cmd: Entity<InputState>,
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
    pub hover_coords: Option<(i32, i32)>,
    pub last_hover_notify: Instant,
    pub last_hover_send: Instant,
    pub tick_counter: u64,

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
    pub host_modal_transport: HostTransport,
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

    // Overlays & copy badges
    pub agent_cursor: Option<CursorOverlay>,
    pub hud_toast: Option<HudToast>,
    pub copied_badge: Option<(String, Instant)>,

    // Agent tab state
    pub agent_goal_input: Entity<InputState>,
    pub agent_autonomy_mode: AutonomyMode,
    pub agent_max_steps: u32,
    pub agent_grid_overlay: bool,
    pub expanded_thoughts: HashSet<String>,

    // DVR state
    pub dvr_selected_index: Option<usize>,
    pub dvr_playing: bool,
    pub dvr_last_tick: Instant,
    pub dvr_preview_id: Option<String>,
    pub dvr_preview_image: Option<Arc<RenderImage>>,
    pub dvr_zoom_open: bool,

    // Controls tab state
    pub control_submit_enter: bool,
    pub control_restore_clipboard: bool,
    pub control_inputs: ControlInputs,

    // Providers tab & telemetry state
    pub provider_inputs: ProviderInputs,
    pub provider_banner: Option<(bool, String)>,
    pub openai_mode_draft: OpenAISubMode,
    pub harness_preset_draft: HarnessPreset,
    pub harness_mode_draft: HarnessMode,
    pub harness_timeout_ms_draft: u64,
    pub guacd_probe: Option<GuacdProbeResult>,
    pub discovered_harnesses: Vec<DiscoveredHarness>,
    pub anthropic_models: Vec<DiscoveredModel>,
    pub openai_models: Vec<DiscoveredModel>,
    pub openai_models_source: String,
    pub anthropic_model_dropdown_open: bool,
    pub anthropic_custom_model_mode: bool,
    pub openai_model_dropdown_open: bool,
    pub openai_custom_model_mode: bool,
    pub provider_testing: bool,
    pub ollama_discovery: Option<OllamaDiscoveryResult>,
    pub oauth_status: OAuthFlowStatus,
    pub device_code: Option<DeviceCodeResponse>,

    event_rx: Option<broadcast::Receiver<SessionStreamEvent>>,
}

fn single_input(
    placeholder: &str,
    initial: &str,
    masked: bool,
    window: &mut Window,
    cx: &mut App,
) -> Entity<InputState> {
    cx.new(|cx| {
        let mut s = InputState::new(window, cx)
            .placeholder(placeholder.to_string())
            .masked(masked);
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
            name: single_input("e.g. Lab Windows 11 Workstation", "", false, window, cx),
            description: single_input("Optional notes", "", false, window, cx),
            hostname: single_input("192.168.1.50", "", false, window, cx),
            port: single_input("3389", "3389", false, window, cx),
            username: single_input("Administrator", "", false, window, cx),
            password: single_input("Password (leave blank to keep)", "", true, window, cx),
            domain: single_input("Optional domain", "", false, window, cx),
            width: single_input("1280", "1280", false, window, cx),
            height: single_input("720", "720", false, window, cx),
            dpi: single_input("96", "96", false, window, cx),
            guacd_host: single_input("Default global guacd", "", false, window, cx),
            guacd_port: single_input("4822", "", false, window, cx),
        };

        let control_inputs = ControlInputs {
            type_text: multi_input(
                "Type or paste multiline text into the focused Windows control…",
                2,
                window,
                cx,
            ),
            region_name: single_input("name (e.g. chat_input)", "", false, window, cx),
            region_x: single_input("x", "100", false, window, cx),
            region_y: single_input("y", "100", false, window, cx),
            region_w: single_input("w", "500", false, window, cx),
            region_h: single_input("h", "300", false, window, cx),
            zone_name: single_input("No-click zone name", "", false, window, cx),
            zone_x: single_input("x", "0", false, window, cx),
            zone_y: single_input("y", "0", false, window, cx),
            zone_w: single_input("w", "120", false, window, cx),
            zone_h: single_input("h", "60", false, window, cx),
            blocked_hotkey: single_input("Block hotkey (e.g. win+x)", "", false, window, cx),
        };

        let p = &cfg.providers;
        let provider_inputs = ProviderInputs {
            anthropic_key: single_input("sk-ant-api03-… (blank to keep)", "", true, window, cx),
            anthropic_base_url: single_input(
                "https://api.anthropic.com",
                &p.anthropic.base_url,
                false,
                window,
                cx,
            ),
            anthropic_model: single_input("Model ID", &p.anthropic.model, false, window, cx),
            anthropic_max_tokens: single_input(
                "4096",
                &p.anthropic.max_tokens.to_string(),
                false,
                window,
                cx,
            ),
            anthropic_thinking: single_input(
                "0 (off)",
                &p.anthropic.thinking_budget.unwrap_or(0).to_string(),
                false,
                window,
                cx,
            ),
            openai_model: single_input("Model ID", &p.openai_sub.model, false, window, cx),
            openai_api_key: single_input("sk-… (API Key mode)", "", true, window, cx),
            openai_oauth_token: single_input("Paste ChatGPT OAuth access token (optional)", "", true, window, cx),
            openai_base_url: single_input(
                "https://api.openai.com/v1",
                &p.openai_sub.base_url,
                false,
                window,
                cx,
            ),
            openai_codex_base_url: single_input(
                "https://chatgpt.com/backend-api",
                &p.openai_sub.codex_base_url,
                false,
                window,
                cx,
            ),
            harness_binary: single_input(
                "Auto-detected if blank",
                &p.local_harness.binary_path,
                false,
                window,
                cx,
            ),
            harness_model: single_input(
                "Optional model override",
                &p.local_harness.model,
                false,
                window,
                cx,
            ),
            harness_extra_args: single_input(
                "Optional extra CLI flags",
                &p.local_harness.extra_args,
                false,
                window,
                cx,
            ),
            harness_custom_cmd: single_input(
                "Custom CLI template (optional)",
                &p.local_harness.custom_command_template,
                false,
                window,
                cx,
            ),
            harness_custom_mins: single_input(
                "Minutes (0 = Unlimited)",
                &(p.local_harness.timeout_ms / 60_000).to_string(),
                false,
                window,
                cx,
            ),
            ollama_base_url: single_input(
                "http://127.0.0.1:11434",
                &p.ollama.base_url,
                false,
                window,
                cx,
            ),
            ollama_model: single_input("e.g. qwen3-vl:8b", &p.ollama.model, false, window, cx),
            ollama_num_ctx: single_input(
                "16384",
                &p.ollama.num_ctx.to_string(),
                false,
                window,
                cx,
            ),
            ollama_keep_alive: single_input("15m", &p.ollama.keep_alive, false, window, cx),
            ollama_pull_model: single_input("e.g. qwen2.5vl:7b", "", false, window, cx),
            guacd_host: single_input("127.0.0.1", &cfg.guacd.host, false, window, cx),
            guacd_port: single_input("4822", &cfg.guacd.port.to_string(), false, window, cx),
        };

        let clipboard_input = multi_input(
            "Paste text to push to remote Windows clipboard…",
            3,
            window,
            cx,
        );
        let resize_w_input = single_input("Width", "1280", false, window, cx);
        let resize_h_input = single_input("Height", "720", false, window, cx);
        let agent_goal_input = multi_input(
            "Tell the agent what to do on this Windows PC…",
            2,
            window,
            cx,
        );

        let viewport_focus = cx.focus_handle();
        let sidebar_resizable = cx.new(|_| ResizableState::default());

        let initial_subtab = match cfg.agent.active_provider {
            ProviderId::Anthropic => ProvidersSubTab::Anthropic,
            ProviderId::OpenAISub => ProvidersSubTab::OpenAISub,
            ProviderId::LocalHarness => ProvidersSubTab::LocalHarness,
            ProviderId::Ollama => ProvidersSubTab::Ollama,
        };

        Self::start_background_loops(cx);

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
            hover_coords: None,
            last_hover_notify: Instant::now(),
            last_hover_send: Instant::now(),
            tick_counter: 0,
            scale_mode: ScaleMode::Fit,
            show_grid: false,
            show_sidebar: true,
            sidebar_tab: SidebarTab::Agent,
            providers_subtab: initial_subtab,
            sidebar_resizable,
            clipboard_popover_open: false,
            display_popover_open: false,
            host_switcher_open: false,
            host_modal_open: false,
            host_modal_edit_id: None,
            host_modal_protocol: HostProtocol::Rdp,
            host_modal_transport: HostTransport::Direct,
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
            copied_badge: None,
            agent_goal_input,
            agent_autonomy_mode: cfg.agent.autonomy_mode,
            agent_max_steps: cfg.agent.max_steps,
            agent_grid_overlay: cfg.agent.grid_overlay_for_vision,
            expanded_thoughts: HashSet::new(),
            dvr_selected_index: None,
            dvr_playing: false,
            dvr_last_tick: Instant::now(),
            dvr_preview_id: None,
            dvr_preview_image: None,
            dvr_zoom_open: false,
            control_submit_enter: true,
            control_restore_clipboard: true,
            control_inputs,
            provider_inputs,
            provider_banner: None,
            openai_mode_draft: p.openai_sub.mode,
            harness_preset_draft: p.local_harness.harness,
            harness_mode_draft: p.local_harness.mode,
            harness_timeout_ms_draft: p.local_harness.timeout_ms,
            guacd_probe: None,
            discovered_harnesses: Vec::new(),
            anthropic_models: Vec::new(),
            openai_models: Vec::new(),
            openai_models_source: String::new(),
            anthropic_model_dropdown_open: false,
            anthropic_custom_model_mode: false,
            openai_model_dropdown_open: false,
            openai_custom_model_mode: false,
            provider_testing: false,
            ollama_discovery: None,
            oauth_status: openai_sub::get_openai_oauth_flow_status(),
            device_code: None,
            event_rx: None,
        };

        cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                this.release_held_modifiers(cx);
            }
        })
        .detach();

        wb.trigger_discovery(cx);
        wb
    }

    fn start_background_loops(cx: &mut Context<Self>) {
        cx.spawn(async move |weak, cx| {
            loop {
                // 60 Hz frame/event check for responsive VNC/RDP streaming with minimal idle work
                cx.background_executor().timer(Duration::from_millis(16)).await;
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
        let mut changed = false;
        self.tick_counter = self.tick_counter.wrapping_add(1);

        // Poll global session list at ~4 Hz instead of every frame to avoid unnecessary clones
        if self.tick_counter.is_multiple_of(15) {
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
        }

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
                SessionStreamEvent::SessionUpdate { .. }
                | SessionStreamEvent::ClipboardUpdate { .. } => {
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
            && now >= c.expires_at
        {
            self.agent_cursor = None;
            changed = true;
        }
        if let Some(ref h) = self.hud_toast
            && now >= h.expires_at
        {
            self.hud_toast = None;
            changed = true;
        }
        if let Some((_, exp)) = self.copied_badge
            && now >= exp
        {
            self.copied_badge = None;
            changed = true;
        }

        if self.dvr_playing && now.duration_since(self.dvr_last_tick) >= Duration::from_millis(850) {
            self.dvr_last_tick = now;
            if !self.timeline_frames.is_empty() {
                let next = match self.dvr_selected_index {
                    Some(i) if i + 1 < self.timeline_frames.len() => i + 1,
                    _ => {
                        self.dvr_playing = false;
                        self.timeline_frames.len() - 1
                    }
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
                let succeeded = next_oauth.state == "success";
                self.oauth_status = next_oauth;
                self.sanitized_config = CONFIG_STORE.get_sanitized_config();
                if succeeded {
                    self.provider_banner =
                        Some((true, "Signed in with ChatGPT Subscription!".into()));
                    self.refresh_openai_models_for_mode(OpenAISubMode::Subscription, cx);
                }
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
                && let Some(next_img) = rgba_to_render_image(&frame)
            {
                if let Some(prev) = self.current_render_image.replace(next_img) {
                    let _ = window.drop_image(prev);
                }
                self.current_frame_seq = frame.seq;
            }
        } else if let Some(prev) = self.current_render_image.take() {
            let _ = window.drop_image(prev);
            self.current_frame_seq = 0;
        }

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

    pub fn copy_to_local(&mut self, tag: &str, text: &str, cx: &mut Context<Self>) {
        if let Ok(mut cb) = arboard::Clipboard::new() {
            let _ = cb.set_text(text.to_string());
        }
        self.copied_badge = Some((tag.to_string(), Instant::now() + Duration::from_millis(1800)));
        cx.notify();
    }

    pub fn is_copied(&self, tag: &str) -> bool {
        self.copied_badge
            .as_ref()
            .map(|(t, exp)| t == tag && Instant::now() < *exp)
            .unwrap_or(false)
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
        let _tokio_guard = self.tokio_rt.enter();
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

    pub fn attach_session(
        &mut self,
        sess: Arc<GuacSession>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
        self.host_switcher_open = false;
        self.refresh_all_snapshots(cx);
        window.focus(&self.viewport_focus);
    }

    pub fn reconnect_active_session(&mut self, cx: &mut Context<Self>) {
        let _tokio_guard = self.tokio_rt.enter();
        if let Some(ref s) = self.active_session {
            s.reconnect();
            self.current_frame_seq = 0;
            self.refresh_all_snapshots(cx);
        }
    }

    pub fn match_viewport_size(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let (Some(b), Some(s)) = (self.viewport_bounds.get(), self.active_session.clone()) {
            let vw: f32 = b.size.width.into();
            let vh: f32 = b.size.height.into();
            let target_w = ((vw.round() as u32).saturating_sub(20)).clamp(800, 2560);
            let target_h = ((vh.round() as u32).saturating_sub(20)).clamp(600, 1600);
            let (nw, nh) = s.request_resize(target_w, target_h);
            self.resize_w_input
                .update(cx, |st, cx| st.set_value(nw.to_string(), window, cx));
            self.resize_h_input
                .update(cx, |st, cx| st.set_value(nh.to_string(), window, cx));
            self.refresh_all_snapshots(cx);
        }
    }

    pub fn detach_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.release_held_modifiers(cx);
        self.active_session_id = None;
        self.active_session = None;
        self.event_rx = None;
        self.current_frame_seq = 0;
        self.hover_coords = None;
        self.timeline_frames.clear();
        self.mcp_activities.clear();
        self.transferred_files.clear();
        self.recorded_actions.clear();
        self.dvr_selected_index = None;
        self.dvr_playing = false;
        self.dvr_zoom_open = false;
        if let Some(prev) = self.current_render_image.take() {
            let _ = window.drop_image(prev);
        }
        if let Some(prev) = self.dvr_preview_image.take() {
            let _ = window.drop_image(prev);
        }
        self.dvr_preview_id = None;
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

    /// Coalesced mouse move handler: sends pure hover at <=60 Hz (button drags immediately)
    /// and updates the `(x, y)` HUD pill at <=15 Hz to avoid full-tree GPUI re-layouts on every pixel.
    pub fn handle_viewport_mouse_move(&mut self, rx: i32, ry: i32, cx: &mut Context<Self>) {
        let now = Instant::now();
        let coords_changed = self.hover_coords != Some((rx, ry));
        if coords_changed {
            self.hover_coords = Some((rx, ry));
            if now.duration_since(self.last_hover_notify) >= Duration::from_millis(66) {
                self.last_hover_notify = now;
                cx.notify();
            }
        }
        if let Some(ref s) = self.active_session
            && (self.pressed_mouse_mask != 0
                || now.duration_since(self.last_hover_send) >= Duration::from_millis(16))
        {
            self.last_hover_send = now;
            s.send_human_mouse(rx, ry, i32::from(self.pressed_mouse_mask));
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

    pub fn handle_viewport_key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        // Esc stops an active autonomous agent run immediately (human takeover)
        if event.keystroke.key.eq_ignore_ascii_case("escape")
            && let Some(ref run) = self.active_run
            && matches!(
                run.status,
                agentguac_core::types::AgentRunStatus::Running
                    | agentguac_core::types::AgentRunStatus::AwaitingApproval
            )
        {
            AGENT_RUNNER.stop_run();
            self.show_toast("Agent stopped — human takeover", "warning", cx);
            self.refresh_all_snapshots(cx);
            return;
        }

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

    pub fn handle_modifiers_changed(
        &mut self,
        event: &ModifiersChangedEvent,
        _cx: &mut Context<Self>,
    ) {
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
        self.host_modal_transport = HostTransport::Direct;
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
        set(&self.host_modal_inputs.description, "", window, cx);
        set(&self.host_modal_inputs.hostname, "", window, cx);
        set(&self.host_modal_inputs.port, "3389", window, cx);
        set(&self.host_modal_inputs.username, "", window, cx);
        set(&self.host_modal_inputs.password, "", window, cx);
        set(&self.host_modal_inputs.domain, "", window, cx);
        set(&self.host_modal_inputs.width, "1280", window, cx);
        set(&self.host_modal_inputs.height, "720", window, cx);
        set(&self.host_modal_inputs.dpi, "96", window, cx);
        set(&self.host_modal_inputs.guacd_host, "", window, cx);
        set(&self.host_modal_inputs.guacd_port, "", window, cx);

        self.host_switcher_open = false;
        self.host_modal_open = true;
        cx.notify();
    }

    pub fn open_edit_host_modal(
        &mut self,
        host_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(h) = CONFIG_STORE.get_host(host_id) else {
            return;
        };
        self.host_modal_edit_id = Some(h.id.clone());
        self.host_modal_protocol = h.protocol;
        self.host_modal_transport = h.effective_transport();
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
        set(
            &self.host_modal_inputs.description,
            h.description.unwrap_or_default(),
            window,
            cx,
        );
        set(&self.host_modal_inputs.hostname, h.hostname, window, cx);
        set(&self.host_modal_inputs.port, h.port.to_string(), window, cx);
        set(
            &self.host_modal_inputs.username,
            h.username.unwrap_or_default(),
            window,
            cx,
        );
        set(&self.host_modal_inputs.password, String::new(), window, cx);
        set(
            &self.host_modal_inputs.domain,
            h.domain.unwrap_or_default(),
            window,
            cx,
        );
        set(
            &self.host_modal_inputs.width,
            h.width.unwrap_or(1280).to_string(),
            window,
            cx,
        );
        set(
            &self.host_modal_inputs.height,
            h.height.unwrap_or(720).to_string(),
            window,
            cx,
        );
        set(
            &self.host_modal_inputs.dpi,
            h.dpi.unwrap_or(96).to_string(),
            window,
            cx,
        );
        set(
            &self.host_modal_inputs.guacd_host,
            h.guacd_host.unwrap_or_default(),
            window,
            cx,
        );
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
        let hostname = if self.host_modal_protocol == HostProtocol::Sandbox {
            "sandbox.local".to_string()
        } else {
            get(&self.host_modal_inputs.hostname, cx).trim().to_string()
        };
        if name.is_empty() || hostname.is_empty() {
            self.show_toast("Name and hostname are required.", "warning", cx);
            return;
        }
        let description = {
            let d = get(&self.host_modal_inputs.description, cx).trim().to_string();
            if d.is_empty() { None } else { Some(d) }
        };
        let port = get(&self.host_modal_inputs.port, cx).trim().parse::<u16>().ok();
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
            description,
            protocol: Some(self.host_modal_protocol),
            transport: Some(self.host_modal_transport),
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

    pub fn start_agent_run_with_goal(
        &mut self,
        goal: String,
        mode: AutonomyMode,
        clear_input: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        let _tokio_guard = self.tokio_rt.enter();
        let Some(ref sess_id) = self.active_session_id else {
            return;
        };
        let trimmed = goal.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        let _ = CONFIG_STORE.update_agent_defaults(json!({
            "autonomyMode": mode,
            "maxSteps": self.agent_max_steps,
            "gridOverlayForVision": self.agent_grid_overlay,
        }));
        match AGENT_RUNNER.start_run(StartAgentRunInput {
            session_id: sess_id.clone(),
            goal: trimmed,
            provider: None,
            autonomy_mode: Some(mode),
            max_steps: Some(self.agent_max_steps),
            grid_overlay: Some(self.agent_grid_overlay),
        }) {
            Ok(run) => {
                self.active_run = Some(run);
                if let Some(window) = clear_input {
                    self.agent_goal_input
                        .update(cx, |s, cx| s.set_value(String::new(), window, cx));
                }
                cx.notify();
            }
            Err(e) => self.show_toast(e, "warning", cx),
        }
    }

    pub fn start_agent_run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let goal = self.agent_goal_input.read(cx).value().to_string();
        self.start_agent_run_with_goal(goal, self.agent_autonomy_mode, Some(window), cx);
    }

    pub fn inject_text(&mut self, as_paste: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sess) = self.active_session.clone() else {
            return;
        };
        let text = self.control_inputs.type_text.read(cx).value().to_string();
        if text.is_empty() {
            return;
        }
        self.control_inputs
            .type_text
            .update(cx, |s, cx| s.set_value(String::new(), window, cx));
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

    pub fn replay_recorded_actions(&mut self, cx: &mut Context<Self>) {
        let Some(sess) = self.active_session.clone() else {
            return;
        };
        let actions: Vec<DesktopAction> = self
            .recorded_actions
            .iter()
            .map(|r| r.action.clone())
            .collect();
        if actions.is_empty() {
            return;
        }
        let rt = self.tokio_rt.clone();
        let weak = cx.entity().downgrade();
        self.show_toast(format!("Replaying {} recorded actions…", actions.len()), "info", cx);
        cx.spawn(async move |_, cx| {
            let count = actions.len();
            let _ = rt
                .spawn(async move {
                    for act in actions {
                        let _ = sess.execute_action(act, ActionSource::Human).await;
                        tokio::time::sleep(Duration::from_millis(120)).await;
                    }
                })
                .await;
            let _ = weak.update(cx, |this, cx| {
                this.show_toast(format!("Replayed {count} actions"), "info", cx);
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
            self.show_toast("Clipboard pushed to Windows PC", "info", cx);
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
        self.show_toast("Copied remote clipboard to local PC", "info", cx);
    }

    pub fn paste_from_local_clipboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Ok(mut cb) = arboard::Clipboard::new()
            && let Ok(txt) = cb.get_text()
        {
            self.clipboard_input
                .update(cx, |st, cx| st.set_value(txt.clone(), window, cx));
            if let Some(ref s) = self.active_session {
                s.set_clipboard(&txt);
            }
            self.show_toast("Local → PC clipboard synced!", "info", cx);
            return;
        }
        self.show_toast("Local clipboard is empty or unavailable", "warning", cx);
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
                    Ok(()) => {
                        this.show_toast(format!("Saved PNG snapshot to {}", path.display()), "info", cx)
                    }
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
                .spawn(async move { rfd::FileDialog::new().pick_files() })
                .await;
            let Some(paths) = picked else {
                return;
            };
            let mut uploaded = 0usize;
            for path in paths {
                let fname = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("upload.bin")
                    .to_string();
                if let Ok(bytes) = std::fs::read(&path)
                    && sess.save_transferred_file(&fname, &bytes).is_ok()
                {
                    uploaded += 1;
                }
            }
            let _ = weak.update(cx, |this, cx| {
                if uploaded > 0 {
                    this.show_toast(format!("Uploaded {uploaded} file(s)"), "info", cx);
                    this.refresh_all_snapshots(cx);
                }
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
                && sess.save_transferred_file(fname, &bytes).is_ok()
            {
                count += 1;
            }
        }
        if count > 0 {
            self.refresh_all_snapshots(cx);
            self.show_toast(format!("Transferred {count} file(s) to AgentGuac drive"), "info", cx);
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
                this.openai_models_source = oai.1.to_string();
                this.ollama_discovery = Some(ollama_res);
                this.sanitized_config = CONFIG_STORE.get_sanitized_config();
                cx.notify();
            });
        })
        .detach();
    }

    pub fn select_provider_card(
        &mut self,
        subtab: ProvidersSubTab,
        provider: ProviderId,
        cx: &mut Context<Self>,
    ) {
        self.providers_subtab = subtab;
        self.anthropic_model_dropdown_open = false;
        self.openai_model_dropdown_open = false;
        let _ = CONFIG_STORE.update_agent_defaults(json!({ "activeProvider": provider }));
        self.sanitized_config = CONFIG_STORE.get_sanitized_config();
        if provider == ProviderId::OpenAISub {
            self.refresh_openai_models_for_mode(self.openai_mode_draft, cx);
        }
        cx.notify();
    }

    pub fn refresh_openai_models_for_mode(
        &mut self,
        mode: OpenAISubMode,
        cx: &mut Context<Self>,
    ) {
        let rt = self.tokio_rt.clone();
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let (models, src) = rt
                .spawn(openai_sub::fetch_openai_sub_models_for_mode(mode))
                .await
                .unwrap_or_default();
            let _ = weak.update(cx, |this, cx| {
                this.openai_models = models;
                this.openai_models_source = src.to_string();
                this.sanitized_config = CONFIG_STORE.get_sanitized_config();
                cx.notify();
            });
        })
        .detach();
    }

    pub fn test_provider_connection(&mut self, provider: ProviderId, cx: &mut Context<Self>) {
        self.provider_testing = true;
        self.provider_banner = None;
        cx.notify();
        let rt = self.tokio_rt.clone();
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let res = rt
                .spawn(agentguac_core::agent::providers::test_provider(provider))
                .await
                .unwrap_or_else(|e| Err(e.to_string()));
            let _ = weak.update(cx, |this, cx| {
                this.provider_testing = false;
                this.provider_banner = Some(match res {
                    Ok(msg) => (true, msg),
                    Err(err) => (false, err),
                });
                this.sanitized_config = CONFIG_STORE.get_sanitized_config();
                cx.notify();
            });
        })
        .detach();
    }

    pub fn save_and_probe_guacd(&mut self, cx: &mut Context<Self>) {
        let gh = self.provider_inputs.guacd_host.read(cx).value().trim().to_string();
        let gp = self
            .provider_inputs
            .guacd_port
            .read(cx)
            .value()
            .trim()
            .parse::<u16>()
            .ok();
        let updated = CONFIG_STORE.update_guacd_config(if gh.is_empty() { None } else { Some(gh) }, gp);
        let host = updated.host.clone();
        let port = updated.port;
        self.sanitized_config = CONFIG_STORE.get_sanitized_config();
        self.provider_banner = Some((true, format!("Probing Apache guacd at {host}:{port}…")));
        cx.notify();

        let rt = self.tokio_rt.clone();
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let probe = rt
                .spawn(async move { probe_guacd(&host, port, 2500).await })
                .await
                .ok();
            let _ = weak.update(cx, |this, cx| {
                if let Some(p) = probe {
                    let msg = if p.reachable {
                        format!(
                            "Apache guacd online at {}:{} ({}, {}ms).",
                            p.host,
                            p.port,
                            p.protocol_version.as_deref().unwrap_or("ready"),
                            p.latency_ms.unwrap_or(0)
                        )
                    } else {
                        p.error
                            .clone()
                            .unwrap_or_else(|| format!("guacd unreachable at {}:{}", p.host, p.port))
                    };
                    this.provider_banner = Some((p.reachable, msg));
                    this.guacd_probe = Some(p);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn add_saved_region(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ref s) = self.active_session else {
            return;
        };
        let get = |ent: &Entity<InputState>| ent.read(cx).value().to_string();
        let name = get(&self.control_inputs.region_name).trim().to_string();
        if name.is_empty() {
            return;
        }
        let x = get(&self.control_inputs.region_x).trim().parse::<u32>().unwrap_or(0);
        let y = get(&self.control_inputs.region_y).trim().parse::<u32>().unwrap_or(0);
        let width = get(&self.control_inputs.region_w)
            .trim()
            .parse::<u32>()
            .unwrap_or(200)
            .max(1);
        let height = get(&self.control_inputs.region_h)
            .trim()
            .parse::<u32>()
            .unwrap_or(200)
            .max(1);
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
                self.control_inputs
                    .region_name
                    .update(cx, |st, cx| st.set_value(String::new(), window, cx));
                self.refresh_all_snapshots(cx);
                self.show_toast(format!("Saved region \"{name}\""), "info", cx);
            }
            Err(e) => self.show_toast(e, "warning", cx),
        }
    }

    pub fn toggle_blocked_hotkey(&mut self, sig: &str, cx: &mut Context<Self>) {
        let Some(ref s) = self.active_session else {
            return;
        };
        let mut current = CONFIG_STORE
            .get_host(&s.host.id)
            .and_then(|h| h.guardrails)
            .unwrap_or_default();
        if current.blocked_hotkeys.iter().any(|k| k == sig) {
            current.blocked_hotkeys.retain(|k| k != sig);
        } else {
            current.blocked_hotkeys.push(sig.to_string());
        }
        let _ = CONFIG_STORE.update_host_guardrails(&s.host.id, Some(current.blocked_hotkeys), None);
        self.refresh_all_snapshots(cx);
    }

    pub fn add_protected_zone(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ref s) = self.active_session else {
            return;
        };
        let get = |ent: &Entity<InputState>| ent.read(cx).value().to_string();
        let name = get(&self.control_inputs.zone_name).trim().to_string();
        if name.is_empty() {
            return;
        }
        let x = get(&self.control_inputs.zone_x).trim().parse::<i32>().unwrap_or(0);
        let y = get(&self.control_inputs.zone_y).trim().parse::<i32>().unwrap_or(0);
        let width = get(&self.control_inputs.zone_w)
            .trim()
            .parse::<u32>()
            .unwrap_or(120)
            .max(1);
        let height = get(&self.control_inputs.zone_h)
            .trim()
            .parse::<u32>()
            .unwrap_or(60)
            .max(1);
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
        self.control_inputs
            .zone_name
            .update(cx, |st, cx| st.set_value(String::new(), window, cx));
        self.refresh_all_snapshots(cx);
        self.show_toast(format!("Protected zone \"{name}\" saved"), "info", cx);
    }

    pub fn add_blocked_hotkey(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
        self.control_inputs
            .blocked_hotkey
            .update(cx, |st, cx| st.set_value(String::new(), window, cx));
        self.refresh_all_snapshots(cx);
        self.show_toast(format!("Blocked hotkey \"{hk}\""), "info", cx);
    }

    pub fn save_provider_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let get = |ent: &Entity<InputState>, cx: &App| ent.read(cx).value().to_string();

        let msg = match self.providers_subtab {
            ProvidersSubTab::Anthropic => {
                let key = get(&self.provider_inputs.anthropic_key, cx).trim().to_string();
                let mut patch = json!({
                    "baseUrl": get(&self.provider_inputs.anthropic_base_url, cx).trim(),
                    "model": get(&self.provider_inputs.anthropic_model, cx).trim(),
                    "maxTokens": get(&self.provider_inputs.anthropic_max_tokens, cx).trim().parse::<u32>().unwrap_or(4096),
                    "thinkingBudget": get(&self.provider_inputs.anthropic_thinking, cx).trim().parse::<u32>().unwrap_or(0),
                });
                if !key.is_empty() {
                    patch["apiKey"] = json!(key);
                    self.provider_inputs
                        .anthropic_key
                        .update(cx, |st, cx| st.set_value(String::new(), window, cx));
                }
                let _ = CONFIG_STORE.update_provider_config(ProviderId::Anthropic, patch);
                let _ = CONFIG_STORE
                    .update_agent_defaults(json!({ "activeProvider": ProviderId::Anthropic }));
                "Anthropic settings saved & set active."
            }
            ProvidersSubTab::OpenAISub => {
                let key = get(&self.provider_inputs.openai_api_key, cx).trim().to_string();
                let oauth_tok = get(&self.provider_inputs.openai_oauth_token, cx).trim().to_string();
                let mut patch = json!({
                    "mode": self.openai_mode_draft,
                    "model": get(&self.provider_inputs.openai_model, cx).trim(),
                    "baseUrl": get(&self.provider_inputs.openai_base_url, cx).trim(),
                    "codexBaseUrl": get(&self.provider_inputs.openai_codex_base_url, cx).trim(),
                });
                if !key.is_empty() {
                    patch["apiKey"] = json!(key);
                    self.provider_inputs
                        .openai_api_key
                        .update(cx, |st, cx| st.set_value(String::new(), window, cx));
                }
                if !oauth_tok.is_empty() {
                    patch["oauthAccessToken"] = json!(oauth_tok);
                    self.provider_inputs
                        .openai_oauth_token
                        .update(cx, |st, cx| st.set_value(String::new(), window, cx));
                }
                let _ = CONFIG_STORE.update_provider_config(ProviderId::OpenAISub, patch);
                let _ = CONFIG_STORE
                    .update_agent_defaults(json!({ "activeProvider": ProviderId::OpenAISub }));
                "OpenAI Sub settings saved & set active."
            }
            ProvidersSubTab::LocalHarness => {
                // Honor typed custom minutes even if the user clicked Save directly without pressing Set Mins
                let raw_mins = get(&self.provider_inputs.harness_custom_mins, cx);
                if let Ok(mins) = raw_mins.trim().parse::<u64>() {
                    self.harness_timeout_ms_draft = if mins == 0 {
                        0
                    } else {
                        (mins * 60_000).min(2_147_000_000)
                    };
                }
                let patch = json!({
                    "harness": self.harness_preset_draft,
                    "mode": self.harness_mode_draft,
                    "binaryPath": get(&self.provider_inputs.harness_binary, cx).trim(),
                    "model": get(&self.provider_inputs.harness_model, cx).trim(),
                    "extraArgs": get(&self.provider_inputs.harness_extra_args, cx).trim(),
                    "customCommandTemplate": get(&self.provider_inputs.harness_custom_cmd, cx).trim(),
                    "timeoutMs": self.harness_timeout_ms_draft,
                });
                let _ = CONFIG_STORE.update_provider_config(ProviderId::LocalHarness, patch);
                let _ = CONFIG_STORE
                    .update_agent_defaults(json!({ "activeProvider": ProviderId::LocalHarness }));
                "Local Harness settings saved & set active."
            }
            ProvidersSubTab::Ollama => {
                let raw_url = get(&self.provider_inputs.ollama_base_url, cx);
                let normalized = normalize_ollama_base_url(Some(&raw_url));
                let patch = json!({
                    "baseUrl": normalized,
                    "model": get(&self.provider_inputs.ollama_model, cx).trim(),
                    "numCtx": get(&self.provider_inputs.ollama_num_ctx, cx).trim().parse::<u32>().unwrap_or(16384),
                    "keepAlive": get(&self.provider_inputs.ollama_keep_alive, cx).trim(),
                });
                let _ = CONFIG_STORE.update_provider_config(ProviderId::Ollama, patch);
                let _ = CONFIG_STORE
                    .update_agent_defaults(json!({ "activeProvider": ProviderId::Ollama }));
                "Local Ollama settings saved & set active."
            }
        };

        let gh = get(&self.provider_inputs.guacd_host, cx).trim().to_string();
        let gp = get(&self.provider_inputs.guacd_port, cx).trim().parse::<u16>().ok();
        CONFIG_STORE.update_guacd_config(if gh.is_empty() { None } else { Some(gh) }, gp);

        self.provider_banner = Some((true, msg.to_string()));
        self.refresh_all_snapshots(cx);
        self.trigger_discovery(cx);
    }

    pub fn open_system_url(&self, url: &str) {
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt as _;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            let _ = std::process::Command::new("cmd.exe")
                .args(["/c", "start", "", url])
                .creation_flags(CREATE_NO_WINDOW)
                .spawn();
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = std::process::Command::new("xdg-open").arg(url).spawn();
        }
    }
}
