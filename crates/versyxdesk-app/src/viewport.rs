use crate::assets::VersyxIcon;
use crate::color_picker;
use crate::state::{
    ANNOTATION_COLOR_PRESETS, AnnotationToolMode, MIN_DRAW_RECT_PX, OverlayHighlightTarget,
    VersyxDeskWorkbench, ViewportDrawTarget, clip_rect_to_desktop,
};
use crate::theme::{self, ScaleMode};
use crate::{ViewportShiftTab, ViewportTab};
use versyxdesk_core::agent::runner::AGENT_RUNNER;
use versyxdesk_core::desktop::guardrails::check_action_guardrails;
use versyxdesk_core::i18n::{self, MsgKey, ResolvedLanguage};
use versyxdesk_core::types::{
    ActionPreviewMeta, AgentRunState, AgentRunStatus, AgentStepStatus, ControlMode, DesktopAction,
    HostGuardrails, HostProtocol, McpActivityRecord, McpActivityStatus, MonitorInfo,
    MouseButton as CoreMouseButton, RegionWatcherStatus, RemoteWindowInfo, ScreenRegion,
    SessionInfo, SessionLeaseSnapshot, SupportChatSender, TypeMethod,
};
use gpui::{
    AnyElement, Bounds, Context, InteractiveElement as _, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _, PathBuilder, PinchEvent,
    Pixels, Point, ScrollEvent, SharedString, StatefulInteractiveElement as _, Styled as _,
    TouchPhase, Window, canvas, div, fill, point, prelude::FluentBuilder as _, px, rgba, size,
};
use gpui_component::input::Input;
use gpui_component::label::Label;
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::tooltip::Tooltip;
use gpui_component::{ElementExt as _, GlobalState, Icon, IconName};

#[derive(Debug, Clone, Copy)]
#[allow(dead_code)]
pub struct ViewportTransform {
    pub offset_x: f32,
    pub offset_y: f32,
    pub draw_w: f32,
    pub draw_h: f32,
    pub scale_x: f32,
    pub scale_y: f32,
}

pub fn compute_viewport_transform(
    stage_w: f32,
    stage_h: f32,
    remote_w: u32,
    remote_h: u32,
    mode: ScaleMode,
) -> ViewportTransform {
    let rw = (remote_w.max(1)) as f32;
    let rh = (remote_h.max(1)) as f32;
    let vw = stage_w.max(1.0);
    let vh = stage_h.max(1.0);

    match mode {
        ScaleMode::Fit => {
            let pad = 20.0;
            let avail_w = (vw - pad).max(64.0);
            let avail_h = (vh - pad).max(64.0);
            let scale = (avail_w / rw).min(avail_h / rh).max(0.05);
            let draw_w = rw * scale;
            let draw_h = rh * scale;
            ViewportTransform {
                offset_x: (vw - draw_w) * 0.5,
                offset_y: (vh - draw_h) * 0.5,
                draw_w,
                draw_h,
                scale_x: scale,
                scale_y: scale,
            }
        }
        ScaleMode::Fill => ViewportTransform {
            offset_x: 0.0,
            offset_y: 0.0,
            draw_w: vw,
            draw_h: vh,
            scale_x: vw / rw,
            scale_y: vh / rh,
        },
        ScaleMode::Native => {
            let draw_w = rw;
            let draw_h = rh;
            ViewportTransform {
                offset_x: ((vw - draw_w) * 0.5).max(0.0),
                offset_y: ((vh - draw_h) * 0.5).max(0.0),
                draw_w,
                draw_h,
                scale_x: 1.0,
                scale_y: 1.0,
            }
        }
    }
}

pub fn map_canvas_point_to_remote(
    pos: Point<Pixels>,
    canvas_bounds: Bounds<Pixels>,
    remote_w: u32,
    remote_h: u32,
) -> Option<(i32, i32)> {
    let bx: f32 = canvas_bounds.origin.x.into();
    let by: f32 = canvas_bounds.origin.y.into();
    let bw: f32 = canvas_bounds.size.width.into();
    let bh: f32 = canvas_bounds.size.height.into();
    if bw <= 0.5 || bh <= 0.5 {
        return None;
    }
    let px_f: f32 = pos.x.into();
    let py_f: f32 = pos.y.into();
    let rel_x = (px_f - bx) / bw;
    let rel_y = (py_f - by) / bh;
    if !(-0.02..=1.02).contains(&rel_x) || !(-0.02..=1.02).contains(&rel_y) {
        return None;
    }
    let rx = (rel_x * remote_w as f32)
        .round()
        .clamp(0.0, (remote_w.saturating_sub(1)) as f32) as i32;
    let ry = (rel_y * remote_h as f32)
        .round()
        .clamp(0.0, (remote_h.saturating_sub(1)) as f32) as i32;
    Some((rx, ry))
}

/// Maps a canvas point to remote desktop pixel boundaries `[0, remote_w] × [0, remote_h]`,
/// clamping pointers dragged outside the frame so screen-edge / taskbar rectangles snap cleanly
/// to `0` or `remote_w`/`remote_h`.
pub fn map_canvas_point_to_remote_clamped(
    pos: Point<Pixels>,
    canvas_bounds: Bounds<Pixels>,
    remote_w: u32,
    remote_h: u32,
) -> Option<(i32, i32)> {
    let bx: f32 = canvas_bounds.origin.x.into();
    let by: f32 = canvas_bounds.origin.y.into();
    let bw: f32 = canvas_bounds.size.width.into();
    let bh: f32 = canvas_bounds.size.height.into();
    if bw <= 0.5 || bh <= 0.5 || remote_w == 0 || remote_h == 0 {
        return None;
    }
    let px_f: f32 = pos.x.into();
    let py_f: f32 = pos.y.into();
    let rel_x = ((px_f - bx) / bw).clamp(0.0, 1.0);
    let rel_y = ((py_f - by) / bh).clamp(0.0, 1.0);
    let max_x = i32::try_from(remote_w).unwrap_or(i32::MAX);
    let max_y = i32::try_from(remote_h).unwrap_or(i32::MAX);
    let rx = (rel_x * remote_w as f32).round().clamp(0.0, max_x as f32) as i32;
    let ry = (rel_y * remote_h as f32).round().clamp(0.0, max_y as f32) as i32;
    Some((rx, ry))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum OverlayKind {
    SavedRegion,
    ProtectedZone,
    WatcherArmed,
    WatcherTriggered,
    WatcherPaused,
}

#[derive(Clone)]
struct OverlayPaintRect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    kind: OverlayKind,
    highlighted: bool,
}

#[derive(Clone, Copy)]
struct DraftPaintRect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    is_zone: bool,
    is_watcher: bool,
    valid: bool,
}

fn paint_dashed_rect_outline(
    window: &mut Window,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    thickness: f32,
    color: gpui::Hsla,
) {
    let t = thickness.min(w * 0.5).min(h * 0.5).max(1.0);
    let dash = 8.0_f32;
    let gap = 5.0_f32;
    let step = dash + gap;

    // Top & bottom dashed horizontal edges
    let mut cx_d = 0.0_f32;
    while cx_d < w {
        let seg_w = (w - cx_d).min(dash);
        if seg_w > 0.5 {
            window.paint_quad(fill(
                Bounds::new(point(px(x + cx_d), px(y)), size(px(seg_w), px(t))),
                color,
            ));
            window.paint_quad(fill(
                Bounds::new(point(px(x + cx_d), px(y + h - t)), size(px(seg_w), px(t))),
                color,
            ));
        }
        cx_d += step;
    }

    // Left & right dashed vertical edges
    let mut cy_d = 0.0_f32;
    while cy_d < h {
        let seg_h = (h - cy_d).min(dash);
        if seg_h > 0.5 {
            window.paint_quad(fill(
                Bounds::new(point(px(x), px(y + cy_d)), size(px(t), px(seg_h))),
                color,
            ));
            window.paint_quad(fill(
                Bounds::new(point(px(x + w - t), px(y + cy_d)), size(px(t), px(seg_h))),
                color,
            ));
        }
        cy_d += step;
    }
}

fn paint_rect_outline(
    window: &mut Window,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    thickness: f32,
    color: gpui::Hsla,
) {
    let t = thickness.min(w * 0.5).min(h * 0.5).max(1.0);
    // Top
    window.paint_quad(fill(
        Bounds::new(point(px(x), px(y)), size(px(w), px(t))),
        color,
    ));
    // Bottom
    window.paint_quad(fill(
        Bounds::new(point(px(x), px(y + h - t)), size(px(w), px(t))),
        color,
    ));
    let inner_h = (h - 2.0 * t).max(0.0);
    if inner_h > 0.0 {
        // Left
        window.paint_quad(fill(
            Bounds::new(point(px(x), px(y + t)), size(px(t), px(inner_h))),
            color,
        ));
        // Right
        window.paint_quad(fill(
            Bounds::new(point(px(x + w - t), px(y + t)), size(px(t), px(inner_h))),
            color,
        ));
    }
}

/// Paints clipped 45° diagonal caution hatch lines strictly inside `[x0, x1] × [y0, y1]`.
fn paint_diagonal_hatch(
    window: &mut Window,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    step: f32,
    color: gpui::Hsla,
) {
    let w = x1 - x0;
    let h = y1 - y0;
    if w < 10.0 || h < 10.0 {
        return;
    }
    let span = w + h;
    // Dynamically widen spacing for huge zones so paint cost stays bounded (<= 140 strokes).
    let eff_step = step.max(span / 140.0);
    let mut d = eff_step;
    while d < span {
        // Line x + y = (x0 + y0) + d clipped to [x0, x1] × [y0, y1]
        let sx = x0 + (d - h).max(0.0);
        let sy = (y0 + d).min(y1);
        let ex = (x0 + d).min(x1);
        let ey = y0 + (d - w).max(0.0);
        if (ex - sx).abs() > 1.0 || (ey - sy).abs() > 1.0 {
            let mut pb = PathBuilder::stroke(px(1.0));
            pb.move_to(point(px(sx), px(sy)));
            pb.line_to(point(px(ex), px(ey)));
            if let Ok(path) = pb.build() {
                window.paint_path(path, color);
            }
        }
        d += eff_step;
    }
}

/// Authoritative source of a Ghost Action Preview currently pinned on the viewport.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GhostActionSource {
    CoPilot,
    ExternalMcp,
}

impl GhostActionSource {
    fn tag(self, lang: ResolvedLanguage) -> std::borrow::Cow<'static, str> {
        match self {
            Self::CoPilot => i18n::t(lang, MsgKey::ViewportGhostSourceCopilot),
            Self::ExternalMcp => std::borrow::Cow::Borrowed("MCP"),
        }
    }
}

/// Resolved pending action rendered as a live Ghost Action Preview while `AwaitingApproval`.
#[derive(Debug, Clone, PartialEq)]
pub struct GhostActionPreview {
    pub source: GhostActionSource,
    pub run_id: Option<String>,
    pub agent_label: Option<String>,
    pub agent_color: Option<String>,
    pub action: Option<DesktopAction>,
    pub meta: ActionPreviewMeta,
    pub label: String,
    pub guardrail_violation: Option<String>,
}

/// Picks which Co-Pilot run awaiting approval on `session_id` should be shown in the Viewport
/// Ghost Action Preview: prefers the operator's currently selected run if it is awaiting approval
/// on `session_id`, falling back to the first awaiting run on `session_id`.
pub fn pick_awaiting_agent_for_preview<'a>(
    active_runs: &'a [AgentRunState],
    session_id: &str,
    selected_run_id: Option<&str>,
) -> Option<&'a AgentRunState> {
    if let Some(sel) = selected_run_id
        && let Some(found) = active_runs.iter().find(|r| {
            r.session_id == session_id
                && r.run_id == sel
                && r.status == AgentRunStatus::AwaitingApproval
        })
    {
        return Some(found);
    }
    active_runs
        .iter()
        .find(|r| r.session_id == session_id && r.status == AgentRunStatus::AwaitingApproval)
}

/// Formats the Ghost Preview source tag with an optional sanitized agent label (e.g. `CO-PILOT · Agent 2`).
#[cfg(test)]
pub fn format_ghost_source_badge(
    source: GhostActionSource,
    agent_label: Option<&str>,
) -> String {
    format_ghost_source_badge_localized(source, agent_label, ResolvedLanguage::ENGLISH)
}

/// Locale-aware variant of `format_ghost_source_badge`.
pub fn format_ghost_source_badge_localized(
    source: GhostActionSource,
    agent_label: Option<&str>,
    lang: ResolvedLanguage,
) -> String {
    let base = source.tag(lang);
    match agent_label
        .map(sanitize_ghost_inline_text)
        .filter(|s| !s.is_empty())
    {
        Some(lbl) => format!("{base} · {lbl}"),
        None => base.into_owned(),
    }
}

/// Returns `true` when the live cursor reticle keyed by `cursor_key` belongs to the exact same
/// agent currently represented by `preview` (suppressing overlapping reticles on the previewed
/// agent while keeping collaborating peers visible across both Co-Pilot and labeled MCP calls).
pub fn should_suppress_cursor_for_preview(
    cursor_key: &str,
    preview: &GhostActionPreview,
) -> bool {
    let preview_key = crate::state::cursor_overlay_key(
        preview.run_id.as_deref(),
        preview.agent_label.as_deref(),
    );
    cursor_key == preview_key
}

/// Formats the bottom-left Active Lease / Multi-Agent Team HUD badge when >= 2 agents are live
/// or when external MCP / built-in participants are actively contending for `input_lease`.
#[cfg(test)]
pub fn format_viewport_lease_hud(
    session_live_count: usize,
    lease: Option<&SessionLeaseSnapshot>,
) -> Option<(gpui::Hsla, String)> {
    format_viewport_lease_hud_localized(session_live_count, lease, ResolvedLanguage::ENGLISH)
}

/// Locale-aware variant of `format_viewport_lease_hud`.
pub fn format_viewport_lease_hud_localized(
    session_live_count: usize,
    lease: Option<&SessionLeaseSnapshot>,
    lang: ResolvedLanguage,
) -> Option<(gpui::Hsla, String)> {
    let active_lease = lease.and_then(|l| l.active.as_ref());
    let waiter_count = lease.map(|l| l.waiters.len()).unwrap_or(0);
    if session_live_count < 2 && !(active_lease.is_some() && waiter_count > 0) {
        return None;
    }
    let participant_count = session_live_count.max(1 + waiter_count);
    let agents_str = i18n::t_plural(lang, MsgKey::ViewportLeaseAgents, participant_count as u64, &[]);
    let dot = active_lease
        .map(|a| theme::agent_color_hsla(Some(a.agent_color.as_str()), 0xff))
        .unwrap_or_else(theme::signal_live);
    let text = if let Some(holder) = active_lease {
        let clean_lbl = sanitize_ghost_inline_text(&holder.agent_label);
        let default_agent = i18n::t(lang, MsgKey::ViewportDefaultAgent);
        let holder_name = if clean_lbl.is_empty() {
            default_agent.as_ref()
        } else {
            clean_lbl.as_str()
        };
        if waiter_count > 0 {
            let waiters_str = waiter_count.to_string();
            i18n::t_fmt(
                lang,
                MsgKey::ViewportLeaseHolderQueued,
                &[
                    ("agents", agents_str.as_str()),
                    ("holder", holder_name),
                    ("waiters", waiters_str.as_str()),
                ],
            )
        } else {
            i18n::t_fmt(
                lang,
                MsgKey::ViewportLeaseHolder,
                &[("agents", agents_str.as_str()), ("holder", holder_name)],
            )
        }
    } else {
        i18n::t_fmt(
            lang,
            MsgKey::ViewportLeaseParallel,
            &[("agents", agents_str.as_str())],
        )
    };
    Some((dot, text))
}

/// Returns `true` when `action` has screen-space coordinates rendered directly onto the remote
/// desktop frame (as opposed to keyboard/clipboard/tool previews docked on the outer stage).
pub fn is_spatial_ghost_action(action: Option<&DesktopAction>) -> bool {
    matches!(
        action,
        Some(
            DesktopAction::Click { .. }
                | DesktopAction::DoubleClick { .. }
                | DesktopAction::RightClick { .. }
                | DesktopAction::MoveMouse { .. }
                | DesktopAction::Scroll { .. }
                | DesktopAction::Drag { .. }
                | DesktopAction::ClickElement {
                    resolved_x: Some(_),
                    resolved_y: Some(_),
                    ..
                }
                | DesktopAction::TypeElement {
                    resolved_x: Some(_),
                    resolved_y: Some(_),
                    ..
                }
        )
    )
}

/// Evaluates `check_action_guardrails` on a prepared preview action, re-checking newline shortcuts
/// (`enter` / `shift+enter`) if `meta.has_newline` indicates a newline existed past the 240-char cap.
fn evaluate_preview_guardrails(
    clamped_action: &DesktopAction,
    meta: &ActionPreviewMeta,
    guardrails: &HostGuardrails,
    lang: ResolvedLanguage,
) -> Option<String> {
    if let Some(v) = check_action_guardrails(clamped_action, Some(guardrails)) {
        return Some(v);
    }
    if meta.hotkey_has_unrecognized_key && !guardrails.blocked_hotkeys.is_empty() {
        return Some(i18n::t(lang, MsgKey::ViewportGuardrailUnrecognizedHotkey).into_owned());
    }
    if meta.has_newline {
        match clamped_action {
            DesktopAction::TypeText {
                submit,
                newline_mode,
                method,
                restore_clipboard,
                ..
            } => {
                let newline_probe = DesktopAction::TypeText {
                    text: "\n".to_string(),
                    submit: *submit,
                    newline_mode: *newline_mode,
                    method: *method,
                    restore_clipboard: *restore_clipboard,
                };
                return check_action_guardrails(&newline_probe, Some(guardrails));
            }
            DesktopAction::TypeElement {
                target,
                clear_first,
                submit,
                newline_mode,
                method,
                restore_clipboard,
                resolved_x,
                resolved_y,
                resolved_rect,
                resolved_label,
                resolved_is_password,
                ..
            } => {
                let newline_probe = DesktopAction::TypeElement {
                    target: target.clone(),
                    text: "\n".to_string(),
                    clear_first: *clear_first,
                    submit: *submit,
                    newline_mode: *newline_mode,
                    method: *method,
                    restore_clipboard: *restore_clipboard,
                    resolved_x: *resolved_x,
                    resolved_y: *resolved_y,
                    resolved_rect: *resolved_rect,
                    resolved_label: resolved_label.clone(),
                    resolved_is_password: *resolved_is_password,
                };
                return check_action_guardrails(&newline_probe, Some(guardrails));
            }
            _ => {}
        }
    }
    None
}

/// Resolves the highest-priority pending approval action for the active session
/// (`CO-PILOT APPROVAL REQUIRED` > `EXTERNAL MCP ACTION PENDING`, matching the bottom banner).
/// Coordinates are clamped identically to `DesktopSession::execute_action()`, and submit /
/// guardrail checks are evaluated on the full unsanitized action before display truncation.
#[cfg(test)]
pub fn resolve_ghost_action_preview(
    awaiting_agent: Option<&AgentRunState>,
    pending_mcp: Option<&McpActivityRecord>,
    guardrails: &HostGuardrails,
    remote_w: u32,
    remote_h: u32,
) -> Option<GhostActionPreview> {
    resolve_ghost_action_preview_localized(
        awaiting_agent,
        pending_mcp,
        guardrails,
        remote_w,
        remote_h,
        ResolvedLanguage::ENGLISH,
    )
}

/// Locale-aware variant of `resolve_ghost_action_preview`.
pub fn resolve_ghost_action_preview_localized(
    awaiting_agent: Option<&AgentRunState>,
    pending_mcp: Option<&McpActivityRecord>,
    guardrails: &HostGuardrails,
    remote_w: u32,
    remote_h: u32,
    lang: ResolvedLanguage,
) -> Option<GhostActionPreview> {
    if let Some(run) = awaiting_agent {
        let step = run
            .pending_approval_step_id
            .as_deref()
            .and_then(|sid| run.steps.iter().find(|s| s.id == sid))
            .or_else(|| {
                run.steps
                    .iter()
                    .rev()
                    .find(|s| s.status == AgentStepStatus::AwaitingApproval)
            });
        let clamped_full = step
            .and_then(|s| s.action.as_ref())
            .map(|a| a.clamp_to_desktop(remote_w, remote_h));
        let guardrail_violation = clamped_full
            .as_ref()
            .and_then(|a| check_action_guardrails(a, Some(guardrails)));
        let (action, meta) = match clamped_full {
            Some(full) => {
                let (sanitized, meta) = full.prepare_for_preview();
                (Some(sanitized), meta)
            }
            None => (None, ActionPreviewMeta::default()),
        };
        let label = step
            .and_then(|s| s.action_summary.clone().or_else(|| s.thought.clone()))
            .unwrap_or_else(|| i18n::t(lang, MsgKey::ViewportPendingDesktopAction).into_owned());
        return Some(GhostActionPreview {
            source: GhostActionSource::CoPilot,
            run_id: Some(run.run_id.clone()),
            agent_label: run.agent_label.clone(),
            agent_color: run.agent_color.clone(),
            action,
            meta,
            label,
            guardrail_violation,
        });
    }

    if let Some(rec) = pending_mcp {
        // `McpActivityRecord.action` is already prepared once via `prepare_for_preview()` in
        // `session_manager.rs` (when `action_meta` is present). Never truncate it a second time!
        let (action, meta, guardrail_violation) = match (&rec.action, &rec.action_meta) {
            (Some(act), Some(existing_meta)) => {
                let clamped = act.clamp_to_desktop(remote_w, remote_h);
                let violation =
                    evaluate_preview_guardrails(&clamped, existing_meta, guardrails, lang);
                (Some(clamped), existing_meta.clone(), violation)
            }
            (Some(act), None) => {
                let clamped = act.clamp_to_desktop(remote_w, remote_h);
                let violation = check_action_guardrails(&clamped, Some(guardrails));
                let (sanitized, derived_meta) = clamped.prepare_for_preview();
                (Some(sanitized), derived_meta, violation)
            }
            (None, _) => (None, rec.action_meta.clone().unwrap_or_default(), None),
        };
        let label = if rec.label.trim().is_empty() {
            rec.tool.clone()
        } else {
            format!("{} — {}", rec.tool, rec.label)
        };
        return Some(GhostActionPreview {
            source: GhostActionSource::ExternalMcp,
            run_id: None,
            agent_label: rec.agent_label.clone(),
            agent_color: rec.agent_color.clone(),
            action,
            meta,
            label,
            guardrail_violation,
        });
    }

    None
}

fn is_bidi_or_unsafe_control(c: char) -> bool {
    matches!(
        c,
        '\u{061C}'
            | '\u{200E}'
            | '\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2066}'..='\u{2069}'
    ) || c.is_control()
}

/// Strips Unicode bidi overrides/isolates and non-printable control characters and trims
/// whitespace for inline Ghost Preview tokens (keycaps, fallback labels, guardrail messages).
pub fn sanitize_ghost_inline_text(raw: &str) -> String {
    raw.chars()
        .filter(|&c| !is_bidi_or_unsafe_control(c))
        .collect::<String>()
        .trim()
        .to_string()
}

/// Formats preview text for single-glance visibility: surfaces line breaks as `↵` and tabs as `⇥`,
/// strips non-printable control and Unicode bidi override characters to prevent visual spoofing,
/// and appends the omitted-character suffix once from `ActionPreviewMeta`.
#[cfg(test)]
pub fn format_ghost_preview_text(raw: &str, truncated_chars: Option<usize>) -> String {
    format_ghost_preview_text_localized(raw, truncated_chars, ResolvedLanguage::ENGLISH)
}

/// Locale-aware variant of `format_ghost_preview_text`.
pub fn format_ghost_preview_text_localized(
    raw: &str,
    truncated_chars: Option<usize>,
    lang: ResolvedLanguage,
) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push('↵');
            }
            '\n' => out.push('↵'),
            '\t' => out.push('⇥'),
            other if is_bidi_or_unsafe_control(other) => {}
            other => out.push(other),
        }
    }
    if let Some(rem) = truncated_chars
        && rem > 0
    {
        out.push_str(&i18n::t_plural(
            lang,
            MsgKey::ViewportGhostCharsOmitted,
            rem as u64,
            &[],
        ));
    }
    out
}

/// Formats the Ghost Preview badge label for a `Scroll` action without overflowing on `i32::MIN`.
#[cfg(test)]
pub fn format_ghost_scroll_tag(delta_y: i32) -> String {
    format_ghost_scroll_tag_localized(delta_y, ResolvedLanguage::ENGLISH)
}

/// Locale-aware variant of `format_ghost_scroll_tag`.
pub fn format_ghost_scroll_tag_localized(delta_y: i32, lang: ResolvedLanguage) -> String {
    let mag = delta_y.unsigned_abs().to_string();
    if delta_y < 0 {
        i18n::t_fmt(lang, MsgKey::ViewportGhostScrollUp, &[("amount", mag.as_str())])
    } else if delta_y > 0 {
        i18n::t_fmt(
            lang,
            MsgKey::ViewportGhostScrollDown,
            &[("amount", mag.as_str())],
        )
    } else {
        i18n::t(lang, MsgKey::ViewportGhostScrollZero).into_owned()
    }
}

fn paint_circle_stroke(
    window: &mut Window,
    cx: f32,
    cy: f32,
    radius: f32,
    stroke_w: f32,
    segments: usize,
    color: gpui::Hsla,
) {
    if radius < 1.0 || segments < 6 {
        return;
    }
    let mut pb = PathBuilder::stroke(px(stroke_w));
    for i in 0..=segments {
        let ang = (i as f32 / segments as f32) * std::f32::consts::TAU;
        let px_x = cx + radius * ang.cos();
        let px_y = cy + radius * ang.sin();
        if i == 0 {
            pb.move_to(point(px(px_x), px(px_y)));
        } else {
            pb.line_to(point(px(px_x), px(px_y)));
        }
    }
    pb.close();
    if let Ok(path) = pb.build() {
        window.paint_path(path, color);
    }
}

fn paint_circle_fill(
    window: &mut Window,
    cx: f32,
    cy: f32,
    radius: f32,
    segments: usize,
    color: gpui::Hsla,
) {
    if radius < 0.5 || segments < 6 {
        return;
    }
    let mut pb = PathBuilder::fill();
    for i in 0..segments {
        let ang = (i as f32 / segments as f32) * std::f32::consts::TAU;
        let px_x = cx + radius * ang.cos();
        let px_y = cy + radius * ang.sin();
        if i == 0 {
            pb.move_to(point(px(px_x), px(px_y)));
        } else {
            pb.line_to(point(px(px_x), px(px_y)));
        }
    }
    pb.close();
    if let Ok(path) = pb.build() {
        window.paint_path(path, color);
    }
}

fn paint_ghost_crosshair(
    window: &mut Window,
    cx: f32,
    cy: f32,
    inner_gap: f32,
    arm_len: f32,
    stroke_w: f32,
    color: gpui::Hsla,
) {
    let arms = [
        (cx - inner_gap - arm_len, cy, cx - inner_gap, cy),
        (cx + inner_gap, cy, cx + inner_gap + arm_len, cy),
        (cx, cy - inner_gap - arm_len, cx, cy - inner_gap),
        (cx, cy + inner_gap, cx, cy + inner_gap + arm_len),
    ];
    for (x0, y0, x1, y1) in arms {
        let mut pb = PathBuilder::stroke(px(stroke_w));
        pb.move_to(point(px(x0), px(y0)));
        pb.line_to(point(px(x1), px(y1)));
        if let Ok(path) = pb.build() {
            window.paint_path(path, color);
        }
    }
}

fn paint_dashed_vector(
    window: &mut Window,
    from: (f32, f32),
    to: (f32, f32),
    dash_len: f32,
    gap_len: f32,
    stroke_w: f32,
    color: gpui::Hsla,
) {
    let (x0, y0) = from;
    let (x1, y1) = to;
    let dx = x1 - x0;
    let dy = y1 - y0;
    let total = dx.hypot(dy);
    if total < 2.0 {
        return;
    }
    let ux = dx / total;
    let uy = dy / total;
    // Bound dash segments so 4K full-diagonal drags remain ultra-cheap to paint.
    let stride = (dash_len + gap_len).max(total / 160.0);
    let eff_dash = (stride * (dash_len / (dash_len + gap_len))).max(2.0);
    let mut dist = 0.0_f32;
    while dist < total {
        let end = (dist + eff_dash).min(total);
        let mut pb = PathBuilder::stroke(px(stroke_w));
        pb.move_to(point(px(x0 + ux * dist), px(y0 + uy * dist)));
        pb.line_to(point(px(x0 + ux * end), px(y0 + uy * end)));
        if let Ok(path) = pb.build() {
            window.paint_path(path, color);
        }
        dist += stride;
    }
}

fn paint_arrowhead(
    window: &mut Window,
    tip: (f32, f32),
    dir: (f32, f32),
    length: f32,
    half_width: f32,
    color: gpui::Hsla,
) {
    let (tip_x, tip_y) = tip;
    let (ux, uy) = dir;
    let base_x = tip_x - ux * length;
    let base_y = tip_y - uy * length;
    let perp_x = -uy;
    let perp_y = ux;
    let mut pb = PathBuilder::fill();
    pb.move_to(point(px(tip_x), px(tip_y)));
    pb.line_to(point(
        px(base_x + perp_x * half_width),
        px(base_y + perp_y * half_width),
    ));
    pb.line_to(point(
        px(base_x - perp_x * half_width),
        px(base_y - perp_y * half_width),
    ));
    pb.close();
    if let Ok(path) = pb.build() {
        window.paint_path(path, color);
    }
}

fn paint_scroll_chevrons(
    window: &mut Window,
    cx: f32,
    cy: f32,
    scroll_up: bool,
    stroke_w: f32,
    color: gpui::Hsla,
) {
    let dir = if scroll_up { -1.0_f32 } else { 1.0_f32 };
    for offset in [20.0_f32, 27.0_f32] {
        let tip_y = cy + dir * offset;
        let base_y = tip_y - dir * 5.0;
        let mut pb = PathBuilder::stroke(px(stroke_w));
        pb.move_to(point(px(cx - 6.0), px(base_y)));
        pb.line_to(point(px(cx), px(tip_y)));
        pb.line_to(point(px(cx + 6.0), px(base_y)));
        if let Ok(path) = pb.build() {
            window.paint_path(path, color);
        }
    }
}

