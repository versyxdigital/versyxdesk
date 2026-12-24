use crate::desktop::canvas::{RgbaCanvas, TextAlign};
use crate::desktop::framebuffer::encode_rgba_as_png;
use crate::desktop::keysyms::keysym;
use crate::desktop::protocol::{
    DesktopInstruction, InstructionParser, encode_clipboard_stream, encode_image_stream,
    encode_instruction_owned,
};
use crate::desktop::ui_tree::{
    UiElementNode, UiInspectScope, UiRect, UiTreeRequestPayload, UiTreeResponsePayload,
};
use crate::types::{RemoteWindowInfo, RgbaFrame, ScreenRegion};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use tokio::sync::{broadcast, watch};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppId {
    Notepad,
    Powershell,
    Calculator,
    Explorer,
    Settings,
    Run,
}

impl AppId {
    fn as_str(self) -> &'static str {
        match self {
            AppId::Notepad => "notepad",
            AppId::Powershell => "powershell",
            AppId::Calculator => "calculator",
            AppId::Explorer => "explorer",
            AppId::Settings => "settings",
            AppId::Run => "run",
        }
    }

    fn process_name(self) -> &'static str {
        match self {
            AppId::Notepad => "notepad.exe",
            AppId::Powershell => "powershell.exe",
            AppId::Calculator => "CalculatorApp.exe",
            AppId::Explorer => "explorer.exe",
            AppId::Settings => "SystemSettings.exe",
            AppId::Run => "explorer.exe",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExplorerFolder {
    Desktop,
    Documents,
    Downloads,
}

impl ExplorerFolder {
    fn as_str(self) -> &'static str {
        match self {
            ExplorerFolder::Desktop => "Desktop",
            ExplorerFolder::Documents => "Documents",
            ExplorerFolder::Downloads => "Downloads",
        }
    }
}

#[derive(Debug, Clone)]
struct DesktopWindow {
    id: String,
    hwnd: u64,
    app: AppId,
    title: String,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    z_index: u64,
    minimized: bool,
}

#[derive(Debug, Clone)]
struct VirtualFile {
    name: String,
    folder: ExplorerFolder,
    content: String,
    modified: String,
}

#[derive(Debug, Clone)]
struct CalcState {
    display: String,
    accumulator: Option<f64>,
    operator: Option<char>,
    reset_on_next_digit: bool,
    expression: String,
}

#[derive(Clone)]
enum HitAction {
    SelectIcon(AppId),
    OpenApp(AppId),
    ToggleStartMenu,
    MinimizeWindow(String),
    CloseWindow(String),
    FocusWindow(String),
    SaveNotepad,
    ClearNotepad,
    PressCalc(String),
    SelectFolder(ExplorerFolder),
    OpenExplorerFile(String),
    ExecRun,
    CloseRun,
}

#[derive(Clone)]
struct HitRegion {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    on_click: Option<HitAction>,
    on_double_click: Option<HitAction>,
}

#[derive(Debug, Clone)]
pub enum SandboxEvent {
    Instruction(String),
    Clipboard(String),
    Closed,
}

pub struct SandboxDesktopSession {
    width: u32,
    height: u32,
    closed: bool,
    parser: InstructionParser,
    stream_seq: i32,
    z_seq: u64,
    win_seq: u64,

    windows: Vec<DesktopWindow>,
    focused_window_id: Option<String>,
    start_menu_open: bool,
    selected_desktop_icon: Option<AppId>,
    active_explorer_folder: ExplorerFolder,

    notepad_file_name: String,
    notepad_text: String,
    notepad_select_all: bool,
    ps_history: Vec<String>,
    ps_input: String,
    run_input: String,
    calc: CalcState,
    files: Vec<VirtualFile>,

    mouse_x: i32,
    mouse_y: i32,
    last_button_mask: i32,
    last_click_at: std::time::Instant,
    last_click_x: i32,
    last_click_y: i32,
    dragging_window: Option<(String, i32, i32)>,
    pressed_modifiers: HashSet<u32>,
    win_combo_used: bool,
    pub clipboard_text: String,
    incoming_clipboard: HashMap<i32, Vec<u8>>,
    hit_regions: Vec<HitRegion>,

    last_png: Option<Vec<u8>>,
    wallpaper_cache: Option<(u32, u32, Vec<u8>)>,
    wire_stream_enabled: bool,
    latest_frame: Arc<RgbaFrame>,
    frame_seq: u64,
    frame_tx: watch::Sender<Arc<RgbaFrame>>,
    event_tx: broadcast::Sender<SandboxEvent>,
}

impl SandboxDesktopSession {
    pub fn new(width: u32, height: u32) -> Self {
        let w = width.clamp(800, 2560);
        let h = height.clamp(600, 1600);
        let initial_frame = Arc::new(RgbaFrame {
            width: w,
            height: h,
            data: Arc::new(vec![0u8; (w * h * 4) as usize]),
            seq: 0,
        });
        let (frame_tx, _) = watch::channel(initial_frame.clone());
        let (event_tx, _) = broadcast::channel(256);

        let mut s = Self {
            width: w,
            height: h,
            closed: false,
            parser: InstructionParser::new(),
            stream_seq: 10,
            z_seq: 10,
            win_seq: 1,
            windows: Vec::new(),
            focused_window_id: None,
            start_menu_open: false,
            selected_desktop_icon: None,
            active_explorer_folder: ExplorerFolder::Documents,
            notepad_file_name: "welcome.txt".to_string(),
            notepad_text: concat!(
                "Welcome to VersyxDesk - Windows 11 Agent Sandbox!\n\n",
                "This desktop is rendered by the built-in VersyxDesk Windows 11 simulator.\n",
                "Try asking the AI agent in the sidebar to:\n",
                "  - Edit this note or write a summary\n",
                "  - Open Calculator and compute an equation\n",
                "  - Open PowerShell and run \"systeminfo\" or \"ipconfig\"\n",
                "  - Browse File Explorer or press Win+R\n",
            )
            .to_string(),
            notepad_select_all: false,
            ps_history: vec![
                "Windows PowerShell".to_string(),
                "Copyright (C) Microsoft Corporation. All rights reserved.".to_string(),
                String::new(),
                "VersyxDesk Virtual Host: WIN11-AGENT-01 (Native Remote Desktop Engine Ready)".to_string(),
                "Type \"help\" for available commands.".to_string(),
                String::new(),
            ],
            ps_input: String::new(),
            run_input: String::new(),
            calc: CalcState {
                display: "0".to_string(),
                accumulator: None,
                operator: None,
                reset_on_next_digit: false,
                expression: String::new(),
            },
            files: vec![
                VirtualFile {
                    name: "welcome.txt".into(),
                    folder: ExplorerFolder::Documents,
                    content: "Welcome to VersyxDesk - Windows 11 Agent Sandbox!\n\nThis desktop is rendered by the built-in VersyxDesk Windows 11 simulator.\n".into(),
                    modified: "Today, 09:15".into(),
                },
                VirtualFile {
                    name: "quarterly-metrics.txt".into(),
                    folder: ExplorerFolder::Documents,
                    content: "Q4 Operations Summary\n=====================\nActive Windows Nodes: 14\nAutomated Tasks Completed: 1,284\nMedian Task Latency: 11.4s\nRemote Desktop Uptime: 99.98%\n".into(),
                    modified: "Yesterday, 16:40".into(),
                },
                VirtualFile {
                    name: "deploy-checklist.txt".into(),
                    folder: ExplorerFolder::Desktop,
                    content: "Windows RDP Agent Checklist\n[x] Enable Remote Desktop (3389)\n[x] Configure Direct RDP / VNC host\n[x] Connect VersyxDesk workbench\n[ ] Run autonomous verification task\n".into(),
                    modified: "Today, 08:02".into(),
                },
                VirtualFile {
                    name: "agent-telemetry.log".into(),
                    folder: ExplorerFolder::Downloads,
                    content: "[08:00:01] INFO  VersyxDesk session established (1280x720 @ 32bpp)\n[08:00:02] INFO  MCP server listening on /mcp\n[08:00:05] INFO  Clipboard bridge synchronized\n".into(),
                    modified: "Today, 08:00".into(),
                },
            ],
            mouse_x: (w / 2) as i32,
            mouse_y: (h / 2) as i32,
            last_button_mask: 0,
            last_click_at: std::time::Instant::now() - std::time::Duration::from_secs(10),
            last_click_x: 0,
            last_click_y: 0,
            dragging_window: None,
            pressed_modifiers: HashSet::new(),
            win_combo_used: false,
            clipboard_text: String::new(),
            incoming_clipboard: HashMap::new(),
            hit_regions: Vec::new(),
            last_png: None,
            wallpaper_cache: None,
            wire_stream_enabled: true,
            latest_frame: initial_frame,
            frame_seq: 0,
            frame_tx,
            event_tx,
        };
        s.open_app(AppId::Notepad);
        s.flush_frame();
        s
    }

    pub fn subscribe_events(&self) -> broadcast::Receiver<SandboxEvent> {
        self.event_tx.subscribe()
    }

    pub fn subscribe_frames(&self) -> watch::Receiver<Arc<RgbaFrame>> {
        self.frame_tx.subscribe()
    }

    pub fn latest_rgba_frame(&self) -> Arc<RgbaFrame> {
        self.latest_frame.clone()
    }

    pub fn get_dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// Lists all open Sandbox windows ordered front-to-back (synthetic monotonic HWNDs `1..N`).
    pub fn list_windows(&self) -> Vec<RemoteWindowInfo> {
        let mut sorted: Vec<&DesktopWindow> = self.windows.iter().collect();
        sorted.sort_by(|a, b| {
            a.minimized
                .cmp(&b.minimized)
                .then_with(|| b.z_index.cmp(&a.z_index))
        });
        sorted
            .into_iter()
            .map(|w| self.window_to_remote_info(w))
            .collect()
    }

    /// Restores and focuses an open Sandbox window by its synthetic `hwnd`, re-rendering immediately
    /// so `RgbaFrame.seq` advances for cooperative screenshot freshness barriers.
    pub fn focus_window_by_hwnd(&mut self, hwnd: u64) -> Result<RemoteWindowInfo, String> {
        if hwnd == 0 {
            return Err("Invalid window handle (0).".into());
        }
        let Some(idx) = self.windows.iter().position(|w| w.hwnd == hwnd) else {
            return Err(format!("Sandbox window (hwnd {hwnd}) not found."));
        };
        self.start_menu_open = false;
        self.z_seq += 1;
        self.windows[idx].minimized = false;
        self.windows[idx].z_index = self.z_seq;
        let id = self.windows[idx].id.clone();
        self.focused_window_id = Some(id);
        let info = self.window_to_remote_info(&self.windows[idx]);
        self.flush_frame();
        Ok(info)
    }