/// Renders spatial Ghost Action Preview overlays (clicks, moves, scroll, drag vectors) directly
/// in remote-frame coordinates (`draw_w × draw_h`). Returns `None` for non-spatial actions, which
/// are rendered on the outer stage above the approval banner via `render_ghost_non_spatial_card`.
fn render_ghost_spatial_overlay(
    preview: &GhostActionPreview,
    remote_w: u32,
    remote_h: u32,
    draw_w: f32,
    draw_h: f32,
    lang: ResolvedLanguage,
) -> Option<AnyElement> {
    if !is_spatial_ghost_action(preview.action.as_ref()) {
        return None;
    }

    let rw = remote_w.max(1) as f32;
    let rh = remote_h.max(1) as f32;
    let scale_x = draw_w / rw;
    let scale_y = draw_h / rh;
    let is_blocked = preview.guardrail_violation.is_some();

    let (stroke_col, fill_halo, badge_bg, badge_border, badge_fg) = if is_blocked {
        (
            theme::rose_400(),
            rgba(0xef44442b).into(),
            rgba(0x1f0b0ef2).into(),
            theme::rose_border(),
            theme::rose_200(),
        )
    } else {
        (
            theme::amber_400(),
            rgba(0xf59e0b26).into(),
            theme::amber_bg_dark(),
            theme::amber_border_strong(),
            theme::amber_200(),
        )
    };

    let source_tag =
        format_ghost_source_badge_localized(preview.source, preview.agent_label.as_deref(), lang);
    let agent_dot_col = preview
        .agent_label
        .as_deref()
        .map(sanitize_ghost_inline_text)
        .filter(|s| !s.is_empty())
        .map(|_| theme::agent_color_hsla(preview.agent_color.as_deref(), 0xff));
    let guardrail_msg = preview
        .guardrail_violation
        .as_deref()
        .map(sanitize_ghost_inline_text)
        .filter(|s| !s.is_empty());

    let mut layer = div().absolute().inset_0();

    match preview.action.as_ref() {
        Some(
            DesktopAction::Click { x, y, .. }
            | DesktopAction::DoubleClick { x, y }
            | DesktopAction::RightClick { x, y }
            | DesktopAction::MoveMouse { x, y }
            | DesktopAction::Scroll { x, y, .. },
        ) => {
            let rx = *x as f32;
            let ry = *y as f32;
            let (is_double, scroll_dir) = match preview.action.as_ref() {
                Some(DesktopAction::DoubleClick { .. }) => (true, None),
                Some(DesktopAction::Scroll { delta_y, .. }) if *delta_y != 0 => {
                    (false, Some(*delta_y < 0))
                }
                _ => (false, None),
            };
            let action_tag = match preview.action.as_ref() {
                Some(DesktopAction::Click {
                    button: Some(CoreMouseButton::Right),
                    ..
                })
                | Some(DesktopAction::RightClick { .. }) => {
                    i18n::t(lang, MsgKey::ViewportGhostTagRClick).into_owned()
                }
                Some(DesktopAction::Click {
                    button: Some(CoreMouseButton::Middle),
                    ..
                }) => i18n::t(lang, MsgKey::ViewportGhostTagMClick).into_owned(),
                Some(DesktopAction::Click { .. }) => {
                    i18n::t(lang, MsgKey::ViewportGhostTagClick).into_owned()
                }
                Some(DesktopAction::DoubleClick { .. }) => {
                    i18n::t(lang, MsgKey::ViewportGhostTagDblClick).into_owned()
                }
                Some(DesktopAction::MoveMouse { .. }) => {
                    i18n::t(lang, MsgKey::ViewportGhostTagMove).into_owned()
                }
                Some(DesktopAction::Scroll { delta_y, .. }) => {
                    format_ghost_scroll_tag_localized(*delta_y, lang)
                }
                _ => i18n::t(lang, MsgKey::ViewportGhostTagAction).into_owned(),
            };
            let coord_text = format!("({x}, {y})");

            layer = layer.child(
                canvas(
                    move |bounds, _, _| bounds,
                    move |bounds, _, window, _cx| {
                        let ox: f32 = bounds.origin.x.into();
                        let oy: f32 = bounds.origin.y.into();
                        let bw: f32 = bounds.size.width.into();
                        let bh: f32 = bounds.size.height.into();
                        let actual_sx = if bw > 1.0 { bw / rw } else { scale_x };
                        let actual_sy = if bh > 1.0 { bh / rh } else { scale_y };
                        let cx = (ox + rx * actual_sx).clamp(ox, ox + bw);
                        let cy = (oy + ry * actual_sy).clamp(oy, oy + bh);

                        // Translucent halo + outer target ring + extended crosshair hairlines
                        paint_circle_fill(window, cx, cy, 18.0, 28, fill_halo);
                        paint_circle_stroke(window, cx, cy, 18.0, 2.0, 32, stroke_col);
                        if is_double {
                            paint_circle_stroke(window, cx, cy, 11.0, 1.5, 24, badge_fg);
                        }
                        paint_ghost_crosshair(window, cx, cy, 11.0, 12.0, 1.5, stroke_col);
                        paint_circle_fill(window, cx, cy, 2.5, 12, theme::text_white());
                        if let Some(up) = scroll_dir {
                            paint_scroll_chevrons(window, cx, cy, up, 2.0, stroke_col);
                        }
                    },
                )
                .absolute()
                .inset_0(),
            );

            let cx_px = (rx * scale_x).clamp(0.0, draw_w);
            let cy_px = (ry * scale_y).clamp(0.0, draw_h);
            let badge_max_w = (draw_w - 16.0).clamp(112.0, 310.0);
            let space_right = (draw_w - cx_px).max(0.0);
            let flip_left = space_right < (badge_max_w + 32.0) && cx_px > space_right;
            let top_px = if cy_px > (draw_h - 92.0).max(48.0) {
                (cy_px - 48.0).clamp(6.0, (draw_h - 36.0).max(6.0))
            } else {
                (cy_px - 15.0).clamp(6.0, (draw_h - 36.0).max(6.0))
            };
            let badge = div()
                .max_w(px(badge_max_w))
                .overflow_hidden()
                .px(px(8.))
                .py(px(4.))
                .rounded(px(theme::RADIUS_SM))
                .bg(badge_bg)
                .border_1()
                .border_color(badge_border)
                .shadow_md()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .flex_none()
                                .whitespace_nowrap()
                                .px(px(4.))
                                .py(px(0.5))
                                .rounded(px(theme::RADIUS_XS))
                                .bg(if is_blocked {
                                    theme::rose_bg()
                                } else {
                                    theme::amber_bg()
                                })
                                .font_family(theme::MONO_FONT)
                                .text_size(px(10.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(badge_fg)
                                .child(action_tag),
                        )
                        .child(
                            div()
                                .flex_none()
                                .whitespace_nowrap()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_2XS))
                                .text_color(theme::text_primary())
                                .child(coord_text),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .max_w(px(110.))
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .when_some(agent_dot_col, |r, dot| {
                                    r.child(div().flex_none().size(px(5.)).rounded_full().bg(dot))
                                })
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(10.))
                                        .text_color(theme::text_muted())
                                        .child(source_tag.clone()),
                                ),
                        ),
                )
                .when_some(guardrail_msg, |col, msg| {
                    col.child(
                        div()
                            .w_full()
                            .truncate()
                            .font_family(theme::MONO_FONT)
                            .text_size(px(10.))
                            .text_color(theme::rose_300())
                            .child(format!("⊘ {msg}")),
                    )
                });

            let max_inset = (draw_w - badge_max_w - 8.0).max(8.0);
            let positioned = if flip_left {
                let right_px = (draw_w - cx_px + 24.0).clamp(8.0, max_inset);
                div()
                    .absolute()
                    .right(px(right_px))
                    .top(px(top_px))
                    .child(badge)
            } else {
                let left_px = (cx_px + 24.0).clamp(8.0, max_inset);
                div()
                    .absolute()
                    .left(px(left_px))
                    .top(px(top_px))
                    .child(badge)
            };
            layer = layer.child(positioned);
        }

        Some(
            DesktopAction::ClickElement {
                target,
                button,
                double_click,
                resolved_x: Some(x),
                resolved_y: Some(y),
                resolved_rect,
                resolved_label,
            },
        ) => {
            let rx = *x as f32;
            let ry = *y as f32;
            let is_double = double_click.unwrap_or(false);
            let rect_opt = *resolved_rect;
            let action_tag = if is_double {
                i18n::t(lang, MsgKey::ViewportGhostTagUiDblClick)
            } else if *button == Some(CoreMouseButton::Right) {
                i18n::t(lang, MsgKey::ViewportGhostTagUiRClick)
            } else if *button == Some(CoreMouseButton::Middle) {
                i18n::t(lang, MsgKey::ViewportGhostTagUiMClick)
            } else {
                i18n::t(lang, MsgKey::ViewportGhostTagUiClick)
            };
            let elem_desc = resolved_label
                .as_deref()
                .map(sanitize_ghost_inline_text)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| sanitize_ghost_inline_text(&target.describe()));
            let coord_text = format!("{elem_desc} ({x}, {y})");

            layer = layer.child(
                canvas(
                    move |bounds, _, _| bounds,
                    move |bounds, _, window, _cx| {
                        let ox: f32 = bounds.origin.x.into();
                        let oy: f32 = bounds.origin.y.into();
                        let bw: f32 = bounds.size.width.into();
                        let bh: f32 = bounds.size.height.into();
                        let actual_sx = if bw > 1.0 { bw / rw } else { scale_x };
                        let actual_sy = if bh > 1.0 { bh / rh } else { scale_y };
                        if let Some(r) = rect_opt {
                            paint_semantic_element_rect(
                                window,
                                r,
                                ox,
                                oy,
                                bw,
                                bh,
                                actual_sx,
                                actual_sy,
                                fill_halo,
                                stroke_col,
                            );
                        }
                        let cx = (ox + rx * actual_sx).clamp(ox, ox + bw);
                        let cy = (oy + ry * actual_sy).clamp(oy, oy + bh);
                        paint_circle_fill(window, cx, cy, 16.0, 24, fill_halo);
                        paint_circle_stroke(window, cx, cy, 16.0, 2.0, 28, stroke_col);
                        if is_double {
                            paint_circle_stroke(window, cx, cy, 10.0, 1.5, 20, badge_fg);
                        }
                        paint_ghost_crosshair(window, cx, cy, 10.0, 10.0, 1.5, stroke_col);
                        paint_circle_fill(window, cx, cy, 2.5, 12, theme::text_white());
                    },
                )
                .absolute()
                .inset_0(),
            );

            layer = layer.child(render_spatial_semantic_badge(
                action_tag,
                coord_text,
                &source_tag,
                agent_dot_col,
                (rx * scale_x).clamp(0.0, draw_w),
                (ry * scale_y).clamp(0.0, draw_h),
                draw_w,
                draw_h,
                is_blocked,
                badge_bg,
                badge_border,
                badge_fg,
                guardrail_msg,
            ));
        }

        Some(
            DesktopAction::TypeElement {
                target,
                clear_first,
                method,
                resolved_x: Some(x),
                resolved_y: Some(y),
                resolved_rect,
                resolved_label,
                ..
            },
        ) => {
            let rx = *x as f32;
            let ry = *y as f32;
            let rect_opt = *resolved_rect;
            let action_tag = if *method == Some(TypeMethod::Paste) {
                i18n::t(lang, MsgKey::ViewportGhostTagUiPaste)
            } else if clear_first.unwrap_or(false) {
                i18n::t(lang, MsgKey::ViewportGhostTagUiReplace)
            } else {
                i18n::t(lang, MsgKey::ViewportGhostTagUiType)
            };
            let elem_desc = resolved_label
                .as_deref()
                .map(sanitize_ghost_inline_text)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| sanitize_ghost_inline_text(&target.describe()));
            let coord_text = format!("{elem_desc} ({x}, {y})");

            layer = layer.child(
                canvas(
                    move |bounds, _, _| bounds,
                    move |bounds, _, window, _cx| {
                        let ox: f32 = bounds.origin.x.into();
                        let oy: f32 = bounds.origin.y.into();
                        let bw: f32 = bounds.size.width.into();
                        let bh: f32 = bounds.size.height.into();
                        let actual_sx = if bw > 1.0 { bw / rw } else { scale_x };
                        let actual_sy = if bh > 1.0 { bh / rh } else { scale_y };
                        if let Some(r) = rect_opt {
                            paint_semantic_element_rect(
                                window,
                                r,
                                ox,
                                oy,
                                bw,
                                bh,
                                actual_sx,
                                actual_sy,
                                fill_halo,
                                stroke_col,
                            );
                        }
                        let cx = (ox + rx * actual_sx).clamp(ox, ox + bw);
                        let cy = (oy + ry * actual_sy).clamp(oy, oy + bh);
                        paint_circle_fill(window, cx, cy, 14.0, 24, fill_halo);
                        paint_circle_stroke(window, cx, cy, 14.0, 2.0, 28, stroke_col);
                        paint_circle_fill(window, cx, cy, 2.5, 12, theme::text_white());
                    },
                )
                .absolute()
                .inset_0(),
            );

            layer = layer.child(render_spatial_semantic_badge(
                action_tag,
                coord_text,
                &source_tag,
                agent_dot_col,
                (rx * scale_x).clamp(0.0, draw_w),
                (ry * scale_y).clamp(0.0, draw_h),
                draw_w,
                draw_h,
                is_blocked,
                badge_bg,
                badge_border,
                badge_fg,
                guardrail_msg,
            ));
        }

        Some(DesktopAction::Drag {
            from_x,
            from_y,
            to_x,
            to_y,
        }) => {
            let fx = *from_x as f32;
            let fy = *from_y as f32;
            let tx = *to_x as f32;
            let ty = *to_y as f32;
            let drag_coords = format!("({from_x},{from_y}) → ({to_x},{to_y})");

            layer = layer.child(
                canvas(
                    move |bounds, _, _| bounds,
                    move |bounds, _, window, _cx| {
                        let ox: f32 = bounds.origin.x.into();
                        let oy: f32 = bounds.origin.y.into();
                        let bw: f32 = bounds.size.width.into();
                        let bh: f32 = bounds.size.height.into();
                        let actual_sx = if bw > 1.0 { bw / rw } else { scale_x };
                        let actual_sy = if bh > 1.0 { bh / rh } else { scale_y };

                        let x0 = (ox + fx * actual_sx).clamp(ox, ox + bw);
                        let y0 = (oy + fy * actual_sy).clamp(oy, oy + bh);
                        let x1 = (ox + tx * actual_sx).clamp(ox, ox + bw);
                        let y1 = (oy + ty * actual_sy).clamp(oy, oy + bh);

                        let dx = x1 - x0;
                        let dy = y1 - y0;
                        let dist = dx.hypot(dy);

                        // Destination target ring painted first so short/zero-length drags keep
                        // the crisp origin dot unobstructed on top.
                        paint_circle_fill(window, x1, y1, 14.0, 24, fill_halo);
                        paint_circle_stroke(window, x1, y1, 14.0, 2.0, 28, stroke_col);

                        // Dashed trajectory shaft + filled arrowhead
                        if dist >= 4.0 {
                            let ux = dx / dist;
                            let uy = dy / dist;
                            let tip_trim = 10.0_f32.min(dist * 0.4);
                            paint_dashed_vector(
                                window,
                                (x0, y0),
                                (x1 - ux * tip_trim, y1 - uy * tip_trim),
                                8.0,
                                5.0,
                                2.25,
                                stroke_col,
                            );
                            paint_arrowhead(window, (x1, y1), (ux, uy), 12.0, 6.0, stroke_col);
                        }

                        // Origin anchor dot
                        paint_circle_fill(window, x0, y0, 7.0, 20, rgba(0x0e0e0eef).into());
                        paint_circle_stroke(window, x0, y0, 7.0, 2.0, 20, stroke_col);
                        paint_circle_fill(window, x0, y0, 2.5, 12, theme::text_white());
                    },
                )
                .absolute()
                .inset_0(),
            );

            let badge_max_w = (draw_w - 16.0).clamp(132.0, 320.0);
            let max_left = (draw_w - badge_max_w - 8.0).max(8.0);
            let mid_x = (((fx + tx) * 0.5) * scale_x - badge_max_w * 0.5).clamp(8.0, max_left);
            let mid_y = (((fy + ty) * 0.5) * scale_y - 34.0)
                .clamp(8.0, (draw_h - 56.0).max(8.0));
            layer = layer.child(
                div()
                    .absolute()
                    .left(px(mid_x))
                    .top(px(mid_y))
                    .max_w(px(badge_max_w))
                    .overflow_hidden()
                    .px(px(8.))
                    .py(px(4.))
                    .rounded(px(theme::RADIUS_SM))
                    .bg(badge_bg)
                    .border_1()
                    .border_color(badge_border)
                    .shadow_md()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .flex_none()
                                    .whitespace_nowrap()
                                    .px(px(4.))
                                    .py(px(0.5))
                                    .rounded(px(theme::RADIUS_XS))
                                    .bg(if is_blocked {
                                        theme::rose_bg()
                                    } else {
                                        theme::amber_bg()
                                    })
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(10.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(badge_fg)
                                    .child(i18n::t(lang, MsgKey::ViewportGhostTagDrag)),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(theme::TEXT_2XS))
                                    .text_color(theme::text_primary())
                                    .child(drag_coords),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .max_w(px(110.))
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .when_some(agent_dot_col, |r, dot| {
                                        r.child(div().flex_none().size(px(5.)).rounded_full().bg(dot))
                                    })
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .font_family(theme::MONO_FONT)
                                            .text_size(px(10.))
                                            .text_color(theme::text_muted())
                                            .child(source_tag),
                                    ),
                            ),
                    )
                    .when_some(guardrail_msg, |col, msg| {
                        col.child(
                            div()
                                .w_full()
                                .truncate()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(10.))
                                .text_color(theme::rose_300())
                                .child(format!("⊘ {msg}")),
                        )
                    }),
            );
        }

        _ => return None,
    }

    Some(layer.into_any_element())
}

/// Computes clamped canvas-pixel bounds `(x, y, w, h)` for a resolved UIA control rectangle using
/// `i64` arithmetic so `u32 > i32::MAX` never wraps negative and completely offscreen rects return
/// `None` instead of painting bogus 2×2 artifacts outside the viewport edge.
#[allow(clippy::too_many_arguments)]
fn compute_clamped_semantic_rect_px(
    r: versyxdesk_core::types::UiRect,
    ox: f32,
    oy: f32,
    bw: f32,
    bh: f32,
    actual_sx: f32,
    actual_sy: f32,
) -> Option<(f32, f32, f32, f32)> {
    if r.is_empty() || bw <= 0.0 || bh <= 0.0 {
        return None;
    }
    let rx1 = i64::from(r.x).saturating_add(i64::from(r.width)) as f32;
    let ry1 = i64::from(r.y).saturating_add(i64::from(r.height)) as f32;
    let bx0 = (ox + r.x as f32 * actual_sx).clamp(ox, ox + bw);
    let by0 = (oy + r.y as f32 * actual_sy).clamp(oy, oy + bh);
    let bx1 = (ox + rx1 * actual_sx).clamp(ox, ox + bw);
    let by1 = (oy + ry1 * actual_sy).clamp(oy, oy + bh);
    if bx1 <= bx0 || by1 <= by0 {
        return None;
    }
    let rw_px = (bx1 - bx0).max(2.0).min((ox + bw - bx0).max(0.0));
    let rh_px = (by1 - by0).max(2.0).min((oy + bh - by0).max(0.0));
    if rw_px <= 0.0 || rh_px <= 0.0 {
        return None;
    }
    Some((bx0, by0, rw_px, rh_px))
}

#[allow(clippy::too_many_arguments)]
fn paint_semantic_element_rect(
    window: &mut Window,
    r: versyxdesk_core::types::UiRect,
    ox: f32,
    oy: f32,
    bw: f32,
    bh: f32,
    actual_sx: f32,
    actual_sy: f32,
    fill_halo: gpui::Hsla,
    stroke_col: gpui::Hsla,
) {
    if let Some((bx0, by0, rw_px, rh_px)) =
        compute_clamped_semantic_rect_px(r, ox, oy, bw, bh, actual_sx, actual_sy)
    {
        window.paint_quad(fill(
            Bounds::new(point(px(bx0), px(by0)), size(px(rw_px), px(rh_px))),
            fill_halo,
        ));
        paint_rect_outline(window, bx0, by0, rw_px, rh_px, 2.0, stroke_col);
    }
}

#[allow(clippy::too_many_arguments)]
fn render_spatial_semantic_badge(
    action_tag: std::borrow::Cow<'static, str>,
    coord_text: String,
    source_tag: &str,
    agent_dot_col: Option<gpui::Hsla>,
    cx_px: f32,
    cy_px: f32,
    draw_w: f32,
    draw_h: f32,
    is_blocked: bool,
    badge_bg: gpui::Hsla,
    badge_border: gpui::Hsla,
    badge_fg: gpui::Hsla,
    guardrail_msg: Option<String>,
) -> AnyElement {
    let badge_max_w = (draw_w - 16.0).clamp(140.0, 340.0);
    let space_right = (draw_w - cx_px).max(0.0);
    let flip_left = space_right < (badge_max_w + 32.0) && cx_px > space_right;
    let top_px = if cy_px > (draw_h - 92.0).max(48.0) {
        (cy_px - 48.0).clamp(6.0, (draw_h - 36.0).max(6.0))
    } else {
        (cy_px - 15.0).clamp(6.0, (draw_h - 36.0).max(6.0))
    };
    let badge = div()
        .max_w(px(badge_max_w))
        .overflow_hidden()
        .px(px(8.))
        .py(px(4.))
        .rounded(px(theme::RADIUS_SM))
        .bg(badge_bg)
        .border_1()
        .border_color(badge_border)
        .shadow_md()
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(
            div()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(
                    div()
                        .flex_none()
                        .whitespace_nowrap()
                        .px(px(4.))
                        .py(px(0.5))
                        .rounded(px(theme::RADIUS_XS))
                        .bg(if is_blocked {
                            theme::rose_bg()
                        } else {
                            theme::amber_bg()
                        })
                        .font_family(theme::MONO_FONT)
                        .text_size(px(10.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(badge_fg)
                        .child(action_tag),
                )
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_family(theme::MONO_FONT)
                        .text_size(px(theme::TEXT_2XS))
                        .text_color(theme::text_primary())
                        .child(coord_text),
                )
                .child(
                    div()
                        .min_w_0()
                        .max_w(px(110.))
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .when_some(agent_dot_col, |r, dot| {
                            r.child(div().flex_none().size(px(5.)).rounded_full().bg(dot))
                        })
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(10.))
                                .text_color(theme::text_muted())
                                .child(source_tag.to_string()),
                        ),
                ),
        )
        .when_some(guardrail_msg, |col, msg| {
            col.child(
                div()
                    .w_full()
                    .truncate()
                    .font_family(theme::MONO_FONT)
                    .text_size(px(10.))
                    .text_color(theme::rose_300())
                    .child(format!("⊘ {msg}")),
            )
        });
    let max_inset = (draw_w - badge_max_w - 8.0).max(8.0);
    if flip_left {
        let right_px = (draw_w - cx_px + 24.0).clamp(8.0, max_inset);
        div()
            .absolute()
            .right(px(right_px))
            .top(px(top_px))
            .child(badge)
            .into_any_element()
    } else {
        let left_px = (cx_px + 24.0).clamp(8.0, max_inset);
        div()
            .absolute()
            .left(px(left_px))
            .top(px(top_px))
            .child(badge)
            .into_any_element()
    }
}

/// Renders non-spatial Ghost Action Preview cards (`TypeText`, `Paste`, `PressKey`, `Hotkey`,
/// `ClipboardSet`, `Wait`, or tool fallbacks) on the outer stage directly above the bottom-right
/// approval banner so they never scroll off-screen in `Native` (1:1) mode or collide with top HUD
/// toasts / the Fullscreen floating pill.
fn render_ghost_non_spatial_card(
    preview: &GhostActionPreview,
    stage_w: f32,
    lang: ResolvedLanguage,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> Option<AnyElement> {
    // `TypeElement` intentionally renders BOTH its spatial target control bounding box AND its
    // text draft card so operators see *where* it clicks and *what* it types in a single glance.
    if is_spatial_ghost_action(preview.action.as_ref())
        && !matches!(preview.action, Some(DesktopAction::TypeElement { .. }))
    {
        return None;
    }

    const MAX_RENDERED_KEYCAPS: usize = 8;

    let is_blocked = preview.guardrail_violation.is_some();
    let (badge_bg, badge_border, badge_fg) = if is_blocked {
        (
            rgba(0x1f0b0ef2).into(),
            theme::rose_border(),
            theme::rose_200(),
        )
    } else {
        (
            theme::amber_bg_dark(),
            theme::amber_border_strong(),
            theme::amber_200(),
        )
    };
    let source_tag =
        format_ghost_source_badge_localized(preview.source, preview.agent_label.as_deref(), lang);
    let agent_dot_col = preview
        .agent_label
        .as_deref()
        .map(sanitize_ghost_inline_text)
        .filter(|s| !s.is_empty())
        .map(|_| theme::agent_color_hsla(preview.agent_color.as_deref(), 0xff));
    let submits = preview.meta.will_submit;
    let truncated_chars = preview.meta.truncated_text_chars;
    let spawn_agents_preview: Option<Vec<String>> = match preview.action.as_ref() {
        Some(DesktopAction::SpawnAgents { agents }) if !agents.is_empty() => Some(
            agents
                .iter()
                .take(8)
                .enumerate()
                .map(|(ix, spec)| {
                    let num_str = (ix + 1).to_string();
                    let lbl = spec
                        .label
                        .as_deref()
                        .map(sanitize_ghost_inline_text)
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| {
                            i18n::t_fmt(
                                lang,
                                MsgKey::ViewportGhostCoAgentNum,
                                &[("num", num_str.as_str())],
                            )
                        });
                    let goal = format_ghost_preview_text_localized(&spec.goal, None, lang);
                    let scope = if let Some(ref rn) = spec.workspace_region_name {
                        let clean = sanitize_ghost_inline_text(rn);
                        if clean.is_empty() {
                            String::new()
                        } else {
                            format!(
                                " {}",
                                i18n::t_fmt(
                                    lang,
                                    MsgKey::ViewportGhostScopeRegion,
                                    &[("name", clean.as_str())],
                                )
                            )
                        }
                    } else if let Some(ref reg) = spec.workspace_region {
                        format!(" [{}×{} @ {},{}]", reg.width, reg.height, reg.x, reg.y)
                    } else if let Some(ref tw) = spec.target_window {
                        let win_lbl = tw
                            .title
                            .as_deref()
                            .map(sanitize_ghost_inline_text)
                            .filter(|s| !s.is_empty())
                            .unwrap_or_else(|| format!("HWND 0x{:X}", tw.hwnd));
                        format!(
                            " {}",
                            i18n::t_fmt(
                                lang,
                                MsgKey::ViewportGhostScopeWin,
                                &[("title", win_lbl.as_str())],
                            )
                        )
                    } else {
                        String::new()
                    };
                    format!("{}. {lbl}{scope}: {goal}", ix + 1)
                })
                .collect(),
        ),
        _ => None,
    };

    let (kind_tag, keycaps, extra_keys, text_preview, is_empty_text) = match preview.action.as_ref()
    {
        Some(DesktopAction::TypeText { text, method, .. }) => {
            let tag = if *method == Some(TypeMethod::Paste) {
                i18n::t(lang, MsgKey::ViewportGhostTagPaste)
            } else {
                i18n::t(lang, MsgKey::ViewportGhostTagType)
            };
            let formatted = format_ghost_preview_text_localized(text, truncated_chars, lang);
            let empty = formatted.is_empty();
            (tag, Vec::new(), 0usize, (!empty).then_some(formatted), empty)
        }
        Some(DesktopAction::TypeElement {
            text,
            clear_first,
            method,
            resolved_label,
            resolved_is_password,
            target,
            ..
        }) => {
            let tag = if *method == Some(TypeMethod::Paste) {
                i18n::t(lang, MsgKey::ViewportGhostTagUiPaste)
            } else if clear_first.unwrap_or(false) {
                i18n::t(lang, MsgKey::ViewportGhostTagUiReplace)
            } else {
                i18n::t(lang, MsgKey::ViewportGhostTagUiType)
            };
            let desc = resolved_label
                .as_deref()
                .map(sanitize_ghost_inline_text)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| sanitize_ghost_inline_text(&target.describe()));
            let formatted = if resolved_is_password.unwrap_or(false) {
                format!("{desc}: ••••")
            } else {
                let body = format_ghost_preview_text_localized(text, truncated_chars, lang);
                if body.is_empty() {
                    let empty_lbl = i18n::t(lang, MsgKey::ViewportGhostEmptyText);
                    if desc.is_empty() {
                        empty_lbl.into_owned()
                    } else {
                        format!("{desc}: {empty_lbl}")
                    }
                } else if desc.is_empty() {
                    body
                } else {
                    format!("{desc}: {body}")
                }
            };
            let empty = formatted.is_empty();
            (tag, Vec::new(), 0usize, (!empty).then_some(formatted), empty)
        }
        Some(DesktopAction::PressKey { key }) => {
            let tag = i18n::t(lang, MsgKey::ViewportGhostTagKey);
            let clean = sanitize_ghost_inline_text(key);
            if clean.is_empty() {
                (
                    tag,
                    Vec::new(),
                    0,
                    Some(sanitize_ghost_inline_text(&preview.label)),
                    false,
                )
            } else {
                (tag, vec![clean], 0, None, false)
            }
        }
        Some(DesktopAction::Hotkey { keys }) => {
            let tag = i18n::t(lang, MsgKey::ViewportGhostTagHotkey);
            let cleaned: Vec<String> = keys
                .iter()
                .map(|k| sanitize_ghost_inline_text(k))
                .filter(|k| !k.is_empty())
                .collect();
            let visible: Vec<String> = cleaned.iter().take(MAX_RENDERED_KEYCAPS).cloned().collect();
            let overflow = cleaned
                .len()
                .saturating_sub(visible.len())
                .saturating_add(preview.meta.truncated_hotkey_count.unwrap_or(0));
            if visible.is_empty() {
                (
                    tag,
                    Vec::new(),
                    0,
                    Some(sanitize_ghost_inline_text(&preview.label)),
                    false,
                )
            } else {
                (tag, visible, overflow, None, false)
            }
        }
        Some(DesktopAction::ClipboardSet { text }) => {
            let formatted = format_ghost_preview_text_localized(text, truncated_chars, lang);
            let empty = formatted.is_empty();
            (
                i18n::t(lang, MsgKey::ViewportGhostTagClipboard),
                Vec::new(),
                0,
                (!empty).then_some(formatted),
                empty,
            )
        }
        Some(DesktopAction::Wait { ms }) => {
            let ms_str = i18n::format_integer(lang.locale, *ms);
            (
                i18n::t(lang, MsgKey::ViewportGhostTagWait),
                Vec::new(),
                0,
                Some(i18n::t_fmt(
                    lang,
                    MsgKey::ViewportGhostWaitMs,
                    &[("ms", ms_str.as_str())],
                )),
                false,
            )
        }
        Some(DesktopAction::SpawnAgents { agents }) => (
            i18n::t(lang, MsgKey::ViewportGhostTagSpawnTeam),
            Vec::new(),
            0,
            if agents.is_empty() {
                Some(i18n::t(lang, MsgKey::ViewportGhostNoCoAgents).into_owned())
            } else {
                None
            },
            false,
        ),
        Some(DesktopAction::FocusWindow { hwnd, title }) => {
            let desc = title
                .as_deref()
                .map(sanitize_ghost_inline_text)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| format!("HWND 0x{hwnd:X}"));
            (
                i18n::t(lang, MsgKey::ViewportGhostTagFocusWin),
                Vec::new(),
                0,
                Some(desc),
                false,
            )
        }
        Some(DesktopAction::PostNote {
            target, message, ..
        }) => {
            let body = format_ghost_preview_text_localized(message, truncated_chars, lang);
            let txt = match target
                .as_deref()
                .map(sanitize_ghost_inline_text)
                .filter(|s| !s.is_empty())
            {
                Some(t) => format!("[{t}] {body}"),
                None => body,
            };
            (
                i18n::t(lang, MsgKey::ViewportGhostTagBoardNote),
                Vec::new(),
                0,
                Some(txt),
                false,
            )
        }
        _ => (
            i18n::t(lang, MsgKey::ViewportGhostTagAction),
            Vec::new(),
            0,
            Some(format_ghost_preview_text_localized(
                &preview.label,
                None,
                lang,
            )),
            false,
        ),
    };

    let card_max_w = (stage_w - 24.0).clamp(220.0, 520.0);
    let mut card = div()
        .max_w(px(card_max_w))
        .px(px(12.))
        .py(px(8.))
        .rounded(px(theme::RADIUS_MD))
        .bg(badge_bg)
        .border_1()
        .border_color(badge_border)
        .shadow_lg()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .flex_none()
                                .whitespace_nowrap()
                                .px(px(5.))
                                .py(px(1.))
                                .rounded(px(theme::RADIUS_XS))
                                .bg(if is_blocked {
                                    theme::rose_bg()
                                } else {
                                    theme::amber_bg()
                                })
                                .font_family(theme::MONO_FONT)
                                .text_size(px(10.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(badge_fg)
                                .child(kind_tag),
                        )
                        .when_some(agent_dot_col, |row, dot| {
                            row.child(div().flex_none().size(px(5.)).rounded_full().bg(dot))
                        })
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(10.))
                                .text_color(theme::text_muted())
                                .child(i18n::t_fmt(
                                    lang,
                                    MsgKey::ViewportGhostHeader,
                                    &[("source", source_tag.as_str())],
                                )),
                        ),
                )
                .when(submits, |hdr| {
                    hdr.child(
                        div()
                            .flex_none()
                            .whitespace_nowrap()
                            .px(px(5.))
                            .py(px(1.))
                            .rounded(px(theme::RADIUS_XS))
                            .bg(theme::amber_bg())
                            .border_1()
                            .border_color(theme::amber_border())
                            .font_family(theme::MONO_FONT)
                            .text_size(px(10.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme::amber_200())
                            .child(i18n::t(lang, MsgKey::ViewportGhostSubmit)),
                    )
                }),
        );

    if !keycaps.is_empty() {
        let mut row = div().flex().flex_wrap().items_center().gap(px(4.));
        for (ix, key) in keycaps.iter().enumerate() {
            if ix > 0 {
                row = row.child(
                    div()
                        .font_family(theme::MONO_FONT)
                        .text_size(px(theme::TEXT_2XS))
                        .text_color(theme::text_muted())
                        .child("+"),
                );
            }
            row = row.child(
                div()
                    .px(px(7.))
                    .py(px(2.))
                    .rounded(px(theme::RADIUS_XS))
                    .bg(theme::bg_elevated())
                    .border_1()
                    .border_color(theme::border_strong())
                    .font_family(theme::MONO_FONT)
                    .text_size(px(theme::TEXT_XS))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme::text_white())
                    .child(key.clone()),
            );
        }
        if extra_keys > 0 {
            row = row.child(
                div()
                    .px(px(6.))
                    .py(px(2.))
                    .rounded(px(theme::RADIUS_XS))
                    .bg(theme::bg_pill())
                    .font_family(theme::MONO_FONT)
                    .text_size(px(theme::TEXT_2XS))
                    .text_color(theme::text_muted())
                    .child(format!("+{extra_keys}")),
            );
        }
        card = card.child(row);
    }

    if let Some(lines) = spawn_agents_preview {
        card = card.child(
            div()
                .w_full()
                .max_h(px(136.))
                .overflow_hidden()
                .px(px(8.))
                .py(px(6.))
                .rounded(px(theme::RADIUS_SM))
                .bg(theme::bg_input())
                .border_1()
                .border_color(theme::border_subtle())
                .flex()
                .flex_col()
                .gap(px(4.))
                .children(lines.into_iter().map(|line| {
                    div()
                        .w_full()
                        .truncate()
                        .font_family(theme::MONO_FONT)
                        .text_size(px(theme::TEXT_XS))
                        .text_color(theme::text_primary())
                        .child(line)
                })),
        );
    } else if let Some(txt) = text_preview {
        card = card.child(
            div()
                .w_full()
                .max_h(px(72.))
                .overflow_hidden()
                .px(px(8.))
                .py(px(5.))
                .rounded(px(theme::RADIUS_SM))
                .bg(theme::bg_input())
                .border_1()
                .border_color(theme::border_subtle())
                .font_family(theme::MONO_FONT)
                .text_size(px(theme::TEXT_XS))
                .text_color(theme::text_primary())
                .child(txt),
        );
    } else if is_empty_text {
        card = card.child(
            div()
                .font_family(theme::MONO_FONT)
                .text_size(px(theme::TEXT_2XS))
                .text_color(theme::text_muted())
                .child(i18n::t(lang, MsgKey::ViewportGhostEmptyText)),
        );
    }

    if let Some(ref msg) = preview.guardrail_violation {
        let safe_msg = sanitize_ghost_inline_text(msg);
        if !safe_msg.is_empty() {
            card = card.child(
                div()
                    .w_full()
                    .truncate()
                    .font_family(theme::MONO_FONT)
                    .text_size(px(10.))
                    .text_color(theme::rose_300())
                    .child(format!("⊘ {safe_msg}")),
            );
        }
    }

    Some(
        card.id("vp-ghost-card")
            .occlude()
            .cursor_default()
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if *hovered {
                    this.update_remote_cursor_local_pos(None, cx);
                }
            }))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_up(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
            .on_mouse_up(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .into_any_element(),
    )
}

/// Renders color-coded dashed workspace boundary outlines for active region- or window-scoped
/// runs on a monitor canvas (`draw_w × draw_h`). Shared across single-monitor and Side-by-Side.
fn render_agent_workspace_overlays(
    session_live_runs: &[&AgentRunState],
    windows_cache: &[RemoteWindowInfo],
    remote_w: u32,
    remote_h: u32,
    draw_w: f32,
    draw_h: f32,
    lang: ResolvedLanguage,
) -> Option<AnyElement> {
    if session_live_runs.is_empty() || remote_w == 0 || remote_h == 0 {
        return None;
    }
    let scale_x = draw_w / remote_w as f32;
    let scale_y = draw_h / remote_h as f32;
    let mut agent_workspaces: Vec<(ScreenRegion, String, gpui::Hsla, gpui::Hsla)> = Vec::new();
    for run in session_live_runs {
        let run_lbl = run
            .agent_label
            .as_deref()
            .map(sanitize_ghost_inline_text)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| i18n::t(lang, MsgKey::ViewportDefaultAgent).into_owned());
        let (raw_rect, scope_desc) = if let Some(reg) = run.workspace_region {
            let desc = run
                .workspace_region_name
                .as_deref()
                .map(sanitize_ghost_inline_text)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| format!("{}×{}", reg.width, reg.height));
            (Some(reg), desc)
        } else if let Some(ref tw) = run.target_window {
            let found = windows_cache
                .iter()
                .find(|w| w.hwnd == tw.hwnd && !w.minimized);
            let desc = found
                .map(|w| sanitize_ghost_inline_text(&w.title))
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    tw.title
                        .as_deref()
                        .map(sanitize_ghost_inline_text)
                        .filter(|s| !s.is_empty())
                })
                .unwrap_or_else(|| format!("HWND 0x{:X}", tw.hwnd));
            (found.map(|w| w.rect), desc)
        } else {
            (None, String::new())
        };

        if let Some(r) = raw_rect
            && let Some(vis) = clip_rect_to_desktop(
                i64::from(r.x),
                i64::from(r.y),
                r.width,
                r.height,
                remote_w,
                remote_h,
            )
        {
            let stroke = theme::agent_color_hsla(run.agent_color.as_deref(), 0xd8);
            let tint = theme::agent_color_hsla(run.agent_color.as_deref(), 0x16);
            agent_workspaces.push((vis, format!("{run_lbl} · {scope_desc}"), stroke, tint));
        }
    }

    if agent_workspaces.is_empty() {
        return None;
    }

    let paint_items: Vec<(f32, f32, f32, f32, gpui::Hsla, gpui::Hsla)> = agent_workspaces
        .iter()
        .map(|(vis, _, stroke, tint)| {
            (
                vis.x as f32,
                vis.y as f32,
                vis.width as f32,
                vis.height as f32,
                *stroke,
                *tint,
            )
        })
        .collect();
    let mut layer = div().absolute().inset_0().child(
        canvas(
            move |bounds, _, _| bounds,
            move |bounds, _, window, _cx| {
                let ox: f32 = bounds.origin.x.into();
                let oy: f32 = bounds.origin.y.into();
                let bw: f32 = bounds.size.width.into();
                let bh: f32 = bounds.size.height.into();
                let actual_sx = if bw > 1.0 { bw / remote_w as f32 } else { scale_x };
                let actual_sy = if bh > 1.0 { bh / remote_h as f32 } else { scale_y };
                for &(rx, ry, rw, rh, stroke, tint) in &paint_items {
                    let x0 = (ox + rx * actual_sx).clamp(ox, ox + bw);
                    let y0 = (oy + ry * actual_sy).clamp(oy, oy + bh);
                    let x1 = (ox + (rx + rw) * actual_sx).clamp(ox, ox + bw);
                    let y1 = (oy + (ry + rh) * actual_sy).clamp(oy, oy + bh);
                    let w_px = x1 - x0;
                    let h_px = y1 - y0;
                    if w_px < 4.0 || h_px < 4.0 {
                        continue;
                    }
                    window.paint_quad(fill(
                        Bounds::new(point(px(x0), px(y0)), size(px(w_px), px(h_px))),
                        tint,
                    ));
                    paint_dashed_rect_outline(window, x0, y0, w_px, h_px, 1.75, stroke);
                }
            },
        )
        .absolute()
        .inset_0(),
    );

    for (vis, tag, stroke, _) in agent_workspaces {
        let left_px = (vis.x as f32 * scale_x + 5.0).clamp(4.0, (draw_w - 110.0).max(4.0));
        let top_px = ((vis.y as f32 + vis.height as f32) * scale_y - 22.0)
            .clamp(4.0, (draw_h - 24.0).max(4.0));
        let max_w = (draw_w - left_px - 4.0).clamp(64.0, 220.0);
        layer = layer.child(
            div()
                .absolute()
                .left(px(left_px))
                .top(px(top_px))
                .max_w(px(max_w))
                .px(px(6.))
                .py(px(1.5))
                .rounded(px(theme::RADIUS_XS))
                .bg(rgba(0x0b0b0be8))
                .border_1()
                .border_color(stroke)
                .flex()
                .items_center()
                .gap(px(5.))
                .child(div().flex_none().size(px(5.5)).rounded_full().bg(stroke))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_family(theme::MONO_FONT)
                        .text_size(px(theme::TEXT_2XS))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(theme::text_primary())
                        .child(tag),
                ),
        );
    }

    Some(layer.into_any_element())
}

/// Renders simultaneous 8-color agent cursor reticles and drag vectors onto a monitor canvas.
/// Shared across single-monitor and Side-by-Side primary display tiles.
fn render_multi_agent_cursor_overlays(
    agent_cursors: &std::collections::HashMap<String, crate::state::CursorOverlay>,
    ghost_preview: Option<&GhostActionPreview>,
    remote_w: u32,
    remote_h: u32,
    draw_w: f32,
    draw_h: f32,
) -> Option<AnyElement> {
    if agent_cursors.is_empty() || remote_w == 0 || remote_h == 0 {
        return None;
    }
    let scale_x = draw_w / remote_w as f32;
    let scale_y = draw_h / remote_h as f32;

    let mut sorted_cursors: Vec<(&String, &crate::state::CursorOverlay)> =
        agent_cursors.iter().collect();
    sorted_cursors.sort_by_key(|(ka, _)| *ka);

    let mut layer = div().absolute().inset_0();
    let mut rendered_any = false;

    for (key, cur) in sorted_cursors {
        if cur.action == "preview" {
            continue;
        }
        if let Some(preview) = ghost_preview
            && should_suppress_cursor_for_preview(key, preview)
        {
            continue;
        }
        rendered_any = true;

        let cx_px = cur.x as f32 * scale_x;
        let cy_px = cur.y as f32 * scale_y;
        let drag_from = cur
            .from_x
            .zip(cur.from_y)
            .map(|(fx, fy)| (fx as f32 * scale_x, fy as f32 * scale_y));

        let (reticle_bg, reticle_border, drag_stroke) = if cur.agent_color.is_some() {
            (
                theme::agent_color_hsla(cur.agent_color.as_deref(), 0x33),
                theme::agent_color_hsla(cur.agent_color.as_deref(), 0xff),
                theme::agent_color_hsla(cur.agent_color.as_deref(), 0xd8),
            )
        } else if cur.action == "right_click" {
            (theme::amber_bg(), theme::amber_400(), theme::amber_300())
        } else {
            (
                theme::signal_live_bg(),
                theme::signal_live(),
                rgba(0xecececcc).into(),
            )
        };

        if let Some((fx_px, fy_px)) = drag_from {
            layer = layer.child(
                canvas(
                    move |bounds, _, _| bounds,
                    move |bounds, _, window, _cx| {
                        let ox: f32 = bounds.origin.x.into();
                        let oy: f32 = bounds.origin.y.into();
                        let mut pb = PathBuilder::stroke(px(2.));
                        pb.move_to(point(px(ox + fx_px), px(oy + fy_px)));
                        pb.line_to(point(px(ox + cx_px), px(oy + cy_px)));
                        if let Ok(path) = pb.build() {
                            window.paint_path(path, drag_stroke);
                        }
                    },
                )
                .absolute()
                .inset_0(),
            );
        }

        let action_lbl = sanitize_ghost_inline_text(if cur.label.is_empty() {
            &cur.action
        } else {
            &cur.label
        });
        let agent_prefix = cur
            .agent_label
            .as_deref()
            .map(sanitize_ghost_inline_text)
            .filter(|s| !s.is_empty());
        let label_text = match (agent_prefix, action_lbl.is_empty()) {
            (Some(ag), false) => format!("{ag} · {action_lbl}"),
            (Some(ag), true) => ag,
            (None, false) => action_lbl,
            (None, true) => String::new(),
        };

        let flip_left = cx_px > (draw_w - 170.0).max(160.0);
        let top_clamped = (cy_px - 14.0).clamp(4.0, (draw_h - 32.0).max(4.0));
        let left_clamped = (cx_px - 14.0).clamp(4.0, (draw_w - 32.0).max(4.0));
        let right_clamped = (draw_w - cx_px - 14.0).clamp(4.0, (draw_w - 32.0).max(4.0));

        let reticle_dot = div()
            .size(px(28.))
            .flex_none()
            .rounded_full()
            .bg(reticle_bg)
            .border_2()
            .border_color(reticle_border)
            .flex()
            .items_center()
            .justify_center()
            .child(div().size(px(6.)).rounded_full().bg(theme::text_white()));

        let reticle_lbl = (!label_text.is_empty()).then(|| {
            div()
                .max_w(px(176.))
                .px(px(6.))
                .py(px(2.))
                .rounded(px(theme::RADIUS_SM))
                .bg(rgba(0x0e0e0eef))
                .border_1()
                .border_color(reticle_border)
                .flex()
                .items_center()
                .gap(px(5.))
                .child(
                    div()
                        .flex_none()
                        .size(px(5.5))
                        .rounded_full()
                        .bg(reticle_border),
                )
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_family(theme::MONO_FONT)
                        .text_size(px(theme::TEXT_2XS))
                        .text_color(theme::text_primary())
                        .child(label_text),
                )
        });

        let reticle_row = if flip_left {
            div()
                .absolute()
                .right(px(right_clamped))
                .top(px(top_clamped))
                .flex()
                .items_center()
                .gap(px(6.))
                .children(reticle_lbl)
                .child(reticle_dot)
        } else {
            div()
                .absolute()
                .left(px(left_clamped))
                .top(px(top_clamped))
                .flex()
                .items_center()
                .gap(px(6.))
                .child(reticle_dot)
                .children(reticle_lbl)
        };
        layer = layer.child(reticle_row);
    }

    rendered_any.then(|| layer.into_any_element())
}

/// Formats the live auto-reconnect countdown string for the Viewport HUD card.
#[cfg(test)]
pub fn format_reconnect_countdown(next_retry_at_ms: i64, now_ms: i64, is_connecting: bool) -> String {
    format_reconnect_countdown_localized(
        next_retry_at_ms,
        now_ms,
        is_connecting,
        ResolvedLanguage::ENGLISH,
    )
}

/// Locale-aware variant of `format_reconnect_countdown`.
pub fn format_reconnect_countdown_localized(
    next_retry_at_ms: i64,
    now_ms: i64,
    is_connecting: bool,
    lang: ResolvedLanguage,
) -> String {
    if is_connecting {
        return i18n::t(lang, MsgKey::ViewportReconnectConnectingNow).into_owned();
    }
    let rem_ms = next_retry_at_ms.saturating_sub(now_ms).max(0);
    let secs = rem_ms.saturating_add(999) / 1000;
    if secs == 0 {
        i18n::t(lang, MsgKey::ViewportReconnectRetryingNow).into_owned()
    } else {
        let secs_str = secs.to_string();
        i18n::t_fmt(
            lang,
            MsgKey::ViewportReconnectRetryingIn,
            &[("secs", secs_str.as_str())],
        )
    }
}