    fn window_to_remote_info(&self, w: &DesktopWindow) -> RemoteWindowInfo {
        let max_x = self.width.saturating_sub(1);
        let max_y = self.height.saturating_sub(1);
        let x = (w.x.max(0) as u32).min(max_x);
        let y = (w.y.max(0) as u32).min(max_y);
        let width = (w.w.max(1) as u32).min(self.width.saturating_sub(x).max(1));
        let height = (w.h.max(1) as u32).min(self.height.saturating_sub(y).max(1));
        RemoteWindowInfo {
            hwnd: w.hwnd,
            title: w.title.clone(),
            process_name: Some(w.app.process_name().to_string()),
            rect: ScreenRegion {
                x,
                y,
                width,
                height,
            },
            focused: !w.minimized && self.focused_window_id.as_deref() == Some(w.id.as_str()),
            minimized: w.minimized,
        }
    }

    pub fn set_wire_stream_enabled(&mut self, enabled: bool) {
        self.wire_stream_enabled = enabled;
    }

    pub fn start(&mut self) {
        if self.closed {
            return;
        }
        self.send_to_client(encode_instruction_owned("name", ["VersyxDesk Sandbox"]));
        self.send_to_client(encode_instruction_owned(
            "size",
            ["0".to_string(), self.width.to_string(), self.height.to_string()],
        ));
        self.flush_frame();
    }

    pub fn close(&mut self) {
        if self.closed {
            return;
        }
        self.closed = true;
        let _ = self.event_tx.send(SandboxEvent::Closed);
    }

    pub fn capture_png(&mut self) -> Vec<u8> {
        if let Some(ref png) = self.last_png {
            return png.clone();
        }
        let png = encode_rgba_as_png(
            self.latest_frame.width,
            self.latest_frame.height,
            &self.latest_frame.data,
        )
        .unwrap_or_default();
        self.last_png = Some(png.clone());
        png
    }

    pub fn receive_from_client(&mut self, raw: &str) {
        if self.closed {
            return;
        }
        let instructions = self.parser.receive(raw);
        for instr in instructions {
            self.handle_instruction(&instr);
        }
    }

    fn send_to_client(&self, raw: String) {
        if !self.closed {
            let _ = self.event_tx.send(SandboxEvent::Instruction(raw));
        }
    }

    fn handle_instruction(&mut self, instr: &DesktopInstruction) {
        match instr.opcode.as_str() {
            "mouse" => {
                if let (Some(Ok(x)), Some(Ok(y)), Some(Ok(mask))) = (
                    instr.args.first().map(|s| s.parse::<i32>()),
                    instr.args.get(1).map(|s| s.parse::<i32>()),
                    instr.args.get(2).map(|s| s.parse::<i32>()),
                ) {
                    self.handle_mouse(x, y, mask);
                }
            }
            "key" => {
                if let (Some(Ok(ks)), Some(Ok(pressed))) = (
                    instr.args.first().map(|s| s.parse::<u32>()),
                    instr.args.get(1).map(|s| s.parse::<i32>()),
                ) {
                    self.handle_key(ks, pressed == 1);
                }
            }
            "size" => {
                let w = instr.args.first().and_then(|s| s.parse::<u32>().ok()).unwrap_or(1280);
                let h = instr.args.get(1).and_then(|s| s.parse::<u32>().ok()).unwrap_or(720);
                let next_w = w.min(2560);
                let next_h = h.min(1600);
                if next_w >= 800 && next_h >= 600 && (next_w != self.width || next_h != self.height) {
                    self.width = next_w;
                    self.height = next_h;
                    self.send_to_client(encode_instruction_owned(
                        "size",
                        ["0".to_string(), self.width.to_string(), self.height.to_string()],
                    ));
                    self.flush_frame();
                }
            }
            "clipboard" => {
                let stream_idx = instr.args.first().and_then(|s| s.parse::<i32>().ok()).unwrap_or(0);
                if self.incoming_clipboard.len() >= 16 && !self.incoming_clipboard.contains_key(&stream_idx) {
                    self.incoming_clipboard.clear();
                }
                self.incoming_clipboard.insert(stream_idx, Vec::new());
                self.send_to_client(encode_instruction_owned(
                    "ack",
                    [stream_idx.to_string(), "OK".to_string(), "0".to_string()],
                ));
            }
            "blob" => {
                const MAX_SANDBOX_CLIPBOARD_BYTES: usize = 1024 * 1024;
                let stream_idx = instr.args.first().and_then(|s| s.parse::<i32>().ok()).unwrap_or(0);
                if let (Some(buf), Some(b64)) = (self.incoming_clipboard.get_mut(&stream_idx), instr.args.get(1))
                    && let Ok(bytes) = STANDARD.decode(b64)
                {
                    if buf.len().saturating_add(bytes.len()) <= MAX_SANDBOX_CLIPBOARD_BYTES {
                        buf.extend_from_slice(&bytes);
                        self.send_to_client(encode_instruction_owned(
                            "ack",
                            [stream_idx.to_string(), "OK".to_string(), "0".to_string()],
                        ));
                    } else {
                        self.incoming_clipboard.remove(&stream_idx);
                    }
                }
            }
            "end" => {
                let stream_idx = instr.args.first().and_then(|s| s.parse::<i32>().ok()).unwrap_or(0);
                if let Some(bytes) = self.incoming_clipboard.remove(&stream_idx) {
                    let text = String::from_utf8_lossy(&bytes).to_string();
                    self.clipboard_text = text.clone();
                    let _ = self.event_tx.send(SandboxEvent::Clipboard(text));
                }
            }
            _ => {}
        }
    }

    pub fn flush_frame(&mut self) {
        if self.closed {
            return;
        }
        let canvas = self.render_canvas();
        let should_stream_wire = self.wire_stream_enabled && self.event_tx.receiver_count() > 0;
        let png = if should_stream_wire {
            Some(encode_rgba_as_png(canvas.width, canvas.height, &canvas.data).unwrap_or_default())
        } else {
            None
        };

        self.frame_seq += 1;
        let frame = Arc::new(RgbaFrame {
            width: canvas.width,
            height: canvas.height,
            data: Arc::new(canvas.data),
            seq: self.frame_seq,
        });
        self.latest_frame = frame.clone();
        self.frame_tx.send_replace(frame);

        if let Some(ref png_bytes) = png {
            let stream_idx = self.stream_seq;
            self.stream_seq += 1;
            for raw in encode_image_stream(stream_idx, 0, "image/png", 0, 0, png_bytes, 6048) {
                self.send_to_client(raw);
            }
            self.send_to_client(encode_instruction_owned(
                "sync",
                [chrono::Utc::now().timestamp_millis().to_string()],
            ));
        }
        self.last_png = png;
    }

    fn push_clipboard_to_client(&mut self, text: String) {
        self.clipboard_text = text.clone();
        let _ = self.event_tx.send(SandboxEvent::Clipboard(text.clone()));
        let stream_idx = self.stream_seq;
        self.stream_seq += 1;
        for raw in encode_clipboard_stream(stream_idx, &text) {
            self.send_to_client(raw);
        }
    }

    fn open_app(&mut self, app: AppId) -> String {
        self.start_menu_open = false;
        if let Some(idx) = self.windows.iter().position(|w| w.app == app) {
            self.z_seq += 1;
            self.windows[idx].minimized = false;
            self.windows[idx].z_index = self.z_seq;
            let id = self.windows[idx].id.clone();
            self.focused_window_id = Some(id.clone());
            return id;
        }

        let (title, x, y, w, h) = match app {
            AppId::Notepad => (format!("{} — Notepad", self.notepad_file_name), 160, 70, 680, 430),
            AppId::Powershell => ("Windows PowerShell".to_string(), 250, 110, 720, 450),
            AppId::Calculator => ("Calculator".to_string(), 840, 90, 330, 470),
            AppId::Explorer => ("File Explorer".to_string(), 150, 88, 740, 460),
            AppId::Settings => ("Settings — System".to_string(), 220, 80, 740, 470),
            AppId::Run => ("Run".to_string(), 40, self.height as i32 - 260, 500, 190),
        };

        self.win_seq += 1;
        self.z_seq += 1;
        let hwnd = self.win_seq.saturating_sub(1).max(1);
        let id = format!("win-{}-{}", app.as_str(), self.win_seq);
        let win = DesktopWindow {
            id: id.clone(),
            hwnd,
            app,
            title,
            x: x.min((self.width as i32 - w - 20).max(20)),
            y: y.min((self.height as i32 - h - 68).max(20)),
            w,
            h,
            z_index: self.z_seq,
            minimized: false,
        };
        self.windows.push(win);
        self.focused_window_id = Some(id.clone());
        id
    }

    fn close_window(&mut self, id: &str) {
        self.windows.retain(|w| w.id != id);
        if self.focused_window_id.as_deref() == Some(id) {
            self.focused_window_id = self
                .sorted_visible_window_ids()
                .last()
                .cloned();
        }
    }

    fn focus_window(&mut self, id: &str) {
        if let Some(w) = self.windows.iter_mut().find(|w| w.id == id) {
            self.z_seq += 1;
            w.minimized = false;
            w.z_index = self.z_seq;
            self.focused_window_id = Some(id.to_string());
        }
    }

    fn sorted_visible_window_ids(&self) -> Vec<String> {
        let mut vis: Vec<&DesktopWindow> = self.windows.iter().filter(|w| !w.minimized).collect();
        vis.sort_by_key(|w| w.z_index);
        vis.into_iter().map(|w| w.id.clone()).collect()
    }

    fn focused_window_app(&self) -> Option<(String, AppId)> {
        let fid = self.focused_window_id.as_deref()?;
        self.windows
            .iter()
            .find(|w| w.id == fid && !w.minimized)
            .map(|w| (w.id.clone(), w.app))
    }

    fn run_hit_action(&mut self, action: HitAction) {
        match action {
            HitAction::SelectIcon(app) => {
                self.selected_desktop_icon = Some(app);
                self.start_menu_open = false;
            }
            HitAction::OpenApp(app) => {
                self.open_app(app);
            }
            HitAction::ToggleStartMenu => {
                self.start_menu_open = !self.start_menu_open;
            }
            HitAction::MinimizeWindow(id) => {
                if let Some(w) = self.windows.iter_mut().find(|w| w.id == id) {
                    w.minimized = true;
                }
                if self.focused_window_id.as_deref() == Some(&id) {
                    self.focused_window_id = self.sorted_visible_window_ids().last().cloned();
                }
            }
            HitAction::CloseWindow(id) => {
                self.close_window(&id);
            }
            HitAction::FocusWindow(id) => {
                self.start_menu_open = false;
                self.focus_window(&id);
            }
            HitAction::SaveNotepad => self.save_notepad_file(),
            HitAction::ClearNotepad => {
                self.notepad_text.clear();
                self.notepad_select_all = false;
            }
            HitAction::PressCalc(label) => self.press_calc_button(&label),
            HitAction::SelectFolder(folder) => self.active_explorer_folder = folder,
            HitAction::OpenExplorerFile(name) => {
                if let Some(file) = self.files.iter().find(|f| f.name == name).cloned() {
                    self.notepad_file_name = file.name.clone();
                    self.notepad_text = file.content;
                    self.notepad_select_all = false;
                    let wid = self.open_app(AppId::Notepad);
                    if let Some(w) = self.windows.iter_mut().find(|w| w.id == wid) {
                        w.title = format!("{} — Notepad", file.name);
                    }
                }
            }
            HitAction::ExecRun => self.execute_run_command(),
            HitAction::CloseRun => {
                if let Some(id) = self.windows.iter().find(|w| w.app == AppId::Run).map(|w| w.id.clone()) {
                    self.close_window(&id);
                }
            }
        }
    }