pub fn render_viewport(
    wb: &VersyxDeskWorkbench,
    info: &SessionInfo,
    is_connecting: bool,
    last_error: Option<String>,
    window: &mut Window,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement {
    let lang = wb.resolved_language;
    let remote_w = info.width.max(1);
    let remote_h = info.height.max(1);
    let stage_bounds_cell = wb.viewport_bounds.clone();
    let canvas_bounds_cell = wb.viewport_canvas_bounds.clone();

    let stage_w: f32 = stage_bounds_cell
        .get()
        .map(|b| b.size.width.into())
        .unwrap_or(1040.0);
    let stage_h: f32 = stage_bounds_cell
        .get()
        .map(|b| b.size.height.into())
        .unwrap_or(820.0);
    let tf = compute_viewport_transform(stage_w, stage_h, remote_w, remote_h, wb.scale_mode);

    let is_focused = wb.viewport_focus.is_focused(window);

    let session_live_runs: Vec<&AgentRunState> = wb
        .active_runs
        .iter()
        .filter(|r| r.session_id == info.id && r.status.is_live())
        .collect();
    let awaiting_agent = pick_awaiting_agent_for_preview(
        &wb.active_runs,
        &info.id,
        wb.selected_agent_run_id.as_deref(),
    );
    let awaiting_agent_count = session_live_runs
        .iter()
        .filter(|r| r.status == AgentRunStatus::AwaitingApproval)
        .count();
    let running_agent = wb
        .active_run
        .as_ref()
        .filter(|r| r.session_id == info.id && r.status == AgentRunStatus::Running)
        .or_else(|| {
            session_live_runs
                .iter()
                .copied()
                .find(|r| r.status == AgentRunStatus::Running)
        });
    let pending_mcp = wb
        .mcp_activities
        .iter()
        .find(|m| m.status == McpActivityStatus::AwaitingApproval);
    let ghost_preview = resolve_ghost_action_preview_localized(
        awaiting_agent,
        pending_mcp,
        &wb.active_host_guardrails,
        remote_w,
        remote_h,
        lang,
    );
    let ghost_guardrail_blocked = ghost_preview
        .as_ref()
        .is_some_and(|p| p.guardrail_violation.is_some());

    let draw_mode = wb.viewport_draw.as_ref();
    let is_drawing = draw_mode.is_some();

    let border_col = if let Some(dm) = draw_mode {
        if dm.target.is_protected_zone() {
            theme::amber_400()
        } else {
            theme::sky_400()
        }
    } else if ghost_guardrail_blocked {
        theme::rose_400()
    } else if awaiting_agent.is_some() || pending_mcp.is_some() {
        theme::amber_400()
    } else if running_agent.is_some() {
        theme::signal_live()
    } else if is_focused {
        theme::border_strong()
    } else {
        theme::border_hairline()
    };

    let border_thick =
        is_drawing || awaiting_agent.is_some() || pending_mcp.is_some() || running_agent.is_some();

    let cb_measure = canvas_bounds_cell.clone();
    let cb_move = canvas_bounds_cell.clone();
    let cb_down_l = canvas_bounds_cell.clone();
    let cb_down_m = canvas_bounds_cell.clone();
    let cb_down_r = canvas_bounds_cell.clone();
    let cb_up_l = canvas_bounds_cell.clone();
    let cb_up_m = canvas_bounds_cell.clone();
    let cb_up_r = canvas_bounds_cell.clone();
    let cb_scroll = canvas_bounds_cell.clone();
    let cb_pinch = canvas_bounds_cell.clone();
    let cb_stage_down = canvas_bounds_cell.clone();
    let cb_stage_move = canvas_bounds_cell.clone();
    let cb_stage_up = canvas_bounds_cell.clone();
    let cb_stage_up_out = canvas_bounds_cell.clone();
    let pen_handle_primary = wb.pen_input_handle();
    let pen_hwnd_primary = wb.window_hwnd;
    let pen_clip_primary = wb.viewport_bounds.clone();
    let pen_pill_excl_primary = wb.viewport_pen_exclusion_rects();
    let active_mon_idx = info.active_monitor_index;
    let is_annotating = wb.annotation_mode.is_some();

    let rel_locked = wb.is_relative_mouse_effectively_locked();
    let apply_remote_cursor = !rel_locked && !is_annotating && wb.should_apply_remote_cursor(info);
    wb.remote_cursor_render_ctx
        .set((apply_remote_cursor, remote_w, remote_h));
    wb.primary_annotation_ctx.set((
        !info.annotations_captured_in_video,
        active_mon_idx,
        remote_w,
        remote_h,
    ));
    crate::keyboard_grab::set_window_os_cursor_hidden(
        wb.window_hwnd,
        rel_locked
            || (wb.viewport_canvas_hovered
                && !is_drawing
                && !is_annotating
                && !wb.is_side_by_side_active(info)
                && apply_remote_cursor
                && wb.remote_cursor_hide_os),
    );
    let canvas_cursor = if is_drawing || is_annotating {
        gpui::CursorStyle::Crosshair
    } else if apply_remote_cursor {
        wb.remote_cursor_style
    } else {
        gpui::CursorStyle::Arrow
    };

    // In FILL mode, size `frame_box` with `size_full()` instead of echoing measured `stage_w`/`stage_h`
    // back into layout — eliminates Taffy feedback loops and sidebar height desync!
    let mut frame_box = div()
        .id("remote-desktop-canvas")
        .relative()
        .flex()
        .bg(rgba(0x000000ff))
        .overflow_hidden()
        .cursor(canvas_cursor)
        .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
            this.viewport_canvas_hovered = *hovered;
            let hide = this.is_relative_mouse_effectively_locked()
                || (*hovered
                    && this.viewport_draw.is_none()
                    && this.annotation_mode.is_none()
                    && this.remote_cursor_hide_os
                    && this.remote_cursor_render_ctx.get().0);
            crate::keyboard_grab::set_window_os_cursor_hidden(this.window_hwnd, hide);
            if !hovered {
                this.update_remote_cursor_local_pos(None, cx);
            }
        }))
        .when(wb.scale_mode == ScaleMode::Fill, |d| d.size_full())
        .when(wb.scale_mode != ScaleMode::Fill, |d| {
            d.flex_none().w(px(tf.draw_w)).h(px(tf.draw_h)).rounded_lg()
        })
        .when(border_thick, |d| d.border_2().border_color(border_col))
        .when(!border_thick && wb.scale_mode != ScaleMode::Fill, |d| {
            d.border_1().border_color(border_col)
        })
        // Track exact rendered bounds of the canvas box for 100% pixel-accurate mouse & stylus mapping
        .child(
            canvas(
                move |bounds, window, _cx| {
                    cb_measure.set(Some(bounds));
                    pen_handle_primary.update_target_bounds(
                        pen_hwnd_primary,
                        active_mon_idx,
                        bounds,
                        pen_clip_primary.get(),
                        pen_pill_excl_primary,
                        remote_w,
                        remote_h,
                        window.scale_factor(),
                    );
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0(),
        )
        // Mouse events on canvas box (coalesced hover to eliminate high-Hz UI layout storms;
        // completely intercepted in interactive Draw Mode so zero accidental input leaks to remote PC!)
        .on_mouse_move(cx.listener(move |this, evt: &MouseMoveEvent, window, cx| {
            if this.relative_mouse_locked {
                cx.stop_propagation();
                return;
            }
            let Some(cb) = cb_move.get() else {
                return;
            };
            if this.annotation_mode.is_some() {
                if let Some((rx, ry)) =
                    map_canvas_point_to_remote(evt.position, cb, remote_w, remote_h)
                {
                    this.update_hover_coords_throttled(rx, ry, cx);
                    this.handle_annotation_pointer_move(active_mon_idx, rx, ry, cx);
                }
                cx.stop_propagation();
                return;
            }
            if this.viewport_draw.is_some() {
                if this.is_viewport_draw_dragging() {
                    if evt.dragging() {
                        if let Some((rx, ry)) =
                            map_canvas_point_to_remote_clamped(evt.position, cb, remote_w, remote_h)
                        {
                            this.update_viewport_draw_drag(rx, ry, cx);
                        }
                    } else {
                        let end = map_canvas_point_to_remote_clamped(
                            evt.position,
                            cb,
                            remote_w,
                            remote_h,
                        );
                        this.finish_viewport_draw_drag(end, remote_w, remote_h, window, cx);
                    }
                    cx.stop_propagation();
                } else if let Some((rx, ry)) =
                    map_canvas_point_to_remote_clamped(evt.position, cb, remote_w, remote_h)
                {
                    if map_canvas_point_to_remote(evt.position, cb, remote_w, remote_h).is_some() {
                        this.update_remote_cursor_local_pos(Some(evt.position), cx);
                    }
                    this.update_hover_coords_now(rx, ry, cx);
                }
                return;
            }
            if let Some((rx, ry)) = map_canvas_point_to_remote(evt.position, cb, remote_w, remote_h)
            {
                this.update_remote_cursor_local_pos(Some(evt.position), cx);
                this.handle_viewport_mouse_move(rx, ry, cx);
            } else {
                this.update_remote_cursor_local_pos(None, cx);
            }
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, evt: &MouseDownEvent, window, cx| {
                if this.relative_mouse_locked {
                    cx.stop_propagation();
                    return;
                }
                if this.annotation_mode.is_some() {
                    if let Some(cb) = cb_down_l.get()
                        && let Some((rx, ry)) =
                            map_canvas_point_to_remote(evt.position, cb, remote_w, remote_h)
                    {
                        this.handle_annotation_pointer_down(active_mon_idx, rx, ry, cx);
                    }
                    cx.stop_propagation();
                    return;
                }
                if this.viewport_draw.is_some() {
                    if let Some(cb) = cb_down_l.get()
                        && let Some((rx, ry)) =
                            map_canvas_point_to_remote_clamped(evt.position, cb, remote_w, remote_h)
                    {
                        this.begin_viewport_draw_drag(rx, ry, window, cx);
                    }
                    cx.stop_propagation();
                    return;
                }
                this.focus_viewport(window, cx);
                this.pressed_mouse_mask |= VersyxDeskWorkbench::mouse_button_bit(MouseButton::Left);
                if let Some(cb) = cb_down_l.get()
                    && let Some((rx, ry)) =
                        map_canvas_point_to_remote(evt.position, cb, remote_w, remote_h)
                {
                    this.update_remote_cursor_local_pos(Some(evt.position), cx);
                    this.update_hover_coords_now(rx, ry, cx);
                    if let Some(ref s) = this.active_session {
                        s.send_human_mouse(rx, ry, i32::from(this.pressed_mouse_mask));
                    }
                    this.record_human_mouse_down(rx, ry, CoreMouseButton::Left, window, cx);
                }
            }),
        )
        .on_mouse_down(
            MouseButton::Middle,
            cx.listener(move |this, evt: &MouseDownEvent, window, cx| {
                if this.relative_mouse_locked
                    || this.viewport_draw.is_some()
                    || this.annotation_mode.is_some()
                {
                    cx.stop_propagation();
                    return;
                }
                this.focus_viewport(window, cx);
                this.pressed_mouse_mask |=
                    VersyxDeskWorkbench::mouse_button_bit(MouseButton::Middle);
                if let Some(cb) = cb_down_m.get()
                    && let Some((rx, ry)) =
                        map_canvas_point_to_remote(evt.position, cb, remote_w, remote_h)
                {
                    this.update_remote_cursor_local_pos(Some(evt.position), cx);
                    this.update_hover_coords_now(rx, ry, cx);
                    if let Some(ref s) = this.active_session {
                        s.send_human_mouse(rx, ry, i32::from(this.pressed_mouse_mask));
                    }
                    this.record_human_mouse_down(rx, ry, CoreMouseButton::Middle, window, cx);
                }
            }),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, evt: &MouseDownEvent, window, cx| {
                if this.relative_mouse_locked
                    || this.viewport_draw.is_some()
                    || this.annotation_mode.is_some()
                {
                    cx.stop_propagation();
                    return;
                }
                this.focus_viewport(window, cx);
                this.pressed_mouse_mask |=
                    VersyxDeskWorkbench::mouse_button_bit(MouseButton::Right);
                if let Some(cb) = cb_down_r.get()
                    && let Some((rx, ry)) =
                        map_canvas_point_to_remote(evt.position, cb, remote_w, remote_h)
                {
                    this.update_remote_cursor_local_pos(Some(evt.position), cx);
                    this.update_hover_coords_now(rx, ry, cx);
                    if let Some(ref s) = this.active_session {
                        s.send_human_mouse(rx, ry, i32::from(this.pressed_mouse_mask));
                    }
                    this.record_human_mouse_down(rx, ry, CoreMouseButton::Right, window, cx);
                }
            }),
        )
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(move |this, evt: &MouseUpEvent, window, cx| {
                if this.relative_mouse_locked {
                    cx.stop_propagation();
                    return;
                }
                if this.annotation_mode.is_some() {
                    this.handle_annotation_pointer_up(cx);
                    cx.stop_propagation();
                    return;
                }
                if this.viewport_draw.is_some() {
                    if this.is_viewport_draw_dragging() {
                        let end = cb_up_l.get().and_then(|cb| {
                            map_canvas_point_to_remote_clamped(evt.position, cb, remote_w, remote_h)
                        });
                        this.finish_viewport_draw_drag(end, remote_w, remote_h, window, cx);
                    }
                    cx.stop_propagation();
                    return;
                }
                this.pressed_mouse_mask &=
                    !VersyxDeskWorkbench::mouse_button_bit(MouseButton::Left);
                if let (Some(cb), Some(s)) = (cb_up_l.get(), &this.active_session)
                    && let Some((rx, ry)) =
                        map_canvas_point_to_remote(evt.position, cb, remote_w, remote_h)
                {
                    let s = s.clone();
                    this.update_remote_cursor_local_pos(Some(evt.position), cx);
                    s.send_human_mouse(rx, ry, i32::from(this.pressed_mouse_mask));
                    this.record_human_mouse_up(rx, ry, CoreMouseButton::Left, cx);
                }
            }),
        )
        .on_mouse_up(
            MouseButton::Middle,
            cx.listener(move |this, evt: &MouseUpEvent, _, cx| {
                if this.relative_mouse_locked
                    || this.viewport_draw.is_some()
                    || this.annotation_mode.is_some()
                {
                    cx.stop_propagation();
                    return;
                }
                this.pressed_mouse_mask &=
                    !VersyxDeskWorkbench::mouse_button_bit(MouseButton::Middle);
                if let (Some(cb), Some(s)) = (cb_up_m.get(), &this.active_session)
                    && let Some((rx, ry)) =
                        map_canvas_point_to_remote(evt.position, cb, remote_w, remote_h)
                {
                    let s = s.clone();
                    this.update_remote_cursor_local_pos(Some(evt.position), cx);
                    s.send_human_mouse(rx, ry, i32::from(this.pressed_mouse_mask));
                    this.record_human_mouse_up(rx, ry, CoreMouseButton::Middle, cx);
                }
            }),
        )
        .on_mouse_up(
            MouseButton::Right,
            cx.listener(move |this, evt: &MouseUpEvent, _, cx| {
                if this.relative_mouse_locked
                    || this.viewport_draw.is_some()
                    || this.annotation_mode.is_some()
                {
                    cx.stop_propagation();
                    return;
                }
                this.pressed_mouse_mask &=
                    !VersyxDeskWorkbench::mouse_button_bit(MouseButton::Right);
                if let (Some(cb), Some(s)) = (cb_up_r.get(), &this.active_session)
                    && let Some((rx, ry)) =
                        map_canvas_point_to_remote(evt.position, cb, remote_w, remote_h)
                {
                    let s = s.clone();
                    this.update_remote_cursor_local_pos(Some(evt.position), cx);
                    s.send_human_mouse(rx, ry, i32::from(this.pressed_mouse_mask));
                    this.record_human_mouse_up(rx, ry, CoreMouseButton::Right, cx);
                }
            }),
        )
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| {
                if this.annotation_mode.is_some() {
                    this.handle_annotation_pointer_up(cx);
                    return;
                }
                // During Draw Mode, let viewport-stage / root handlers finalize the drag using
                // the live MouseUpEvent position so edge/taskbar drags snap cleanly to 0/max!
                if this.relative_mouse_locked || this.viewport_draw.is_some() {
                    return;
                }
                let bit = VersyxDeskWorkbench::mouse_button_bit(MouseButton::Left);
                if this.pressed_mouse_mask & bit != 0 {
                    this.pressed_mouse_mask &= !bit;
                    if let Some(ref s) = this.active_session {
                        let (rx, ry) = this.hover_coords.unwrap_or((0, 0));
                        s.send_human_mouse(rx, ry, i32::from(this.pressed_mouse_mask));
                        this.record_human_mouse_up(rx, ry, CoreMouseButton::Left, cx);
                    }
                }
            }),
        )
        .on_mouse_up_out(
            MouseButton::Middle,
            cx.listener(|this, _, _, cx| {
                if this.relative_mouse_locked
                    || this.viewport_draw.is_some()
                    || this.annotation_mode.is_some()
                {
                    return;
                }
                let bit = VersyxDeskWorkbench::mouse_button_bit(MouseButton::Middle);
                if this.pressed_mouse_mask & bit != 0 {
                    this.pressed_mouse_mask &= !bit;
                    if let Some(ref s) = this.active_session {
                        let (rx, ry) = this.hover_coords.unwrap_or((0, 0));
                        s.send_human_mouse(rx, ry, i32::from(this.pressed_mouse_mask));
                        this.record_human_mouse_up(rx, ry, CoreMouseButton::Middle, cx);
                    }
                }
            }),
        )
        .on_mouse_up_out(
            MouseButton::Right,
            cx.listener(|this, _, _, cx| {
                if this.relative_mouse_locked
                    || this.viewport_draw.is_some()
                    || this.annotation_mode.is_some()
                {
                    return;
                }
                let bit = VersyxDeskWorkbench::mouse_button_bit(MouseButton::Right);
                if this.pressed_mouse_mask & bit != 0 {
                    this.pressed_mouse_mask &= !bit;
                    if let Some(ref s) = this.active_session {
                        let (rx, ry) = this.hover_coords.unwrap_or((0, 0));
                        s.send_human_mouse(rx, ry, i32::from(this.pressed_mouse_mask));
                        this.record_human_mouse_up(rx, ry, CoreMouseButton::Right, cx);
                    }
                }
            }),
        )
        .on_scroll(cx.listener(move |this, evt: &ScrollEvent, _, cx| {
            if this.relative_mouse_locked || this.annotation_mode.is_some() {
                cx.stop_propagation();
                return;
            }
            if this.viewport_draw.is_some() {
                return;
            }
            let Some(cb) = cb_scroll.get() else {
                return;
            };
            let Some((rx, ry)) = map_canvas_point_to_remote(evt.position, cb, remote_w, remote_h)
            else {
                return;
            };
            this.update_remote_cursor_local_pos(Some(evt.position), cx);
            if this.handle_canvas_scroll(None, rx, ry, evt) {
                // Stop propagation so scrolling the remote PC does not double-scroll 1:1 viewport!
                cx.stop_propagation();
            }
        }))
        .on_pinch(cx.listener(move |this, evt: &PinchEvent, _, cx| {
            if this.relative_mouse_locked || this.annotation_mode.is_some() {
                cx.stop_propagation();
                return;
            }
            if this.viewport_draw.is_some() {
                return;
            }
            let Some(cb) = cb_pinch.get() else {
                return;
            };
            let mapped = if evt.phase == TouchPhase::Started {
                map_canvas_point_to_remote(evt.position, cb, remote_w, remote_h)
            } else {
                map_canvas_point_to_remote_clamped(evt.position, cb, remote_w, remote_h).map(
                    |(x, y)| {
                        (
                            x.min(remote_w.saturating_sub(1) as i32),
                            y.min(remote_h.saturating_sub(1) as i32),
                        )
                    },
                )
            };
            let Some((rx, ry)) = mapped else {
                return;
            };
            if this.handle_canvas_pinch(active_mon_idx, true, rx, ry, evt) {
                cx.stop_propagation();
            }
        }));

    // Isolated 60fps DesktopFrameView entity — swaps & paints GPU RenderImage without
    // re-rendering TopBar, Sidebar, DVR lists, or Markdown on every video frame!
    frame_box = frame_box.child(
        div()
            .absolute()
            .inset_0()
            .child(wb.desktop_frame_view.clone()),
    );

    // Coordinate Grid Overlay (batched 1px quads tinted dynamically by the live Grid colour picker)
    if wb.show_grid {
        let sx = tf.scale_x;
        let sy = tf.scale_y;
        let (gr, gg, gb) = wb.grid_rgb();
        let major_col = color_picker::rgb_to_hsla(gr, gg, gb, 0x9e);
        let minor_col = color_picker::rgb_to_hsla(gr, gg, gb, 0x48);
        let is_dark_grid = color_picker::relative_luminance(gr, gg, gb) < 0.35;
        let label_bg = if is_dark_grid {
            rgba(0xf4f4f4e4)
        } else {
            rgba(0x060606dd)
        };
        let label_border = color_picker::rgb_to_hsla(gr, gg, gb, if is_dark_grid { 0x66 } else { 0x55 });
        let label_fg = color_picker::rgb_to_hsla(gr, gg, gb, 0xff);

        frame_box = frame_box.child(
            canvas(
                move |bounds, _, _| bounds,
                move |bounds, _, window, _cx| {
                    let ox: f32 = bounds.origin.x.into();
                    let oy: f32 = bounds.origin.y.into();
                    let w: f32 = bounds.size.width.into();
                    let h: f32 = bounds.size.height.into();
                    let actual_sx = if w > 1.0 { w / remote_w as f32 } else { sx };
                    let actual_sy = if h > 1.0 { h / remote_h as f32 } else { sy };

                    let mut x = 100u32;
                    while x < remote_w {
                        let px_x = (ox + x as f32 * actual_sx).round();
                        let col = if x.is_multiple_of(200) {
                            major_col
                        } else {
                            minor_col
                        };
                        window.paint_quad(fill(
                            Bounds::new(point(px(px_x), px(oy)), size(px(1.), px(h))),
                            col,
                        ));
                        x += 100;
                    }

                    let mut y = 100u32;
                    while y < remote_h {
                        let px_y = (oy + y as f32 * actual_sy).round();
                        let col = if y.is_multiple_of(200) {
                            major_col
                        } else {
                            minor_col
                        };
                        window.paint_quad(fill(
                            Bounds::new(point(px(ox), px(px_y)), size(px(w), px(1.))),
                            col,
                        ));
                        y += 100;
                    }
                },
            )
            .absolute()
            .inset_0(),
        );

        let step = if tf.scale_x >= 0.55 {
            100u32
        } else if tf.scale_x >= 0.28 {
            200u32
        } else {
            400u32
        };
        let mut x_lbl = step;
        while x_lbl < remote_w {
            let left_px = x_lbl as f32 * tf.scale_x + 3.0;
            frame_box = frame_box.child(
                div()
                    .absolute()
                    .top(px(3.))
                    .left(px(left_px))
                    .px(px(4.))
                    .py(px(1.))
                    .rounded(px(3.))
                    .bg(label_bg)
                    .border_1()
                    .border_color(label_border)
                    .font_family(theme::MONO_FONT)
                    .text_size(px(theme::TEXT_2XS))
                    .text_color(label_fg)
                    .child(x_lbl.to_string()),
            );
            x_lbl += step;
        }
        let mut y_lbl = step;
        while y_lbl < remote_h {
            let top_px = y_lbl as f32 * tf.scale_y + 3.0;
            frame_box = frame_box.child(
                div()
                    .absolute()
                    .left(px(3.))
                    .top(px(top_px))
                    .px(px(4.))
                    .py(px(1.))
                    .rounded(px(3.))
                    .bg(label_bg)
                    .border_1()
                    .border_color(label_border)
                    .font_family(theme::MONO_FONT)
                    .text_size(px(theme::TEXT_2XS))
                    .text_color(label_fg)
                    .child(y_lbl.to_string()),
            );
            y_lbl += step;
        }
    }

    // Isolated 0 ms local vector annotation overlay (always mounted regardless of `show_overlays`
    // so laser pointer & strokes render smoothly whenever `WDA_EXCLUDEFROMCAPTURE` is active,
    // without triggering Workbench/TopBar/Sidebar repaints!).
    frame_box = frame_box.child(
        div()
            .absolute()
            .inset_0()
            .child(wb.primary_annotation_view.clone()),
    );

    // Saved Region, Protected No-Click Zone & Active Region Watcher Overlays + Rubber-Band Draw Canvas
    let session_watchers: Vec<_> = wb
        .all_watchers
        .iter()
        .filter(|w| w.session_id == info.id)
        .collect();
    if wb.show_overlays || is_drawing || !session_watchers.is_empty() {
        let editing_region_lower = draw_mode.and_then(|dm| match &dm.target {
            ViewportDrawTarget::SavedRegion { editing_name } => {
                editing_name.as_deref().map(str::to_lowercase)
            }
            ViewportDrawTarget::ProtectedZone { .. } | ViewportDrawTarget::RegionWatcher => None,
        });
        let editing_zone_index = draw_mode.and_then(|dm| match &dm.target {
            ViewportDrawTarget::ProtectedZone { editing_index, .. } => *editing_index,
            ViewportDrawTarget::SavedRegion { .. } | ViewportDrawTarget::RegionWatcher => None,
        });

        let mut overlay_rects: Vec<OverlayPaintRect> = Vec::new();
        let mut label_items: Vec<(String, f32, f32, OverlayKind, bool)> = Vec::new();

        if wb.show_overlays || is_drawing {
            for reg in &wb.active_host_regions {
                let reg_lower = reg.name.to_lowercase();
                if editing_region_lower.as_deref() == Some(reg_lower.as_str()) {
                    continue;
                }
                let Some(vis) = clip_rect_to_desktop(
                    i64::from(reg.x),
                    i64::from(reg.y),
                    reg.width,
                    reg.height,
                    remote_w,
                    remote_h,
                ) else {
                    continue;
                };
                let highlighted = wb.hovered_overlay.as_ref().is_some_and(|h| {
                    matches!(h, OverlayHighlightTarget::Region(n) if n.to_lowercase() == reg_lower)
                });
                overlay_rects.push(OverlayPaintRect {
                    x: vis.x as f32,
                    y: vis.y as f32,
                    w: vis.width as f32,
                    h: vis.height as f32,
                    kind: OverlayKind::SavedRegion,
                    highlighted,
                });
                label_items.push((
                    reg.name.clone(),
                    vis.x as f32,
                    vis.y as f32,
                    OverlayKind::SavedRegion,
                    highlighted,
                ));
            }

            for (ix, zone) in wb.active_host_guardrails.protected_zones.iter().enumerate() {
                if editing_zone_index == Some(ix) {
                    continue;
                }
                let Some(vis) = clip_rect_to_desktop(
                    i64::from(zone.x),
                    i64::from(zone.y),
                    zone.width,
                    zone.height,
                    remote_w,
                    remote_h,
                ) else {
                    continue;
                };
                let highlighted =
                    wb.hovered_overlay == Some(OverlayHighlightTarget::ProtectedZone(ix));
                overlay_rects.push(OverlayPaintRect {
                    x: vis.x as f32,
                    y: vis.y as f32,
                    w: vis.width as f32,
                    h: vis.height as f32,
                    kind: OverlayKind::ProtectedZone,
                    highlighted,
                });
                label_items.push((
                    zone.name.clone(),
                    vis.x as f32,
                    vis.y as f32,
                    OverlayKind::ProtectedZone,
                    highlighted,
                ));
            }
        }

        // Active session Region Watchers render subtle emerald/amber dashed overlays even when
        // generic Saved Region overlays are toggled off so armed watchers stay visible.
        for watcher in &session_watchers {
            let Some(vis) = clip_rect_to_desktop(
                i64::from(watcher.region.x),
                i64::from(watcher.region.y),
                watcher.region.width,
                watcher.region.height,
                remote_w,
                remote_h,
            ) else {
                continue;
            };
            let highlighted = wb.hovered_overlay.as_ref().is_some_and(|h| {
                matches!(h, OverlayHighlightTarget::RegionWatcher(id) if id == &watcher.id)
            });
            let kind = match watcher.status {
                RegionWatcherStatus::Armed => OverlayKind::WatcherArmed,
                RegionWatcherStatus::Triggered => OverlayKind::WatcherTriggered,
                RegionWatcherStatus::Paused | RegionWatcherStatus::Error => {
                    OverlayKind::WatcherPaused
                }
            };
            let tag = match watcher.status {
                RegionWatcherStatus::Triggered => i18n::t_fmt(
                    lang,
                    MsgKey::ViewportWatcherTriggered,
                    &[("name", watcher.name.as_str())],
                ),
                RegionWatcherStatus::Paused => i18n::t_fmt(
                    lang,
                    MsgKey::ViewportWatcherPaused,
                    &[("name", watcher.name.as_str())],
                ),
                RegionWatcherStatus::Error => i18n::t_fmt(
                    lang,
                    MsgKey::ViewportWatcherError,
                    &[("name", watcher.name.as_str())],
                ),
                RegionWatcherStatus::Armed => i18n::t_fmt(
                    lang,
                    MsgKey::ViewportWatcherArmed,
                    &[("name", watcher.name.as_str())],
                ),
            };
            overlay_rects.push(OverlayPaintRect {
                x: vis.x as f32,
                y: vis.y as f32,
                w: vis.width as f32,
                h: vis.height as f32,
                kind,
                highlighted,
            });
            label_items.push((tag, vis.x as f32, vis.y as f32, kind, highlighted));
        }

        let live_draft: Option<(DraftPaintRect, ScreenRegion)> = draw_mode.and_then(|dm| {
            let is_zone = dm.target.is_protected_zone();
            let is_watcher = dm.target.is_region_watcher();
            if let (Some(a), Some(b)) = (dm.drag_start, dm.drag_current) {
                let max_x = i32::try_from(remote_w).unwrap_or(i32::MAX);
                let max_y = i32::try_from(remote_h).unwrap_or(i32::MAX);
                let x1 = a.0.min(b.0).clamp(0, max_x);
                let y1 = a.1.min(b.1).clamp(0, max_y);
                let x2 = a.0.max(b.0).clamp(0, max_x);
                let y2 = a.1.max(b.1).clamp(0, max_y);
                let rw = u32::try_from((x2 - x1).max(0)).unwrap_or(0);
                let rh = u32::try_from((y2 - y1).max(0)).unwrap_or(0);
                let valid = rw >= MIN_DRAW_RECT_PX && rh >= MIN_DRAW_RECT_PX;
                let reg = ScreenRegion {
                    x: u32::try_from(x1).unwrap_or(0),
                    y: u32::try_from(y1).unwrap_or(0),
                    width: rw,
                    height: rh,
                };
                Some((
                    DraftPaintRect {
                        x: reg.x as f32,
                        y: reg.y as f32,
                        w: reg.width as f32,
                        h: reg.height as f32,
                        is_zone,
                        is_watcher,
                        valid,
                    },
                    reg,
                ))
            } else {
                dm.draft_rect.map(|reg| {
                    (
                        DraftPaintRect {
                            x: reg.x as f32,
                            y: reg.y as f32,
                            w: reg.width as f32,
                            h: reg.height as f32,
                            is_zone,
                            is_watcher,
                            valid: true,
                        },
                        reg,
                    )
                })
            }
        });

        let draft_paint = live_draft.map(|(d, _)| d);
        let sx = tf.scale_x;
        let sy = tf.scale_y;

        if !overlay_rects.is_empty() || draft_paint.is_some() {
            frame_box = frame_box.child(
                canvas(
                    move |bounds, _, _| bounds,
                    move |bounds, _, window, _cx| {
                        let ox: f32 = bounds.origin.x.into();
                        let oy: f32 = bounds.origin.y.into();
                        let bw: f32 = bounds.size.width.into();
                        let bh: f32 = bounds.size.height.into();
                        let actual_sx = if bw > 1.0 { bw / remote_w as f32 } else { sx };
                        let actual_sy = if bh > 1.0 { bh / remote_h as f32 } else { sy };

                        for item in &overlay_rects {
                            let x0 = (ox + item.x * actual_sx).clamp(ox, ox + bw);
                            let y0 = (oy + item.y * actual_sy).clamp(oy, oy + bh);
                            let x1 = (ox + (item.x + item.w) * actual_sx).clamp(ox, ox + bw);
                            let y1 = (oy + (item.y + item.h) * actual_sy).clamp(oy, oy + bh);
                            let rw = x1 - x0;
                            let rh = y1 - y0;
                            if rw < 1.0 || rh < 1.0 {
                                continue;
                            }
                            let (fill_col, border_col, border_w, dashed) = match item.kind {
                                OverlayKind::ProtectedZone => {
                                    if item.highlighted {
                                        (rgba(0xf59e0b3d), theme::amber_300(), 2.5, false)
                                    } else {
                                        (rgba(0xf59e0b22), theme::amber_400(), 1.5, false)
                                    }
                                }
                                OverlayKind::SavedRegion => {
                                    if item.highlighted {
                                        (rgba(0x38bdf838), theme::sky_300(), 2.5, false)
                                    } else {
                                        (rgba(0x38bdf820), theme::sky_border_strong(), 1.5, false)
                                    }
                                }
                                OverlayKind::WatcherArmed => {
                                    if item.highlighted {
                                        (rgba(0x22c55e28), theme::signal_live(), 2.5, true)
                                    } else {
                                        (rgba(0x22c55e14), theme::signal_live(), 1.5, true)
                                    }
                                }
                                OverlayKind::WatcherTriggered => {
                                    if item.highlighted {
                                        (rgba(0xf59e0b34), theme::amber_300(), 2.5, true)
                                    } else {
                                        (rgba(0xf59e0b20), theme::amber_400(), 2.0, true)
                                    }
                                }
                                OverlayKind::WatcherPaused => {
                                    if item.highlighted {
                                        (rgba(0xffffff1a), theme::text_secondary(), 2.0, true)
                                    } else {
                                        (rgba(0xffffff0d), theme::text_muted(), 1.5, true)
                                    }
                                }
                            };
                            window.paint_quad(fill(
                                Bounds::new(point(px(x0), px(y0)), size(px(rw), px(rh))),
                                fill_col,
                            ));
                            if item.kind == OverlayKind::ProtectedZone {
                                let hatch_col = if item.highlighted {
                                    rgba(0xfbbf2458).into()
                                } else {
                                    rgba(0xfbbf2432).into()
                                };
                                paint_diagonal_hatch(window, x0, y0, x1, y1, 14.0, hatch_col);
                            }
                            if dashed {
                                paint_dashed_rect_outline(window, x0, y0, rw, rh, border_w, border_col);
                            } else {
                                paint_rect_outline(window, x0, y0, rw, rh, border_w, border_col);
                            }
                        }

                        if let Some(d) = draft_paint {
                            let x0 = (ox + d.x * actual_sx).clamp(ox, ox + bw);
                            let y0 = (oy + d.y * actual_sy).clamp(oy, oy + bh);
                            let x1 = (ox + (d.x + d.w) * actual_sx).clamp(ox, ox + bw);
                            let y1 = (oy + (d.y + d.h) * actual_sy).clamp(oy, oy + bh);
                            let rw = (x1 - x0).max(1.0);
                            let rh = (y1 - y0).max(1.0);
                            let (fill_col, border_col, handle_col) = if !d.valid {
                                (rgba(0xef444424), theme::rose_400(), theme::rose_300())
                            } else if d.is_zone {
                                (rgba(0xf59e0b33), theme::amber_400(), theme::amber_200())
                            } else if d.is_watcher {
                                (rgba(0x22c55e28), theme::signal_live(), theme::signal_live_text())
                            } else {
                                (rgba(0x38bdf830), theme::sky_400(), theme::sky_200())
                            };
                            window.paint_quad(fill(
                                Bounds::new(point(px(x0), px(y0)), size(px(rw), px(rh))),
                                fill_col,
                            ));
                            if d.is_zone && d.valid {
                                paint_diagonal_hatch(
                                    window,
                                    x0,
                                    y0,
                                    x0 + rw,
                                    y0 + rh,
                                    14.0,
                                    rgba(0xfbbf244a).into(),
                                );
                            }
                            if d.is_watcher {
                                paint_dashed_rect_outline(window, x0, y0, rw, rh, 2.0, border_col);
                            } else {
                                paint_rect_outline(window, x0, y0, rw, rh, 2.0, border_col);
                            }
                            // Crisp 6×6 corner handles on the active rubber-band / draft rectangle
                            if d.valid && rw >= 12.0 && rh >= 12.0 {
                                let hs = 6.0;
                                let corners = [
                                    (x0 - hs * 0.5, y0 - hs * 0.5),
                                    (x0 + rw - hs * 0.5, y0 - hs * 0.5),
                                    (x0 - hs * 0.5, y0 + rh - hs * 0.5),
                                    (x0 + rw - hs * 0.5, y0 + rh - hs * 0.5),
                                ];
                                for (cx_h, cy_h) in corners {
                                    let hx = cx_h.clamp(ox, (ox + bw - hs).max(ox));
                                    let hy = cy_h.clamp(oy, (oy + bh - hs).max(oy));
                                    window.paint_quad(fill(
                                        Bounds::new(point(px(hx), px(hy)), size(px(hs), px(hs))),
                                        handle_col,
                                    ));
                                }
                            }
                        }
                    },
                )
                .absolute()
                .inset_0(),
            );
        }

        // Non-interactive clamped corner labels for saved regions, protected zones & watchers
        for (name, rx, ry, kind, highlighted) in label_items {
            let left_px = (rx * tf.scale_x + 4.0).clamp(4.0, (tf.draw_w - 96.0).max(4.0));
            let top_px = (ry * tf.scale_y + 4.0).clamp(4.0, (tf.draw_h - 24.0).max(4.0));
            let label_max_w = (tf.draw_w - left_px - 4.0).clamp(48.0, 210.0);
            let (bg_col, border_col, fg_col) = match kind {
                OverlayKind::ProtectedZone => (
                    theme::amber_bg_dark(),
                    if highlighted {
                        theme::amber_300()
                    } else {
                        theme::amber_border()
                    },
                    theme::amber_200(),
                ),
                OverlayKind::SavedRegion => (
                    theme::sky_bg_dark(),
                    if highlighted {
                        theme::sky_300()
                    } else {
                        theme::sky_border()
                    },
                    theme::sky_200(),
                ),
                OverlayKind::WatcherArmed => (
                    rgba(0x08180ff0).into(),
                    if highlighted {
                        theme::signal_live()
                    } else {
                        theme::signal_live_border()
                    },
                    theme::signal_live_text(),
                ),
                OverlayKind::WatcherTriggered => (
                    theme::amber_bg_dark(),
                    if highlighted {
                        theme::amber_300()
                    } else {
                        theme::amber_border_strong()
                    },
                    theme::amber_200(),
                ),
                OverlayKind::WatcherPaused => (
                    rgba(0x141414ee).into(),
                    if highlighted {
                        theme::text_white()
                    } else {
                        theme::border_strong()
                    },
                    theme::text_secondary(),
                ),
            };
            let display_text = if kind == OverlayKind::ProtectedZone {
                format!("⊘ {name}")
            } else {
                name
            };
            frame_box = frame_box.child(
                div()
                    .absolute()
                    .left(px(left_px))
                    .top(px(top_px))
                    .flex()
                    .child(
                        div()
                            .max_w(px(label_max_w))
                            .truncate()
                            .px(px(5.))
                            .py(px(1.5))
                            .rounded(px(theme::RADIUS_XS))
                            .bg(bg_col)
                            .border_1()
                            .border_color(border_col)
                            .font_family(theme::MONO_FONT)
                            .text_size(px(theme::TEXT_2XS))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(fg_col)
                            .child(display_text),
                    ),
            );
        }

        // Live dimension readout badge tucked next to the active draft/rubber-band rectangle
        if let Some((d, reg)) = live_draft {
            let raw_left = d.x * tf.scale_x + 4.0;
            let raw_top = if d.y * tf.scale_y >= 26.0 {
                d.y * tf.scale_y - 24.0
            } else {
                d.y * tf.scale_y + 4.0
            };
            let left_px = raw_left.clamp(4.0, (tf.draw_w - 168.0).max(4.0));
            let top_px = raw_top.clamp(4.0, (tf.draw_h - 24.0).max(4.0));
            let (bg_col, border_col, fg_col) = if !d.valid {
                (rgba(0x1f0c0ff0).into(), theme::rose_border(), theme::rose_200())
            } else if d.is_zone {
                (theme::amber_bg_dark(), theme::amber_border_strong(), theme::amber_200())
            } else if d.is_watcher {
                (rgba(0x08180ff0).into(), theme::signal_live_border(), theme::signal_live_text())
            } else {
                (theme::sky_bg_dark(), theme::sky_border_strong(), theme::sky_200())
            };
            frame_box = frame_box.child(
                div()
                    .absolute()
                    .left(px(left_px))
                    .top(px(top_px))
                    .whitespace_nowrap()
                    .px(px(6.))
                    .py(px(2.))
                    .rounded(px(theme::RADIUS_XS))
                    .bg(bg_col)
                    .border_1()
                    .border_color(border_col)
                    .font_family(theme::MONO_FONT)
                    .text_size(px(theme::TEXT_2XS))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(fg_col)
                    .child(format!(
                        "{}×{} @ ({},{})",
                        reg.width, reg.height, reg.x, reg.y
                    )),
            );
        }
    }

    // Color-coded dashed workspace outlines for active region/window-scoped agents
    if !is_drawing
        && let Some(ws_layer) = render_agent_workspace_overlays(
            &session_live_runs,
            &wb.session_windows_cache,
            remote_w,
            remote_h,
            tf.draw_w,
            tf.draw_h,
            lang,
        )
    {
        frame_box = frame_box.child(ws_layer);
    }

    // Authoritative spatial Ghost Action Preview overlay (Co-Pilot or MCP Gate AwaitingApproval)
    if let Some(ref preview) = ghost_preview
        && let Some(spatial_el) =
            render_ghost_spatial_overlay(preview, remote_w, remote_h, tf.draw_w, tf.draw_h, lang)
    {
        frame_box = frame_box.child(spatial_el);
    }

    // Simultaneous Multi-Agent Cursor Reticles & Drag Vectors (8-color palette + label pills).
    if let Some(cursors_layer) = render_multi_agent_cursor_overlays(
        &wb.agent_cursors,
        ghost_preview.as_ref(),
        remote_w,
        remote_h,
        tf.draw_w,
        tf.draw_h,
    ) {
        frame_box = frame_box.child(cursors_layer);
    }

    // Isolated RemoteCursorView entity — renders custom/extended remote cursors (diagonal resize,
    // 4-way move, custom app shapes) at zero-lag client coordinates without repainting Workbench.
    frame_box = frame_box.child(
        div()
            .absolute()
            .inset_0()
            .child(wb.remote_cursor_view.clone()),
    );

    // Wrap frame box:
    // - Side-by-Side multi-monitor stage when 2+ monitors are active simultaneously
    // - `Native` (1:1): safe centering ONLY when remote fits inside stage (prevents Taffy negative scroll clipping!)
    // - `Fill`: direct full-size container
    // - `Fit`: centered stage
    let desktop_content = if wb.is_side_by_side_active(info) {
        render_side_by_side_stage(wb, info, ghost_preview.as_ref(), stage_w, stage_h, window, cx)
    } else {
        match wb.scale_mode {
            ScaleMode::Native => {
                let center_x = (remote_w as f32) <= stage_w;
                let center_y = (remote_h as f32) <= stage_h;
                div()
                    .id("viewport-native-scroll")
                    .size_full()
                    .overflow_scrollbar()
                    .child(
                        div()
                            .min_w_full()
                            .min_h_full()
                            .flex()
                            .when(center_x, |d| d.justify_center())
                            .when(!center_x, |d| d.justify_start())
                            .when(center_y, |d| d.items_center())
                            .when(!center_y, |d| d.items_start())
                            .child(frame_box),
                    )
                    .into_any_element()
            }
            ScaleMode::Fill => div().size_full().flex().child(frame_box).into_any_element(),
            ScaleMode::Fit => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(frame_box)
                .into_any_element(),
        }
    };

    // Focus status telemetry label
    let (focus_dot, focus_text, focus_col) = if let Some(dm) = draw_mode {
        if dm.target.is_protected_zone() {
            (
                theme::amber_400(),
                i18n::t(lang, MsgKey::ViewportFocusDrawZone),
                theme::amber_300(),
            )
        } else if dm.target.is_region_watcher() {
            (
                theme::signal_live(),
                i18n::t(lang, MsgKey::ViewportFocusDrawWatcher),
                theme::signal_live_text(),
            )
        } else {
            (
                theme::sky_400(),
                i18n::t(lang, MsgKey::ViewportFocusDrawRegion),
                theme::sky_300(),
            )
        }
    } else if info.control_mode == ControlMode::Watch {
        (
            theme::amber_400(),
            i18n::t(lang, MsgKey::ViewportFocusWatchOnly),
            theme::amber_300(),
        )
    } else if running_agent.is_some() {
        (
            theme::signal_live(),
            i18n::t(lang, MsgKey::ViewportFocusAiDriving),
            theme::signal_live_text(),
        )
    } else if is_focused {
        (
            theme::text_white(),
            i18n::t(lang, MsgKey::ViewportFocusRemote),
            theme::text_primary(),
        )
    } else {
        (
            theme::text_dim(),
            i18n::t(lang, MsgKey::ViewportFocusClickCanvas),
            theme::text_muted(),
        )
    };

    let sb_measure = stage_bounds_cell.clone();
    let draw_hud_state = info.connected.then(|| wb.viewport_draw.clone()).flatten();
    let canvas_rel_top = wb
        .viewport_canvas_bounds
        .get()
        .zip(stage_bounds_cell.get())
        .map(|(cb, sb)| {
            let cy: f32 = cb.origin.y.into();
            let sy: f32 = sb.origin.y.into();
            cy - sy
        })
        .unwrap_or(tf.offset_y);

    div()
        .id("viewport-stage")
        .key_context("RemoteViewport")
        .relative()
        .size_full()
        .flex()
        .flex_col()
        .bg(theme::bg_stage())
        .overflow_hidden()
        .track_focus(&wb.viewport_focus)
        // Allow initiating Draw Mode drags smoothly even from the Fit-mode letterbox margins
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, evt: &MouseDownEvent, window, cx| {
                if this.viewport_draw.is_some()
                    && let Some(cb) = cb_stage_down.get()
                    && let Some((rx, ry)) =
                        map_canvas_point_to_remote_clamped(evt.position, cb, remote_w, remote_h)
                {
                    this.begin_viewport_draw_drag(rx, ry, window, cx);
                    cx.stop_propagation();
                }
            }),
        )
        .on_mouse_move(cx.listener(move |this, evt: &MouseMoveEvent, window, cx| {
            if !this.is_viewport_draw_dragging() {
                return;
            }
            let Some(cb) = cb_stage_move.get() else {
                return;
            };
            if evt.dragging() {
                if let Some((rx, ry)) =
                    map_canvas_point_to_remote_clamped(evt.position, cb, remote_w, remote_h)
                {
                    this.update_viewport_draw_drag(rx, ry, cx);
                }
            } else {
                let end =
                    map_canvas_point_to_remote_clamped(evt.position, cb, remote_w, remote_h);
                this.finish_viewport_draw_drag(end, remote_w, remote_h, window, cx);
            }
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(move |this, evt: &MouseUpEvent, window, cx| {
                if !this.is_viewport_draw_dragging() {
                    return;
                }
                let end = cb_stage_up.get().and_then(|cb| {
                    map_canvas_point_to_remote_clamped(evt.position, cb, remote_w, remote_h)
                });
                this.finish_viewport_draw_drag(end, remote_w, remote_h, window, cx);
            }),
        )
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(move |this, evt: &MouseUpEvent, window, cx| {
                if this.is_viewport_draw_dragging() {
                    let end = cb_stage_up_out.get().and_then(|cb| {
                        map_canvas_point_to_remote_clamped(evt.position, cb, remote_w, remote_h)
                    });
                    this.finish_viewport_draw_drag(end, remote_w, remote_h, window, cx);
                }
            }),
        )
        .on_action(cx.listener(|this, _: &ViewportTab, window, cx| {
            this.handle_viewport_tab(false, window, cx);
        }))
        .on_action(cx.listener(|this, _: &ViewportShiftTab, window, cx| {
            this.handle_viewport_tab(true, window, cx);
        }))
        .on_key_down(cx.listener(|this, evt, window, cx| {
            this.handle_viewport_key_down(evt, window, cx);
        }))
        .on_key_up(cx.listener(|this, evt, window, cx| {
            this.handle_viewport_key_up(evt, window, cx);
        }))
        .on_modifiers_changed(cx.listener(|this, evt, window, cx| {
            this.handle_modifiers_changed(evt, window, cx);
        }))
        .on_drop(cx.listener(|this, paths: &gpui::ExternalPaths, _, cx| {
            this.stage_dropped_files(paths.paths(), cx);
        }))
        .drag_over::<gpui::ExternalPaths>(|style, _, _, _| {
            style
                .border_2()
                .border_color(theme::text_white())
                .bg(rgba(0xffffff12))
        })
        // Measure outer stage bounds & trigger immediate refresh when window/sidebar size changes
        .child(
            canvas(
                move |bounds, window, _cx| {
                    let prev_size = sb_measure.get().map(|b| b.size);
                    sb_measure.set(Some(bounds));
                    if prev_size != Some(bounds.size) {
                        window.refresh();
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0(),
        )
        // Main remote desktop surface
        .child(desktop_content)
        // ---------------- WAITING FOR FIRST GRAPHICAL FRAME OVERLAY ----------------
        .when(info.connected && !info.headless_ready, |stage| {
            stage.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .max_w(px(460.))
                            .px(px(14.))
                            .py(px(9.))
                            .rounded(px(theme::RADIUS_MD))
                            .bg(rgba(0x0e0e0ef0))
                            .border_1()
                            .border_color(theme::border_hairline())
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(
                                Icon::new(IconName::LoaderCircle)
                                    .size(px(16.))
                                    .text_color(theme::text_primary())
                                    .flex_none(),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(theme::TEXT_SM))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::text_secondary())
                                    .child(i18n::t_fmt(
                                        lang,
                                        MsgKey::ViewportAwaitingFirstFrame,
                                        &[("host", info.host_name.as_str())],
                                    )),
                            ),
                    ),
            )
        })
        // ---------------- AUTO-RECONNECT HUD OVERLAY ----------------
        .when_some(
            (!info.connected && info.approval_pending.is_none())
                .then_some(info.reconnect.as_ref())
                .flatten(),
            |stage, rec| {
                let now_ms = chrono::Utc::now().timestamp_millis();
                let countdown = format_reconnect_countdown_localized(
                    rec.next_retry_at_ms,
                    now_ms,
                    is_connecting,
                    lang,
                );
                let detail = rec
                    .last_error
                    .as_deref()
                    .or(last_error.as_deref())
                    .map(str::to_string)
                    .unwrap_or_else(|| {
                        i18n::t(lang, MsgKey::ViewportReconnectDefaultDetail).into_owned()
                    });
                let attempt_str = rec.attempt.to_string();
                let max_str = rec.max_attempts.to_string();
            stage.child(
                div()
                    .absolute()
                    .inset_0()
                    .occlude()
                    .cursor_default()
                    .bg(rgba(0x060606dc))
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .on_scroll(|_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .w(px(430.))
                            .max_w_full()
                            .rounded(px(theme::RADIUS_MD))
                            .bg(theme::bg_topbar())
                            .border_1()
                            .border_color(theme::amber_border())
                            .p_6()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap_3()
                            .child(
                                Icon::new(IconName::LoaderCircle)
                                    .size(px(26.))
                                    .text_color(theme::amber_400()),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .truncate()
                                    .text_center()
                                    .text_size(px(theme::TEXT_LG))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::text_white())
                                    .child(i18n::t_fmt(
                                        lang,
                                        MsgKey::CommonReconnectingHost,
                                        &[("host", info.host_name.as_str())],
                                    )),
                            )
                            .child(
                                div()
                                    .max_w_full()
                                    .truncate()
                                    .px(px(10.))
                                    .py(px(3.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(theme::amber_bg())
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(theme::TEXT_XS))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::amber_300())
                                    .child(i18n::t_fmt(
                                        lang,
                                        MsgKey::ViewportReconnectAttempt,
                                        &[
                                            ("attempt", attempt_str.as_str()),
                                            ("max", max_str.as_str()),
                                            ("countdown", countdown.as_str()),
                                        ],
                                    )),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .max_h(px(96.))
                                    .overflow_hidden()
                                    .text_center()
                                    .text_size(px(theme::TEXT_XS))
                                    .text_color(theme::text_muted())
                                    .child(detail),
                            )
                            .child(
                                div()
                                    .pt_2()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .justify_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .id("vp-retry-now")
                                            .h(px(32.))
                                            .px(px(13.))
                                            .rounded(px(theme::RADIUS_SM))
                                            .bg(theme::btn_primary_bg())
                                            .border_1()
                                            .border_color(theme::btn_primary_border())
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .whitespace_nowrap()
                                            .text_size(px(theme::TEXT_SM))
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(theme::text_white())
                                            .cursor_pointer()
                                            .hover(|s| {
                                                s.bg(theme::btn_primary_hover())
                                                    .border_color(theme::btn_primary_border_hover())
                                            })
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.reconnect_active_session(window, cx);
                                            }))
                                            .child(i18n::t(lang, MsgKey::ViewportRetryNow)),
                                    )
                                    .child(
                                        div()
                                            .id("vp-cancel-reconnect")
                                            .h(px(32.))
                                            .px(px(12.))
                                            .rounded(px(theme::RADIUS_SM))
                                            .bg(theme::rose_bg())
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .whitespace_nowrap()
                                            .text_size(px(theme::TEXT_SM))
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(theme::rose_300())
                                            .cursor_pointer()
                                            .hover(|s| {
                                                s.bg(rgba(0xef444438))
                                                    .text_color(theme::rose_200())
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.cancel_active_auto_reconnect(cx);
                                            }))
                                            .child(i18n::t(lang, MsgKey::CommonCancel)),
                                    )
                                    .child(
                                        div()
                                            .id("vp-reconnect-mc")
                                            .h(px(32.))
                                            .px(px(12.))
                                            .rounded(px(theme::RADIUS_SM))
                                            .bg(theme::bg_pill())
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .whitespace_nowrap()
                                            .text_size(px(theme::TEXT_SM))
                                            .text_color(theme::text_secondary())
                                            .cursor_pointer()
                                            .hover(|s| {
                                                s.bg(theme::bg_pill_hover())
                                                    .text_color(theme::text_white())
                                            })
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.detach_session(window, cx);
                                            }))
                                            .child(i18n::t(lang, MsgKey::CommonMissionControl)),
                                    ),
                            ),
                    ),
            )
        })
        // ---------------- CONNECTING / KNOCK-TO-CONNECT APPROVAL OVERLAY ----------------
        .when(
            !info.connected
                && (info.approval_pending.is_some()
                    || (is_connecting && info.reconnect.is_none())),
            |stage| {
            let approval = info.approval_pending.as_ref();
            let rem_ms = approval.map(|p| {
                let now_ms = chrono::Utc::now().timestamp_millis();
                (p.expires_at_ms - now_ms).max(0) as u64
            });
            stage.child(
                div()
                    .absolute()
                    .inset_0()
                    .occlude()
                    .cursor_default()
                    .bg(rgba(0x060606dc))
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .on_scroll(|_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .w(px(380.))
                            .max_w_full()
                            .rounded(px(theme::RADIUS_MD))
                            .bg(theme::bg_topbar())
                            .border_1()
                            .border_color(if approval.is_some() {
                                theme::amber_border()
                            } else {
                                theme::border_hairline()
                            })
                            .p_6()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap_3()
                            .child(
                                Icon::new(if approval.is_some() {
                                    IconName::Bell
                                } else {
                                    IconName::LoaderCircle
                                })
                                .size(px(26.))
                                .text_color(if approval.is_some() {
                                    theme::amber_400()
                                } else {
                                    theme::text_primary()
                                }),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .truncate()
                                    .text_center()
                                    .text_size(px(theme::TEXT_BASE))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::text_white())
                                    .child(if approval.is_some() {
                                        i18n::t_fmt(
                                            lang,
                                            MsgKey::ViewportApprovalWaitingTitle,
                                            &[("host", info.host_name.as_str())],
                                        )
                                    } else {
                                        i18n::t_fmt(
                                            lang,
                                            MsgKey::CommonConnectingHost,
                                            &[("host", info.host_name.as_str())],
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .text_center()
                                    .text_size(px(theme::TEXT_XS))
                                    .text_color(theme::text_muted())
                                    .child(if approval.is_some() {
                                        i18n::t(lang, MsgKey::ViewportApprovalWaitingBody)
                                    } else {
                                        match info.protocol {
                                            HostProtocol::Native => {
                                                i18n::t(lang, MsgKey::ViewportConnectingNative)
                                            }
                                            HostProtocol::Vnc => {
                                                i18n::t(lang, MsgKey::ViewportConnectingVnc)
                                            }
                                            HostProtocol::Rdp => {
                                                i18n::t(lang, MsgKey::ViewportConnectingRdp)
                                            }
                                            HostProtocol::Sandbox => {
                                                i18n::t(lang, MsgKey::ViewportConnectingSandbox)
                                            }
                                        }
                                    }),
                            )
                            .when_some(rem_ms, |card, ms| {
                                let label = if ms == 0 {
                                    i18n::t(lang, MsgKey::ViewportApprovalExpiring).into_owned()
                                } else {
                                    let secs_str = ms.div_ceil(1000).to_string();
                                    i18n::t_fmt(
                                        lang,
                                        MsgKey::ViewportApprovalRemaining,
                                        &[("secs", secs_str.as_str())],
                                    )
                                };
                                card.child(
                                    div()
                                        .px(px(8.))
                                        .py(px(3.))
                                        .rounded(px(theme::RADIUS_SM))
                                        .bg(theme::amber_bg())
                                        .border_1()
                                        .border_color(theme::amber_border())
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(theme::TEXT_XS))
                                        .text_color(theme::amber_300())
                                        .child(label),
                                )
                                .child(
                                    div()
                                        .pt_1()
                                        .child(
                                            div()
                                                .id("vp-cancel-approval")
                                                .h(px(30.))
                                                .px(px(14.))
                                                .rounded(px(theme::RADIUS_SM))
                                                .bg(theme::rose_bg())
                                                .border_1()
                                                .border_color(theme::rose_border())
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .text_size(px(theme::TEXT_XS))
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(theme::rose_300())
                                                .cursor_pointer()
                                                .hover(|s| {
                                                    s.bg(rgba(0xef444438))
                                                        .text_color(theme::rose_200())
                                                })
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.cancel_pending_approval_session(window, cx);
                                                }))
                                                .child(i18n::t(lang, MsgKey::CommonCancel)),
                                        ),
                                )
                            }),
                    ),
            )
        })
        // ---------------- DISCONNECTED / ERROR OVERLAY ----------------
        .when(
            !is_connecting
                && !info.connected
                && info.reconnect.is_none()
                && info.approval_pending.is_none(),
            |stage| {
            let err_msg = last_error.unwrap_or_else(|| {
                i18n::t(lang, MsgKey::ViewportDisconnectedDefaultErr).into_owned()
            });
            stage.child(
                div()
                    .absolute()
                    .inset_0()
                    .occlude()
                    .cursor_default()
                    .bg(rgba(0x060606e2))
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .on_scroll(|_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .w(px(410.))
                            .max_w_full()
                            .rounded(px(theme::RADIUS_MD))
                            .bg(theme::bg_topbar())
                            .border_1()
                            .border_color(theme::rose_border())
                            .p_6()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap_3()
                            .child(
                                Icon::new(IconName::TriangleAlert)
                                    .size(px(26.))
                                    .text_color(theme::rose_400()),
                            )
                            .child(
                                div()
                                    .text_center()
                                    .text_size(px(theme::TEXT_LG))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::text_white())
                                    .child(i18n::t(lang, MsgKey::CommonSessionDisconnected)),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .max_h(px(140.))
                                    .overflow_hidden()
                                    .text_center()
                                    .text_size(px(theme::TEXT_SM))
                                    .text_color(theme::text_secondary())
                                    .child(err_msg),
                            )
                            .child(
                                div()
                                    .pt_2()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .justify_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .id("vp-reconnect")
                                            .h(px(32.))
                                            .px(px(14.))
                                            .rounded(px(theme::RADIUS_SM))
                                            .bg(theme::btn_primary_bg())
                                            .border_1()
                                            .border_color(theme::btn_primary_border())
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .whitespace_nowrap()
                                            .text_size(px(theme::TEXT_SM))
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(theme::text_white())
                                            .cursor_pointer()
                                            .hover(|s| {
                                                s.bg(theme::btn_primary_hover())
                                                    .border_color(theme::btn_primary_border_hover())
                                            })
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.reconnect_active_session(window, cx);
                                            }))
                                            .child(i18n::t(lang, MsgKey::CommonReconnect)),
                                    )
                                    .child(
                                        div()
                                            .id("vp-back-mc")
                                            .h(px(32.))
                                            .px(px(12.))
                                            .rounded(px(theme::RADIUS_SM))
                                            .bg(theme::bg_pill())
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .whitespace_nowrap()
                                            .text_size(px(theme::TEXT_SM))
                                            .text_color(theme::text_secondary())
                                            .cursor_pointer()
                                            .hover(|s| {
                                                s.bg(theme::bg_pill_hover())
                                                    .text_color(theme::text_white())
                                            })
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.detach_session(window, cx);
                                            }))
                                            .child(i18n::t(lang, MsgKey::CommonMissionControl)),
                                    ),
                            ),
                    ),
            )
        })
        // ---------------- FLOATING 15s DISPLAY MODE KEEP / REVERT BANNER ----------------
        .when_some(
            wb.pending_display_confirm
                .as_ref()
                .filter(|p| info.connected && p.session_id == info.id)
                .cloned(),
            |stage, confirm| {
                let rem_secs = confirm
                    .expires_at
                    .saturating_duration_since(std::time::Instant::now())
                    .as_secs()
                    .saturating_add(1)
                    .min(60);
                let top_offset = if wb.is_fullscreen && wb.fullscreen_pill_visible {
                    px(52.)
                } else {
                    px(14.)
                };
                let mode_desc = match (confirm.mode, confirm.dpi_scale_pct) {
                    (Some(m), Some(dpi)) => {
                        let w_s = m.width.to_string();
                        let h_s = m.height.to_string();
                        let d_s = dpi.to_string();
                        i18n::t_fmt(
                            lang,
                            MsgKey::ViewportDisplayModeDpi,
                            &[
                                ("width", w_s.as_str()),
                                ("height", h_s.as_str()),
                                ("dpi", d_s.as_str()),
                            ],
                        )
                    }
                    (Some(m), None) => {
                        let w_s = m.width.to_string();
                        let h_s = m.height.to_string();
                        let hz_s = m.refresh_hz.to_string();
                        i18n::t_fmt(
                            lang,
                            MsgKey::ViewportDisplayModeHz,
                            &[
                                ("width", w_s.as_str()),
                                ("height", h_s.as_str()),
                                ("hz", hz_s.as_str()),
                            ],
                        )
                    }
                    (None, Some(dpi)) => {
                        let d_s = dpi.to_string();
                        i18n::t_fmt(lang, MsgKey::ViewportDisplayDpiOnly, &[("dpi", d_s.as_str())])
                    }
                    (None, None) => i18n::t(lang, MsgKey::ViewportDisplayNewSettings).into_owned(),
                };
                let rem_secs_str = rem_secs.to_string();
                stage.child(
                    div()
                        .absolute()
                        .top(top_offset)
                        .left_0()
                        .right_0()
                        .px(px(12.))
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .id("vp-display-confirm-banner")
                                .max_w_full()
                                .occlude()
                                .cursor_default()
                                .px(px(12.))
                                .py(px(7.))
                                .rounded(px(theme::RADIUS_MD))
                                .bg(rgba(0x0e0e0ef5))
                                .border_1()
                                .border_color(theme::amber_border())
                                .shadow_lg()
                                .flex()
                                .items_center()
                                .gap(px(10.))
                                .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                                    if *hovered {
                                        this.update_remote_cursor_local_pos(None, cx);
                                    }
                                }))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
                                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                                .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_mouse_up(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
                                .on_mouse_up(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                                .on_scroll(|_, _, cx| cx.stop_propagation())
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .child(
                                            div()
                                                .flex_none()
                                                .size(px(6.5))
                                                .rounded_full()
                                                .bg(theme::amber_400()),
                                        )
                                        .child(
                                            div()
                                                .min_w_0()
                                                .truncate()
                                                .text_size(px(theme::TEXT_XS))
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(theme::text_primary())
                                                .child(i18n::t_fmt(
                                                    lang,
                                                    MsgKey::ViewportDisplayKeepPrompt,
                                                    &[("mode", mode_desc.as_str())],
                                                )),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("vp-display-keep-btn")
                                        .flex_none()
                                        .whitespace_nowrap()
                                        .px(px(10.))
                                        .py(px(4.))
                                        .rounded(px(theme::RADIUS_SM))
                                        .bg(theme::signal_live_bg())
                                        .text_size(px(theme::TEXT_XS))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(theme::signal_live_text())
                                        .cursor_pointer()
                                        .hover(|s| s.bg(rgba(0x22c55e33)))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.confirm_remote_display_mode(cx);
                                        }))
                                        .child(i18n::t(lang, MsgKey::ViewportDisplayKeep)),
                                )
                                .child(
                                    div()
                                        .id("vp-display-revert-btn")
                                        .flex_none()
                                        .whitespace_nowrap()
                                        .px(px(9.))
                                        .py(px(4.))
                                        .rounded(px(theme::RADIUS_SM))
                                        .bg(theme::amber_bg())
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(theme::TEXT_XS))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(theme::amber_300())
                                        .cursor_pointer()
                                        .hover(|s| {
                                            s.bg(rgba(0xf59e0b36)).text_color(theme::amber_200())
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.revert_pending_remote_display_mode(cx);
                                        }))
                                        .child(i18n::t_fmt(
                                            lang,
                                            MsgKey::ViewportDisplayRevert,
                                            &[("secs", rem_secs_str.as_str())],
                                        )),
                                ),
                        ),
                )
            },
        )
        // ---------------- BOTTOM-LEFT INPUT FOCUS + LIVE COORDS ----------------
        // Pure click-through translucent status HUD (no cursor override or occlusion so Fill-mode
        // bottom-left remote clicks like Windows Start still pass through with a single cursor).
        .child(
            div()
                .absolute()
                .left(px(12.))
                .bottom(px(12.))
                .flex()
                .items_center()
                .gap(px(6.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .px(px(9.))
                        .py(px(3.))
                        .rounded(px(theme::RADIUS_SM))
                        .bg(rgba(0x0e0e0ee8))
                        .border_1()
                        .border_color(theme::border_hairline())
                        .child(div().size(px(6.)).rounded_full().bg(focus_dot))
                        .child(
                            div()
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(focus_col)
                                .child(focus_text),
                        ),
                )
                .child(wb.hover_coords_view.clone())
                // Compact Active Lease / Multi-Agent Team HUD badge (pure click-through, shown only when >= 2 agents active or waiters queued)
                .when_some(
                    format_viewport_lease_hud_localized(
                        session_live_runs.len(),
                        wb.session_coop_snapshot.as_ref().map(|c| &c.lease),
                        lang,
                    ),
                    |row, (dot, txt)| {
                        row.child(
                            div()
                                .max_w(px(260.))
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .px(px(8.))
                                .py(px(3.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(rgba(0x0e0e0ee8))
                                .border_1()
                                .border_color(theme::border_hairline())
                                .child(div().flex_none().size(px(6.)).rounded_full().bg(dot))
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(theme::TEXT_XS))
                                        .text_color(theme::text_primary())
                                        .child(txt),
                                ),
                        )
                    },
                ),
        )
        // ---------------- PRIORITY SINGLE BOTTOM-RIGHT/CENTER ACTION BANNER ----------------
        // Priority order: Co-Pilot Approval > External MCP Approval > AI Active (eliminates stacking
        // collisions and stays clear of bottom-left focus/coords pills!)
        .when(
            awaiting_agent.is_some() || pending_mcp.is_some() || running_agent.is_some(),
            |stage| {
                let non_spatial_ghost = ghost_preview
                    .as_ref()
                    .and_then(|p| render_ghost_non_spatial_card(p, stage_w, lang, cx));
                let banner_bg = if ghost_guardrail_blocked {
                    rgba(0x1f0b0ef2).into()
                } else {
                    theme::amber_bg_dark()
                };
                let banner_border = if ghost_guardrail_blocked {
                    theme::rose_border()
                } else {
                    theme::amber_border()
                };
                let banner_accent = if ghost_guardrail_blocked {
                    theme::rose_300()
                } else {
                    theme::amber_300()
                };
                let banner_icon_col = if ghost_guardrail_blocked {
                    theme::rose_400()
                } else {
                    theme::amber_400()
                };

                let banner = if let Some(run) = awaiting_agent {
                    let pending_step_id = run.pending_approval_step_id.clone().unwrap_or_default();
                    let pending_step_id_rej = pending_step_id.clone();
                    let pending_desc = sanitize_ghost_inline_text(
                        &run.steps
                            .iter()
                            .find(|s| s.id == pending_step_id)
                            .and_then(|s| s.action_summary.clone().or_else(|| s.thought.clone()))
                            .unwrap_or_else(|| {
                                i18n::t(lang, MsgKey::ViewportPendingDesktopAction).into_owned()
                            }),
                    );
                    let agent_pill_label = run
                        .agent_label
                        .as_deref()
                        .map(sanitize_ghost_inline_text)
                        .filter(|s| !s.is_empty());
                    let agent_dot_col =
                        theme::agent_color_hsla(run.agent_color.as_deref(), 0xff);
                    let extra_awaiting = awaiting_agent_count.saturating_sub(1);
                    div()
                        .max_w(px((stage_w - 24.0).clamp(240.0, 560.0)))
                        .px(px(12.))
                        .py(px(8.))
                        .rounded(px(theme::RADIUS_MD))
                        .bg(banner_bg)
                        .border_1()
                        .border_color(banner_border)
                        .shadow_lg()
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(
                            Icon::new(IconName::TriangleAlert)
                                .size(px(15.))
                                .text_color(banner_icon_col)
                                .flex_none(),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .child(
                                            div()
                                                .min_w_0()
                                                .truncate()
                                                .font_family(theme::MONO_FONT)
                                                .text_size(px(theme::TEXT_2XS))
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(banner_accent)
                                                .child(i18n::t(
                                                    lang,
                                                    MsgKey::ViewportBannerCopilotApproval,
                                                )),
                                        )
                                        .when_some(agent_pill_label, |row, lbl| {
                                            row.child(
                                                div()
                                                    .flex_none()
                                                    .max_w(px(120.))
                                                    .px(px(5.))
                                                    .py(px(0.5))
                                                    .rounded(px(theme::RADIUS_XS))
                                                    .bg(theme::bg_elevated())
                                                    .border_1()
                                                    .border_color(theme::border_subtle())
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(4.))
                                                    .child(
                                                        div()
                                                            .flex_none()
                                                            .size(px(5.))
                                                            .rounded_full()
                                                            .bg(agent_dot_col),
                                                    )
                                                    .child(
                                                        div()
                                                            .min_w_0()
                                                            .truncate()
                                                            .font_family(theme::MONO_FONT)
                                                            .text_size(px(10.))
                                                            .text_color(theme::text_primary())
                                                            .child(lbl),
                                                    ),
                                            )
                                        })
                                        .when(extra_awaiting > 0, |row| {
                                            let extra_str = extra_awaiting.to_string();
                                            row.child(
                                                div()
                                                    .flex_none()
                                                    .font_family(theme::MONO_FONT)
                                                    .text_size(px(10.))
                                                    .text_color(theme::text_muted())
                                                    .child(i18n::t_fmt(
                                                        lang,
                                                        MsgKey::ViewportBannerQueued,
                                                        &[("count", extra_str.as_str())],
                                                    )),
                                            )
                                        })
                                        .when(ghost_guardrail_blocked, |row| {
                                            row.child(
                                                div()
                                                    .flex_none()
                                                    .px(px(4.))
                                                    .py(px(0.5))
                                                    .rounded(px(theme::RADIUS_XS))
                                                    .bg(theme::rose_bg())
                                                    .font_family(theme::MONO_FONT)
                                                    .text_size(px(10.))
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_color(theme::rose_200())
                                                    .child(i18n::t(
                                                        lang,
                                                        MsgKey::ViewportBannerGuardrail,
                                                    )),
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .truncate()
                                        .text_size(px(theme::TEXT_SM))
                                        .text_color(theme::text_primary())
                                        .child(pending_desc),
                                ),
                        )
                        .child(
                            div()
                                .id("vp-approve-agent")
                                .flex_none()
                                .whitespace_nowrap()
                                .px(px(11.))
                                .py(px(4.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(theme::signal_live_bg())
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(theme::signal_live_text())
                                .cursor_pointer()
                                .hover(|s| s.bg(rgba(0x22c55e33)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let _ = AGENT_RUNNER.resolve_approval(&pending_step_id, true);
                                    this.refresh_all_snapshots(cx);
                                }))
                                .child(i18n::t(lang, MsgKey::CommonApprove)),
                        )
                        .child(
                            div()
                                .id("vp-reject-agent")
                                .flex_none()
                                .whitespace_nowrap()
                                .px(px(10.))
                                .py(px(4.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(theme::rose_bg())
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::rose_300())
                                .cursor_pointer()
                                .hover(|s| s.bg(rgba(0xef444438)).text_color(theme::rose_200()))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let _ =
                                        AGENT_RUNNER.resolve_approval(&pending_step_id_rej, false);
                                    this.refresh_all_snapshots(cx);
                                }))
                                .child(i18n::t(lang, MsgKey::CommonReject)),
                        )
                        .into_any_element()
                } else if let Some(rec) = pending_mcp {
                    let aid = rec.id.clone();
                    let aid_deny = rec.id.clone();
                    let desc = sanitize_ghost_inline_text(&format!("{} — {}", rec.tool, rec.label));
                    let mcp_agent_label = rec
                        .agent_label
                        .as_deref()
                        .map(sanitize_ghost_inline_text)
                        .filter(|s| !s.is_empty());
                    let mcp_agent_dot =
                        theme::agent_color_hsla(rec.agent_color.as_deref(), 0xff);
                    div()
                        .max_w(px((stage_w - 24.0).clamp(240.0, 560.0)))
                        .px(px(12.))
                        .py(px(8.))
                        .rounded(px(theme::RADIUS_MD))
                        .bg(banner_bg)
                        .border_1()
                        .border_color(banner_border)
                        .shadow_lg()
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .child(
                                            div()
                                                .min_w_0()
                                                .truncate()
                                                .font_family(theme::MONO_FONT)
                                                .text_size(px(theme::TEXT_2XS))
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(banner_accent)
                                                .child(i18n::t(
                                                    lang,
                                                    MsgKey::ViewportBannerMcpApproval,
                                                )),
                                        )
                                        .when_some(mcp_agent_label, |row, lbl| {
                                            row.child(
                                                div()
                                                    .flex_none()
                                                    .max_w(px(120.))
                                                    .px(px(5.))
                                                    .py(px(0.5))
                                                    .rounded(px(theme::RADIUS_XS))
                                                    .bg(theme::bg_elevated())
                                                    .border_1()
                                                    .border_color(theme::border_subtle())
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(4.))
                                                    .child(
                                                        div()
                                                            .flex_none()
                                                            .size(px(5.))
                                                            .rounded_full()
                                                            .bg(mcp_agent_dot),
                                                    )
                                                    .child(
                                                        div()
                                                            .min_w_0()
                                                            .truncate()
                                                            .font_family(theme::MONO_FONT)
                                                            .text_size(px(10.))
                                                            .text_color(theme::text_primary())
                                                            .child(lbl),
                                                    ),
                                            )
                                        })
                                        .when(ghost_guardrail_blocked, |row| {
                                            row.child(
                                                div()
                                                    .flex_none()
                                                    .px(px(4.))
                                                    .py(px(0.5))
                                                    .rounded(px(theme::RADIUS_XS))
                                                    .bg(theme::rose_bg())
                                                    .font_family(theme::MONO_FONT)
                                                    .text_size(px(10.))
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_color(theme::rose_200())
                                                    .child(i18n::t(
                                                        lang,
                                                        MsgKey::ViewportBannerGuardrail,
                                                    )),
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .truncate()
                                        .text_size(px(theme::TEXT_SM))
                                        .text_color(theme::text_primary())
                                        .child(desc),
                                ),
                        )
                        .child(
                            div()
                                .id("vp-approve-mcp")
                                .flex_none()
                                .whitespace_nowrap()
                                .px(px(11.))
                                .py(px(4.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(theme::signal_live_bg())
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(theme::signal_live_text())
                                .cursor_pointer()
                                .hover(|s| s.bg(rgba(0x22c55e33)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(ref s) = this.active_session {
                                        let _ = s.resolve_mcp_approval(&aid, true);
                                        this.refresh_all_snapshots(cx);
                                    }
                                }))
                                .child(i18n::t(lang, MsgKey::CommonApprove)),
                        )
                        .child(
                            div()
                                .id("vp-deny-mcp")
                                .flex_none()
                                .whitespace_nowrap()
                                .px(px(10.))
                                .py(px(4.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(theme::rose_bg())
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::rose_300())
                                .cursor_pointer()
                                .hover(|s| s.bg(rgba(0xef444438)).text_color(theme::rose_200()))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(ref s) = this.active_session {
                                        let _ = s.resolve_mcp_approval(&aid_deny, false);
                                        this.refresh_all_snapshots(cx);
                                    }
                                }))
                                .child(i18n::t(lang, MsgKey::CommonDeny)),
                        )
                        .into_any_element()
                } else {
                    let run = running_agent.expect("checked above");
                    let multi_n = session_live_runs.len();
                    let step_s = run.steps.len().to_string();
                    let max_s = run.max_steps.to_string();
                    let step_txt = if multi_n >= 2 {
                        let cnt_s = multi_n.to_string();
                        i18n::t_fmt(
                            lang,
                            MsgKey::ViewportBannerMultiAgentsStep,
                            &[
                                ("count", cnt_s.as_str()),
                                ("step", step_s.as_str()),
                                ("max", max_s.as_str()),
                            ],
                        )
                    } else {
                        i18n::t_fmt(
                            lang,
                            MsgKey::ViewportBannerAiActiveStep,
                            &[("step", step_s.as_str()), ("max", max_s.as_str())],
                        )
                    };
                    let stop_lbl = if multi_n >= 2 {
                        i18n::t(lang, MsgKey::ViewportBannerStopAllEsc)
                    } else {
                        i18n::t(lang, MsgKey::ViewportBannerTakeOverEsc)
                    };
                    div()
                        .px(px(10.))
                        .py(px(5.))
                        .rounded(px(theme::RADIUS_MD))
                        .bg(rgba(0x0e0e0ef2))
                        .border_1()
                        .border_color(theme::signal_live_border())
                        .shadow_lg()
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(div().size(px(7.)).rounded_full().bg(theme::signal_live()))
                        .child(
                            div()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_XS))
                                .text_color(theme::text_primary())
                                .child(step_txt),
                        )
                        .child(
                            div()
                                .id("vp-takeover")
                                .flex_none()
                                .whitespace_nowrap()
                                .px(px(8.))
                                .py(px(3.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(theme::rose_bg())
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::rose_300())
                                .cursor_pointer()
                                .hover(|s| s.bg(rgba(0xef444438)).text_color(theme::rose_200()))
                                .on_click({
                                    let takeover_sid = info.id.clone();
                                    cx.listener(move |this, _, _, cx| {
                                        this.stop_agent_run_for_session(&takeover_sid, true, cx);
                                    })
                                })
                                .child(stop_lbl),
                        )
                        .into_any_element()
                };

                let banner_box = div()
                    .id("vp-action-banner-card")
                    .occlude()
                    .cursor_default()
                    .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                        if *hovered {
                            this.update_remote_cursor_local_pos(None, cx);
                        }
                    }))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_up(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
                    .on_mouse_up(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .on_scroll(|_, _, cx| cx.stop_propagation())
                    .child(banner);

                stage.child(
                    div()
                        .id("vp-action-banner")
                        .absolute()
                        .bottom(px(12.))
                        .right(px(12.))
                        .flex()
                        .flex_col()
                        .items_end()
                        .gap(px(8.))
                        .children(non_spatial_ghost)
                        .child(banner_box),
                )
            },
        )
        // ---------------- FLOATING RECORD-TO-PLAYBOOK HUD PILL (TOP-CENTER) ----------------
        .when_some(
            wb.viewport_draw.is_none().then(|| {
                wb.playbook_recording.as_ref().and_then(|rec| {
                    (rec.mode == crate::state::RecorderUiMode::Recording
                        && rec.session_id == info.id)
                        .then_some((
                            rec.recorder.steps.len(),
                            rec.recorder.limit_reached,
                            rec.pending_uia_snaps,
                        ))
                })
            })
            .flatten(),
            |stage, (step_count, limit_reached, pending_snaps)| {
                let count_label = if limit_reached {
                    let cnt_s = step_count.to_string();
                    let max_s = versyxdesk_core::playbooks::MAX_PLAYBOOK_STEPS.to_string();
                    i18n::t_fmt(
                        lang,
                        MsgKey::ViewportRecStepsLimit,
                        &[("count", cnt_s.as_str()), ("max", max_s.as_str())],
                    )
                } else if pending_snaps > 0 {
                    i18n::t_plural(
                        lang,
                        MsgKey::ViewportRecStepsSnapping,
                        step_count as u64,
                        &[],
                    )
                } else {
                    i18n::t_plural(lang, MsgKey::ViewportRecSteps, step_count as u64, &[])
                };
                let has_display_confirm = wb
                    .pending_display_confirm
                    .as_ref()
                    .is_some_and(|p| info.connected && p.session_id == info.id);
                let has_sbs_bar = !wb.side_by_side_monitors.is_empty();
                let top_offset = if window.is_fullscreen() && wb.is_fullscreen_pill_shown() {
                    50.
                } else if has_sbs_bar {
                    36.
                } else {
                    12.
                } + if has_display_confirm { 46. } else { 0. };

                stage.child(
                    div()
                        .absolute()
                        .top(px(top_offset))
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_center()
                        .px(px(12.))
                        .child(
                            div()
                                .id("vp-rec-hud-pill")
                                .max_w_full()
                                .occlude()
                                .cursor_default()
                                .px(px(10.))
                                .py(px(6.))
                                .rounded(px(theme::RADIUS_MD))
                                .bg(rgba(0x16090cf2))
                                .border_1()
                                .border_color(theme::rose_border())
                                .shadow_lg()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                                    if *hovered {
                                        this.update_remote_cursor_local_pos(None, cx);
                                    }
                                }))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_mouse_down(MouseButton::Middle, |_, _, cx| {
                                    cx.stop_propagation()
                                })
                                .on_mouse_down(MouseButton::Right, |_, _, cx| {
                                    cx.stop_propagation()
                                })
                                .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_mouse_up(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
                                .on_mouse_up(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                                .on_scroll(|_, _, cx| cx.stop_propagation())
                                .child(
                                    div()
                                        .flex_none()
                                        .size(px(7.))
                                        .rounded_full()
                                        .bg(theme::rose_400()),
                                )
                                .child(
                                    div()
                                        .flex_none()
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(theme::TEXT_2XS))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(theme::rose_200())
                                        .child(i18n::t(lang, MsgKey::ChromeRecShort)),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(theme::TEXT_XS))
                                        .text_color(theme::text_primary())
                                        .child(count_label),
                                )
                                .child(
                                    div()
                                        .id("vp-rec-stop-btn")
                                        .flex_none()
                                        .whitespace_nowrap()
                                        .px(px(8.))
                                        .py(px(3.))
                                        .rounded(px(theme::RADIUS_SM))
                                        .bg(theme::rose_bg())
                                        .border_1()
                                        .border_color(theme::rose_border())
                                        .text_size(px(theme::TEXT_XS))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(theme::rose_200())
                                        .cursor_pointer()
                                        .hover(|s| {
                                            s.bg(rgba(0xef444444)).text_color(theme::text_white())
                                        })
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            cx.stop_propagation();
                                            this.stop_playbook_recording_for_review(window, cx);
                                        }))
                                        .child(i18n::t(lang, MsgKey::ViewportRecStopReview)),
                                )
                                .child(
                                    div()
                                        .id("vp-rec-cancel-btn")
                                        .flex_none()
                                        .size(px(20.))
                                        .rounded(px(theme::RADIUS_XS))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_color(theme::text_muted())
                                        .cursor_pointer()
                                        .hover(|s| {
                                            s.bg(theme::bg_hover()).text_color(theme::text_white())
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.cancel_playbook_recording(cx);
                                        }))
                                        .child(Icon::new(IconName::Close).size(px(11.))),
                                ),
                        ),
                )
            },
        )
        // ---------------- CLICKABLE SMART ALERT BANNER (REGION WATCHERS) ----------------
        .when(!wb.watcher_alerts.is_empty() && draw_hud_state.is_none(), |stage| {
            let alert = &wb.watcher_alerts[0];
            let extra = wb.watcher_alerts.len().saturating_sub(1);
            let is_other_session = alert.session_id != info.id;
            let jump_sid = alert.session_id.clone();
            let dismiss_id = alert.alert_id.clone();
            let summary_txt = match alert.ocr_snippet.as_deref().filter(|s| !s.is_empty()) {
                Some(snip) => format!("{} — {} ({snip})", alert.watcher_name, alert.summary),
                None => format!("{} — {}", alert.watcher_name, alert.summary),
            };
            let host_txt = alert.host_name.clone();
            let has_display_confirm = wb
                .pending_display_confirm
                .as_ref()
                .is_some_and(|p| info.connected && p.session_id == info.id);
            let has_rec_hud = wb.is_recording_active_session();
            let has_sbs_bar = !wb.side_by_side_monitors.is_empty();
            let top_offset = if window.is_fullscreen() && wb.is_fullscreen_pill_shown() {
                50.
            } else if has_sbs_bar {
                36.
            } else {
                12.
            } + if has_display_confirm { 46. } else { 0. }
                + if has_rec_hud { 46. } else { 0. };

            stage.child(
                div()
                    .absolute()
                    .top(px(top_offset))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .px(px(12.))
                    .child(
                        div()
                            .id("vp-watcher-alert-banner")
                            .occlude()
                            .cursor_default()
                            .max_w(px((stage_w - 24.0).clamp(260.0, 680.0)))
                            .px(px(10.))
                            .py(px(6.))
                            .rounded(px(theme::RADIUS_MD))
                            .bg(rgba(0x09160ef4))
                            .border_1()
                            .border_color(theme::signal_live_border())
                            .shadow_lg()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                                if *hovered {
                                    this.update_remote_cursor_local_pos(None, cx);
                                }
                            }))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
                            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                            .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_mouse_up(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
                            .on_mouse_up(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                            .on_scroll(|_, _, cx| cx.stop_propagation())
                            .child(div().flex_none().size(px(7.)).rounded_full().bg(theme::signal_live()))
                            .child(
                                div()
                                    .flex_none()
                                    .px(px(5.))
                                    .py(px(1.))
                                    .rounded(px(theme::RADIUS_XS))
                                    .bg(theme::signal_live_bg())
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(9.5))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(theme::signal_live_text())
                                    .child(if extra > 0 {
                                        let extra_s = extra.to_string();
                                        i18n::t_fmt(
                                            lang,
                                            MsgKey::ViewportAlertBadgeExtra,
                                            &[("extra", extra_s.as_str())],
                                        )
                                    } else {
                                        i18n::t(lang, MsgKey::ViewportAlertBadge).into_owned()
                                    }),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .max_w(px(120.))
                                    .truncate()
                                    .text_size(px(theme::TEXT_XS))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::text_white())
                                    .child(host_txt),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(theme::TEXT_XS))
                                    .text_color(theme::text_secondary())
                                    .child(summary_txt),
                            )
                            .when(is_other_session, |row| {
                                row.child(
                                    div()
                                        .id("vp-alert-jump")
                                        .flex_none()
                                        .whitespace_nowrap()
                                        .px(px(7.))
                                        .py(px(2.5))
                                        .rounded(px(theme::RADIUS_SM))
                                        .bg(theme::signal_live_bg())
                                        .text_size(px(theme::TEXT_XS))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(theme::signal_live_text())
                                        .cursor_pointer()
                                        .hover(|s| s.bg(rgba(0x22c55e33)))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            cx.stop_propagation();
                                            this.jump_to_session(&jump_sid, false, window, cx);
                                        }))
                                        .child(i18n::t(lang, MsgKey::CommonJump)),
                                )
                            })
                            .child(
                                div()
                                    .id("vp-alert-dismiss")
                                    .flex_none()
                                    .size(px(20.))
                                    .rounded(px(theme::RADIUS_XS))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_color(theme::text_muted())
                                    .cursor_pointer()
                                    .hover(|s| {
                                        s.bg(theme::bg_hover()).text_color(theme::text_white())
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.dismiss_watcher_alert(&dismiss_id, cx);
                                    }))
                                    .child(Icon::new(IconName::Close).size(px(11.))),
                            ),
                    ),
            )
        })
        // ---------------- FLOATING INTERACTIVE DRAW MODE HUD BAR ----------------
        .when_some(draw_hud_state, |stage, dm| {
            let is_zone = dm.target.is_protected_zone();
            let is_watcher = dm.target.is_region_watcher();
            let is_editing = dm.target.is_editing();
            let is_dragging = dm.drag_start.is_some();
            let (accent_dot, badge_bg, badge_border, badge_fg, save_bg, save_hover, save_fg) =
                if is_zone {
                    (
                        theme::amber_400(),
                        theme::amber_bg(),
                        theme::amber_border(),
                        theme::amber_200(),
                        theme::amber_bg(),
                        rgba(0xf59e0b3a),
                        theme::amber_200(),
                    )
                } else if is_watcher {
                    (
                        theme::signal_live(),
                        theme::signal_live_bg(),
                        theme::signal_live_border(),
                        theme::signal_live_text(),
                        theme::signal_live_bg(),
                        rgba(0x22c55e33),
                        theme::signal_live_text(),
                    )
                } else {
                    (
                        theme::sky_400(),
                        theme::sky_bg(),
                        theme::sky_border(),
                        theme::sky_200(),
                        theme::sky_bg(),
                        rgba(0x38bdf83a),
                        theme::sky_200(),
                    )
                };

            let dock_bottom = !is_dragging
                && dm
                    .draft_rect
                    .is_some_and(|r| (canvas_rel_top + r.y as f32 * tf.scale_y) < 84.0);
            let show_hud_coords = stage_w >= 580.0;

            let badge_label = if is_watcher {
                i18n::t(lang, MsgKey::ViewportDrawBadgeWatch)
            } else {
                match (is_zone, is_editing) {
                    (false, false) => i18n::t(lang, MsgKey::ViewportDrawBadgeDrawRegion),
                    (false, true) => i18n::t(lang, MsgKey::ViewportDrawBadgeEditRegion),
                    (true, false) => i18n::t(lang, MsgKey::ViewportDrawBadgeDrawZone),
                    (true, true) => i18n::t(lang, MsgKey::ViewportDrawBadgeEditZone),
                }
            };

            let hud_card = if !is_dragging && let Some(rect) = dm.draft_rect {
                div()
                    .id("vp-draw-hud-draft")
                    .occlude()
                    .cursor_default()
                    .max_w(px((stage_w - 24.0).clamp(240.0, 660.0)))
                    .px(px(10.))
                    .py(px(7.))
                    .rounded(px(theme::RADIUS_MD))
                    .bg(rgba(0x0e0e0ef5))
                    .border_1()
                    .border_color(badge_border)
                    .shadow_lg()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_up(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
                    .on_mouse_up(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .on_scroll(|_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .flex_none()
                            .px(px(6.))
                            .py(px(2.))
                            .rounded(px(theme::RADIUS_XS))
                            .bg(badge_bg)
                            .border_1()
                            .border_color(badge_border)
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .child(div().size(px(5.5)).rounded_full().bg(accent_dot))
                            .child(
                                div()
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(theme::TEXT_2XS))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(badge_fg)
                                    .child(badge_label),
                            ),
                    )
                    .when(show_hud_coords, |row| {
                        row.child(
                            div()
                                .flex_none()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_XS))
                                .text_color(theme::text_muted())
                                .child(format!(
                                    "{}×{} @ ({},{})",
                                    rect.width, rect.height, rect.x, rect.y
                                )),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(110.))
                            .max_w(px(200.))
                            .child(theme::styled_compact_input(&wb.draw_name_input)),
                    )
                    .child(
                        div()
                            .id("vp-draw-save")
                            .flex_none()
                            .whitespace_nowrap()
                            .h(px(30.))
                            .px(px(11.))
                            .rounded(px(theme::RADIUS_SM))
                            .bg(save_bg)
                            .border_1()
                            .border_color(badge_border)
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(theme::TEXT_XS))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(save_fg)
                            .cursor_pointer()
                            .hover(move |s| s.bg(save_hover))
                            .on_click(cx.listener(|this, _, window, cx| {
                                cx.stop_propagation();
                                this.commit_viewport_draw(window, cx);
                            }))
                            .child(if is_watcher {
                                i18n::t(lang, MsgKey::ViewportDrawUseRegion)
                            } else {
                                i18n::t(lang, MsgKey::CommonSave)
                            }),
                    )
                    .child(
                        div()
                            .id("vp-draw-redraw")
                            .flex_none()
                            .whitespace_nowrap()
                            .h(px(30.))
                            .px(px(8.))
                            .rounded(px(theme::RADIUS_SM))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(theme::TEXT_XS))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(theme::text_secondary())
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_white()))
                            .on_click(cx.listener(|this, _, window, cx| {
                                cx.stop_propagation();
                                this.reset_viewport_draw_rect(window, cx);
                            }))
                            .child(i18n::t(lang, MsgKey::ViewportDrawRedraw)),
                    )
                    .child(
                        div()
                            .id("vp-draw-cancel")
                            .flex_none()
                            .size(px(28.))
                            .rounded(px(theme::RADIUS_SM))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::bg_hover()))
                            .on_click(cx.listener(|this, _, window, cx| {
                                cx.stop_propagation();
                                this.cancel_viewport_draw(window, cx);
                            }))
                            .child(
                                Icon::new(IconName::Close)
                                    .size(px(13.))
                                    .text_color(theme::text_muted()),
                            ),
                    )
                    .into_any_element()
            } else {
                let prompt_text = if is_dragging {
                    i18n::t(lang, MsgKey::ViewportDrawPromptDragging)
                } else if is_watcher {
                    i18n::t(lang, MsgKey::ViewportDrawPromptWatcher)
                } else if is_zone {
                    i18n::t(lang, MsgKey::ViewportDrawPromptZone)
                } else {
                    i18n::t(lang, MsgKey::ViewportDrawPromptRegion)
                };
                div()
                    .id("vp-draw-hud-prompt")
                    .cursor_default()
                    .max_w_full()
                    .px(px(11.))
                    .py(px(6.))
                    .rounded(px(theme::RADIUS_MD))
                    .bg(rgba(0x0e0e0ef2))
                    .border_1()
                    .border_color(badge_border)
                    .shadow_lg()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .when(!is_dragging, |el| {
                        el.on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_mouse_up(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
                            .on_mouse_up(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    })
                    .on_scroll(|_, _, cx| cx.stop_propagation())
                    .child(div().flex_none().size(px(6.5)).rounded_full().bg(accent_dot))
                    .child(
                        div()
                            .flex_none()
                            .font_family(theme::MONO_FONT)
                            .text_size(px(theme::TEXT_2XS))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(badge_fg)
                            .child(badge_label),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(theme::TEXT_XS))
                            .text_color(theme::text_secondary())
                            .child(prompt_text),
                    )
                    .child(
                        div()
                            .id("vp-draw-cancel-hint")
                            .flex_none()
                            .whitespace_nowrap()
                            .px(px(7.))
                            .py(px(2.))
                            .rounded(px(theme::RADIUS_SM))
                            .bg(theme::bg_pill())
                            .text_size(px(theme::TEXT_2XS))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(theme::text_secondary())
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::bg_pill_hover()).text_color(theme::text_white()))
                            .on_click(cx.listener(|this, _, window, cx| {
                                cx.stop_propagation();
                                this.cancel_viewport_draw(window, cx);
                            }))
                            .child(i18n::t(lang, MsgKey::ViewportDrawCancelEsc)),
                    )
                    .into_any_element()
            };

            let top_offset = if window.is_fullscreen() && wb.is_fullscreen_pill_shown() {
                50.
            } else {
                12.
            };
            stage.child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .when(dock_bottom, |d| d.bottom(px(52.)))
                    .when(!dock_bottom, |d| d.top(px(top_offset)))
                    .flex()
                    .justify_center()
                    .px(px(12.))
                    .child(hud_card),
            )
        })
        // ---------------- RELATIVE MOUSE LOCK HINT PILL ----------------
        .when(wb.relative_mouse_locked, |stage| {
            let esc_lbl = wb.keyboard_grab_escape_chord.label();
            stage.child(
                div()
                    .absolute()
                    .bottom(px(14.))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .max_w(px((stage_w - 24.0).max(200.0)))
                            .px(px(11.))
                            .py(px(5.))
                            .rounded(px(theme::RADIUS_MD))
                            .bg(rgba(0x0a0a0ae6))
                            .border_1()
                            .border_color(theme::signal_live_border())
                            .shadow_lg()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .flex_none()
                                    .size(px(6.))
                                    .rounded_full()
                                    .bg(theme::signal_live()),
                            )
                            .child(
                                div()
                                    .text_size(px(theme::TEXT_XS))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::text_primary())
                                    .child(i18n::t(lang, MsgKey::CommonRelMouseLocked)),
                            )
                            .child(
                                div()
                                    .text_size(px(theme::TEXT_2XS))
                                    .text_color(theme::text_dim())
                                    .child("·"),
                            )
                            .child(
                                div()
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(theme::TEXT_2XS))
                                    .text_color(theme::signal_live_text())
                                    .child(i18n::t_fmt(
                                        lang,
                                        MsgKey::CommonPressToRelease,
                                        &[("chord", esc_lbl)],
                                    )),
                            ),
                    ),
            )
        })
        // ---------------- FULLSCREEN COMPACT & REVEALABLE CONTROL STRIP (Spec v1.0 §08 & AC 10) ----------------
        .when(window.is_fullscreen(), |stage| {
            let fs_health = crate::topbar::evaluate_connection_health(
                info,
                is_connecting,
                wb.active_session_quic_loss_delta(&info.id),
                wb.resolved_language,
            );
            let fs_owner = crate::topbar::active_owner_label_for_session(wb, &info.id);
            let fs_rec = info
                .video_recording
                .as_ref()
                .filter(|r| r.recording)
                .map(|r| crate::topbar::format_recording_hms(r.duration_ms));
            let fs_sid_takeover = info.id.clone();
            let fs_sid_takeover_compact = info.id.clone();
            let fs_status_dot = if !info.connected {
                theme::chrome_status_stop()
            } else if fs_health.is_alert {
                theme::chrome_status_warning()
            } else {
                theme::chrome_status_positive()
            };

            if wb.is_fullscreen_pill_shown() {
                let grab_on = wb.keyboard_grab_enabled;
                let grab_armed = wb.is_keyboard_grab_armed(window);
                let esc_badge = wb.keyboard_grab_escape_chord.short_badge();
                let esc_full = wb.keyboard_grab_escape_chord.label();
                let status_dot = fs_status_dot;
                let pinned = wb.fullscreen_pill_pinned;
                let show_sidebar = wb.show_sidebar;
                let scale_label = match wb.scale_mode {
                    ScaleMode::Fit => i18n::t(lang, MsgKey::ChromeScaleFit),
                    ScaleMode::Fill => i18n::t(lang, MsgKey::ChromeScaleFill),
                    ScaleMode::Native => i18n::t(lang, MsgKey::ChromeScaleNative),
                };
                let multi_mon_label = (info.remote_monitors.len() > 1).then(|| {
                    let cur_num = info
                        .remote_monitors
                        .iter()
                        .position(|m| m.index == info.active_monitor_index)
                        .map(|i| i + 1)
                        .unwrap_or(1);
                    let cur_s = cur_num.to_string();
                    let tot_s = info.remote_monitors.len().to_string();
                    i18n::t_fmt(
                        lang,
                        MsgKey::ViewportFsDispProgress,
                        &[("current", cur_s.as_str()), ("total", tot_s.as_str())],
                    )
                });

                let is_draw_dragging = wb.is_viewport_draw_dragging();
                let show_esc_badge = stage_w >= 640.0;
                let pill_max_w = (stage_w - 16.0).max(240.0);

                // Non-occluding top-edge hover bridge (`pt(8.)`) eliminates the 0..8px Fitts's-Law
                // gap so parking the pointer at y = 0 keeps the pill open seamlessly, while only
                // the inner pill card carries `.occlude()`.
                stage.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .px(px(8.))
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .id("vp-fullscreen-pill-bridge")
                                .pt(px(8.))
                                .max_w_full()
                                .flex()
                                .justify_center()
                                .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                                    this.on_fullscreen_pill_hover(*hovered, cx);
                                }))
                                .child(
                                    div()
                                        .id("vp-fullscreen-pill")
                                        .max_w(px(pill_max_w))
                                        .min_w_0()
                                        .overflow_hidden()
                                        .h(px(32.))
                                        .px(px(9.))
                                        .rounded(px(theme::RADIUS_MD))
                                        .bg(rgba(0x0e0f10f2))
                                        .border_1()
                                        .border_color(theme::chrome_divider())
                                        .shadow_lg()
                                        .occlude()
                                        .cursor_default()
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation()
                                        })
                                        .on_mouse_down(MouseButton::Middle, |_, _, cx| {
                                            cx.stop_propagation()
                                        })
                                        .on_mouse_down(MouseButton::Right, |_, _, cx| {
                                            cx.stop_propagation()
                                        })
                                        .when(!is_draw_dragging, |el| {
                                            el.on_mouse_up(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation()
                                            })
                                            .on_mouse_up(MouseButton::Middle, |_, _, cx| {
                                                cx.stop_propagation()
                                            })
                                            .on_mouse_up(MouseButton::Right, |_, _, cx| {
                                                cx.stop_propagation()
                                            })
                                        })
                                        .on_scroll(|_, _, cx| cx.stop_propagation())
                                        .flex()
                                        .items_center()
                                        .gap(px(6.))
                                        // Host identity + live status dot
                                        .child(
                                            div()
                                                .flex_none()
                                                .size(px(6.5))
                                                .rounded_full()
                                                .bg(status_dot),
                                        )
                                        .child(
                                            div()
                                                .min_w_0()
                                                .max_w(px(150.))
                                                .truncate()
                                                .text_size(px(theme::TEXT_XS))
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(theme::chrome_text_primary())
                                                .child(info.host_name.clone()),
                                        )
                                        .when(fs_health.is_alert, |pill| {
                                            pill.child(
                                                div()
                                                    .flex_none()
                                                    .px(px(6.))
                                                    .py(px(1.5))
                                                    .rounded(px(theme::RADIUS_XS))
                                                    .bg(theme::chrome_status_warning_bg())
                                                    .font_family(theme::MONO_FONT)
                                                    .text_size(px(10.5))
                                                    .text_color(theme::chrome_status_warning())
                                                    .child(fs_health.compact_label.clone()),
                                            )
                                        })
                                        .when_some(fs_owner.clone(), |pill, owner| {
                                            pill.child(
                                                div()
                                                    .flex_none()
                                                    .px(px(6.))
                                                    .py(px(1.5))
                                                    .rounded(px(theme::RADIUS_XS))
                                                    .bg(theme::chrome_status_positive_bg())
                                                    .text_size(px(11.))
                                                    .text_color(theme::chrome_status_positive())
                                                    .child(owner),
                                            )
                                            .child(
                                                div()
                                                    .id("fsp-takeover")
                                                    .flex_none()
                                                    .whitespace_nowrap()
                                                    .h(px(22.))
                                                    .px(px(7.))
                                                    .rounded(px(theme::RADIUS_SM))
                                                    .bg(theme::chrome_status_stop_bg())
                                                    .border_1()
                                                    .border_color(theme::chrome_status_stop_border())
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(4.))
                                                    .text_size(px(11.))
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_color(theme::chrome_status_stop())
                                                    .cursor_pointer()
                                                    .hover(|s| s.bg(rgba(0xff928a3c)))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        cx.stop_propagation();
                                                        this.take_over_session(&fs_sid_takeover, cx);
                                                    }))
                                                    .child(i18n::t(lang, MsgKey::ChromeTakeoverEsc)),
                                            )
                                        })
                                        .when_some(fs_rec.clone(), |pill, hms| {
                                            pill.child(
                                                div()
                                                    .flex_none()
                                                    .px(px(6.))
                                                    .py(px(1.5))
                                                    .rounded(px(theme::RADIUS_XS))
                                                    .bg(theme::chrome_status_stop_bg())
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(4.))
                                                    .child(
                                                        div()
                                                            .size(px(6.))
                                                            .rounded_full()
                                                            .bg(theme::chrome_status_stop()),
                                                    )
                                                    .child(
                                                        div()
                                                            .font_family(theme::MONO_FONT)
                                                            .text_size(px(10.5))
                                                            .text_color(theme::chrome_status_stop())
                                                            .child(hms),
                                                    ),
                                            )
                                        })
                                        .child(
                                            div()
                                                .flex_none()
                                                .w(px(1.))
                                                .h(px(14.))
                                                .bg(theme::border_subtle()),
                                        )
                                        // Keyboard Grab toggle + Escape chord badge
                                        .child(
                                            div()
                                                .id("fsp-grab")
                                                .flex_none()
                                                .whitespace_nowrap()
                                                .h(px(22.))
                                                .px(px(7.))
                                                .rounded(px(theme::RADIUS_SM))
                                                .bg(if grab_armed {
                                                    theme::signal_live_bg()
                                                } else if grab_on {
                                                    theme::bg_selected()
                                                } else {
                                                    theme::bg_pill()
                                                })
                                                .border_1()
                                                .border_color(if grab_armed {
                                                    theme::signal_live_border()
                                                } else {
                                                    theme::border_subtle()
                                                })
                                                .flex()
                                                .items_center()
                                                .gap(px(5.))
                                                .cursor_pointer()
                                                .hover(|s| {
                                                    if grab_armed {
                                                        s
                                                    } else {
                                                        s.bg(theme::bg_pill_hover())
                                                    }
                                                })
                                                .tooltip(move |window, cx| {
                                                    Tooltip::new(if grab_on {
                                                        i18n::t_fmt(
                                                            lang,
                                                            MsgKey::ViewportFsGrabActiveTip,
                                                            &[("chord", esc_full)],
                                                        )
                                                    } else {
                                                        i18n::t_fmt(
                                                            lang,
                                                            MsgKey::ViewportFsGrabInactiveTip,
                                                            &[("chord", esc_full)],
                                                        )
                                                    })
                                                    .build(window, cx)
                                                })
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    cx.stop_propagation();
                                                    this.toggle_keyboard_grab(window, cx);
                                                }))
                                                .child(
                                                    Icon::new(VersyxIcon::Keyboard)
                                                        .size(px(11.5))
                                                        .text_color(if grab_armed {
                                                            theme::signal_live()
                                                        } else if grab_on {
                                                            theme::text_white()
                                                        } else {
                                                            theme::text_muted()
                                                        }),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(theme::TEXT_2XS))
                                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                                        .text_color(if grab_armed {
                                                            theme::signal_live_text()
                                                        } else if grab_on {
                                                            theme::text_white()
                                                        } else {
                                                            theme::text_secondary()
                                                        })
                                                        .child(if grab_on {
                                                            i18n::t(lang, MsgKey::CommonGrabbed)
                                                        } else {
                                                            i18n::t(lang, MsgKey::CommonGrab)
                                                        }),
                                                )
                                                .when(show_esc_badge, |btn| {
                                                    btn.child(
                                                        div()
                                                            .font_family(theme::MONO_FONT)
                                                            .text_size(px(theme::TEXT_2XS))
                                                            .text_color(theme::text_dim())
                                                            .child(esc_badge),
                                                    )
                                                }),
                                        )
                                        // Relative Mouse Lock toggle (Native hosts)
                                        .when(info.protocol == HostProtocol::Native, |row| {
                                            let rel_locked = wb.relative_mouse_locked;
                                            let rel_supported = info.relative_mouse_supported;
                                            let esc_rel = esc_full;
                                            row.child(
                                                div()
                                                    .id("fsp-rel-mouse")
                                                    .flex_none()
                                                    .whitespace_nowrap()
                                                    .h(px(22.))
                                                    .px(px(7.))
                                                    .rounded(px(theme::RADIUS_SM))
                                                    .bg(if rel_locked {
                                                        theme::signal_live_bg()
                                                    } else {
                                                        theme::bg_pill()
                                                    })
                                                    .border_1()
                                                    .border_color(if rel_locked {
                                                        theme::signal_live_border()
                                                    } else {
                                                        theme::border_subtle()
                                                    })
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(4.))
                                                    .cursor_pointer()
                                                    .hover(|s| {
                                                        if rel_locked {
                                                            s
                                                        } else {
                                                            s.bg(theme::bg_pill_hover())
                                                        }
                                                    })
                                                    .tooltip(move |window, cx| {
                                                        Tooltip::new(if !rel_supported {
                                                            i18n::t(
                                                                lang,
                                                                MsgKey::CommonRelMouseRequiresHost,
                                                            )
                                                            .into_owned()
                                                        } else if rel_locked {
                                                            i18n::t_fmt(
                                                                lang,
                                                                MsgKey::ViewportFsRelLockedTip,
                                                                &[("chord", esc_rel)],
                                                            )
                                                        } else {
                                                            i18n::t_fmt(
                                                                lang,
                                                                MsgKey::ViewportFsRelUnlockedTip,
                                                                &[("chord", esc_rel)],
                                                            )
                                                        })
                                                        .build(window, cx)
                                                    })
                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                        cx.stop_propagation();
                                                        this.toggle_relative_mouse_lock(window, cx);
                                                    }))
                                                    .child(
                                                        Icon::new(VersyxIcon::Lock)
                                                            .size(px(10.5))
                                                            .text_color(if rel_locked {
                                                                theme::signal_live()
                                                            } else if rel_supported {
                                                                theme::text_muted()
                                                            } else {
                                                                theme::text_dim()
                                                            }),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(theme::TEXT_2XS))
                                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                                            .text_color(if rel_locked {
                                                                theme::signal_live_text()
                                                            } else if rel_supported {
                                                                theme::text_secondary()
                                                            } else {
                                                                theme::text_dim()
                                                            })
                                                            .child(if rel_locked {
                                                                i18n::t(
                                                                    lang,
                                                                    MsgKey::CommonRelLocked,
                                                                )
                                                            } else {
                                                                i18n::t(
                                                                    lang,
                                                                    MsgKey::CommonRelMouse,
                                                                )
                                                            }),
                                                    ),
                                            )
                                        })
                                        // Quick Monitor cycle (only when >1 monitor)
                                        .when_some(multi_mon_label, |row, mon_lbl| {
                                            row.child(
                                                div()
                                                    .id("fsp-monitor")
                                                    .flex_none()
                                                    .whitespace_nowrap()
                                                    .h(px(22.))
                                                    .px(px(7.))
                                                    .rounded(px(theme::RADIUS_SM))
                                                    .bg(theme::bg_pill())
                                                    .border_1()
                                                    .border_color(theme::border_subtle())
                                                    .flex()
                                                    .items_center()
                                                    .font_family(theme::MONO_FONT)
                                                    .text_size(px(theme::TEXT_2XS))
                                                    .text_color(theme::text_secondary())
                                                    .cursor_pointer()
                                                    .hover(|s| {
                                                        s.bg(theme::bg_pill_hover())
                                                            .text_color(theme::text_white())
                                                    })
                                                    .tooltip(move |window, cx| {
                                                        Tooltip::new(
                                                            i18n::t(
                                                                lang,
                                                                MsgKey::ViewportFsSwitchMonitorTip,
                                                            )
                                                            .into_owned(),
                                                        )
                                                        .build(window, cx)
                                                    })
                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                        cx.stop_propagation();
                                                        this.cycle_active_monitor(window, cx);
                                                    }))
                                                    .child(mon_lbl),
                                            )
                                        })
                                        // Fit / Fill quick toggle
                                        .child(
                                            div()
                                                .id("fsp-scale")
                                                .flex_none()
                                                .whitespace_nowrap()
                                                .h(px(22.))
                                                .px(px(7.))
                                                .rounded(px(theme::RADIUS_SM))
                                                .bg(theme::bg_pill())
                                                .border_1()
                                                .border_color(theme::border_subtle())
                                                .flex()
                                                .items_center()
                                                .font_family(theme::MONO_FONT)
                                                .text_size(px(theme::TEXT_2XS))
                                                .text_color(theme::text_secondary())
                                                .cursor_pointer()
                                                .hover(|s| {
                                                    s.bg(theme::bg_pill_hover())
                                                        .text_color(theme::text_white())
                                                })
                                                .tooltip(move |window, cx| {
                                                    Tooltip::new(
                                                        i18n::t(
                                                            lang,
                                                            MsgKey::ViewportFsToggleScaleTip,
                                                        )
                                                        .into_owned(),
                                                    )
                                                    .build(window, cx)
                                                })
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    cx.stop_propagation();
                                                    this.scale_mode = match this.scale_mode {
                                                        ScaleMode::Fill => ScaleMode::Fit,
                                                        ScaleMode::Fit | ScaleMode::Native => {
                                                            ScaleMode::Fill
                                                        }
                                                    };
                                                    this.restore_viewport_focus_if_unblocked(
                                                        window, cx,
                                                    );
                                                    cx.notify();
                                                }))
                                                .child(scale_label),
                                        )
                                        // Sidebar toggle
                                        .child(
                                            div()
                                                .id("fsp-sidebar")
                                                .flex_none()
                                                .size(px(22.))
                                                .rounded(px(theme::RADIUS_SM))
                                                .bg(if show_sidebar {
                                                    theme::bg_selected()
                                                } else {
                                                    rgba(0x00000000).into()
                                                })
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .hover(|s| s.bg(theme::bg_hover()))
                                                .tooltip(move |window, cx| {
                                                    Tooltip::new(
                                                        if show_sidebar {
                                                            i18n::t(
                                                                lang,
                                                                MsgKey::ViewportFsHideSidebarTip,
                                                            )
                                                        } else {
                                                            i18n::t(
                                                                lang,
                                                                MsgKey::ViewportFsShowSidebarTip,
                                                            )
                                                        }
                                                        .into_owned(),
                                                    )
                                                    .build(window, cx)
                                                })
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    cx.stop_propagation();
                                                    this.show_sidebar = !this.show_sidebar;
                                                    if !this.show_sidebar {
                                                        this.hovered_overlay = None;
                                                        this.restore_viewport_focus_if_unblocked(
                                                            window, cx,
                                                        );
                                                    }
                                                    cx.notify();
                                                }))
                                                .child(
                                                    Icon::new(IconName::Bot)
                                                        .size(px(12.))
                                                        .text_color(if show_sidebar {
                                                            theme::text_white()
                                                        } else {
                                                            theme::text_muted()
                                                        }),
                                                ),
                                        )
                                        // Pin pill toggle
                                        .child(
                                            div()
                                                .id("fsp-pin")
                                                .flex_none()
                                                .size(px(22.))
                                                .rounded(px(theme::RADIUS_SM))
                                                .bg(if pinned {
                                                    theme::bg_selected()
                                                } else {
                                                    rgba(0x00000000).into()
                                                })
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .hover(|s| s.bg(theme::bg_hover()))
                                                .tooltip(move |window, cx| {
                                                    Tooltip::new(
                                                        if pinned {
                                                            i18n::t(
                                                                lang,
                                                                MsgKey::ViewportFsUnpinTip,
                                                            )
                                                        } else {
                                                            i18n::t(lang, MsgKey::ViewportFsPinTip)
                                                        }
                                                        .into_owned(),
                                                    )
                                                    .build(window, cx)
                                                })
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    cx.stop_propagation();
                                                    this.toggle_fullscreen_pill_pinned(window, cx);
                                                }))
                                                .child(
                                                    Icon::new(if pinned {
                                                        VersyxIcon::Pin
                                                    } else {
                                                        VersyxIcon::PinOff
                                                    })
                                                    .size(px(11.5))
                                                    .text_color(if pinned {
                                                        theme::text_white()
                                                    } else {
                                                        theme::text_muted()
                                                    }),
                                                ),
                                        )
                                        // Exit Fullscreen
                                        .child(
                                            div()
                                                .id("fsp-exit")
                                                .flex_none()
                                                .whitespace_nowrap()
                                                .h(px(22.))
                                                .px(px(7.))
                                                .rounded(px(theme::RADIUS_SM))
                                                .bg(theme::bg_pill())
                                                .border_1()
                                                .border_color(theme::border_subtle())
                                                .flex()
                                                .items_center()
                                                .gap(px(4.))
                                                .text_size(px(theme::TEXT_2XS))
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(theme::text_secondary())
                                                .cursor_pointer()
                                                .hover(|s| {
                                                    s.bg(theme::bg_pill_hover())
                                                        .text_color(theme::text_white())
                                                })
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    cx.stop_propagation();
                                                    this.toggle_fullscreen_mode(window, cx);
                                                }))
                                                .child(Icon::new(IconName::Minimize).size(px(11.)))
                                                .child(i18n::t(lang, MsgKey::CommonExit)),
                                        ),
                                ),
                        ),
                )
            } else if wb.is_relative_mouse_effectively_locked() {
                stage
            } else {
                // Compact persistent top-center status strip visible WITHOUT hover (Spec v1.0 §08 & AC 10):
                // keeps Host, Connection Warning, Agent Owner + Take over, Recording, and Exit (F11)
                // always visible without pointer hover while hovering reveals the full expanded strip.
                stage.child(
                    div()
                        .absolute()
                        .top(px(4.))
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .id("vp-fullscreen-compact-strip")
                                .max_w(px((stage_w - 16.0).max(240.0)))
                                .min_w_0()
                                .overflow_hidden()
                                .occlude()
                                .h(px(24.))
                                .px(px(8.))
                                .rounded(px(theme::RADIUS_MD))
                                .bg(rgba(0x0e0f10d9))
                                .border_1()
                                .border_color(theme::chrome_divider())
                                .shadow_md()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                                    if *hovered {
                                        this.on_fullscreen_pill_hotzone_hover(cx);
                                    }
                                }))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                                .child(
                                    div()
                                        .flex_none()
                                        .size(px(6.))
                                        .rounded_full()
                                        .bg(fs_status_dot),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .max_w(px(136.))
                                        .truncate()
                                        .text_size(px(11.))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(theme::chrome_text_primary())
                                        .child(info.host_name.clone()),
                                )
                                .when(fs_health.is_alert, |strip| {
                                    strip.child(
                                        div()
                                            .flex_none()
                                            .whitespace_nowrap()
                                            .font_family(theme::MONO_FONT)
                                            .text_size(px(10.5))
                                            .text_color(theme::chrome_status_warning())
                                            .child(fs_health.compact_label.clone()),
                                    )
                                })
                                .when_some(fs_owner, |strip, owner| {
                                    strip
                                        .child(
                                            div()
                                                .flex_none()
                                                .whitespace_nowrap()
                                                .text_size(px(11.))
                                                .text_color(theme::chrome_status_positive())
                                                .child(owner),
                                        )
                                        .child(
                                            div()
                                                .id("fsp-compact-takeover")
                                                .flex_none()
                                                .whitespace_nowrap()
                                                .px(px(6.))
                                                .py(px(1.))
                                                .rounded(px(theme::RADIUS_XS))
                                                .bg(theme::chrome_status_stop_bg())
                                                .text_size(px(10.5))
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(theme::chrome_status_stop())
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    this.take_over_session(
                                                        &fs_sid_takeover_compact,
                                                        cx,
                                                    );
                                                }))
                                                .child(i18n::t(lang, MsgKey::ChromeTakeoverEsc)),
                                        )
                                })
                                .when_some(fs_rec, |strip, hms| {
                                    strip.child(
                                        div()
                                            .flex_none()
                                            .whitespace_nowrap()
                                            .flex()
                                            .items_center()
                                            .gap(px(4.))
                                            .child(
                                                div()
                                                    .flex_none()
                                                    .size(px(5.5))
                                                    .rounded_full()
                                                    .bg(theme::chrome_status_stop()),
                                            )
                                            .child(
                                                div()
                                                    .font_family(theme::MONO_FONT)
                                                    .text_size(px(10.5))
                                                    .text_color(theme::chrome_status_stop())
                                                    .child(hms),
                                            ),
                                    )
                                })
                                .child(
                                    div()
                                        .id("fsp-compact-exit")
                                        .flex_none()
                                        .whitespace_nowrap()
                                        .px(px(5.))
                                        .py(px(1.))
                                        .rounded(px(theme::RADIUS_XS))
                                        .text_size(px(10.5))
                                        .text_color(theme::chrome_text_secondary())
                                        .cursor_pointer()
                                        .hover(|s| {
                                            s.bg(theme::chrome_hover_bg())
                                                .text_color(theme::chrome_text_primary())
                                        })
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            cx.stop_propagation();
                                            this.toggle_fullscreen_mode(window, cx);
                                        }))
                                        .child(i18n::t(lang, MsgKey::ViewportFsExitF11)),
                                ),
                        ),
                )
            }
        })
        // ---------------- FLOATING ANNOTATION TOOLBAR (TOP-CENTER) ----------------
        .when_some(wb.annotation_mode, |stage, active_tool| {
            let cur_color = wb.annotation_color_rgb;
            let top_px = if window.is_fullscreen() && wb.is_fullscreen_pill_shown() {
                54.0
            } else {
                12.0
            };
            stage.child(
                div()
                    .absolute()
                    .top(px(top_px))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .id("vp-annotation-toolbar")
                            .occlude()
                            .cursor_default()
                            .px(px(8.))
                            .py(px(5.))
                            .rounded(px(theme::RADIUS_MD))
                            .bg(rgba(0x0e0e0ef4))
                            .border_1()
                            .border_color(theme::amber_border())
                            .shadow_lg()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                                if *hovered {
                                    this.update_remote_cursor_local_pos(None, cx);
                                }
                            }))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
                            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                            .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_mouse_up(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
                            .on_mouse_up(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                            .on_scroll(|_, _, cx| cx.stop_propagation())
                            .child(
                                div()
                                    .id("vp-annot-tool-laser")
                                    .flex_none()
                                    .whitespace_nowrap()
                                    .h(px(24.))
                                    .px(px(8.))
                                    .rounded(px(theme::RADIUS_XS))
                                    .bg(if active_tool == AnnotationToolMode::Laser {
                                        theme::amber_bg()
                                    } else {
                                        rgba(0x00000000).into()
                                    })
                                    .border_1()
                                    .border_color(if active_tool == AnnotationToolMode::Laser {
                                        theme::amber_border()
                                    } else {
                                        rgba(0x00000000).into()
                                    })
                                    .flex()
                                    .items_center()
                                    .cursor_pointer()
                                    .text_size(px(theme::TEXT_XS))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(if active_tool == AnnotationToolMode::Laser {
                                        theme::amber_200()
                                    } else {
                                        theme::text_secondary()
                                    })
                                    .hover(|s| {
                                        s.bg(theme::bg_hover()).text_color(theme::text_white())
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.set_annotation_tool(AnnotationToolMode::Laser, cx);
                                    }))
                                    .child(i18n::t(lang, MsgKey::ViewportAnnotLaser)),
                            )
                            .child(
                                div()
                                    .id("vp-annot-tool-draw")
                                    .flex_none()
                                    .whitespace_nowrap()
                                    .h(px(24.))
                                    .px(px(8.))
                                    .rounded(px(theme::RADIUS_XS))
                                    .bg(if active_tool == AnnotationToolMode::Draw {
                                        theme::amber_bg()
                                    } else {
                                        rgba(0x00000000).into()
                                    })
                                    .border_1()
                                    .border_color(if active_tool == AnnotationToolMode::Draw {
                                        theme::amber_border()
                                    } else {
                                        rgba(0x00000000).into()
                                    })
                                    .flex()
                                    .items_center()
                                    .cursor_pointer()
                                    .text_size(px(theme::TEXT_XS))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(if active_tool == AnnotationToolMode::Draw {
                                        theme::amber_200()
                                    } else {
                                        theme::text_secondary()
                                    })
                                    .hover(|s| {
                                        s.bg(theme::bg_hover()).text_color(theme::text_white())
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.set_annotation_tool(AnnotationToolMode::Draw, cx);
                                    }))
                                    .child(i18n::t(lang, MsgKey::ViewportAnnotDraw)),
                            )
                            .child(div().w(px(1.)).h(px(14.)).bg(theme::border_hairline()))
                            .children(ANNOTATION_COLOR_PRESETS.iter().enumerate().map(
                                |(idx, &(rgb, label))| {
                                    let selected = cur_color == rgb;
                                    let color_name: std::borrow::Cow<'static, str> = match label {
                                        "Red" => i18n::t(lang, MsgKey::ColorRed),
                                        "Amber" => i18n::t(lang, MsgKey::ViewportAnnotColorAmber),
                                        "Sky" => i18n::t(lang, MsgKey::ViewportAnnotColorSky),
                                        "Green" => i18n::t(lang, MsgKey::ColorGreen),
                                        other => std::borrow::Cow::Borrowed(other),
                                    };
                                    let tip: SharedString = i18n::t_fmt(
                                        lang,
                                        MsgKey::ViewportAnnotColorTip,
                                        &[("color", color_name.as_ref())],
                                    )
                                    .into();
                                    div()
                                        .id(("vp-annot-color", idx))
                                        .size(px(20.))
                                        .rounded_full()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .border_1()
                                        .border_color(if selected {
                                            theme::text_white()
                                        } else {
                                            rgba(0x00000000).into()
                                        })
                                        .cursor_pointer()
                                        .tooltip(move |window, cx| {
                                            Tooltip::new(tip.clone()).build(window, cx)
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.set_annotation_color(rgb, cx);
                                        }))
                                        .child(
                                            div()
                                                .size(px(12.))
                                                .rounded_full()
                                                .bg(rgba((rgb << 8) | 0xFF)),
                                        )
                                },
                            ))
                            .child(div().w(px(1.)).h(px(14.)).bg(theme::border_hairline()))
                            .child(
                                div()
                                    .id("vp-annot-clear")
                                    .flex_none()
                                    .whitespace_nowrap()
                                    .h(px(24.))
                                    .px(px(8.))
                                    .rounded(px(theme::RADIUS_XS))
                                    .bg(theme::bg_pill())
                                    .flex()
                                    .items_center()
                                    .cursor_pointer()
                                    .text_size(px(theme::TEXT_XS))
                                    .text_color(theme::text_secondary())
                                    .hover(|s| {
                                        s.bg(theme::bg_pill_hover())
                                            .text_color(theme::text_white())
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.clear_annotations(cx);
                                    }))
                                    .child(i18n::t(lang, MsgKey::CommonClear)),
                            )
                            .child(
                                div()
                                    .id("vp-annot-done")
                                    .flex_none()
                                    .whitespace_nowrap()
                                    .h(px(24.))
                                    .px(px(8.))
                                    .rounded(px(theme::RADIUS_XS))
                                    .bg(theme::bg_selected())
                                    .border_1()
                                    .border_color(theme::border_strong())
                                    .flex()
                                    .items_center()
                                    .cursor_pointer()
                                    .text_size(px(theme::TEXT_XS))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::text_white())
                                    .hover(|s| s.bg(theme::bg_white_06()))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.exit_annotation_mode(window, cx);
                                    }))
                                    .child(i18n::t(lang, MsgKey::ViewportAnnotDoneEsc)),
                            ),
                    ),
            )
        })
        // ---------------- OCCLUDED HOST ↔ CLIENT SUPPORT CHAT PANEL (BOTTOM-RIGHT) ----------------
        .when(
            wb.support_chat_open
                && info.protocol == HostProtocol::Native
                && info.connected
                && info.support_chat_supported,
            |stage| {
                let msgs = wb
                    .support_chat_messages
                    .get(&info.id)
                    .cloned()
                    .unwrap_or_default();
                let chat_allowed = info.support_chat_allowed;
                let host_label = info.host_name.clone();
                let (drawer_w, drawer_h, chat_bottom) =
                    crate::shell_drawer::support_chat_drawer_layout(
                        stage_w,
                        stage_h,
                        wb.shell_drawer_open && info.protocol == HostProtocol::Native,
                        wb.shell_drawer_expanded,
                    );
                stage.child(
                    div()
                        .id("vp-support-chat-drawer")
                        .occlude()
                        .cursor_default()
                        .track_focus(&wb.support_chat_focus)
                        .absolute()
                        .bottom(px(chat_bottom))
                        .right(px(14.))
                        .w(px(drawer_w))
                        .h(px(drawer_h))
                        .rounded(px(theme::RADIUS_MD))
                        .bg(rgba(0x0e0e0ef7))
                        .border_1()
                        .border_color(theme::border_hairline())
                        .shadow_lg()
                        .flex()
                        .flex_col()
                        .overflow_hidden()
                        .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                            if *hovered {
                                this.update_remote_cursor_local_pos(None, cx);
                            }
                        }))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                // Only block propagation during interactive Draw Mode so normal
                                // drags inside Host Chat messages bubble to `Root`'s text selection.
                                if this.viewport_draw.is_some() {
                                    cx.stop_propagation();
                                }
                            }),
                        )
                        .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
                        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                        .on_mouse_up(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                if this.viewport_draw.is_some() {
                                    cx.stop_propagation();
                                }
                            }),
                        )
                        .on_mouse_up(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
                        .on_mouse_up(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                        .on_scroll(|_, _, cx| cx.stop_propagation())
                        .on_action(|_: &ViewportTab, _, cx| cx.stop_propagation())
                        .on_action(|_: &ViewportShiftTab, _, cx| cx.stop_propagation())
                        // Header
                        .child(
                            div()
                                .flex_none()
                                .w_full()
                                .px(px(12.))
                                .py(px(8.))
                                .border_b_1()
                                .border_color(theme::border_subtle())
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .child(
                                            div()
                                                .w_full()
                                                .truncate()
                                                .text_size(px(theme::TEXT_SM))
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(theme::text_white())
                                                .child(i18n::t_fmt(
                                                    lang,
                                                    MsgKey::ViewportChatTitle,
                                                    &[("host", host_label.as_str())],
                                                )),
                                        )
                                        .child(
                                            div()
                                                .w_full()
                                                .truncate()
                                                .text_size(px(theme::TEXT_2XS))
                                                .text_color(theme::text_dim())
                                                .child(if chat_allowed {
                                                    i18n::t(
                                                        lang,
                                                        MsgKey::ViewportChatSubtitleAllowed,
                                                    )
                                                } else {
                                                    i18n::t(
                                                        lang,
                                                        MsgKey::ViewportChatSubtitleDisabled,
                                                    )
                                                }),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("vp-support-chat-close")
                                        .flex_none()
                                        .size(px(22.))
                                        .rounded(px(theme::RADIUS_XS))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .text_color(theme::text_muted())
                                        .hover(|s| {
                                            s.bg(theme::bg_hover())
                                                .text_color(theme::text_white())
                                        })
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            GlobalState::suppress_text_selection(cx);
                                        })
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.toggle_support_chat(window, cx);
                                        }))
                                        .child(Icon::new(IconName::Close).size(px(12.))),
                                ),
                        )
                        // Scrollable message list (.flex().flex_col().overflow_hidden() wrapper!)
                        .child(
                            div()
                                .flex_1()
                                .min_h(px(0.))
                                .w_full()
                                .flex()
                                .flex_col()
                                .overflow_hidden()
                                .relative()
                                .child(
                                    div()
                                        .id("vp-support-chat-scroll")
                                        .size_full()
                                        .overflow_y_scroll()
                                        .track_scroll(&wb.support_chat_scroll)
                                        .child(if msgs.is_empty() {
                                            div()
                                                .w_full()
                                                .px(px(16.))
                                                .py(px(36.))
                                                .flex()
                                                .flex_col()
                                                .items_center()
                                                .gap(px(4.))
                                                .child(
                                                    div()
                                                        .text_size(px(theme::TEXT_XS))
                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                        .text_color(theme::text_secondary())
                                                        .child(i18n::t(
                                                            lang,
                                                            MsgKey::ViewportChatEmptyTitle,
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .text_center()
                                                        .text_size(px(theme::TEXT_2XS))
                                                        .text_color(theme::text_dim())
                                                        .child(i18n::t(
                                                            lang,
                                                            MsgKey::ViewportChatEmptyHint,
                                                        )),
                                                )
                                                .into_any_element()
                                        } else {
                                            div()
                                                .w_full()
                                                .p(px(10.))
                                                .flex()
                                                .flex_col()
                                                .gap(px(6.))
                                                .children(msgs.into_iter().enumerate().map(|(mix, m)| {
                                                    let is_own_client = m.sender
                                                        == SupportChatSender::Client
                                                        && m.client_msg_id
                                                            .as_deref()
                                                            .is_some_and(|cid| {
                                                                wb.own_support_chat_msg_ids
                                                                    .contains(cid)
                                                            });
                                                    let is_other_client = m.sender
                                                        == SupportChatSender::Client
                                                        && !is_own_client;
                                                    let is_system =
                                                        m.sender == SupportChatSender::System;
                                                    let msg_key = {
                                                        use std::hash::{Hash as _, Hasher as _};
                                                        let mut h = std::collections::hash_map::DefaultHasher::new();
                                                        info.id.hash(&mut h);
                                                        m.id.hash(&mut h);
                                                        m.timestamp_ms.hash(&mut h);
                                                        m.client_msg_id.hash(&mut h);
                                                        if m.id == 0 && m.client_msg_id.is_none() {
                                                            mix.hash(&mut h);
                                                        }
                                                        h.finish() as usize
                                                    };
                                                    let time_str =
                                                        chrono::DateTime::from_timestamp_millis(
                                                            m.timestamp_ms,
                                                        )
                                                        .map(|dt| {
                                                            i18n::format_time_hm(
                                                                lang.locale,
                                                                dt.with_timezone(&chrono::Local)
                                                                    .time(),
                                                            )
                                                        })
                                                        .unwrap_or_default();
                                                    div()
                                                        .w_full()
                                                        .flex()
                                                        .flex_col()
                                                        .when(is_own_client, |d| d.items_end())
                                                        .when(!is_own_client, |d| d.items_start())
                                                        .child(
                                                            div()
                                                                .max_w(px((drawer_w - 70.0).max(160.0)))
                                                                .px(px(9.))
                                                                .py(px(6.))
                                                                .rounded(px(theme::RADIUS_SM))
                                                                .bg(if is_system {
                                                                    theme::amber_bg()
                                                                } else if is_own_client {
                                                                    theme::bg_selected()
                                                                } else {
                                                                    theme::bg_elevated()
                                                                })
                                                                .border_1()
                                                                .border_color(if is_system {
                                                                    theme::amber_border()
                                                                } else if is_own_client {
                                                                    theme::border_strong()
                                                                } else {
                                                                    theme::border_subtle()
                                                                })
                                                                .flex()
                                                                .flex_col()
                                                                .gap(px(2.))
                                                                .child(
                                                                    div()
                                                                        .w_full()
                                                                        .flex()
                                                                        .items_center()
                                                                        .justify_between()
                                                                        .gap(px(8.))
                                                                        .child(
                                                                            div()
                                                                                .flex_1()
                                                                                .min_w_0()
                                                                                .truncate()
                                                                                .text_size(px(
                                                                                    theme::TEXT_2XS,
                                                                                ))
                                                                                .font_weight(
                                                                                    gpui::FontWeight::SEMIBOLD,
                                                                                )
                                                                                .text_color(
                                                                                    if is_system {
                                                                                        theme::amber_200()
                                                                                    } else if is_own_client || is_other_client {
                                                                                        theme::sky_300()
                                                                                    } else {
                                                                                        theme::amber_300()
                                                                                    },
                                                                                )
                                                                                .child(
                                                                                    if is_system {
                                                                                        i18n::t(
                                                                                            lang,
                                                                                            MsgKey::ViewportChatHostNotice,
                                                                                        )
                                                                                        .into_owned()
                                                                                    } else if is_own_client {
                                                                                        i18n::t(
                                                                                            lang,
                                                                                            MsgKey::ViewportChatYou,
                                                                                        )
                                                                                        .into_owned()
                                                                                    } else {
                                                                                        m.sender_name
                                                                                    },
                                                                                ),
                                                                        )
                                                                        .when(
                                                                            !time_str.is_empty(),
                                                                            |r| {
                                                                                r.child(
                                                                                    div()
                                                                                        .flex_none()
                                                                                        .font_family(
                                                                                            theme::MONO_FONT,
                                                                                        )
                                                                                        .text_size(
                                                                                            px(9.5),
                                                                                        )
                                                                                        .text_color(
                                                                                            theme::text_dim(),
                                                                                        )
                                                                                        .child(
                                                                                            time_str,
                                                                                        ),
                                                                                )
                                                                            },
                                                                        ),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .w_full()
                                                                        .min_w_0()
                                                                        .cursor_text()
                                                                        .child(
                                                                            Label::new(m.text)
                                                                                .id((
                                                                                    "vp-sc-msg",
                                                                                    msg_key,
                                                                                ))
                                                                                .selectable(true)
                                                                                .w_full()
                                                                                .min_w_0()
                                                                                .text_size(px(
                                                                                    theme::TEXT_XS,
                                                                                ))
                                                                                .text_color(
                                                                                    theme::text_primary(),
                                                                                ),
                                                                        ),
                                                                ),
                                                        )
                                                }))
                                                .into_any_element()
                                        })
                                        .contain_text_selection("vp-support-chat-messages"),
                                )
                                .vertical_scrollbar(&wb.support_chat_scroll),
                        )
                        // Composer footer
                        .child(
                            div()
                                .flex_none()
                                .w_full()
                                .p(px(8.))
                                .border_t_1()
                                .border_color(theme::border_subtle())
                                .bg(theme::bg_topbar())
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .child(
                                            <Input as gpui::Styled>::h(
                                                Input::new(&wb.support_chat_input)
                                                    .disabled(!chat_allowed),
                                                px(28.),
                                            )
                                            .min_w_0()
                                            .px(px(7.))
                                            .py(px(3.))
                                            .rounded(px(theme::RADIUS_SM))
                                            .bg(theme::bg_input())
                                            .overflow_hidden()
                                            .text_size(px(theme::TEXT_XS))
                                            .text_color(theme::text_primary()),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("vp-support-chat-send")
                                        .flex_none()
                                        .whitespace_nowrap()
                                        .h(px(28.))
                                        .px(px(10.))
                                        .rounded(px(theme::RADIUS_SM))
                                        .bg(if chat_allowed {
                                            theme::bg_selected()
                                        } else {
                                            theme::bg_card()
                                        })
                                        .border_1()
                                        .border_color(if chat_allowed {
                                            theme::border_strong()
                                        } else {
                                            theme::border_subtle()
                                        })
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_size(px(theme::TEXT_XS))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(if chat_allowed {
                                            theme::text_white()
                                        } else {
                                            theme::text_dim()
                                        })
                                        .when(chat_allowed, |btn| {
                                            btn.cursor_pointer()
                                                .hover(|s| s.bg(theme::bg_white_06()))
                                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                    GlobalState::suppress_text_selection(cx);
                                                })
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.send_support_chat_message(window, cx);
                                                }))
                                        })
                                        .child(i18n::t(lang, MsgKey::CommonSend)),
                                ),
                        ),
                )
            },
        )
        // ---------------- OCCLUDED CONPTY INTEGRATED REMOTE SHELL DRAWER (BOTTOM) ----------------
        .when_some(
            crate::shell_drawer::render_shell_drawer(wb, info, stage_h, window, cx),
            |stage, drawer| stage.child(drawer),
        )
}