    fn handle_mouse(&mut self, x: i32, y: i32, mask: i32) {
        self.mouse_x = x.clamp(0, self.width as i32 - 1);
        self.mouse_y = y.clamp(0, self.height as i32 - 1);

        let left_now = (mask & 1) != 0;
        let left_prev = (self.last_button_mask & 1) != 0;
        self.last_button_mask = mask;

        if let Some((wid, off_x, off_y)) = self.dragging_window.clone() {
            if !left_now {
                self.dragging_window = None;
            } else if let Some(win) = self.windows.iter_mut().find(|w| w.id == wid) {
                win.x = (self.mouse_x - off_x).clamp(0, (self.width as i32 - 120).max(0));
                win.y = (self.mouse_y - off_y).clamp(0, (self.height as i32 - 90).max(0));
                self.flush_frame();
            }
            return;
        }

        if left_now && !left_prev {
            if self.hit_regions.is_empty() {
                self.render_canvas();
            }

            let now = std::time::Instant::now();
            let dist = (((self.mouse_x - self.last_click_x).pow(2)
                + (self.mouse_y - self.last_click_y).pow(2)) as f64)
                .sqrt();
            let is_double_click =
                now.duration_since(self.last_click_at).as_millis() < 420 && dist < 12.0;
            self.last_click_at = now;
            self.last_click_x = self.mouse_x;
            self.last_click_y = self.mouse_y;

            let hit = self.hit_regions.iter().rev().find(|r| {
                self.mouse_x >= r.x
                    && self.mouse_x <= r.x + r.w
                    && self.mouse_y >= r.y
                    && self.mouse_y <= r.y + r.h
            }).cloned();

            if let Some(r) = hit {
                if is_double_click
                    && let Some(act) = r.on_double_click {
                        self.run_hit_action(act);
                        self.flush_frame();
                        return;
                    }
                if let Some(act) = r.on_click {
                    self.run_hit_action(act);
                    self.flush_frame();
                    return;
                }
            }

            let visible_ids = self.sorted_visible_window_ids();
            for wid in visible_ids.iter().rev() {
                if let Some(w) = self.windows.iter().find(|w| &w.id == wid).cloned()
                    && self.mouse_x >= w.x
                        && self.mouse_x <= w.x + w.w
                        && self.mouse_y >= w.y
                        && self.mouse_y <= w.y + w.h
                    {
                        self.start_menu_open = false;
                        self.focus_window(&w.id);
                        if self.mouse_y <= w.y + 36 {
                            self.dragging_window =
                                Some((w.id, self.mouse_x - w.x, self.mouse_y - w.y));
                        }
                        self.flush_frame();
                        return;
                    }
            }

            self.start_menu_open = false;
            self.selected_desktop_icon = None;
            self.flush_frame();
        }
    }

    fn handle_key(&mut self, ks: u32, pressed: bool) {
        let is_mod = matches!(
            ks,
            keysym::CTRL
                | keysym::CTRL_RIGHT
                | keysym::ALT
                | keysym::ALT_RIGHT
                | keysym::SHIFT
                | keysym::SHIFT_RIGHT
                | keysym::WIN
                | keysym::SUPER_RIGHT
        );

        if is_mod {
            if pressed {
                if ks == keysym::WIN || ks == keysym::SUPER_RIGHT {
                    self.win_combo_used = false;
                }
                self.pressed_modifiers.insert(ks);
            } else {
                let was_win_only = (ks == keysym::WIN || ks == keysym::SUPER_RIGHT)
                    && !self.win_combo_used
                    && self.pressed_modifiers.len() == 1
                    && self.pressed_modifiers.contains(&ks);
                self.pressed_modifiers.remove(&ks);
                if was_win_only {
                    self.start_menu_open = !self.start_menu_open;
                    self.flush_frame();
                }
                if ks == keysym::WIN || ks == keysym::SUPER_RIGHT {
                    self.win_combo_used = false;
                }
            }
            return;
        }

        if !pressed {
            return;
        }

        let has_ctrl = self.pressed_modifiers.contains(&keysym::CTRL)
            || self.pressed_modifiers.contains(&keysym::CTRL_RIGHT);
        let has_alt = self.pressed_modifiers.contains(&keysym::ALT)
            || self.pressed_modifiers.contains(&keysym::ALT_RIGHT);
        let has_win = self.pressed_modifiers.contains(&keysym::WIN)
            || self.pressed_modifiers.contains(&keysym::SUPER_RIGHT);

        if has_win {
            self.win_combo_used = true;
        }

        if has_win
            && let Some(ch) = keysym_to_char(ks).map(|c| c.to_ascii_lowercase()) {
                match ch {
                    'r' => {
                        self.run_input.clear();
                        self.open_app(AppId::Run);
                        self.flush_frame();
                        return;
                    }
                    'e' => {
                        self.open_app(AppId::Explorer);
                        self.flush_frame();
                        return;
                    }
                    'i' => {
                        self.open_app(AppId::Settings);
                        self.flush_frame();
                        return;
                    }
                    'd' => {
                        let any_vis = self.windows.iter().any(|w| !w.minimized);
                        for w in &mut self.windows {
                            w.minimized = any_vis;
                        }
                        if any_vis {
                            self.focused_window_id = None;
                        }
                        self.flush_frame();
                        return;
                    }
                    _ => {}
                }
            }

        if has_alt && ks == keysym::F4 {
            if let Some((wid, _)) = self.focused_window_app() {
                self.close_window(&wid);
                self.flush_frame();
            }
            return;
        }

        if has_alt && ks == keysym::TAB {
            let vis = self.sorted_visible_window_ids();
            if vis.len() > 1 {
                self.focus_window(&vis[0]);
                self.flush_frame();
            }
            return;
        }

        if ks == keysym::ESCAPE && self.start_menu_open {
            self.start_menu_open = false;
            self.flush_frame();
            return;
        }

        if let Some((_, app)) = self.focused_window_app() {
            match app {
                AppId::Notepad => self.handle_notepad_key(ks, has_ctrl),
                AppId::Powershell => self.handle_powershell_key(ks, has_ctrl),
                AppId::Run => self.handle_run_key(ks),
                AppId::Calculator => self.handle_calculator_key(ks),
                AppId::Explorer | AppId::Settings => {}
            }
            self.flush_frame();
        }
    }

    fn handle_notepad_key(&mut self, ks: u32, has_ctrl: bool) {
        if has_ctrl {
            if let Some(ch) = keysym_to_char(ks).map(|c| c.to_ascii_lowercase()) {
                match ch {
                    'a' => self.notepad_select_all = true,
                    'c' => self.push_clipboard_to_client(self.notepad_text.clone()),
                    'v' => {
                        if !self.clipboard_text.is_empty() {
                            if self.notepad_select_all {
                                self.notepad_text = self.clipboard_text.clone();
                                self.notepad_select_all = false;
                            } else {
                                self.notepad_text.push_str(&self.clipboard_text);
                            }
                        }
                    }
                    's' => self.save_notepad_file(),
                    _ => {}
                }
            }
            return;
        }
        match ks {
            keysym::BACKSPACE => {
                if self.notepad_select_all {
                    self.notepad_text.clear();
                    self.notepad_select_all = false;
                } else {
                    self.notepad_text.pop();
                }
            }
            keysym::ENTER => {
                if self.notepad_select_all {
                    self.notepad_text.clear();
                    self.notepad_select_all = false;
                }
                self.notepad_text.push('\n');
            }
            keysym::TAB => {
                if self.notepad_select_all {
                    self.notepad_text.clear();
                    self.notepad_select_all = false;
                }
                self.notepad_text.push_str("  ");
            }
            _ => {
                if let Some(ch) = keysym_to_char(ks) {
                    if self.notepad_select_all {
                        self.notepad_text.clear();
                        self.notepad_select_all = false;
                    }
                    self.notepad_text.push(ch);
                }
            }
        }
    }

    fn save_notepad_file(&mut self) {
        if let Some(existing) = self.files.iter_mut().find(|f| f.name == self.notepad_file_name) {
            existing.content = self.notepad_text.clone();
            existing.modified = "Just now".to_string();
        } else {
            self.files.push(VirtualFile {
                name: self.notepad_file_name.clone(),
                folder: ExplorerFolder::Documents,
                content: self.notepad_text.clone(),
                modified: "Just now".to_string(),
            });
        }
    }

    fn handle_powershell_key(&mut self, ks: u32, has_ctrl: bool) {
        if has_ctrl {
            if let Some(ch) = keysym_to_char(ks).map(|c| c.to_ascii_lowercase()) {
                if ch == 'c' {
                    self.ps_history
                        .push(format!("PS C:\\Users\\Agent> {}^C", self.ps_input));
                    self.ps_input.clear();
                } else if ch == 'v' && !self.clipboard_text.is_empty() {
                    let clean = self.clipboard_text.replace(['\r', '\n'], " ");
                    self.ps_input.push_str(&clean);
                }
            }
            return;
        }
        match ks {
            keysym::BACKSPACE => {
                self.ps_input.pop();
            }
            keysym::ENTER => {
                let cmd = self.ps_input.trim().to_string();
                self.ps_history
                    .push(format!("PS C:\\Users\\Agent> {}", self.ps_input));
                self.ps_input.clear();
                self.execute_powershell_command(&cmd);
            }
            _ => {
                if let Some(ch) = keysym_to_char(ks) {
                    self.ps_input.push(ch);
                }
            }
        }
    }