/// Renders 2..=4 remote displays simultaneously in Side-by-Side (2 displays) or 2×2 grid (3–4
/// displays) layout, with isolated `DesktopFrameView` entities per monitor and atomic per-monitor
/// mouse/wheel dispatch (`0x2C MonitorMouseEvent`).
fn render_side_by_side_stage(
    wb: &VersyxDeskWorkbench,
    info: &SessionInfo,
    ghost_preview: Option<&GhostActionPreview>,
    stage_w: f32,
    stage_h: f32,
    _window: &mut Window,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> AnyElement {
    let lang = wb.resolved_language;
    let monitors: Vec<MonitorInfo> = wb
        .side_by_side_monitors
        .iter()
        .filter_map(|&idx| info.remote_monitors.iter().find(|m| m.index == idx).cloned())
        .collect();
    if monitors.len() < 2 {
        return div().size_full().into_any_element();
    }

    let pad = 12.0_f32;
    let gap = 10.0_f32;
    let bar_h = 26.0_f32;
    let tile_hdr_h = 26.0_f32;
    let cols = 2usize;
    let rows = monitors.len().div_ceil(cols);
    let avail_w = (stage_w - pad * 2.0 - gap * (cols.saturating_sub(1) as f32)).max(160.0);
    let avail_h = (stage_h - bar_h - pad * 2.0 - gap * (rows.saturating_sub(1) as f32)).max(120.0);
    let cell_w = (avail_w / cols as f32).max(120.0);
    let cell_h = (avail_h / rows as f32).max(90.0);
    let canvas_avail_h = (cell_h - tile_hdr_h - 4.0).max(60.0);
    let canvas_avail_w = (cell_w - 4.0).max(80.0);

    let is_annotating = wb.annotation_mode.is_some();
    let apply_cursor = !is_annotating && wb.should_apply_remote_cursor(info);
    // Side-by-Side does not mount the single-monitor `RemoteCursorView` bitmap overlay, so
    // fall back to `Arrow` whenever the remote PC is showing a custom bitmap cursor (avoiding
    // hiding the local OS pointer with no replacement bitmap!).
    let canvas_cursor = if is_annotating {
        gpui::CursorStyle::Crosshair
    } else if apply_cursor && !wb.remote_cursor_has_custom_image {
        wb.remote_cursor_style
    } else {
        gpui::CursorStyle::Arrow
    };

    let session_live_runs_sbs: Vec<&AgentRunState> = wb
        .active_runs
        .iter()
        .filter(|r| r.session_id == info.id && r.status.is_live())
        .collect();
    let render_tile = |mon: MonitorInfo, cx: &mut Context<VersyxDeskWorkbench>| {
        let mon_idx = mon.index;
        let rw = mon.width.max(1);
        let rh = mon.height.max(1);
        let is_primary = mon_idx == info.active_monitor_index;
        let is_popped = wb
            .open_monitor_windows
            .contains_key(&(info.id.clone(), mon_idx));
        let is_hovered_mon = wb.hovered_monitor_index == Some(mon_idx);

        let scale = (canvas_avail_w / rw as f32)
            .min(canvas_avail_h / rh as f32)
            .max(0.05);
        let draw_w = (rw as f32 * scale).floor().max(64.0);
        let draw_h = (rh as f32 * scale).floor().max(48.0);

        let frame_entity = if is_primary {
            Some(wb.desktop_frame_view.clone())
        } else {
            wb.secondary_frame_views.get(&mon_idx).cloned()
        };
        let annot_entity = if is_primary {
            wb.primary_annotation_ctx.set((
                !info.annotations_captured_in_video,
                mon_idx,
                rw,
                rh,
            ));
            Some(wb.primary_annotation_view.clone())
        } else {
            wb.secondary_annotation_views.get(&mon_idx).map(|(av, ctx)| {
                ctx.set((!info.annotations_captured_in_video, mon_idx, rw, rh));
                av.clone()
            })
        };
        let bounds_cell = if is_primary {
            wb.viewport_canvas_bounds.clone()
        } else {
            wb.secondary_canvas_bounds
                .get(&mon_idx)
                .cloned()
                .unwrap_or_else(|| std::rc::Rc::new(std::cell::Cell::new(None)))
        };

        let cb_measure = bounds_cell.clone();
        let cb_move = bounds_cell.clone();
        let cb_down_l = bounds_cell.clone();
        let cb_down_m = bounds_cell.clone();
        let cb_down_r = bounds_cell.clone();
        let cb_up_l = bounds_cell.clone();
        let cb_up_m = bounds_cell.clone();
        let cb_up_r = bounds_cell.clone();
        let cb_scroll = bounds_cell.clone();
        let cb_pinch = bounds_cell;
        let pen_handle_sbs = wb.pen_input_handle();
        let pen_hwnd_sbs = wb.window_hwnd;
        let pen_clip_sbs = wb.viewport_bounds.clone();
        let pen_pill_excl_sbs = wb.viewport_pen_exclusion_rects();

        div()
            .id(("sbs-tile", mon_idx as usize))
            .flex_none()
            .w(px(draw_w + 2.0))
            .rounded(px(theme::RADIUS_MD))
            .bg(theme::bg_topbar())
            .border_1()
            .border_color(if is_hovered_mon {
                theme::border_strong()
            } else {
                theme::border_hairline()
            })
            .overflow_hidden()
            .flex()
            .flex_col()
            // Compact 26px tile header strip
            .child(
                div()
                    .flex_none()
                    .h(px(tile_hdr_h))
                    .w_full()
                    .px(px(8.))
                    .bg(theme::bg_card())
                    .border_b_1()
                    .border_color(theme::border_subtle())
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(div().flex_none().size(px(6.)).rounded_full().bg(
                                if is_primary {
                                    theme::signal_live()
                                } else {
                                    theme::text_muted()
                                },
                            ))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(theme::TEXT_2XS))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::text_primary())
                                    .child({
                                        let n_s = (mon_idx + 1).to_string();
                                        let w_s = rw.to_string();
                                        let h_s = rh.to_string();
                                        i18n::t_fmt(
                                            lang,
                                            MsgKey::CommonDisplayNumRes,
                                            &[
                                                ("num", n_s.as_str()),
                                                ("width", w_s.as_str()),
                                                ("height", h_s.as_str()),
                                            ],
                                        )
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .child(
                                div()
                                    .id(("sbs-focus", mon_idx as usize))
                                    .px(px(6.))
                                    .py(px(1.5))
                                    .rounded(px(theme::RADIUS_XS))
                                    .bg(theme::bg_pill())
                                    .text_size(px(theme::TEXT_2XS))
                                    .text_color(theme::text_secondary())
                                    .cursor_pointer()
                                    .hover(|s| {
                                        s.bg(theme::bg_pill_hover()).text_color(theme::text_white())
                                    })
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation()
                                    })
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        cx.stop_propagation();
                                        this.focus_single_monitor(mon_idx, window, cx);
                                    }))
                                    .child(i18n::t(lang, MsgKey::ViewportSbsFocus)),
                            )
                            .child(
                                div()
                                    .id(("sbs-popout", mon_idx as usize))
                                    .size(px(19.))
                                    .rounded(px(theme::RADIUS_XS))
                                    .bg(if is_popped {
                                        theme::bg_selected()
                                    } else {
                                        theme::bg_pill()
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_color(if is_popped {
                                        theme::signal_live()
                                    } else {
                                        theme::text_secondary()
                                    })
                                    .cursor_pointer()
                                    .hover(|s| {
                                        s.bg(theme::bg_pill_hover()).text_color(theme::text_white())
                                    })
                                    .tooltip(move |window, cx| {
                                        Tooltip::new(
                                            if is_popped {
                                                i18n::t(lang, MsgKey::ViewportSbsFocusPopoutTip)
                                            } else {
                                                i18n::t(lang, MsgKey::ViewportSbsPopoutTip)
                                            }
                                            .into_owned(),
                                        )
                                        .build(window, cx)
                                    })
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation()
                                    })
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        cx.stop_propagation();
                                        this.open_or_focus_monitor_window(mon_idx, window, cx);
                                    }))
                                    .child(Icon::new(IconName::ExternalLink).size(px(10.))),
                            ),
                    ),
            )
            // Live remote canvas for this monitor
            .child(
                div()
                    .id(("sbs-canvas", mon_idx as usize))
                    .relative()
                    .flex_none()
                    .w(px(draw_w))
                    .h(px(draw_h))
                    .bg(rgba(0x000000ff))
                    .overflow_hidden()
                    .cursor(canvas_cursor)
                    .child(
                        canvas(
                            move |bounds, window, _| {
                                cb_measure.set(Some(bounds));
                                pen_handle_sbs.update_target_bounds(
                                    pen_hwnd_sbs,
                                    mon_idx,
                                    bounds,
                                    pen_clip_sbs.get(),
                                    pen_pill_excl_sbs,
                                    rw,
                                    rh,
                                    window.scale_factor(),
                                );
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
                    .when_some(frame_entity, |box_div, fv| {
                        box_div.child(div().absolute().inset_0().child(fv))
                    })
                    .when_some(annot_entity, |box_div, av| {
                        box_div.child(div().absolute().inset_0().child(av))
                    })
                    .when(is_primary, |box_div| {
                        box_div
                            .when_some(
                                render_agent_workspace_overlays(
                                    &session_live_runs_sbs,
                                    &wb.session_windows_cache,
                                    rw,
                                    rh,
                                    draw_w,
                                    draw_h,
                                    lang,
                                ),
                                |b, ws| b.child(ws),
                            )
                            .when_some(
                                ghost_preview.and_then(|preview| {
                                    render_ghost_spatial_overlay(
                                        preview, rw, rh, draw_w, draw_h, lang,
                                    )
                                }),
                                |b, spatial| b.child(spatial),
                            )
                            .when_some(
                                render_multi_agent_cursor_overlays(
                                    &wb.agent_cursors,
                                    ghost_preview,
                                    rw,
                                    rh,
                                    draw_w,
                                    draw_h,
                                ),
                                |b, cursors| b.child(cursors),
                            )
                    })
                    .on_mouse_move(cx.listener(move |this, evt: &MouseMoveEvent, _, cx| {
                        if this.relative_mouse_locked {
                            cx.stop_propagation();
                            return;
                        }
                        let Some(cb) = cb_move.get() else {
                            return;
                        };
                        if this.annotation_mode.is_some() {
                            if let Some((rx, ry)) =
                                map_canvas_point_to_remote(evt.position, cb, rw, rh)
                            {
                                this.update_hover_coords_throttled(rx, ry, cx);
                                this.handle_annotation_pointer_move(mon_idx, rx, ry, cx);
                            }
                            cx.stop_propagation();
                            return;
                        }
                        if let Some((rx, ry)) = map_canvas_point_to_remote(evt.position, cb, rw, rh)
                        {
                            this.handle_side_by_side_mouse_move(mon_idx, rx, ry, cx);
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, evt: &MouseDownEvent, window, cx| {
                            if this.relative_mouse_locked {
                                cx.stop_propagation();
                                return;
                            }
                            if this.annotation_mode.is_some() {
                                if let Some(cb) = cb_down_l.get()
                                    && let Some((rx, ry)) =
                                        map_canvas_point_to_remote(evt.position, cb, rw, rh)
                                {
                                    this.handle_annotation_pointer_down(mon_idx, rx, ry, cx);
                                }
                                cx.stop_propagation();
                                return;
                            }
                            this.focus_viewport(window, cx);
                            this.hovered_monitor_index = Some(mon_idx);
                            this.pressed_mouse_mask |=
                                VersyxDeskWorkbench::mouse_button_bit(MouseButton::Left);
                            if let Some(cb) = cb_down_l.get()
                                && let Some((rx, ry)) =
                                    map_canvas_point_to_remote(evt.position, cb, rw, rh)
                            {
                                this.update_hover_coords_now(rx, ry, cx);
                                if let Some(ref s) = this.active_session {
                                    s.send_human_mouse_on_monitor(
                                        mon_idx,
                                        rx,
                                        ry,
                                        i32::from(this.pressed_mouse_mask),
                                    );
                                    if is_primary {
                                        this.record_human_mouse_down(
                                            rx,
                                            ry,
                                            CoreMouseButton::Left,
                                            window,
                                            cx,
                                        );
                                    } else {
                                        this.record_secondary_monitor_click();
                                    }
                                }
                            }
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Middle,
                        cx.listener(move |this, evt: &MouseDownEvent, window, cx| {
                            if this.relative_mouse_locked || this.annotation_mode.is_some() {
                                cx.stop_propagation();
                                return;
                            }
                            this.focus_viewport(window, cx);
                            this.hovered_monitor_index = Some(mon_idx);
                            this.pressed_mouse_mask |=
                                VersyxDeskWorkbench::mouse_button_bit(MouseButton::Middle);
                            if let Some(cb) = cb_down_m.get()
                                && let Some((rx, ry)) =
                                    map_canvas_point_to_remote(evt.position, cb, rw, rh)
                            {
                                this.update_hover_coords_now(rx, ry, cx);
                                if let Some(ref s) = this.active_session {
                                    s.send_human_mouse_on_monitor(
                                        mon_idx,
                                        rx,
                                        ry,
                                        i32::from(this.pressed_mouse_mask),
                                    );
                                    if is_primary {
                                        this.record_human_mouse_down(
                                            rx,
                                            ry,
                                            CoreMouseButton::Middle,
                                            window,
                                            cx,
                                        );
                                    } else {
                                        this.record_secondary_monitor_click();
                                    }
                                }
                            }
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, evt: &MouseDownEvent, window, cx| {
                            if this.relative_mouse_locked || this.annotation_mode.is_some() {
                                cx.stop_propagation();
                                return;
                            }
                            this.focus_viewport(window, cx);
                            this.hovered_monitor_index = Some(mon_idx);
                            this.pressed_mouse_mask |=
                                VersyxDeskWorkbench::mouse_button_bit(MouseButton::Right);
                            if let Some(cb) = cb_down_r.get()
                                && let Some((rx, ry)) =
                                    map_canvas_point_to_remote(evt.position, cb, rw, rh)
                            {
                                this.update_hover_coords_now(rx, ry, cx);
                                if let Some(ref s) = this.active_session {
                                    s.send_human_mouse_on_monitor(
                                        mon_idx,
                                        rx,
                                        ry,
                                        i32::from(this.pressed_mouse_mask),
                                    );
                                    if is_primary {
                                        this.record_human_mouse_down(
                                            rx,
                                            ry,
                                            CoreMouseButton::Right,
                                            window,
                                            cx,
                                        );
                                    } else {
                                        this.record_secondary_monitor_click();
                                    }
                                }
                            }
                        }),
                    )
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(move |this, evt: &MouseUpEvent, _, cx| {
                            if this.relative_mouse_locked {
                                cx.stop_propagation();
                                return;
                            }
                            if this.annotation_mode.is_some() {
                                this.handle_annotation_pointer_up(cx);
                                cx.stop_propagation();
                                return;
                            }
                            this.pressed_mouse_mask &=
                                !VersyxDeskWorkbench::mouse_button_bit(MouseButton::Left);
                            if let (Some(cb), Some(s)) = (cb_up_l.get(), &this.active_session)
                                && let Some((rx, ry)) =
                                    map_canvas_point_to_remote(evt.position, cb, rw, rh)
                            {
                                s.send_human_mouse_on_monitor(
                                    mon_idx,
                                    rx,
                                    ry,
                                    i32::from(this.pressed_mouse_mask),
                                );
                                if is_primary {
                                    this.record_human_mouse_up(rx, ry, CoreMouseButton::Left, cx);
                                } else {
                                    this.cancel_pending_recorded_mouse_press();
                                }
                            }
                        }),
                    )
                    .on_mouse_up(
                        MouseButton::Middle,
                        cx.listener(move |this, evt: &MouseUpEvent, _, cx| {
                            if this.relative_mouse_locked || this.annotation_mode.is_some() {
                                cx.stop_propagation();
                                return;
                            }
                            this.pressed_mouse_mask &=
                                !VersyxDeskWorkbench::mouse_button_bit(MouseButton::Middle);
                            if let (Some(cb), Some(s)) = (cb_up_m.get(), &this.active_session)
                                && let Some((rx, ry)) =
                                    map_canvas_point_to_remote(evt.position, cb, rw, rh)
                            {
                                s.send_human_mouse_on_monitor(
                                    mon_idx,
                                    rx,
                                    ry,
                                    i32::from(this.pressed_mouse_mask),
                                );
                                if is_primary {
                                    this.record_human_mouse_up(
                                        rx,
                                        ry,
                                        CoreMouseButton::Middle,
                                        cx,
                                    );
                                } else {
                                    this.cancel_pending_recorded_mouse_press();
                                }
                            }
                        }),
                    )
                    .on_mouse_up(
                        MouseButton::Right,
                        cx.listener(move |this, evt: &MouseUpEvent, _, cx| {
                            if this.relative_mouse_locked || this.annotation_mode.is_some() {
                                cx.stop_propagation();
                                return;
                            }
                            this.pressed_mouse_mask &=
                                !VersyxDeskWorkbench::mouse_button_bit(MouseButton::Right);
                            if let (Some(cb), Some(s)) = (cb_up_r.get(), &this.active_session)
                                && let Some((rx, ry)) =
                                    map_canvas_point_to_remote(evt.position, cb, rw, rh)
                            {
                                s.send_human_mouse_on_monitor(
                                    mon_idx,
                                    rx,
                                    ry,
                                    i32::from(this.pressed_mouse_mask),
                                );
                                if is_primary {
                                    this.record_human_mouse_up(rx, ry, CoreMouseButton::Right, cx);
                                } else {
                                    this.cancel_pending_recorded_mouse_press();
                                }
                            }
                        }),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            if this.annotation_mode.is_some() {
                                this.handle_annotation_pointer_up(cx);
                                return;
                            }
                            // Only release on this tile if it was the last hovered tile — prevents
                            // cross-tile drags from warping button-up back onto the origin monitor!
                            if this.relative_mouse_locked
                                || !this.hovered_monitor_index.is_none_or(|m| m == mon_idx)
                            {
                                return;
                            }
                            let bit = VersyxDeskWorkbench::mouse_button_bit(MouseButton::Left);
                            if this.pressed_mouse_mask & bit != 0 {
                                this.pressed_mouse_mask &= !bit;
                                if let Some(ref s) = this.active_session {
                                    let (rx, ry) = this.hover_coords.unwrap_or((0, 0));
                                    s.send_human_mouse_on_monitor(
                                        mon_idx,
                                        rx,
                                        ry,
                                        i32::from(this.pressed_mouse_mask),
                                    );
                                    if is_primary {
                                        this.record_human_mouse_up(
                                            rx,
                                            ry,
                                            CoreMouseButton::Left,
                                            cx,
                                        );
                                    } else {
                                        this.cancel_pending_recorded_mouse_press();
                                    }
                                }
                            }
                        }),
                    )
                    .on_mouse_up_out(
                        MouseButton::Middle,
                        cx.listener(move |this, _, _, cx| {
                            if this.relative_mouse_locked
                                || this.annotation_mode.is_some()
                                || !this.hovered_monitor_index.is_none_or(|m| m == mon_idx)
                            {
                                return;
                            }
                            let bit = VersyxDeskWorkbench::mouse_button_bit(MouseButton::Middle);
                            if this.pressed_mouse_mask & bit != 0 {
                                this.pressed_mouse_mask &= !bit;
                                if let Some(ref s) = this.active_session {
                                    let (rx, ry) = this.hover_coords.unwrap_or((0, 0));
                                    s.send_human_mouse_on_monitor(
                                        mon_idx,
                                        rx,
                                        ry,
                                        i32::from(this.pressed_mouse_mask),
                                    );
                                    if is_primary {
                                        this.record_human_mouse_up(
                                            rx,
                                            ry,
                                            CoreMouseButton::Middle,
                                            cx,
                                        );
                                    } else {
                                        this.cancel_pending_recorded_mouse_press();
                                    }
                                }
                            }
                        }),
                    )
                    .on_mouse_up_out(
                        MouseButton::Right,
                        cx.listener(move |this, _, _, cx| {
                            if this.relative_mouse_locked
                                || this.annotation_mode.is_some()
                                || !this.hovered_monitor_index.is_none_or(|m| m == mon_idx)
                            {
                                return;
                            }
                            let bit = VersyxDeskWorkbench::mouse_button_bit(MouseButton::Right);
                            if this.pressed_mouse_mask & bit != 0 {
                                this.pressed_mouse_mask &= !bit;
                                if let Some(ref s) = this.active_session {
                                    let (rx, ry) = this.hover_coords.unwrap_or((0, 0));
                                    s.send_human_mouse_on_monitor(
                                        mon_idx,
                                        rx,
                                        ry,
                                        i32::from(this.pressed_mouse_mask),
                                    );
                                    if is_primary {
                                        this.record_human_mouse_up(
                                            rx,
                                            ry,
                                            CoreMouseButton::Right,
                                            cx,
                                        );
                                    } else {
                                        this.cancel_pending_recorded_mouse_press();
                                    }
                                }
                            }
                        }),
                    )
                    .on_scroll(cx.listener(move |this, evt: &ScrollEvent, _, cx| {
                        if this.relative_mouse_locked || this.annotation_mode.is_some() {
                            cx.stop_propagation();
                            return;
                        }
                        let Some(cb) = cb_scroll.get() else {
                            return;
                        };
                        let Some((rx, ry)) =
                            map_canvas_point_to_remote(evt.position, cb, rw, rh)
                        else {
                            return;
                        };
                        if this.handle_canvas_scroll(Some(mon_idx), rx, ry, evt) {
                            cx.stop_propagation();
                        }
                    }))
                    .on_pinch(cx.listener(move |this, evt: &PinchEvent, _, cx| {
                        if this.relative_mouse_locked || this.annotation_mode.is_some() {
                            cx.stop_propagation();
                            return;
                        }
                        let Some(cb) = cb_pinch.get() else {
                            return;
                        };
                        let mapped = if evt.phase == TouchPhase::Started {
                            map_canvas_point_to_remote(evt.position, cb, rw, rh)
                        } else {
                            map_canvas_point_to_remote_clamped(evt.position, cb, rw, rh).map(
                                |(x, y)| {
                                    (
                                        x.min(rw.saturating_sub(1) as i32),
                                        y.min(rh.saturating_sub(1) as i32),
                                    )
                                },
                            )
                        };
                        let Some((rx, ry)) = mapped else {
                            return;
                        };
                        if this.handle_canvas_pinch(mon_idx, false, rx, ry, evt) {
                            cx.stop_propagation();
                        }
                    })),
            )
    };

    let mon_count = monitors.len();
    let row_chunks: Vec<Vec<MonitorInfo>> = monitors.chunks(cols).map(|c| c.to_vec()).collect();
    let rows_el: Vec<AnyElement> = row_chunks
        .into_iter()
        .map(|chunk| {
            div()
                .flex()
                .items_center()
                .justify_center()
                .gap(px(gap))
                .children(chunk.into_iter().map(|m| render_tile(m, cx)))
                .into_any_element()
        })
        .collect();

    div()
        .size_full()
        .flex()
        .flex_col()
        .overflow_hidden()
        // Subtle 26px Side-by-Side bar with 1-click Exit back to Single Display
        .child(
            div()
                .flex_none()
                .h(px(bar_h))
                .w_full()
                .px(px(12.))
                .bg(rgba(0x0b0b0be8))
                .border_b_1()
                .border_color(theme::border_subtle())
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .flex_none()
                                .size(px(6.))
                                .rounded_full()
                                .bg(theme::signal_live()),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_2XS))
                                .text_color(theme::text_secondary())
                                .child(i18n::t_plural(
                                    lang,
                                    MsgKey::ViewportSbsStreaming,
                                    mon_count as u64,
                                    &[],
                                )),
                        ),
                )
                .child(
                    div()
                        .id("sbs-exit")
                        .flex_none()
                        .whitespace_nowrap()
                        .px(px(7.))
                        .py(px(2.))
                        .rounded(px(theme::RADIUS_XS))
                        .bg(theme::bg_pill())
                        .text_size(px(theme::TEXT_2XS))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(theme::text_secondary())
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::bg_pill_hover()).text_color(theme::text_white()))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.exit_side_by_side_monitors(window, cx);
                            this.restore_viewport_focus_if_unblocked(window, cx);
                            cx.notify();
                        }))
                        .child(i18n::t(lang, MsgKey::ViewportSbsExit)),
                ),
        )
        .child(
            div()
                .flex_1()
                .min_h(px(0.))
                .w_full()
                .p(px(pad))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(gap))
                .overflow_hidden()
                .children(rows_el),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{contain_rect, keystroke_to_typed_char, keystroke_to_x11_keysym};
    use gpui::{Keystroke, Modifiers, size};

    #[test]
    fn test_fit_scale_and_click_mapping() {
        let tf = compute_viewport_transform(1000.0, 600.0, 1280, 720, ScaleMode::Fit);
        assert!((tf.scale_x - tf.scale_y).abs() < 1e-4);
        assert!(tf.draw_w <= 980.1 && tf.draw_h <= 580.1);

        let cb = Bounds {
            origin: point(px(tf.offset_x), px(tf.offset_y)),
            size: size(px(tf.draw_w), px(tf.draw_h)),
        };
        let center = point(px(500.0), px(300.0));
        let mapped = map_canvas_point_to_remote(center, cb, 1280, 720).unwrap();
        assert!((mapped.0 - 640).abs() <= 1);
        assert!((mapped.1 - 360).abs() <= 1);
    }

    #[test]
    fn test_fill_non_uniform_scale_mapping() {
        let tf = compute_viewport_transform(1400.0, 700.0, 1280, 720, ScaleMode::Fill);
        assert_eq!(tf.offset_x, 0.0);
        assert_eq!(tf.offset_y, 0.0);
        assert_eq!(tf.draw_w, 1400.0);
        assert_eq!(tf.draw_h, 700.0);

        let cb = Bounds {
            origin: point(px(0.0), px(0.0)),
            size: size(px(1400.0), px(700.0)),
        };
        let mapped = map_canvas_point_to_remote(point(px(700.0), px(350.0)), cb, 1280, 720).unwrap();
        assert_eq!(mapped, (640, 360));
    }

    #[test]
    fn test_contain_rect_preserves_aspect_without_overflow() {
        let container = Bounds::new(point(px(10.0), px(20.0)), size(px(400.0), px(196.0)));
        let r = contain_rect(container, 1280.0, 720.0);
        let rw: f32 = r.size.width.into();
        let rh: f32 = r.size.height.into();
        assert!(rw <= 400.1);
        assert!(rh <= 196.1);
        assert!(((rw / rh) - (1280.0 / 720.0)).abs() < 0.02);
    }

    #[test]
    fn test_shifted_and_capslock_keysyms() {
        let shift_a = Keystroke {
            modifiers: Modifiers {
                shift: true,
                ..Default::default()
            },
            key: "a".to_string(),
            key_char: Some("A".to_string()),
        };
        assert_eq!(keystroke_to_x11_keysym(&shift_a, false), Some('A' as u32));
        assert_eq!(keystroke_to_x11_keysym(&shift_a, true), Some('a' as u32));

        let plain_a = Keystroke {
            modifiers: Modifiers::default(),
            key: "a".to_string(),
            key_char: Some("a".to_string()),
        };
        assert_eq!(keystroke_to_x11_keysym(&plain_a, true), Some('A' as u32));

        let shift_1 = Keystroke {
            modifiers: Modifiers {
                shift: true,
                ..Default::default()
            },
            key: "1".to_string(),
            key_char: Some("!".to_string()),
        };
        assert_eq!(keystroke_to_x11_keysym(&shift_1, false), Some('!' as u32));
        assert_eq!(keystroke_to_typed_char(&plain_a, false), Some('a'));
        assert_eq!(keystroke_to_typed_char(&plain_a, true), Some('A'));
        assert_eq!(keystroke_to_typed_char(&shift_a, false), Some('A'));
        assert_eq!(keystroke_to_typed_char(&shift_a, true), Some('a'));
        assert_eq!(keystroke_to_typed_char(&shift_1, false), Some('!'));
        assert_eq!(keystroke_to_typed_char(&shift_1, true), Some('!'));

        let shift_space = Keystroke {
            modifiers: Modifiers {
                shift: true,
                ..Default::default()
            },
            key: "space".to_string(),
            key_char: None,
        };
        assert_eq!(keystroke_to_typed_char(&shift_space, false), Some(' '));

        let enter_ks = Keystroke {
            modifiers: Modifiers::default(),
            key: "enter".to_string(),
            key_char: Some("\r".to_string()),
        };
        assert_eq!(keystroke_to_typed_char(&enter_ks, false), None);

        let ctrl_c = Keystroke {
            modifiers: Modifiers {
                control: true,
                ..Default::default()
            },
            key: "c".to_string(),
            key_char: Some("c".to_string()),
        };
        assert_eq!(keystroke_to_typed_char(&ctrl_c, false), None);
        let ctrl_c = Keystroke {
            modifiers: Modifiers {
                control: true,
                ..Default::default()
            },
            key: "c".to_string(),
            key_char: Some("\x03".to_string()),
        };
        assert_eq!(keystroke_to_x11_keysym(&ctrl_c, false), Some('c' as u32));

        let menu = Keystroke {
            modifiers: Modifiers::default(),
            key: "menu".to_string(),
            key_char: None,
        };
        assert_eq!(keystroke_to_x11_keysym(&menu, false), Some(0xFF67));
    }

    #[test]
    fn test_reconnect_countdown_formatting() {
        assert_eq!(format_reconnect_countdown(5_000, 1_000, true), "Connecting now…");
        assert_eq!(format_reconnect_countdown(4_001, 1_000, false), "Retrying in 4s…");
        assert_eq!(format_reconnect_countdown(2_000, 1_000, false), "Retrying in 1s…");
        assert_eq!(format_reconnect_countdown(1_001, 1_000, false), "Retrying in 1s…");
        assert_eq!(format_reconnect_countdown(1_000, 1_000, false), "Retrying now…");
        assert_eq!(format_reconnect_countdown(500, 1_000, false), "Retrying now…");
    }

    #[test]
    fn test_normalize_drag_rect_all_quadrants_clamping_and_min_size() {
        use crate::state::normalize_drag_rect;

        // Top-left -> bottom-right
        assert_eq!(
            normalize_drag_rect((100, 200), (420, 380), 1920, 1080),
            Some(ScreenRegion {
                x: 100,
                y: 200,
                width: 320,
                height: 180,
            })
        );
        // Bottom-right -> top-left
        assert_eq!(
            normalize_drag_rect((420, 380), (100, 200), 1920, 1080),
            Some(ScreenRegion {
                x: 100,
                y: 200,
                width: 320,
                height: 180,
            })
        );
        // Bottom-left -> top-right
        assert_eq!(
            normalize_drag_rect((100, 380), (420, 200), 1920, 1080),
            Some(ScreenRegion {
                x: 100,
                y: 200,
                width: 320,
                height: 180,
            })
        );
        // Top-right -> bottom-left
        assert_eq!(
            normalize_drag_rect((420, 200), (100, 380), 1920, 1080),
            Some(ScreenRegion {
                x: 100,
                y: 200,
                width: 320,
                height: 180,
            })
        );
        // Clamping beyond desktop bounds produces exact full-desktop rect
        assert_eq!(
            normalize_drag_rect((-50, -30), (2500, 1400), 1920, 1080),
            Some(ScreenRegion {
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
            })
        );
        // Rejects tiny clicks (< 8×8 px), tiny remote dims, and same-side out-of-bounds drags
        assert_eq!(normalize_drag_rect((100, 100), (107, 150), 1920, 1080), None);
        assert_eq!(normalize_drag_rect((100, 100), (150, 107), 1920, 1080), None);
        assert_eq!(normalize_drag_rect((100, 100), (100, 100), 1920, 1080), None);
        assert_eq!(normalize_drag_rect((0, 0), (100, 100), 7, 1080), None);
        assert_eq!(normalize_drag_rect((0, 0), (100, 100), 1920, 4), None);
        assert_eq!(normalize_drag_rect((-50, -50), (-10, -10), 1920, 1080), None);
        assert_eq!(normalize_drag_rect((2000, 100), (2500, 500), 1920, 1080), None);
        // Exact 8×8 minimum passes
        assert_eq!(
            normalize_drag_rect((100, 100), (108, 108), 1920, 1080),
            Some(ScreenRegion {
                x: 100,
                y: 100,
                width: 8,
                height: 8,
            })
        );
    }

    #[test]
    fn test_map_canvas_point_to_remote_clamped_fit_fill_native() {
        // Fit mode with padding offset
        let tf_fit = compute_viewport_transform(1000.0, 600.0, 1920, 1080, ScaleMode::Fit);
        let cb_fit = Bounds {
            origin: point(px(tf_fit.offset_x), px(tf_fit.offset_y)),
            size: size(px(tf_fit.draw_w), px(tf_fit.draw_h)),
        };
        assert_eq!(
            map_canvas_point_to_remote_clamped(point(px(-50.0), px(-50.0)), cb_fit, 1920, 1080),
            Some((0, 0))
        );
        assert_eq!(
            map_canvas_point_to_remote_clamped(point(px(2000.0), px(2000.0)), cb_fit, 1920, 1080),
            Some((1920, 1080))
        );

        // Fill mode (non-uniform stretch)
        let cb_fill = Bounds {
            origin: point(px(0.0), px(0.0)),
            size: size(px(1400.0), px(700.0)),
        };
        assert_eq!(
            map_canvas_point_to_remote_clamped(point(px(700.0), px(350.0)), cb_fill, 1920, 1080),
            Some((960, 540))
        );

        // Native 1:1 mode (both un-scrolled and scrolled negative origin offsets)
        let cb_native = Bounds {
            origin: point(px(10.0), px(20.0)),
            size: size(px(1280.0), px(720.0)),
        };
        assert_eq!(
            map_canvas_point_to_remote_clamped(point(px(110.0), px(220.0)), cb_native, 1280, 720),
            Some((100, 200))
        );
        let cb_scrolled_native = Bounds {
            origin: point(px(-300.0), px(-150.0)),
            size: size(px(1920.0), px(1080.0)),
        };
        assert_eq!(
            map_canvas_point_to_remote_clamped(
                point(px(50.0), px(75.0)),
                cb_scrolled_native,
                1920,
                1080
            ),
            Some((350, 225))
        );
        assert_eq!(
            map_canvas_point_to_remote_clamped(
                point(px(10.0), px(20.0)),
                Bounds::new(point(px(0.0), px(0.0)), size(px(0.0), px(0.0))),
                1280,
                720
            ),
            None
        );
    }

    #[test]
    fn test_clip_rect_and_preseed_protected_zone_bounds() {
        use crate::state::{clip_rect_to_desktop, preseed_protected_zone_rect};
        use versyxdesk_core::types::ProtectedZone;

        // Completely off-screen or zero-size yields None (no ghost labels)
        assert_eq!(clip_rect_to_desktop(1400, 100, 200, 100, 1280, 720), None);
        assert_eq!(clip_rect_to_desktop(-200, 50, 100, 100, 1280, 720), None);
        assert_eq!(clip_rect_to_desktop(100, 100, 0, 100, 1280, 720), None);
        assert_eq!(clip_rect_to_desktop(100, 100, 100, 0, 1280, 720), None);

        // Partial negative & overflow clipping preserves exact visible intersection
        assert_eq!(
            clip_rect_to_desktop(-50, 680, 200, 100, 1280, 720),
            Some(ScreenRegion {
                x: 0,
                y: 680,
                width: 150,
                height: 40,
            })
        );

        // Pre-seeding negative ProtectedZone preserves half-open right/bottom edges
        let neg_zone = ProtectedZone {
            name: "left_edge".into(),
            x: -50,
            y: -20,
            width: 200,
            height: 80,
        };
        assert_eq!(
            preseed_protected_zone_rect(&neg_zone),
            Some(ScreenRegion {
                x: 0,
                y: 0,
                width: 150,
                height: 60,
            })
        );
        let fully_neg = ProtectedZone {
            name: "offscreen".into(),
            x: -200,
            y: -100,
            width: 50,
            height: 50,
        };
        assert_eq!(preseed_protected_zone_rect(&fully_neg), None);
    }

    #[test]
    fn test_saved_region_and_protected_zone_commit_validation() {
        use crate::state::{validate_protected_zone_commit, validate_saved_region_commit};
        use versyxdesk_core::types::{ProtectedZone, SavedRegion};

        let regions = vec![
            SavedRegion {
                name: "chat_input".into(),
                description: Some("Main chat box".into()),
                x: 10,
                y: 20,
                width: 300,
                height: 80,
            },
            SavedRegion {
                name: "Über".into(),
                description: None,
                x: 50,
                y: 60,
                width: 120,
                height: 40,
            },
        ];

        // Creating a new region with a unique name succeeds with no old deletion
        assert_eq!(
            validate_saved_region_commit(&regions, None, "sidebar"),
            Ok(None)
        );
        // Creating a new region colliding with existing (ASCII or Unicode case-insensitive) fails
        assert!(validate_saved_region_commit(&regions, None, "CHAT_INPUT").is_err());
        assert!(validate_saved_region_commit(&regions, None, "über").is_err());
        // Renaming to a different existing region fails (no silent overwrite!)
        assert!(validate_saved_region_commit(&regions, Some("chat_input"), "über").is_err());
        // Renaming to a unique new name deletes old name
        assert_eq!(
            validate_saved_region_commit(&regions, Some("chat_input"), "composer"),
            Ok(Some("chat_input".to_string()))
        );
        // Unicode case-only rename ("Über" -> "über") updates in place without post-delete!
        assert_eq!(
            validate_saved_region_commit(&regions, Some("Über"), "über"),
            Ok(None)
        );

        let z0 = ProtectedZone {
            name: "taskbar".into(),
            x: 0,
            y: 1030,
            width: 1920,
            height: 50,
        };
        let z1 = ProtectedZone {
            name: "power_menu".into(),
            x: 0,
            y: 900,
            width: 200,
            height: 130,
        };
        let zones = vec![z0.clone(), z1.clone()];

        // Creating a duplicate zone name is rejected
        assert!(validate_protected_zone_commit(&zones, None, None, "TASKBAR").is_err());
        // Creating a unique zone appends
        assert_eq!(
            validate_protected_zone_commit(&zones, None, None, "system_tray"),
            Ok(None)
        );
        // Editing index 1 after index 0 was externally removed resolves shifted index 0!
        let shifted = vec![z1.clone()];
        assert_eq!(
            validate_protected_zone_commit(&shifted, Some(1), Some(&z1), "power_menu_v2"),
            Ok(Some(0))
        );
        // Editing a zone that was externally deleted does not overwrite another zone at index 0
        let replaced = vec![z0.clone()];
        assert_eq!(
            validate_protected_zone_commit(&replaced, Some(0), Some(&z1), "power_menu_restored"),
            Ok(None)
        );
        // Renaming edited zone to collide with another zone is rejected
        assert!(
            validate_protected_zone_commit(&zones, Some(1), Some(&z1), "taskbar").is_err()
        );
    }

    #[test]
    fn test_suggest_unique_overlay_name() {
        use crate::state::suggest_unique_overlay_name;

        assert_eq!(suggest_unique_overlay_name("region", &[]), "region_1");
        assert_eq!(
            suggest_unique_overlay_name("region", &["REGION_1".into(), "region_2".into()]),
            "region_3"
        );
        assert_eq!(
            suggest_unique_overlay_name("zone", &["zone_1".into(), "zone_3".into()]),
            "zone_2"
        );
    }

    #[test]
    fn test_compute_remote_cursor_scale_hidpi_and_fit() {
        use crate::state::compute_remote_cursor_scale;

        // 100% DPI, 1:1 canvas -> exact 1.0 logical scale (32 logical px = 32 physical px)
        let s1 = compute_remote_cursor_scale(1920.0, 1080.0, 1920, 1080, 32, 32, 1.0);
        assert!((s1 - 1.0).abs() < 1e-4);

        // 150% DPI, 1920x1080 remote filling 1280x720 logical canvas -> 1/1.5 = 0.6667 logical
        // (32 * 0.6667 * 1.5 = 32 physical px on screen — exact 1:1 physical bitmap pixel ratio)
        let s150 = compute_remote_cursor_scale(1280.0, 720.0, 1920, 1080, 32, 32, 1.5);
        assert!((s150 - (1.0 / 1.5)).abs() < 1e-4);

        // 200% DPI, Native 1:1 mode (canvas 1920x1080 logical) -> capped at 1/2.0 = 0.5 logical
        // so cursor is NOT blown up to 2x native size!
        let s200 = compute_remote_cursor_scale(1920.0, 1080.0, 1920, 1080, 32, 32, 2.0);
        assert!((s200 - 0.5).abs() < 1e-4);

        // 100% DPI, 4K remote fitted into 960x540 -> 32px cursor floors at 24 logical px (0.75)
        let s4k = compute_remote_cursor_scale(960.0, 540.0, 3840, 2160, 32, 32, 1.0);
        assert!((s4k - 0.75).abs() < 1e-4);

        // 200% DPI, tiny 16x16 cursor -> min_scale clamps cleanly to max_scale (0.5) without panic
        let stiny = compute_remote_cursor_scale(640.0, 360.0, 3840, 2160, 16, 16, 2.0);
        assert!((stiny - 0.5).abs() < 1e-4);
    }

    #[test]
    fn test_resolve_ghost_action_preview_priority_clamping_and_guardrails() {
        use versyxdesk_core::types::{
            AgentRunState, AgentRunStatus, AgentStepRecord, AgentStepStatus, AutonomyMode,
            DesktopAction, HostGuardrails, MAX_ACTION_PREVIEW_TEXT_CHARS, McpActivityRecord,
            McpActivityStatus, MouseButton as CoreMouseButton, NewlineMode, ProtectedZone,
            ProviderId, TypeMethod,
        };

        let guardrails = HostGuardrails {
            blocked_hotkeys: vec!["win+l".into(), "enter".into()],
            protected_zones: vec![ProtectedZone {
                name: "power_btn".into(),
                x: 0,
                y: 900,
                width: 120,
                height: 180,
            }],
        };

        // 1. Out-of-bounds negative click (-20, 950) clamps to (0, 950) -> hits edge protected zone!
        let (oob_act, oob_meta) = DesktopAction::Click {
            x: -20,
            y: 950,
            button: Some(CoreMouseButton::Left),
        }
        .prepare_for_preview();
        let mcp_rec = McpActivityRecord {
            id: "mcp-1".into(),
            tool: "desktop_click".into(),
            label: "Click (-20, 950)".into(),
            args_summary: "{}".into(),
            status: McpActivityStatus::AwaitingApproval,
            timestamp: "2026-01-01T00:00:00Z".into(),
            duration_ms: None,
            error: None,
            action: Some(oob_act),
            action_meta: Some(oob_meta),
            agent_label: None,
            agent_color: None,
            run_id: None,
            result_summary: None,
        };
        let preview_mcp =
            resolve_ghost_action_preview(None, Some(&mcp_rec), &guardrails, 1920, 1080)
                .expect("mcp preview");
        assert_eq!(preview_mcp.source, GhostActionSource::ExternalMcp);
        assert_eq!(
            preview_mcp.action,
            Some(DesktopAction::Click {
                x: 0,
                y: 950,
                button: Some(CoreMouseButton::Left),
            })
        );
        assert!(preview_mcp
            .guardrail_violation
            .as_deref()
            .is_some_and(|m| m.contains("power_btn")));

        // 2. External MCP TypeText > 240 chars with trailing '\n' past char 240:
        //    - NO double-truncation (omitted count stays exact: 10_000)
        //    - `will_submit` stays true AND blocked `enter` guardrail still triggers!
        let huge_text = format!("{}\n", "x".repeat(MAX_ACTION_PREVIEW_TEXT_CHARS + 9999));
        let (prep_act, prep_meta) = DesktopAction::TypeText {
            text: huge_text,
            submit: Some(false),
            newline_mode: Some(NewlineMode::Enter),
            method: Some(TypeMethod::Keys),
            restore_clipboard: None,
        }
        .prepare_for_preview();
        let mcp_long = McpActivityRecord {
            id: "mcp-long".into(),
            tool: "desktop_type".into(),
            label: "Type long".into(),
            args_summary: "{}".into(),
            status: McpActivityStatus::AwaitingApproval,
            timestamp: "2026-01-01T00:00:00Z".into(),
            duration_ms: None,
            error: None,
            action: Some(prep_act),
            action_meta: Some(prep_meta),
            agent_label: None,
            agent_color: None,
            run_id: None,
            result_summary: None,
        };
        let preview_long =
            resolve_ghost_action_preview(None, Some(&mcp_long), &guardrails, 1920, 1080)
                .expect("long mcp preview");
        assert!(preview_long.meta.will_submit);
        assert!(preview_long.meta.has_newline);
        assert_eq!(preview_long.meta.truncated_text_chars, Some(10_000));
        assert!(
            preview_long
                .guardrail_violation
                .as_deref()
                .is_some_and(|m| m.contains("enter")),
            "newline past char 240 must still trigger enter guardrail"
        );
        if let Some(DesktopAction::TypeText { ref text, .. }) = preview_long.action {
            let formatted =
                format_ghost_preview_text(text, preview_long.meta.truncated_text_chars);
            assert!(formatted.ends_with("… (+10,000 chars)"));
        } else {
            panic!("expected TypeText");
        }

        // 3. Co-Pilot pending takes priority over MCP pending and detects Hotkey submit & guardrail
        let make_run = |action: DesktopAction| AgentRunState {
            run_id: "run-1".into(),
            session_id: "sess-1".into(),
            goal: "Run".into(),
            provider: ProviderId::Anthropic,
            model: "claude".into(),
            autonomy_mode: AutonomyMode::Confirm,
            max_steps: 5,
            status: AgentRunStatus::AwaitingApproval,
            started_at: "2026-01-01T00:00:00Z".into(),
            ended_at: None,
            final_summary: None,
            error: None,
            pending_approval_step_id: Some("step-1".into()),
            parent_run_id: None,
            agent_label: None,
            agent_color: None,
            workspace_region: None,
            workspace_region_name: None,
            target_window: None,
            stale_retries: 0,
            thread_id: None,
            user_message_id: None,
            assistant_message_id: None,
            reply_to_message_id: None,
            tool_call_count: 0,
            steps: vec![AgentStepRecord {
                id: "step-1".into(),
                step_number: 1,
                timestamp: "2026-01-01T00:00:00Z".into(),
                status: AgentStepStatus::AwaitingApproval,
                thought: Some("Act".into()),
                assistant_text: None,
                action: Some(action),
                action_summary: Some("Action".into()),
                screenshot_data_url: None,
                duration_ms: None,
                error: None,
            }],
        };

        let win_l_run = make_run(DesktopAction::Hotkey {
            keys: vec!["win".into(), "l".into()],
        });
        let preview_agent = resolve_ghost_action_preview(
            Some(&win_l_run),
            Some(&mcp_rec),
            &guardrails,
            1920,
            1080,
        )
        .expect("agent preview");
        assert_eq!(preview_agent.source, GhostActionSource::CoPilot);
        assert!(!preview_agent.meta.will_submit);
        assert!(preview_agent
            .guardrail_violation
            .as_deref()
            .is_some_and(|m| m.contains("win+l")));

        // Ctrl+Enter submits, Shift+Enter does NOT submit, padded Return submits
        let ctrl_enter_run = make_run(DesktopAction::Hotkey {
            keys: vec!["Ctrl".into(), "Enter".into()],
        });
        assert!(
            resolve_ghost_action_preview(Some(&ctrl_enter_run), None, &guardrails, 1920, 1080)
                .unwrap()
                .meta
                .will_submit
        );
        let shift_enter_run = make_run(DesktopAction::Hotkey {
            keys: vec!["Shift".into(), "Enter".into()],
        });
        assert!(
            !resolve_ghost_action_preview(Some(&shift_enter_run), None, &guardrails, 1920, 1080)
                .unwrap()
                .meta
                .will_submit
        );
        let padded_return_run = make_run(DesktopAction::PressKey {
            key: "  Return ".into(),
        });
        assert!(
            resolve_ghost_action_preview(Some(&padded_return_run), None, &guardrails, 1920, 1080)
                .unwrap()
                .meta
                .will_submit
        );

        // Co-Pilot long TypeText with '\n' past char 240 preserves guardrail + will_submit
        let long_agent_run = make_run(DesktopAction::TypeText {
            text: format!("{}\n", "z".repeat(MAX_ACTION_PREVIEW_TEXT_CHARS + 50)),
            submit: Some(false),
            newline_mode: Some(NewlineMode::Enter),
            method: Some(TypeMethod::Keys),
            restore_clipboard: None,
        });
        let long_agent_preview =
            resolve_ghost_action_preview(Some(&long_agent_run), None, &guardrails, 1920, 1080)
                .unwrap();
        assert!(long_agent_preview.meta.will_submit);
        assert_eq!(long_agent_preview.meta.truncated_text_chars, Some(51));
        assert!(long_agent_preview
            .guardrail_violation
            .as_deref()
            .is_some_and(|m| m.contains("enter")));

        // Action-less MCP fallback (e.g. `desktop_files` write) resolves cleanly as non-spatial
        let mcp_file_rec = McpActivityRecord {
            id: "mcp-file".into(),
            tool: "desktop_files".into(),
            label: "Write notes.txt".into(),
            args_summary: "{}".into(),
            status: McpActivityStatus::AwaitingApproval,
            timestamp: "2026-01-01T00:00:00Z".into(),
            duration_ms: None,
            error: None,
            action: None,
            action_meta: None,
            agent_label: None,
            agent_color: None,
            run_id: None,
            result_summary: None,
        };
        let file_preview =
            resolve_ghost_action_preview(None, Some(&mcp_file_rec), &guardrails, 1920, 1080)
                .expect("fallback preview");
        assert!(!is_spatial_ghost_action(file_preview.action.as_ref()));
        assert_eq!(file_preview.label, "desktop_files — Write notes.txt");

        // Neither pending -> None
        assert!(resolve_ghost_action_preview(None, None, &guardrails, 1920, 1080).is_none());
    }

    #[test]
    fn test_ghost_scroll_min_bidi_sanitization_and_spatial_classification() {
        use versyxdesk_core::types::DesktopAction;

        // `i32::MIN` scroll delta must never overflow/panic
        assert_eq!(
            format_ghost_scroll_tag(i32::MIN),
            "SCROLL ↑ (2147483648)"
        );
        assert_eq!(format_ghost_scroll_tag(120), "SCROLL ↓ (120)");
        assert_eq!(format_ghost_scroll_tag(0), "SCROLL (0)");

        // Bidi RLO override & ASCII control chars stripped; CRLF/LF/tab surfaced cleanly
        let spoofed = "safe\u{202E}txe\u{0007}\r\nline2\tcol";
        assert_eq!(
            format_ghost_preview_text(spoofed, Some(12)),
            "safetxe↵line2⇥col… (+12 chars)"
        );
        assert_eq!(
            sanitize_ghost_inline_text("  Ctrl\u{202E}\u{0007}  "),
            "Ctrl"
        );

        // Spatial vs non-spatial split
        assert!(is_spatial_ghost_action(Some(&DesktopAction::Drag {
            from_x: 10,
            from_y: 10,
            to_x: 10,
            to_y: 10,
        })));
        assert!(!is_spatial_ghost_action(Some(&DesktopAction::Hotkey {
            keys: vec![],
        })));
        assert!(!is_spatial_ghost_action(None));

        // Resolved semantic actions are spatial, enforce Protected Zones, and redact passwords
        use versyxdesk_core::types::{
            HostGuardrails, McpActivityRecord, McpActivityStatus, ProtectedZone,
            UiElementSelector, UiRect,
        };
        let guardrails = HostGuardrails {
            blocked_hotkeys: vec!["ctrl+a".into()],
            protected_zones: vec![ProtectedZone {
                name: "DangerBtn".into(),
                x: 100,
                y: 200,
                width: 80,
                height: 36,
            }],
        };
        let click_el = DesktopAction::ClickElement {
            target: UiElementSelector {
                role: Some("button".into()),
                name: Some("Delete".into()),
                ..Default::default()
            },
            button: None,
            double_click: None,
            resolved_x: Some(140),
            resolved_y: Some(218),
            resolved_rect: Some(UiRect::from_xywh(100, 200, 80, 36)),
            resolved_label: Some("[button] \"Delete\"".into()),
        };
        assert!(is_spatial_ghost_action(Some(&click_el)));
        let (prep_click, meta_click) = click_el.prepare_for_preview();
        let rec = McpActivityRecord {
            id: "mcp-el".into(),
            tool: "desktop_click_element".into(),
            label: "Click [button] \"Delete\"".into(),
            args_summary: "{}".into(),
            status: McpActivityStatus::AwaitingApproval,
            timestamp: "2026-01-01T00:00:00Z".into(),
            duration_ms: None,
            error: None,
            action: Some(prep_click),
            action_meta: Some(meta_click),
            agent_label: None,
            agent_color: None,
            run_id: None,
            result_summary: None,
        };
        let preview =
            resolve_ghost_action_preview(None, Some(&rec), &guardrails, 1920, 1080).unwrap();
        assert!(
            preview
                .guardrail_violation
                .as_deref()
                .is_some_and(|v| v.contains("DangerBtn"))
        );

        let pwd_type = DesktopAction::TypeElement {
            target: UiElementSelector {
                role: Some("edit".into()),
                name: Some("Password".into()),
                ..Default::default()
            },
            text: "top-secret-password".into(),
            clear_first: Some(true),
            submit: Some(true),
            newline_mode: None,
            method: None,
            restore_clipboard: None,
            resolved_x: Some(400),
            resolved_y: Some(300),
            resolved_rect: Some(UiRect::from_xywh(300, 280, 200, 40)),
            resolved_label: Some("[edit] \"Password\"".into()),
            resolved_is_password: Some(true),
        };
        let (prep_pwd, meta_pwd) = pwd_type.prepare_for_preview();
        assert!(is_spatial_ghost_action(Some(&pwd_type)));
        let unresolved_type = DesktopAction::TypeElement {
            target: UiElementSelector {
                role: Some("edit".into()),
                name: Some("Search".into()),
                ..Default::default()
            },
            text: "query".into(),
            clear_first: None,
            submit: None,
            newline_mode: None,
            method: None,
            restore_clipboard: None,
            resolved_x: None,
            resolved_y: None,
            resolved_rect: None,
            resolved_label: None,
            resolved_is_password: None,
        };
        assert!(!is_spatial_ghost_action(Some(&unresolved_type)));
        assert!(meta_pwd.will_submit);
        match &prep_pwd {
            DesktopAction::TypeElement { text, .. } => assert_eq!(text, "••••"),
            _ => panic!("expected TypeElement"),
        }
        let pwd_rec = McpActivityRecord {
            id: "mcp-pwd".into(),
            tool: "desktop_type_element".into(),
            label: "Type \"••••\" into [edit] \"Password\" + Enter".into(),
            args_summary: "{\"text\":\"••••\"}".into(),
            status: McpActivityStatus::AwaitingApproval,
            timestamp: "2026-01-01T00:00:00Z".into(),
            duration_ms: None,
            error: None,
            action: Some(prep_pwd),
            action_meta: Some(meta_pwd),
            agent_label: None,
            agent_color: None,
            run_id: None,
            result_summary: None,
        };
        let pwd_preview =
            resolve_ghost_action_preview(None, Some(&pwd_rec), &guardrails, 1920, 1080).unwrap();
        assert!(
            pwd_preview
                .guardrail_violation
                .as_deref()
                .is_some_and(|v| v.contains("ctrl+a")),
            "TypeElement clearFirst must surface ctrl+a guardrail block in Ghost Preview"
        );

        // Offscreen and huge-width rects must never wrap negative or paint outside canvas bounds
        let off_right = UiRect::from_xywh(2500, 100, 120, 40);
        assert_eq!(
            compute_clamped_semantic_rect_px(off_right, 0.0, 0.0, 960.0, 540.0, 0.5, 0.5),
            None
        );
        let off_left = UiRect::from_xywh(-300, 100, 100, 40);
        assert_eq!(
            compute_clamped_semantic_rect_px(off_left, 0.0, 0.0, 960.0, 540.0, 0.5, 0.5),
            None
        );
        let huge = UiRect {
            x: 100,
            y: 100,
            width: u32::MAX,
            height: u32::MAX,
            cx: 100,
            cy: 100,
        };
        let (hx, hy, hw, hh) =
            compute_clamped_semantic_rect_px(huge, 10.0, 20.0, 960.0, 540.0, 0.5, 0.5).unwrap();
        assert!((hx - 60.0).abs() < 0.01);
        assert!((hy - 70.0).abs() < 0.01);
        assert!(hx + hw <= 10.0 + 960.0 + 0.01);
        assert!(hy + hh <= 20.0 + 540.0 + 0.01);
    }

    #[test]
    fn ghost_action_preview_picks_selected_agent_and_formats_spawn_agents_and_focus_window() {
        use versyxdesk_core::types::{
            AgentStepRecord, AutonomyMode, ProviderId, SpawnCoAgentSpec,
        };

        let mk_awaiting_run = |id: &str, label: &str, color: &str, action: DesktopAction| {
            AgentRunState {
                run_id: id.into(),
                session_id: "sess-1".into(),
                goal: "Team task".into(),
                provider: ProviderId::Anthropic,
                model: "claude".into(),
                autonomy_mode: AutonomyMode::Confirm,
                status: AgentRunStatus::AwaitingApproval,
                started_at: "2026-12-24T00:00:00Z".into(),
                ended_at: None,
                max_steps: 20,
                steps: vec![AgentStepRecord {
                    id: format!("step-{id}"),
                    step_number: 1,
                    timestamp: "2026-12-24T00:00:01Z".into(),
                    status: AgentStepStatus::AwaitingApproval,
                    thought: None,
                    assistant_text: None,
                    action: Some(action),
                    action_summary: Some("Team action".into()),
                    screenshot_data_url: None,
                    duration_ms: None,
                    error: None,
                }],
                pending_approval_step_id: Some(format!("step-{id}")),
                final_summary: None,
                error: None,
                parent_run_id: None,
                agent_label: Some(label.into()),
                agent_color: Some(color.into()),
                workspace_region: None,
                workspace_region_name: None,
                target_window: None,
                stale_retries: 0,
                thread_id: None,
                user_message_id: None,
                assistant_message_id: None,
                reply_to_message_id: None,
                tool_call_count: 0,
            }
        };

        let r1 = mk_awaiting_run(
            "run-1",
            "Lead Agent",
            "#22c55e",
            DesktopAction::SpawnAgents {
                agents: vec![
                    SpawnCoAgentSpec {
                        label: Some("Sky Painter".into()),
                        goal: "Paint blue sky".into(),
                        workspace_region: None,
                        workspace_region_name: Some("top_canvas".into()),
                        target_window: None,
                        max_steps: None,
                    },
                    SpawnCoAgentSpec {
                        label: Some("House Painter".into()),
                        goal: "Paint house".into(),
                        workspace_region: None,
                        workspace_region_name: None,
                        target_window: None,
                        max_steps: None,
                    },
                ],
            },
        );
        let r2 = mk_awaiting_run(
            "run-2",
            "Window Worker",
            "#38bdf8",
            DesktopAction::FocusWindow {
                hwnd: 0x1234,
                title: Some("Notepad".into()),
            },
        );
        let runs = vec![r1, r2];

        // Prefers selected run when awaiting approval
        let picked = pick_awaiting_agent_for_preview(&runs, "sess-1", Some("run-2")).unwrap();
        assert_eq!(picked.run_id, "run-2");
        let p2 = resolve_ghost_action_preview(
            Some(picked),
            None,
            &HostGuardrails::default(),
            1280,
            720,
        )
        .unwrap();
        assert_eq!(p2.agent_label.as_deref(), Some("Window Worker"));
        assert_eq!(p2.agent_color.as_deref(), Some("#38bdf8"));
        assert_eq!(
            format_ghost_source_badge(p2.source, p2.agent_label.as_deref()),
            "CO-PILOT · Window Worker"
        );
        assert!(!is_spatial_ghost_action(p2.action.as_ref()));

        // Falls back to first awaiting run when selected run is missing
        let fallback = pick_awaiting_agent_for_preview(&runs, "sess-1", Some("run-999")).unwrap();
        assert_eq!(fallback.run_id, "run-1");
        let p1 = resolve_ghost_action_preview(
            Some(fallback),
            None,
            &HostGuardrails::default(),
            1280,
            720,
        )
        .unwrap();
        assert_eq!(p1.run_id.as_deref(), Some("run-1"));
        assert!(!is_spatial_ghost_action(p1.action.as_ref()));

        // Cursor suppression matches Co-Pilot run_id, labeled MCP ("mcp:<label>"), and unlabeled MCP ("default")
        // strictly for the previewed agent while keeping collaborating peers visible.
        assert!(should_suppress_cursor_for_preview("run-2", &p2));
        assert!(!should_suppress_cursor_for_preview("run-1", &p2));
        assert!(!should_suppress_cursor_for_preview("mcp:Subagent A", &p2));

        let labeled_mcp = GhostActionPreview {
            source: GhostActionSource::ExternalMcp,
            run_id: None,
            agent_label: Some("Subagent A".into()),
            agent_color: Some("#38bdf8".into()),
            action: None,
            meta: ActionPreviewMeta::default(),
            label: "desktop_click".into(),
            guardrail_violation: None,
        };
        assert!(should_suppress_cursor_for_preview("mcp:Subagent A", &labeled_mcp));
        assert!(!should_suppress_cursor_for_preview("mcp:Subagent B", &labeled_mcp));
        assert!(!should_suppress_cursor_for_preview("default", &labeled_mcp));
        assert!(!should_suppress_cursor_for_preview("run-1", &labeled_mcp));

        let unlabeled_mcp = GhostActionPreview {
            source: GhostActionSource::ExternalMcp,
            run_id: None,
            agent_label: None,
            agent_color: None,
            action: None,
            meta: ActionPreviewMeta::default(),
            label: "desktop_click".into(),
            guardrail_violation: None,
        };
        assert!(should_suppress_cursor_for_preview("default", &unlabeled_mcp));
        assert!(!should_suppress_cursor_for_preview("mcp:Subagent A", &unlabeled_mcp));
    }

    #[test]
    fn format_viewport_lease_hud_handles_builtin_mcp_contention_and_bidi_labels() {
        use versyxdesk_core::types::{ActiveInputLease, LeaseWaiterInfo};

        // Solo idle or single active without contention stays hidden
        assert!(format_viewport_lease_hud(0, None).is_none());
        assert!(format_viewport_lease_hud(1, None).is_none());

        // Built-in 2-agent team thinking in parallel
        let (_, txt_par) = format_viewport_lease_hud(2, None).unwrap();
        assert_eq!(txt_par, "2 Agents · Parallel");

        // External MCP-only contention (0 built-in runs, 1 holder + 1 waiter => "2 Agents", NOT "1 Agents")
        let mcp_lease = SessionLeaseSnapshot {
            input_epoch: 5,
            active: Some(ActiveInputLease {
                holder_id: "mcp:Subagent A".into(),
                agent_label: "Subagent A".into(),
                agent_color: "#38bdf8".into(),
                action_summary: "Click".into(),
                acquired_at_ms: 0,
            }),
            waiters: vec![LeaseWaiterInfo {
                holder_id: "mcp:Subagent B".into(),
                agent_label: "Subagent B".into(),
                agent_color: "#f59e0b".into(),
                action_summary: "Type".into(),
            }],
        };
        let (_, txt_mcp) = format_viewport_lease_hud(0, Some(&mcp_lease)).unwrap();
        assert_eq!(txt_mcp, "2 Agents · Subagent A [LEASE +1]");

        // Empty/bidi-only holder label falls back cleanly to "Agent"
        let bidi_lease = SessionLeaseSnapshot {
            input_epoch: 6,
            active: Some(ActiveInputLease {
                holder_id: "run-1".into(),
                agent_label: "\u{202E}\n".into(),
                agent_color: "#22c55e".into(),
                action_summary: "Click".into(),
                acquired_at_ms: 0,
            }),
            waiters: vec![],
        };
        let (_, txt_bidi) = format_viewport_lease_hud(2, Some(&bidi_lease)).unwrap();
        assert_eq!(txt_bidi, "2 Agents · Agent [LEASE]");
    }

    #[test]
    fn localized_viewport_formatters_expand_cleanly_under_pseudo_locale() {
        let pseudo = ResolvedLanguage::pseudo();

        let src = format_ghost_source_badge_localized(
            GhostActionSource::CoPilot,
            Some("Agent 2"),
            pseudo,
        );
        assert!(src.contains("Agent 2") && src.contains('['));
        assert_eq!(
            format_ghost_source_badge_localized(GhostActionSource::ExternalMcp, None, pseudo),
            "MCP"
        );

        let (_, lease_par) = format_viewport_lease_hud_localized(2, None, pseudo).unwrap();
        assert!(lease_par.contains('2') && lease_par.contains('['));

        let trunc_one = format_ghost_preview_text_localized("hello", Some(1), ResolvedLanguage::ENGLISH);
        assert_eq!(trunc_one, "hello… (+1 char)");
        let trunc_many = format_ghost_preview_text_localized("hello", Some(4), pseudo);
        assert!(trunc_many.starts_with("hello[") && trunc_many.contains('4'));

        let scroll_up = format_ghost_scroll_tag_localized(-120, pseudo);
        assert!(scroll_up.contains("120") && scroll_up.contains('['));
        let scroll_zero = format_ghost_scroll_tag_localized(0, pseudo);
        assert!(scroll_zero.contains('['));

        let retry = format_reconnect_countdown_localized(5_000, 1_500, false, pseudo);
        assert!(retry.contains('4') && retry.contains('['));
        let conn = format_reconnect_countdown_localized(5_000, 1_500, true, pseudo);
        assert!(conn.contains('['));
    }
}