    fn execute_powershell_command(&mut self, cmd: &str) {
        if cmd.is_empty() {
            return;
        }
        let mut parts = cmd.split_whitespace();
        let raw_verb = parts.next().unwrap_or("");
        let verb = raw_verb.to_lowercase();
        let arg = parts.collect::<Vec<_>>().join(" ");

        match verb.as_str() {
            "help" => {
                self.ps_history.push("Available Sandbox Commands:".into());
                self.ps_history.push("  whoami, hostname, ver, date, pwd, dir, ls, cat <file>, echo <text>".into());
                self.ps_history.push("  systeminfo, ipconfig, ps, cls, notepad [file], calc, explorer, settings".into());
            }
            "whoami" => self.ps_history.push("win11-agent-01\\agent".into()),
            "hostname" => self.ps_history.push("WIN11-AGENT-01".into()),
            "ver" => self.ps_history.push("Microsoft Windows [Version 10.0.26100.2605] (Windows 11 Pro)".into()),
            "pwd" => self.ps_history.push("C:\\Users\\Agent\\Documents".into()),
            "date" | "get-date" => self.ps_history.push(chrono::Local::now().to_string()),
            "dir" | "ls" => {
                self.ps_history.push("Mode   LastWriteTime      Name".into());
                self.ps_history.push("----   -------------      ----".into());
                for f in &self.files {
                    self.ps_history.push(format!(
                        "-a---  {:<18} {}\\{}",
                        f.modified,
                        f.folder.as_str(),
                        f.name
                    ));
                }
            }
            "cat" | "type" | "get-content" => {
                if let Some(m) = self.files.iter().find(|f| f.name.eq_ignore_ascii_case(&arg)) {
                    for line in m.content.lines() {
                        self.ps_history.push(line.to_string());
                    }
                } else {
                    self.ps_history.push(format!("Get-Content : Cannot find file '{arg}'."));
                }
            }
            "echo" | "write-output" => self.ps_history.push(arg),
            "systeminfo" => {
                self.ps_history.push("Host Name:                 WIN11-AGENT-01".into());
                self.ps_history.push("OS Name:                   Microsoft Windows 11 Pro (VersyxDesk Sandbox)".into());
                self.ps_history.push("OS Version:                10.0.26100 N/A Build 26100".into());
                self.ps_history.push("System Type:               x64-based PC".into());
                self.ps_history.push("Total Physical Memory:     16,384 MB".into());
                self.ps_history.push("Remote Protocol:           VersyxDesk Native Engine (RDP / VNC)".into());
                self.ps_history.push(format!("Display Resolution:        {}x{}", self.width, self.height));
            }
            "ipconfig" => {
                self.ps_history.push("Ethernet adapter Ethernet0:".into());
                self.ps_history.push("   Connection-specific DNS Suffix  . : versyxdesk.local".into());
                self.ps_history.push("   IPv4 Address. . . . . . . . . . . : 10.24.0.15".into());
                self.ps_history.push("   Subnet Mask . . . . . . . . . . . : 255.255.255.0".into());
                self.ps_history.push("   Default Gateway . . . . . . . . . : 10.24.0.1".into());
            }
            "ps" | "get-process" => {
                self.ps_history.push("Handles  NPM(K)    WS(M)   ProcessName".into());
                self.ps_history.push("-------  ------    -----   -----------".into());
                self.ps_history.push("    412      28     94.2   explorer".into());
                self.ps_history.push("    298      19     48.6   versyxdesk-core".into());
                self.ps_history.push("    184      14     32.1   powershell".into());
                for w in &self.windows {
                    self.ps_history.push(format!("    120      10     24.0   {}", w.app.as_str()));
                }
            }
            "cls" | "clear" => self.ps_history.clear(),
            "notepad" => {
                if !arg.is_empty() {
                    if let Some(found) = self.files.iter().find(|f| f.name.eq_ignore_ascii_case(&arg)).cloned() {
                        self.notepad_file_name = found.name;
                        self.notepad_text = found.content;
                        self.notepad_select_all = false;
                    } else {
                        self.notepad_file_name = arg;
                        self.notepad_text.clear();
                        self.notepad_select_all = false;
                    }
                }
                self.open_app(AppId::Notepad);
                self.ps_history.push(format!("Launched Notepad ({}).", self.notepad_file_name));
            }
            "calc" | "calculator" => {
                self.open_app(AppId::Calculator);
                self.ps_history.push("Launched Calculator.".into());
            }
            "explorer" => {
                self.open_app(AppId::Explorer);
                self.ps_history.push("Launched File Explorer.".into());
            }
            "settings" => {
                self.open_app(AppId::Settings);
                self.ps_history.push("Launched Windows Settings.".into());
            }
            _ => self.ps_history.push(format!(
                "'{raw_verb}' is not recognized. Type 'help' for supported sandbox commands."
            )),
        }

        if self.ps_history.len() > 80 {
            let drain = self.ps_history.len() - 80;
            self.ps_history.drain(0..drain);
        }
    }

    fn handle_run_key(&mut self, ks: u32) {
        match ks {
            keysym::ESCAPE => {
                if let Some(id) = self.windows.iter().find(|w| w.app == AppId::Run).map(|w| w.id.clone()) {
                    self.close_window(&id);
                }
            }
            keysym::BACKSPACE => {
                self.run_input.pop();
            }
            keysym::ENTER => self.execute_run_command(),
            _ => {
                if let Some(ch) = keysym_to_char(ks) {
                    self.run_input.push(ch);
                }
            }
        }
    }

    fn execute_run_command(&mut self) {
        let cmd = self
            .run_input
            .trim()
            .to_lowercase()
            .trim_end_matches(".exe")
            .to_string();
        if let Some(id) = self.windows.iter().find(|w| w.app == AppId::Run).map(|w| w.id.clone()) {
            self.close_window(&id);
        }
        if cmd.contains("notepad") {
            self.open_app(AppId::Notepad);
        } else if cmd.contains("powershell") || cmd == "pwsh" || cmd == "cmd" {
            self.open_app(AppId::Powershell);
        } else if cmd.contains("calc") {
            self.open_app(AppId::Calculator);
        } else if cmd.contains("explorer") {
            self.open_app(AppId::Explorer);
        } else if cmd.contains("setting") || cmd == "ms-settings:" {
            self.open_app(AppId::Settings);
        } else {
            self.open_app(AppId::Powershell);
            self.execute_powershell_command(&cmd);
        }
    }

    fn handle_calculator_key(&mut self, ks: u32) {
        match ks {
            keysym::ESCAPE => self.press_calc_button("C"),
            keysym::BACKSPACE => self.press_calc_button("BK"),
            keysym::ENTER => self.press_calc_button("="),
            _ => {
                if let Some(ch) = keysym_to_char(ks) {
                    match ch {
                        '0'..='9' | '.' => self.press_calc_button(&ch.to_string()),
                        '+' => self.press_calc_button("+"),
                        '-' => self.press_calc_button("−"),
                        '*' => self.press_calc_button("×"),
                        '/' => self.press_calc_button("÷"),
                        '=' => self.press_calc_button("="),
                        'c' | 'C' => self.press_calc_button("C"),
                        _ => {}
                    }
                }
            }
        }
    }

    fn press_calc_button(&mut self, label: &str) {
        let c = &mut self.calc;
        if label.len() == 1 && label.chars().all(|ch| ch.is_ascii_digit()) {
            if c.reset_on_next_digit || c.display == "0" {
                c.display = label.to_string();
                c.reset_on_next_digit = false;
            } else if c.display.len() < 14 {
                c.display.push_str(label);
            }
            return;
        }
        match label {
            "." => {
                if c.reset_on_next_digit {
                    c.display = "0.".to_string();
                    c.reset_on_next_digit = false;
                } else if !c.display.contains('.') {
                    c.display.push('.');
                }
            }
            "C" => {
                c.display = "0".to_string();
                c.accumulator = None;
                c.operator = None;
                c.reset_on_next_digit = false;
                c.expression.clear();
            }
            "CE" => c.display = "0".to_string(),
            "BK" => {
                if c.display.len() > 1 {
                    c.display.pop();
                } else {
                    c.display = "0".to_string();
                }
            }
            "±" => {
                if c.display != "0" {
                    if c.display.starts_with('-') {
                        c.display.remove(0);
                    } else {
                        c.display.insert(0, '-');
                    }
                }
            }
            "+" | "−" | "×" | "÷" => {
                let op = match label {
                    "+" => '+',
                    "−" => '-',
                    "×" => '*',
                    _ => '/',
                };
                let cur = c.display.parse::<f64>().unwrap_or(0.0);
                if let (Some(acc), Some(prev_op)) = (c.accumulator, c.operator) {
                    if !c.reset_on_next_digit {
                        let res = compute_calc(acc, cur, prev_op);
                        c.accumulator = Some(res);
                        c.display = format_calc_number(res);
                    }
                } else {
                    c.accumulator = Some(cur);
                }
                c.operator = Some(op);
                let acc_val = c.accumulator.unwrap_or(0.0);
                c.expression = format!("{} {}", format_calc_number(acc_val), label);
                c.reset_on_next_digit = true;
            }
            "=" => {
                if let (Some(acc), Some(op)) = (c.accumulator, c.operator) {
                    let cur = c.display.parse::<f64>().unwrap_or(0.0);
                    let sym = match op {
                        '+' => '+',
                        '-' => '−',
                        '*' => '×',
                        _ => '÷',
                    };
                    let res = compute_calc(acc, cur, op);
                    c.expression = format!("{} {} {} =", format_calc_number(acc), sym, format_calc_number(cur));
                    c.display = format_calc_number(res);
                    c.accumulator = None;
                    c.operator = None;
                    c.reset_on_next_digit = true;
                }
            }
            _ => {}
        }
    }

    fn render_canvas(&mut self) -> RgbaCanvas {
        self.hit_regions.clear();
        let mut canvas = RgbaCanvas::new(self.width, self.height);

        self.draw_wallpaper(&mut canvas);
        self.draw_desktop_icons(&mut canvas);

        let visible_ids = self.sorted_visible_window_ids();
        for wid in visible_ids {
            if let Some(win) = self.windows.iter().find(|w| w.id == wid).cloned() {
                let focused = self.focused_window_id.as_deref() == Some(&win.id);
                self.draw_window(&mut canvas, &win, focused);
            }
        }

        if self.start_menu_open {
            self.draw_start_menu(&mut canvas);
        }

        self.draw_taskbar(&mut canvas);
        canvas
    }

    fn draw_wallpaper(&mut self, canvas: &mut RgbaCanvas) {
        let needs_rebuild = match self.wallpaper_cache {
            Some((cw, ch, ref data)) => {
                cw != self.width || ch != self.height || data.len() != canvas.data.len()
            }
            None => true,
        };
        if needs_rebuild {
            let mut bg = RgbaCanvas::new(self.width, self.height);
            bg.fill_diagonal_gradient([6, 12, 31, 255], [12, 27, 61, 255], [7, 16, 36, 255]);
            let cx = self.width as f32 * 0.56;
            let cy = self.height as f32 * 0.48;
            bg.fill_radial_glow(cx, cy, self.width as f32 * 0.44, [56, 189, 248, 72]);
            bg.fill_radial_glow(cx - 140.0, cy + 80.0, self.width as f32 * 0.32, [34, 197, 94, 42]);
            bg.draw_text(
                "Windows 11 Pro • VersyxDesk Sandbox",
                self.width as i32 - 18,
                18,
                1,
                [255, 255, 255, 95],
                TextAlign::Right,
            );
            self.wallpaper_cache = Some((self.width, self.height, bg.data));
        }
        if let Some((_, _, ref cached)) = self.wallpaper_cache {
            canvas.data.copy_from_slice(cached);
        }
    }

    fn draw_desktop_icons(&mut self, canvas: &mut RgbaCanvas) {
        let items: [(AppId, &str, &str, [u8; 4]); 5] = [
            (AppId::Explorer, "File Explorer", "DIR", [245, 158, 11, 255]),
            (AppId::Notepad, "Notepad", "TXT", [56, 189, 248, 255]),
            (AppId::Powershell, "PowerShell", "PS>", [37, 99, 235, 255]),
            (AppId::Calculator, "Calculator", "+-=", [16, 185, 129, 255]),
            (AppId::Settings, "Settings", "SYS", [148, 163, 184, 255]),
        ];

        for (idx, (app, label, badge, color)) in items.iter().enumerate() {
            let x = 22;
            let y = 24 + (idx as i32) * 94;
            let w = 86;
            let h = 80;
            if self.selected_desktop_icon == Some(*app) {
                canvas.fill_round_rect(x, y, w, h, 8, [56, 189, 248, 56]);
                canvas.stroke_round_rect(x, y, w, h, 8, [125, 211, 252, 140]);
            }

            let ix = x + 21;
            let iy = y + 8;
            canvas.fill_round_rect(ix, iy, 44, 44, 10, *color);
            canvas.draw_text(badge, ix + 22, iy + 18, 2, [7, 16, 31, 255], TextAlign::Center);
            canvas.draw_text(label, x + w / 2, y + 62, 1, [248, 250, 252, 255], TextAlign::Center);

            self.hit_regions.push(HitRegion {
                x,
                y,
                w,
                h,
                on_click: Some(HitAction::SelectIcon(*app)),
                on_double_click: Some(HitAction::OpenApp(*app)),
            });
        }
    }

    fn draw_window(&mut self, canvas: &mut RgbaCanvas, win: &DesktopWindow, focused: boolean_alias!()) {
        // Subtle shadow
        canvas.fill_round_rect(win.x - 4, win.y + 4, win.w + 8, win.h + 8, 12, [0, 0, 0, 90]);
        // Window body
        canvas.fill_round_rect(win.x, win.y, win.w, win.h, 10, [20, 25, 35, 255]);
        let border = if focused { [125, 211, 252, 110] } else { [255, 255, 255, 34] };
        canvas.stroke_round_rect(win.x, win.y, win.w, win.h, 10, border);

        // Titlebar
        let tb_bg = if focused { [27, 34, 48, 255] } else { [22, 27, 38, 255] };
        canvas.fill_rect(win.x + 1, win.y + 1, win.w - 2, 35, tb_bg);
        canvas.draw_text(&win.title, win.x + 14, win.y + 13, 1, [226, 232, 240, 255], TextAlign::Left);

        let min_x = win.x + win.w - 76;
        let close_x = win.x + win.w - 38;
        canvas.fill_rect(min_x + 12, win.y + 19, 12, 2, [148, 163, 184, 255]);
        self.hit_regions.push(HitRegion {
            x: min_x,
            y: win.y,
            w: 38,
            h: 36,
            on_click: Some(HitAction::MinimizeWindow(win.id.clone())),
            on_double_click: None,
        });

        canvas.draw_line(close_x + 14, win.y + 13, close_x + 24, win.y + 23, [203, 213, 225, 255]);
        canvas.draw_line(close_x + 24, win.y + 13, close_x + 14, win.y + 23, [203, 213, 225, 255]);
        self.hit_regions.push(HitRegion {
            x: close_x,
            y: win.y,
            w: 38,
            h: 36,
            on_click: Some(HitAction::CloseWindow(win.id.clone())),
            on_double_click: None,
        });

        let bx = win.x + 1;
        let by = win.y + 36;
        let bw = win.w - 2;
        let bh = win.h - 37;
        self.hit_regions.push(HitRegion {
            x: bx,
            y: by,
            w: bw,
            h: bh,
            on_click: Some(HitAction::FocusWindow(win.id.clone())),
            on_double_click: None,
        });

        let clip = (bx, by, bw, bh);
        match win.app {
            AppId::Notepad => self.draw_notepad_body(canvas, bx, by, bw, bh, focused, clip),
            AppId::Powershell => self.draw_powershell_body(canvas, bx, by, bw, bh, focused, clip),
            AppId::Calculator => self.draw_calculator_body(canvas, bx, by, bw, bh),
            AppId::Explorer => self.draw_explorer_body(canvas, bx, by, bw, bh, clip),
            AppId::Settings => self.draw_settings_body(canvas, bx, by, bw, bh, clip),
            AppId::Run => self.draw_run_body(canvas, bx, by, bw, bh, focused, clip),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_notepad_body(
        &mut self,
        canvas: &mut RgbaCanvas,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        focused: bool,
        clip: (i32, i32, i32, i32),
    ) {
        canvas.fill_rect(x, y, w, 30, [24, 30, 42, 255]);
        canvas.draw_text("File    Edit    View", x + 14, y + 11, 1, [148, 163, 184, 255], TextAlign::Left);
        self.draw_mini_button(canvas, x + w - 134, y + 4, 56, 22, "Save", [29, 78, 216, 255], HitAction::SaveNotepad);
        self.draw_mini_button(canvas, x + w - 70, y + 4, 56, 22, "Clear", [51, 65, 85, 255], HitAction::ClearNotepad);

        canvas.fill_rect(x, y + 30, w, h - 54, [15, 19, 27, 255]);

        let lines: Vec<&str> = self.notepad_text.split('\n').collect();
        let line_h = 18;
        let start_y = y + 46;
        let max_visible = ((h - 70) / line_h).max(1) as usize;
        let start_idx = lines.len().saturating_sub(max_visible);
        let slice = &lines[start_idx..];

        for (i, line) in slice.iter().enumerate() {
            canvas.draw_text_clipped(
                line,
                x + 16,
                start_y + (i as i32) * line_h,
                1,
                [226, 232, 240, 255],
                TextAlign::Left,
                clip,
            );
        }

        if focused {
            let last_line = slice.last().copied().unwrap_or("");
            let caret_x = x + 16 + canvas.measure_text_width(last_line, 1) + 2;
            let caret_y = start_y + ((slice.len().saturating_sub(1)) as i32) * line_h - 1;
            canvas.fill_rect_clipped(caret_x, caret_y, 2, 12, [56, 189, 248, 255], clip);
        }

        canvas.fill_rect(x, y + h - 24, w, 24, [24, 30, 42, 255]);
        let status = format!(
            "Lines: {}   Chars: {}   UTF-8   Windows (CRLF)",
            lines.len(),
            self.notepad_text.len()
        );
        canvas.draw_text_clipped(&status, x + 12, y + h - 15, 1, [100, 116, 139, 255], TextAlign::Left, clip);
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_powershell_body(
        &self,
        canvas: &mut RgbaCanvas,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        focused: bool,
        clip: (i32, i32, i32, i32),
    ) {
        canvas.fill_rect(x, y, w, h, [1, 22, 39, 255]);
        let line_h = 19;
        let max_lines = ((h - 24) / line_h).max(1) as usize;
        let mut all_lines = self.ps_history.clone();
        all_lines.push(format!(
            "PS C:\\Users\\Agent> {}{}",
            self.ps_input,
            if focused { "█" } else { "" }
        ));
        let start = all_lines.len().saturating_sub(max_lines);
        for (i, line) in all_lines[start..].iter().enumerate() {
            let color = if line.starts_with("PS C:\\") {
                [56, 189, 248, 255]
            } else if line.contains("Error") || line.contains("not recognized") {
                [248, 113, 113, 255]
            } else {
                [226, 232, 240, 255]
            };
            canvas.draw_text_clipped(line, x + 14, y + 14 + (i as i32) * line_h, 2, color, TextAlign::Left, clip);
        }
    }

    fn draw_calculator_body(&mut self, canvas: &mut RgbaCanvas, x: i32, y: i32, w: i32, h: i32) {
        canvas.fill_rect(x, y, w, h, [22, 27, 38, 255]);
        canvas.draw_text(&self.calc.expression, x + w - 18, y + 24, 1, [148, 163, 184, 255], TextAlign::Right);
        canvas.draw_text(&self.calc.display, x + w - 18, y + 58, 3, [248, 250, 252, 255], TextAlign::Right);

        let grid = [
            ["CE", "C", "BK", "÷"],
            ["7", "8", "9", "×"],
            ["4", "5", "6", "−"],
            ["1", "2", "3", "+"],
            ["±", "0", ".", "="],
        ];
        let pad = 10;
        let gap = 6;
        let top_y = y + 112;
        let btn_w = (w - pad * 2 - gap * 3) / 4;
        let btn_h = (h - 122 - pad - gap * 4) / 5;

        for (r_idx, row) in grid.iter().enumerate() {
            for (c_idx, &label) in row.iter().enumerate() {
                let bx = x + pad + (c_idx as i32) * (btn_w + gap);
                let by = top_y + (r_idx as i32) * (btn_h + gap);
                let is_eq = label == "=";
                let is_op = matches!(label, "÷" | "×" | "−" | "+" | "CE" | "C" | "BK");
                let bg = if is_eq {
                    [34, 197, 94, 255]
                } else if is_op {
                    [35, 44, 61, 255]
                } else {
                    [29, 36, 51, 255]
                };
                canvas.fill_round_rect(bx, by, btn_w, btn_h, 7, bg);
                canvas.stroke_round_rect(bx, by, btn_w, btn_h, 7, [255, 255, 255, 18]);
                let fg = if is_eq { [5, 46, 22, 255] } else { [241, 245, 249, 255] };
                let disp = if label == "BK" { "DEL" } else { label };
                canvas.draw_text(disp, bx + btn_w / 2, by + btn_h / 2 - 6, 2, fg, TextAlign::Center);

                self.hit_regions.push(HitRegion {
                    x: bx,
                    y: by,
                    w: btn_w,
                    h: btn_h,
                    on_click: Some(HitAction::PressCalc(label.to_string())),
                    on_double_click: None,
                });
            }
        }
    }

    fn draw_explorer_body(
        &mut self,
        canvas: &mut RgbaCanvas,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        clip: (i32, i32, i32, i32),
    ) {
        canvas.fill_rect(x, y, w, 38, [24, 30, 42, 255]);
        canvas.fill_round_rect(x + 14, y + 6, w - 28, 26, 6, [15, 19, 27, 255]);
        let path_label = format!("This PC  >  Users  >  Agent  >  {}", self.active_explorer_folder.as_str());
        canvas.draw_text_clipped(&path_label, x + 26, y + 15, 1, [203, 213, 225, 255], TextAlign::Left, clip);

        let side_w = 160;
        canvas.fill_rect(x, y + 38, side_w, h - 38, [18, 23, 33, 255]);

        let folders = [
            ExplorerFolder::Desktop,
            ExplorerFolder::Documents,
            ExplorerFolder::Downloads,
        ];
        for (i, folder) in folders.iter().enumerate() {
            let fy = y + 52 + (i as i32) * 36;
            let active = self.active_explorer_folder == *folder;
            if active {
                canvas.fill_round_rect(x + 10, fy, side_w - 20, 30, 6, [56, 189, 248, 52]);
            }
            let fg = if active { [125, 211, 252, 255] } else { [203, 213, 225, 255] };
            canvas.draw_text(folder.as_str(), x + 22, fy + 11, 1, fg, TextAlign::Left);

            self.hit_regions.push(HitRegion {
                x: x + 10,
                y: fy,
                w: side_w - 20,
                h: 30,
                on_click: Some(HitAction::SelectFolder(*folder)),
                on_double_click: None,
            });
        }

        let list_x = x + side_w;
        canvas.fill_rect(list_x, y + 38, w - side_w, h - 38, [15, 19, 27, 255]);
        canvas.draw_text("NAME", list_x + 18, y + 52, 1, [100, 116, 139, 255], TextAlign::Left);
        canvas.draw_text("MODIFIED", list_x + 310, y + 52, 1, [100, 116, 139, 255], TextAlign::Left);
        canvas.draw_text("SIZE", list_x + 460, y + 52, 1, [100, 116, 139, 255], TextAlign::Left);

        let folder_files: Vec<VirtualFile> = self
            .files
            .iter()
            .filter(|f| f.folder == self.active_explorer_folder)
            .cloned()
            .collect();

        for (idx, file) in folder_files.iter().enumerate() {
            let row_y = y + 74 + (idx as i32) * 36;
            if idx % 2 == 0 {
                canvas.fill_round_rect(list_x + 10, row_y, w - side_w - 20, 32, 6, [255, 255, 255, 8]);
            }
            canvas.draw_text_clipped(&file.name, list_x + 18, row_y + 12, 1, [226, 232, 240, 255], TextAlign::Left, clip);
            canvas.draw_text_clipped(&file.modified, list_x + 310, row_y + 12, 1, [148, 163, 184, 255], TextAlign::Left, clip);
            canvas.draw_text_clipped(&format!("{} B", file.content.len()), list_x + 460, row_y + 12, 1, [148, 163, 184, 255], TextAlign::Left, clip);

            self.hit_regions.push(HitRegion {
                x: list_x + 10,
                y: row_y,
                w: w - side_w - 20,
                h: 32,
                on_click: Some(HitAction::OpenExplorerFile(file.name.clone())),
                on_double_click: None,
            });
        }

        if folder_files.is_empty() {
            canvas.draw_text("This folder is empty.", list_x + 18, y + 86, 1, [100, 116, 139, 255], TextAlign::Left);
        }
    }

    fn draw_settings_body(
        &self,
        canvas: &mut RgbaCanvas,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        clip: (i32, i32, i32, i32),
    ) {
        canvas.fill_rect(x, y, w, h, [15, 19, 27, 255]);
        canvas.draw_text("System  >  Remote Desktop & VersyxDesk", x + 24, y + 26, 2, [248, 250, 252, 255], TextAlign::Left);

        let clip_str = if self.clipboard_text.is_empty() {
            "Ready (Two-Way Sync)".to_string()
        } else {
            format!("Synced ({} chars)", self.clipboard_text.len())
        };
        let geom_str = format!("{} x {} @ 96 DPI", self.width, self.height);
        let cards = [
            ("Device Name", "WIN11-AGENT-01 (Windows 11 Pro Sandbox)"),
            ("Remote Desktop Engine", "VersyxDesk Native Direct RDP / VNC (Active)"),
            ("Display Geometry", &geom_str),
            ("Clipboard Bridge", &clip_str),
            ("Real Windows PC Mode", "Add any Windows 10/11 RDP or VNC host in Host Launcher"),
        ];

        for (i, (title, val)) in cards.iter().enumerate() {
            let cy = y + 66 + (i as i32) * 64;
            canvas.fill_round_rect(x + 24, cy, w - 48, 54, 8, [23, 29, 41, 255]);
            canvas.stroke_round_rect(x + 24, cy, w - 48, 54, 8, [255, 255, 255, 20]);
            canvas.draw_text_clipped(title, x + 40, cy + 12, 1, [226, 232, 240, 255], TextAlign::Left, clip);
            canvas.draw_text_clipped(val, x + 40, cy + 32, 1, [148, 163, 184, 255], TextAlign::Left, clip);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_run_body(
        &mut self,
        canvas: &mut RgbaCanvas,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        focused: bool,
        clip: (i32, i32, i32, i32),
    ) {
        canvas.fill_rect(x, y, w, h, [20, 25, 35, 255]);
        canvas.draw_text_clipped(
            "Type program: notepad, powershell, calc, explorer, settings",
            x + 16,
            y + 20,
            1,
            [203, 213, 225, 255],
            TextAlign::Left,
            clip,
        );
        canvas.draw_text("Open:", x + 16, y + 56, 1, [148, 163, 184, 255], TextAlign::Left);
        canvas.fill_round_rect(x + 64, y + 46, w - 82, 30, 6, [11, 15, 23, 255]);
        let border = if focused { [56, 189, 248, 255] } else { [255, 255, 255, 40] };
        canvas.stroke_round_rect(x + 64, y + 46, w - 82, 30, 6, border);
        let text = format!("{}{}", self.run_input, if focused { "|" } else { "" });
        canvas.draw_text_clipped(&text, x + 74, y + 54, 2, [248, 250, 252, 255], TextAlign::Left, clip);

        self.draw_mini_button(canvas, x + w - 156, y + h - 42, 66, 28, "OK", [34, 197, 94, 255], HitAction::ExecRun);
        self.draw_mini_button(canvas, x + w - 82, y + h - 42, 66, 28, "Cancel", [51, 65, 85, 255], HitAction::CloseRun);
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_mini_button(
        &mut self,
        canvas: &mut RgbaCanvas,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        label: &str,
        bg: [u8; 4],
        action: HitAction,
    ) {
        canvas.fill_round_rect(x, y, w, h, 5, bg);
        let fg = if bg == [34, 197, 94, 255] {
            [5, 46, 22, 255]
        } else {
            [248, 250, 252, 255]
        };
        canvas.draw_text(label, x + w / 2, y + h / 2 - 4, 1, fg, TextAlign::Center);
        self.hit_regions.push(HitRegion {
            x,
            y,
            w,
            h,
            on_click: Some(action),
            on_double_click: None,
        });
    }

    fn draw_start_menu(&mut self, canvas: &mut RgbaCanvas) {
        let mw = 460;
        let mh = 340;
        let mx = (self.width as i32 - mw) / 2;
        let my = self.height as i32 - 56 - mh;

        canvas.fill_round_rect(mx, my, mw, mh, 12, [20, 26, 38, 245]);
        canvas.stroke_round_rect(mx, my, mw, mh, 12, [255, 255, 255, 36]);
        canvas.draw_text("Pinned Apps", mx + 24, my + 24, 1, [226, 232, 240, 255], TextAlign::Left);

        let pinned: [(AppId, &str, &str, [u8; 4]); 6] = [
            (AppId::Notepad, "Notepad", "TXT", [56, 189, 248, 255]),
            (AppId::Powershell, "PowerShell", "PS>", [37, 99, 235, 255]),
            (AppId::Calculator, "Calculator", "+-=", [16, 185, 129, 255]),
            (AppId::Explorer, "Explorer", "DIR", [245, 158, 11, 255]),
            (AppId::Settings, "Settings", "SYS", [148, 163, 184, 255]),
            (AppId::Run, "Run...", "RUN", [168, 85, 247, 255]),
        ];

        for (i, (app, label, badge, color)) in pinned.iter().enumerate() {
            let col = (i % 3) as i32;
            let row = (i / 3) as i32;
            let tx = mx + 24 + col * 140;
            let ty = my + 56 + row * 100;
            canvas.fill_round_rect(tx, ty, 124, 84, 10, [255, 255, 255, 10]);
            canvas.fill_round_rect(tx + 42, ty + 12, 40, 40, 9, *color);
            canvas.draw_text(badge, tx + 62, ty + 25, 2, [7, 16, 31, 255], TextAlign::Center);
            canvas.draw_text(label, tx + 62, ty + 64, 1, [226, 232, 240, 255], TextAlign::Center);

            self.hit_regions.push(HitRegion {
                x: tx,
                y: ty,
                w: 124,
                h: 84,
                on_click: Some(HitAction::OpenApp(*app)),
                on_double_click: None,
            });
        }

        canvas.fill_rect(mx + 1, my + mh - 48, mw - 2, 47, [0, 0, 0, 72]);
        canvas.draw_text("Agent User (WIN11-AGENT-01)", mx + 24, my + mh - 28, 1, [148, 163, 184, 255], TextAlign::Left);
    }

    fn draw_taskbar(&mut self, canvas: &mut RgbaCanvas) {
        let th = 48;
        let ty = self.height as i32 - th;
        canvas.fill_rect(0, ty, self.width as i32, th, [13, 18, 28, 240]);
        canvas.fill_rect(0, ty, self.width as i32, 1, [255, 255, 255, 26]);

        let buttons: [(Option<AppId>, &str, [u8; 4]); 6] = [
            (None, "start", [56, 189, 248, 255]),
            (Some(AppId::Explorer), "DIR", [245, 158, 11, 255]),
            (Some(AppId::Notepad), "TXT", [56, 189, 248, 255]),
            (Some(AppId::Powershell), "PS>", [59, 130, 246, 255]),
            (Some(AppId::Calculator), "+-=", [16, 185, 129, 255]),
            (Some(AppId::Settings), "SYS", [148, 163, 184, 255]),
        ];

        let btn_w = 42;
        let gap = 8;
        let total_w = (buttons.len() as i32) * btn_w + ((buttons.len() as i32) - 1) * gap;
        let start_x = (self.width as i32 - total_w) / 2;
        let focused_app = self.focused_window_app().map(|(_, a)| a);

        for (idx, (app_opt, label, color)) in buttons.iter().enumerate() {
            let bx = start_x + (idx as i32) * (btn_w + gap);
            let by = ty + 6;
            let is_active = match app_opt {
                None => self.start_menu_open,
                Some(app) => focused_app == Some(*app),
            };
            let bg = if is_active {
                [255, 255, 255, 36]
            } else {
                [255, 255, 255, 10]
            };
            canvas.fill_round_rect(bx, by, btn_w, 36, 7, bg);

            if let Some(app) = app_opt {
                canvas.draw_text(label, bx + btn_w / 2, by + 14, 1, *color, TextAlign::Center);
                if self.windows.iter().any(|w| w.app == *app) {
                    canvas.fill_rect(bx + 15, by + 32, 12, 2, *color);
                }
                self.hit_regions.push(HitRegion {
                    x: bx,
                    y: by,
                    w: btn_w,
                    h: 36,
                    on_click: Some(HitAction::OpenApp(*app)),
                    on_double_click: None,
                });
            } else {
                let sx = bx + 13;
                let sy = by + 10;
                canvas.fill_rect(sx, sy, 7, 7, [56, 189, 248, 255]);
                canvas.fill_rect(sx + 9, sy, 7, 7, [56, 189, 248, 255]);
                canvas.fill_rect(sx, sy + 9, 7, 7, [14, 165, 233, 255]);
                canvas.fill_rect(sx + 9, sy + 9, 7, 7, [14, 165, 233, 255]);
                self.hit_regions.push(HitRegion {
                    x: bx,
                    y: by,
                    w: btn_w,
                    h: 36,
                    on_click: Some(HitAction::ToggleStartMenu),
                    on_double_click: None,
                });
            }
        }

        let now_str = chrono::Local::now().format("%H:%M").to_string();
        canvas.draw_text(&now_str, self.width as i32 - 18, ty + 19, 1, [226, 232, 240, 255], TextAlign::Right);
    }

    /// Synthesizes a semantic `UiTreeResponsePayload` matching the live Windows 11 Sandbox
    /// window layout and interactive control rects so `desktop_inspect_ui` works deterministically
    /// without a remote host.
    pub fn inspect_ui_tree(&self, req: &UiTreeRequestPayload) -> UiTreeResponsePayload {
        let req = req.clone().sanitized();
        let started = std::time::Instant::now();
        let max_depth = req.max_depth;
        let max_nodes = req.max_nodes as usize;
        // For `Point` scope, collect up to the full sandbox desktop cap first so hit-testing
        // occurs BEFORE applying a small caller `max_nodes` budget.
        let collect_limit = if req.scope == UiInspectScope::Point {
            crate::desktop::ui_tree::MAX_UI_NODES as usize
        } else {
            max_nodes
        };
        let mut nodes: Vec<UiElementNode> = Vec::new();
        let mut truncated = false;
        let mut focused_node_id: Option<String> = None;

        #[allow(clippy::too_many_arguments)]
        let push_node = |nodes: &mut Vec<UiElementNode>,
                         truncated: &mut bool,
                         focused_node_id: &mut Option<String>,
                         parent_id: Option<&str>,
                         depth: u8,
                         role: &str,
                         name: String,
                         automation_id: Option<&str>,
                         value: Option<String>,
                         focused: bool,
                         selected: Option<bool>,
                         rect: UiRect|
         -> Option<String> {
            if depth > max_depth {
                return None;
            }
            if nodes.len() >= collect_limit {
                *truncated = true;
                return None;
            }
            let id = format!("n{}", nodes.len());
            if focused && focused_node_id.is_none() {
                *focused_node_id = Some(id.clone());
            }
            nodes.push(UiElementNode {
                id: id.clone(),
                parent_id: parent_id.map(str::to_string),
                depth,
                role: role.to_string(),
                name,
                automation_id: automation_id.map(str::to_string),
                class_name: Some("SandboxControl".into()),
                value,
                is_password: false,
                enabled: true,
                focused,
                offscreen: false,
                checked: None,
                expanded: None,
                selected,
                rect,
            });
            Some(id)
        };

        let emit_window = |win: &DesktopWindow,
                           base_depth: u8,
                           parent_id: Option<&str>,
                           nodes: &mut Vec<UiElementNode>,
                           truncated: &mut bool,
                           focused_node_id: &mut Option<String>| {
            let win_focused = self.focused_window_id.as_deref() == Some(win.id.as_str());
            let Some(win_node_id) = push_node(
                nodes,
                truncated,
                focused_node_id,
                parent_id,
                base_depth,
                "window",
                win.title.clone(),
                Some(win.app.as_str()),
                None,
                false,
                None,
                UiRect::from_xywh(win.x, win.y, win.w.max(0) as u32, win.h.max(0) as u32),
            ) else {
                return;
            };
            let child_depth = base_depth.saturating_add(1);
            let min_x = win.x + win.w - 76;
            let close_x = win.x + win.w - 38;
            push_node(
                nodes,
                truncated,
                focused_node_id,
                Some(&win_node_id),
                child_depth,
                "button",
                "Minimize".into(),
                Some("MinimizeButton"),
                None,
                false,
                None,
                UiRect::from_xywh(min_x, win.y, 38, 36),
            );
            push_node(
                nodes,
                truncated,
                focused_node_id,
                Some(&win_node_id),
                child_depth,
                "button",
                "Close".into(),
                Some("CloseButton"),
                None,
                false,
                None,
                UiRect::from_xywh(close_x, win.y, 38, 36),
            );

            let bx = win.x + 1;
            let by = win.y + 36;
            let bw = (win.w - 2).max(1);
            let bh = (win.h - 37).max(1);

            match win.app {
                AppId::Notepad => {
                    push_node(
                        nodes,
                        truncated,
                        focused_node_id,
                        Some(&win_node_id),
                        child_depth,
                        "button",
                        "Save".into(),
                        Some("NotepadSave"),
                        None,
                        false,
                        None,
                        UiRect::from_xywh(bx + bw - 134, by + 4, 56, 22),
                    );
                    push_node(
                        nodes,
                        truncated,
                        focused_node_id,
                        Some(&win_node_id),
                        child_depth,
                        "button",
                        "Clear".into(),
                        Some("NotepadClear"),
                        None,
                        false,
                        None,
                        UiRect::from_xywh(bx + bw - 70, by + 4, 56, 22),
                    );
                    push_node(
                        nodes,
                        truncated,
                        focused_node_id,
                        Some(&win_node_id),
                        child_depth,
                        "edit",
                        self.notepad_file_name.clone(),
                        Some("NotepadEditor"),
                        Some(self.notepad_text.clone()),
                        win_focused,
                        None,
                        UiRect::from_xywh(bx, by + 30, bw as u32, (bh - 54).max(1) as u32),
                    );
                }
                AppId::Powershell => {
                    let tail = self
                        .ps_history
                        .iter()
                        .rev()
                        .take(4)
                        .cloned()
                        .collect::<Vec<_>>()
                        .into_iter()
                        .rev()
                        .collect::<Vec<_>>()
                        .join(" | ");
                    let val = if self.ps_input.is_empty() {
                        tail
                    } else {
                        format!("{tail} > {}", self.ps_input)
                    };
                    push_node(
                        nodes,
                        truncated,
                        focused_node_id,
                        Some(&win_node_id),
                        child_depth,
                        "edit",
                        "Windows PowerShell".into(),
                        Some("PowerShellTerminal"),
                        Some(val),
                        win_focused,
                        None,
                        UiRect::from_xywh(bx, by, bw as u32, bh as u32),
                    );
                }
                AppId::Calculator => {
                    if !self.calc.expression.is_empty() {
                        push_node(
                            nodes,
                            truncated,
                            focused_node_id,
                            Some(&win_node_id),
                            child_depth,
                            "text",
                            "Expression".into(),
                            Some("CalculatorExpression"),
                            Some(self.calc.expression.clone()),
                            false,
                            None,
                            UiRect::from_xywh(bx + 12, by + 14, (bw - 24).max(1) as u32, 24),
                        );
                    }
                    push_node(
                        nodes,
                        truncated,
                        focused_node_id,
                        Some(&win_node_id),
                        child_depth,
                        "text",
                        format!("Display is {}", self.calc.display),
                        Some("CalculatorResults"),
                        Some(self.calc.display.clone()),
                        win_focused,
                        None,
                        UiRect::from_xywh(bx + 12, by + 44, (bw - 24).max(1) as u32, 56),
                    );
                    let grid = [
                        ["CE", "C", "BK", "÷"],
                        ["7", "8", "9", "×"],
                        ["4", "5", "6", "−"],
                        ["1", "2", "3", "+"],
                        ["±", "0", ".", "="],
                    ];
                    let pad = 10;
                    let gap = 6;
                    let top_y = by + 112;
                    let btn_w = (bw - pad * 2 - gap * 3) / 4;
                    let btn_h = (bh - 122 - pad - gap * 4) / 5;
                    for (r_idx, row) in grid.iter().enumerate() {
                        for (c_idx, &label) in row.iter().enumerate() {
                            let cx = bx + pad + (c_idx as i32) * (btn_w + gap);
                            let cy = top_y + (r_idx as i32) * (btn_h + gap);
                            let name = match label {
                                "BK" => "Backspace",
                                "=" => "Equals",
                                "+" => "Plus",
                                "−" => "Minus",
                                "×" => "Multiply",
                                "÷" => "Divide",
                                other => other,
                            };
                            push_node(
                                nodes,
                                truncated,
                                focused_node_id,
                                Some(&win_node_id),
                                child_depth,
                                "button",
                                name.into(),
                                Some(&format!("calc_{label}")),
                                None,
                                false,
                                None,
                                UiRect::from_xywh(cx, cy, btn_w.max(1) as u32, btn_h.max(1) as u32),
                            );
                        }
                    }
                }
                AppId::Explorer => {
                    let path_val = format!(
                        "This PC > Users > Agent > {}",
                        self.active_explorer_folder.as_str()
                    );
                    push_node(
                        nodes,
                        truncated,
                        focused_node_id,
                        Some(&win_node_id),
                        child_depth,
                        "edit",
                        "Address".into(),
                        Some("ExplorerAddressBar"),
                        Some(path_val),
                        false,
                        None,
                        UiRect::from_xywh(bx + 14, by + 6, (bw - 28).max(1) as u32, 26),
                    );
                    let side_w = 160;
                    for (i, folder) in [
                        ExplorerFolder::Desktop,
                        ExplorerFolder::Documents,
                        ExplorerFolder::Downloads,
                    ]
                    .iter()
                    .enumerate()
                    {
                        let fy = by + 52 + (i as i32) * 36;
                        push_node(
                            nodes,
                            truncated,
                            focused_node_id,
                            Some(&win_node_id),
                            child_depth,
                            "treeitem",
                            folder.as_str().into(),
                            Some(&format!("Folder_{}", folder.as_str())),
                            None,
                            false,
                            Some(self.active_explorer_folder == *folder),
                            UiRect::from_xywh(bx + 10, fy, (side_w - 20) as u32, 30),
                        );
                    }
                    let list_x = bx + side_w;
                    let folder_files: Vec<&VirtualFile> = self
                        .files
                        .iter()
                        .filter(|f| f.folder == self.active_explorer_folder)
                        .collect();
                    for (idx, file) in folder_files.iter().enumerate() {
                        let row_y = by + 74 + (idx as i32) * 36;
                        push_node(
                            nodes,
                            truncated,
                            focused_node_id,
                            Some(&win_node_id),
                            child_depth,
                            "listitem",
                            file.name.clone(),
                            Some(&format!("File_{}", file.name)),
                            Some(format!("{} B", file.content.len())),
                            false,
                            None,
                            UiRect::from_xywh(
                                list_x + 10,
                                row_y,
                                (bw - side_w - 20).max(1) as u32,
                                32,
                            ),
                        );
                    }
                }
                AppId::Settings => {
                    let cards = [
                        ("Device Name", "WIN11-AGENT-01 (Windows 11 Pro Sandbox)"),
                        (
                            "Remote Desktop Engine",
                            "VersyxDesk Native Direct RDP / VNC (Active)",
                        ),
                    ];
                    for (i, (title, val)) in cards.iter().enumerate() {
                        let cy = by + 66 + (i as i32) * 64;
                        push_node(
                            nodes,
                            truncated,
                            focused_node_id,
                            Some(&win_node_id),
                            child_depth,
                            "text",
                            (*title).into(),
                            None,
                            Some((*val).into()),
                            false,
                            None,
                            UiRect::from_xywh(bx + 24, cy, (bw - 48).max(1) as u32, 54),
                        );
                    }
                }
                AppId::Run => {
                    push_node(
                        nodes,
                        truncated,
                        focused_node_id,
                        Some(&win_node_id),
                        child_depth,
                        "edit",
                        "Open".into(),
                        Some("RunOpenEdit"),
                        Some(self.run_input.clone()),
                        win_focused,
                        None,
                        UiRect::from_xywh(bx + 64, by + 46, (bw - 82).max(1) as u32, 30),
                    );
                    push_node(
                        nodes,
                        truncated,
                        focused_node_id,
                        Some(&win_node_id),
                        child_depth,
                        "button",
                        "OK".into(),
                        Some("RunOk"),
                        None,
                        false,
                        None,
                        UiRect::from_xywh(bx + bw - 156, by + bh - 42, 66, 28),
                    );
                    push_node(
                        nodes,
                        truncated,
                        focused_node_id,
                        Some(&win_node_id),
                        child_depth,
                        "button",
                        "Cancel".into(),
                        Some("RunCancel"),
                        None,
                        false,
                        None,
                        UiRect::from_xywh(bx + bw - 82, by + bh - 42, 66, 28),
                    );
                }
            }
        };

        let emit_desktop_chrome = |nodes: &mut Vec<UiElementNode>,
                                   truncated: &mut bool,
                                   focused_node_id: &mut Option<String>,
                                   root_id: &str| {
            let desktop_items = [
                (AppId::Explorer, "File Explorer"),
                (AppId::Notepad, "Notepad"),
                (AppId::Powershell, "PowerShell"),
                (AppId::Calculator, "Calculator"),
                (AppId::Settings, "Settings"),
            ];
            for (idx, (app, label)) in desktop_items.iter().enumerate() {
                push_node(
                    nodes,
                    truncated,
                    focused_node_id,
                    Some(root_id),
                    1,
                    "listitem",
                    (*label).into(),
                    Some(&format!("DesktopIcon_{}", app.as_str())),
                    None,
                    false,
                    Some(self.selected_desktop_icon == Some(*app)),
                    UiRect::from_xywh(22, 24 + (idx as i32) * 94, 86, 80),
                );
            }
            if self.start_menu_open {
                let mw = 460;
                let mh = 340;
                let mx = (self.width as i32 - mw) / 2;
                let my = self.height as i32 - 56 - mh;
                if let Some(menu_id) = push_node(
                    nodes,
                    truncated,
                    focused_node_id,
                    Some(root_id),
                    1,
                    "pane",
                    "Start".into(),
                    Some("StartMenu"),
                    None,
                    false,
                    None,
                    UiRect::from_xywh(mx, my, mw as u32, mh as u32),
                ) {
                    let pinned = [
                        (AppId::Notepad, "Notepad"),
                        (AppId::Powershell, "PowerShell"),
                        (AppId::Calculator, "Calculator"),
                        (AppId::Explorer, "Explorer"),
                        (AppId::Settings, "Settings"),
                        (AppId::Run, "Run..."),
                    ];
                    for (i, (app, label)) in pinned.iter().enumerate() {
                        let col = (i % 3) as i32;
                        let row = (i / 3) as i32;
                        push_node(
                            nodes,
                            truncated,
                            focused_node_id,
                            Some(&menu_id),
                            2,
                            "button",
                            (*label).into(),
                            Some(&format!("StartPin_{}", app.as_str())),
                            None,
                            false,
                            None,
                            UiRect::from_xywh(mx + 24 + col * 140, my + 56 + row * 100, 124, 84),
                        );
                    }
                }
            }
            let th = 48;
            let ty = self.height as i32 - th;
            let taskbar_items: [(Option<AppId>, &str); 6] = [
                (None, "Start"),
                (Some(AppId::Explorer), "File Explorer"),
                (Some(AppId::Notepad), "Notepad"),
                (Some(AppId::Powershell), "PowerShell"),
                (Some(AppId::Calculator), "Calculator"),
                (Some(AppId::Settings), "Settings"),
            ];
            let btn_w = 42;
            let gap = 8;
            let total_w =
                (taskbar_items.len() as i32) * btn_w + ((taskbar_items.len() as i32) - 1) * gap;
            let start_x = (self.width as i32 - total_w) / 2;
            for (idx, (_, label)) in taskbar_items.iter().enumerate() {
                push_node(
                    nodes,
                    truncated,
                    focused_node_id,
                    Some(root_id),
                    1,
                    "button",
                    (*label).into(),
                    Some(&format!("Taskbar_{idx}")),
                    None,
                    false,
                    None,
                    UiRect::from_xywh(start_x + (idx as i32) * (btn_w + gap), ty + 6, btn_w as u32, 36),
                );
            }
        };

        let active_window = self
            .focused_window_id
            .as_deref()
            .and_then(|fid| self.windows.iter().find(|w| w.id == fid && !w.minimized))
            .or_else(|| {
                self.windows
                    .iter()
                    .filter(|w| !w.minimized)
                    .max_by_key(|w| w.z_index)
            });

        let (window_title, process_name) = match req.scope {
            UiInspectScope::Foreground => {
                if let Some(win) = active_window {
                    emit_window(
                        win,
                        0,
                        None,
                        &mut nodes,
                        &mut truncated,
                        &mut focused_node_id,
                    );
                    (
                        Some(win.title.clone()),
                        Some(format!("{}.exe", win.app.as_str())),
                    )
                } else {
                    if let Some(root_id) = push_node(
                        &mut nodes,
                        &mut truncated,
                        &mut focused_node_id,
                        None,
                        0,
                        "pane",
                        "Windows 11 Sandbox Desktop".into(),
                        Some("SandboxDesktop"),
                        None,
                        false,
                        None,
                        UiRect::from_xywh(0, 0, self.width, self.height),
                    ) {
                        emit_desktop_chrome(
                            &mut nodes,
                            &mut truncated,
                            &mut focused_node_id,
                            &root_id,
                        );
                    }
                    (
                        Some("Windows 11 Sandbox Desktop".into()),
                        Some("explorer.exe".into()),
                    )
                }
            }
            UiInspectScope::Desktop | UiInspectScope::Point => {
                if let Some(root_id) = push_node(
                    &mut nodes,
                    &mut truncated,
                    &mut focused_node_id,
                    None,
                    0,
                    "pane",
                    "Windows 11 Sandbox Desktop".into(),
                    Some("SandboxDesktop"),
                    None,
                    false,
                    None,
                    UiRect::from_xywh(0, 0, self.width, self.height),
                ) {
                    emit_desktop_chrome(
                        &mut nodes,
                        &mut truncated,
                        &mut focused_node_id,
                        &root_id,
                    );
                    let mut visible: Vec<&DesktopWindow> =
                        self.windows.iter().filter(|w| !w.minimized).collect();
                    visible.sort_by_key(|w| w.z_index);
                    for win in visible {
                        emit_window(
                            win,
                            1,
                            Some(&root_id),
                            &mut nodes,
                            &mut truncated,
                            &mut focused_node_id,
                        );
                    }
                }
                if req.scope == UiInspectScope::Point
                    && let (Some(px), Some(py)) = (req.point_x, req.point_y)
                {
                    let pt_region = crate::types::ScreenRegion {
                        x: px.max(0) as u32,
                        y: py.max(0) as u32,
                        width: 1,
                        height: 1,
                    };
                    nodes.retain(|n| n.rect.intersects_region(&pt_region));
                    truncated = false;
                    if nodes.len() > max_nodes {
                        nodes.truncate(max_nodes);
                        truncated = true;
                    }
                    if let Some(ref fid) = focused_node_id
                        && !nodes.iter().any(|n| n.id == *fid)
                    {
                        focused_node_id = None;
                    }
                }
                (
                    active_window
                        .map(|w| w.title.clone())
                        .or_else(|| Some("Windows 11 Sandbox Desktop".into())),
                    active_window
                        .map(|w| format!("{}.exe", w.app.as_str()))
                        .or_else(|| Some("explorer.exe".into())),
                )
            }
        };

        UiTreeResponsePayload {
            request_id: req.request_id,
            ok: true,
            error: None,
            desktop_name: Some("Default".into()),
            monitor_index: 0,
            window_title,
            process_name,
            process_id: Some(1000),
            focused_node_id,
            truncated,
            elapsed_ms: started.elapsed().as_millis() as u64,
            nodes,
        }
        .sanitized()
    }
}

macro_rules! boolean_alias {
    () => {
        bool
    };
}
use boolean_alias;

fn keysym_to_char(ks: u32) -> Option<char> {
    if (0x20..=0x7e).contains(&ks) || (0xa0..=0xff).contains(&ks) {
        return char::from_u32(ks);
    }
    if (ks & 0x0100_0000) != 0 {
        return char::from_u32(ks & 0x00ff_ffff);
    }
    None
}

fn compute_calc(a: f64, b: f64, op: char) -> f64 {
    match op {
        '+' => a + b,
        '-' => a - b,
        '*' => a * b,
        _ => {
            if b == 0.0 {
                f64::NAN
            } else {
                a / b
            }
        }
    }
}

fn format_calc_number(n: f64) -> String {
    if !n.is_finite() {
        return "Error".to_string();
    }
    let rounded = (n * 1e10).round() / 1e10;
    if (rounded.fract()).abs() < 1e-12 {
        format!("{}", rounded as i64)
    } else {
        rounded.to_string()
    }
}
