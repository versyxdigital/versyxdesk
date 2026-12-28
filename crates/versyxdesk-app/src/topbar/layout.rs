//! Measured two-row GPUI Layout Resolver for VersyxDesk's v1.0 Title Bar (36 px)
//! and Session Row (40 px) chrome.
//!
//! Design invariants (Spec v1.0 §§02, 04, 05, 10, 12, 13):
//! - Consumes usable logical client width once (never double-scaled by DPI).
//! - Measures candidate labels in the active font (cached by font/weight/size/DPI).
//! - Collapses immediately on overflow and requires `+12 px` spare headroom before promoting
//!   a layout group back up, eliminating oscillation at breakpoint boundaries (`±1 px`).
//! - Preserves right-anchored panel alignment at every tab count, pins the active host tab,
//!   evicts furthest-from-active inactive tabs first (LRU tie-break), and disambiguates
//!   similar host names (`BUILD-…-01`, `BUILD-…-02`, and stable `#N` aliases for duplicates).

use crate::theme;
use gpui::{Font, FontFeatures, FontStyle, FontWeight, TextRun, Window, px, rgba};
use std::collections::HashMap;
use versyxdesk_core::i18n::{self, Locale, MsgKey, ResolvedLanguage};

pub const TITLEBAR_HEIGHT: f32 = 36.0;
pub const SESSION_ROW_HEIGHT: f32 = 40.0;
pub const TOTAL_CHROME_HEIGHT: f32 = TITLEBAR_HEIGHT + SESSION_ROW_HEIGHT;
pub const CTRL_HEIGHT: f32 = 28.0;
pub const CTRL_MIN_WIDTH: f32 = 28.0;
pub const TAKEOVER_MIN_WIDTH: f32 = 32.0;
pub const TAB_HEIGHT: f32 = 28.0;
pub const TAB_MIN_ACTIVE_WIDTH: f32 = 116.0;
pub const TAB_MIN_INACTIVE_WIDTH: f32 = 84.0;
pub const TAB_TYPICAL_MIN_WIDTH: f32 = 96.0;
pub const TAB_MAX_WIDTH: f32 = 184.0;
pub const OUTER_INSET: f32 = 8.0;
pub const DRAG_PREFERRED_WIDTH: f32 = 96.0;
pub const DRAG_FLOOR_WIDTH: f32 = 48.0;
pub const HYSTERESIS_PX: f32 = 12.0;
pub const WINDOW_CAPTION_WIDTH: f32 = 130.0; // 42 (Min) + 42 (Max) + 46 (Close)
pub const MEASURED_MIN_CLIENT_WIDTH: f32 = 480.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChromeFontStyle {
    UiMedium12,
    UiSemibold12,
    MonoMedium11,
    MonoMedium12,
    MonoSemibold11,
}

impl ChromeFontStyle {
    fn font_spec(self) -> (&'static str, FontWeight, f32) {
        match self {
            Self::UiMedium12 => (theme::UI_FONT, FontWeight::MEDIUM, 12.0),
            Self::UiSemibold12 => (theme::UI_FONT, FontWeight::SEMIBOLD, 12.0),
            Self::MonoMedium11 => (theme::MONO_FONT, FontWeight::MEDIUM, 11.0),
            Self::MonoMedium12 => (theme::MONO_FONT, FontWeight::MEDIUM, 12.0),
            Self::MonoSemibold11 => (theme::MONO_FONT, FontWeight::SEMIBOLD, 11.0),
        }
    }
}

/// Abstracts text width measurement so production code measures via GPUI's DirectWrite
/// `WindowTextSystem` while unit tests can run deterministically without an HWND.
pub trait TextMeasurer {
    fn measure_text(&mut self, style: ChromeFontStyle, text: &str) -> f32;
}

/// Cached GPUI text width measurer (invalidated automatically when DPI `scale_factor` or active
/// display `locale` changes so DirectWrite CJK/Latin font fallbacks never serve stale widths).
#[derive(Debug, Default)]
pub struct ChromeMeasureCache {
    scale_key: u32,
    locale: Locale,
    widths: HashMap<(ChromeFontStyle, String), f32>,
}

impl ChromeMeasureCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn sync_scale_and_locale(&mut self, scale_factor: f32, locale: Locale) {
        let key = (scale_factor.clamp(0.5, 4.0) * 1000.0).round() as u32;
        if self.scale_key != key || self.locale != locale {
            self.scale_key = key;
            self.locale = locale;
            self.widths.clear();
        }
    }

    pub fn invalidate(&mut self) {
        self.widths.clear();
    }

    pub fn measure_with_window(
        &mut self,
        window: &Window,
        locale: Locale,
        style: ChromeFontStyle,
        text: &str,
    ) -> f32 {
        if text.is_empty() {
            return 0.0;
        }
        self.sync_scale_and_locale(window.scale_factor(), locale);
        if let Some(&w) = self.widths.get(&(style, text.to_string())) {
            return w;
        }
        let (family, weight, size_px) = style.font_spec();
        let run = TextRun {
            len: text.len(),
            font: Font {
                family: family.into(),
                features: FontFeatures::default(),
                fallbacks: Some(theme::font_fallbacks_for_locale(locale)),
                weight,
                style: FontStyle::Normal,
            },
            color: rgba(0xffffffff).into(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let shaped = window
            .text_system()
            .shape_line(text.to_string().into(), px(size_px), &[run], None);
        let width_px: f32 = shaped.width.into();
        let measured = if width_px.is_finite() && width_px > 0.0 {
            width_px.ceil()
        } else {
            estimate_text_width(style, text)
        };
        // Bound cache growth for dynamic host names / timers.
        if self.widths.len() > 2048 {
            self.widths.clear();
        }
        self.widths.insert((style, text.to_string()), measured);
        measured
    }
}

/// Adapter borrowing `Window` and `ChromeMeasureCache` for a single layout resolution pass.
pub struct WindowTextMeasurer<'a> {
    window: &'a Window,
    cache: &'a mut ChromeMeasureCache,
    locale: Locale,
}

impl<'a> WindowTextMeasurer<'a> {
    pub fn new(window: &'a Window, cache: &'a mut ChromeMeasureCache, locale: Locale) -> Self {
        Self {
            window,
            cache,
            locale,
        }
    }
}

impl TextMeasurer for WindowTextMeasurer<'_> {
    fn measure_text(&mut self, style: ChromeFontStyle, text: &str) -> f32 {
        self.cache
            .measure_with_window(self.window, self.locale, style, text)
    }
}

pub(crate) fn is_wide_cjk_char(ch: char) -> bool {
    matches!(
        ch as u32,
        0x1100..=0x115F
            | 0x2E80..=0x303E
            | 0x3040..=0x33FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xA960..=0xA97F
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFE10..=0xFE19
            | 0xFE30..=0xFE6F
            | 0xFF01..=0xFF60
            | 0xFFE0..=0xFFE6
            | 0x20000..=0x2FFFD
            | 0x30000..=0x3FFFD
    )
}

/// Pure-Rust deterministic measurer mirroring Geist 12 px / Geist Mono 11–12 px advance widths,
/// including full-width CJK / Kana / Hangul glyphs (~1.0 em).
pub fn estimate_text_width(style: ChromeFontStyle, text: &str) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    let is_mono = matches!(
        style,
        ChromeFontStyle::MonoMedium11
            | ChromeFontStyle::MonoMedium12
            | ChromeFontStyle::MonoSemibold11
    );
    let size = style.font_spec().2;
    let weight_mul = match style {
        ChromeFontStyle::UiSemibold12 | ChromeFontStyle::MonoSemibold11 => 1.04,
        _ => 1.0,
    };
    let mut sum = 0.0f32;
    for ch in text.chars() {
        let adv = if is_wide_cjk_char(ch) {
            size * 1.0
        } else if is_mono {
            size * 0.61
        } else if ch == ' ' {
            size * 0.28
        } else if matches!(ch, 'i' | 'l' | 'I' | '1' | '|' | ':' | '.' | ',' | '!' | '\'' | '·') {
            size * 0.30
        } else if matches!(ch, 'f' | 'j' | 'r' | 't' | '-' | '(' | ')') {
            size * 0.38
        } else if matches!(ch, 'm' | 'w' | 'M' | 'W' | '…') {
            size * 0.80
        } else if ch.is_ascii_uppercase() {
            size * 0.64
        } else if ch.is_ascii_digit() {
            size * 0.56
        } else {
            size * 0.54
        };
        sum += adv * weight_mul;
    }
    sum.ceil()
}

#[cfg(test)]
#[derive(Debug, Default)]
pub struct DeterministicTextMeasurer;

#[cfg(test)]
impl TextMeasurer for DeterministicTextMeasurer {
    fn measure_text(&mut self, style: ChromeFontStyle, text: &str) -> f32 {
        estimate_text_width(style, text)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum WidthBand {
    Wide,          // >= 1400 px
    Medium,        // 1100..1399 px
    Compact,       // 900..1099 px
    Narrow,        // 700..899 px
    UltraCompact,  // < 700 px
}

impl WidthBand {
    pub fn from_logical_width(width: f32) -> Self {
        if width >= 1400.0 {
            Self::Wide
        } else if width >= 1100.0 {
            Self::Medium
        } else if width >= 900.0 {
            Self::Compact
        } else if width >= 700.0 {
            Self::Narrow
        } else {
            Self::UltraCompact
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum TitlebarDensity {
    /// Wide (>=1400): wordmark, transport+latency, 4 modes, Input label, Scale label, Ctrl+K pill, Help, standard gaps
    Full = 0,
    /// Medium (1100-1399): tighter gaps, wordmark kept if fits, transport+latency, 4 modes, Input label, Scale label, Ctrl+K pill, Help
    CompactGaps = 1,
    /// Wordmark removed, transport+latency kept, 4 modes, Input label, Scale label, Ctrl+K pill, Help
    NoWordmark = 2,
    /// Compact (900-1099): signal+latency only, 4 modes, Input label, Scale label, search icon, Help
    CompactStatusAndPalette = 3,
    /// Narrow (700-899): Input icon-only, Help & Search in More, 4 modes kept if fits, Scale label
    CompactInputAndHelp = 4,
    /// Below 700: Single labelled mode dropdown, Input icon-only, Scale label, Help & Search in More
    ModeDropdown = 5,
    /// Tight live: Scale icon-only, compact recording REC, compact Take over (still >= 32 px)
    CompactLiveAndScale = 6,
    /// Extreme narrow: Input moved to More
    OverflowInput = 7,
    /// Physical minimum: Input & Scale moved to More (status, mode, live takeover/rec, More remain)
    OverflowInputAndScale = 8,
}

impl TitlebarDensity {
    pub fn from_band(band: WidthBand) -> Self {
        match band {
            WidthBand::Wide => Self::Full,
            WidthBand::Medium => Self::CompactGaps,
            WidthBand::Compact => Self::CompactStatusAndPalette,
            WidthBand::Narrow => Self::CompactInputAndHelp,
            WidthBand::UltraCompact => Self::ModeDropdown,
        }
    }

    pub fn next_tighter(self) -> Option<Self> {
        match self {
            Self::Full => Some(Self::CompactGaps),
            Self::CompactGaps => Some(Self::NoWordmark),
            Self::NoWordmark => Some(Self::CompactStatusAndPalette),
            Self::CompactStatusAndPalette => Some(Self::CompactInputAndHelp),
            Self::CompactInputAndHelp => Some(Self::ModeDropdown),
            Self::ModeDropdown => Some(Self::CompactLiveAndScale),
            Self::CompactLiveAndScale => Some(Self::OverflowInput),
            Self::OverflowInput => Some(Self::OverflowInputAndScale),
            Self::OverflowInputAndScale => None,
        }
    }

    pub fn band_min_width(self) -> f32 {
        match self {
            Self::Full => 1400.0,
            Self::CompactGaps | Self::NoWordmark => 1100.0,
            Self::CompactStatusAndPalette => 900.0,
            Self::CompactInputAndHelp => 700.0,
            Self::ModeDropdown
            | Self::CompactLiveAndScale
            | Self::OverflowInput
            | Self::OverflowInputAndScale => 0.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SessionPanelDensity {
    /// Wide/Medium: Audio icon + Chat/Shell/Files/Agent icons+labels + Fullscreen icon; Home labelled
    AllLabels = 0,
    /// Compact (900-1099): Chat/Shell/Files icon-only, Agent labelled; Home labelled
    AgentLabelOnly = 1,
    /// Narrow/UltraCompact (640-899): All panels icon-only, Home icon-only
    AllIcons = 2,
    /// Below 640 / physical limit: fold Files into More -> Panels
    FoldFiles = 3,
    /// Fold Files + Shell into More -> Panels
    FoldFilesShell = 4,
    /// Fold Files + Shell + Chat into More -> Panels
    FoldFilesShellChat = 5,
    /// Fold Files + Shell + Chat + Audio into More -> Panels (Agent + Fullscreen remain)
    FoldSecondaryPanels = 6,
}

impl SessionPanelDensity {
    pub fn from_band(band: WidthBand) -> Self {
        match band {
            WidthBand::Wide | WidthBand::Medium => Self::AllLabels,
            WidthBand::Compact => Self::AgentLabelOnly,
            WidthBand::Narrow | WidthBand::UltraCompact => Self::AllIcons,
        }
    }

    pub fn next_tighter(self) -> Option<Self> {
        match self {
            Self::AllLabels => Some(Self::AgentLabelOnly),
            Self::AgentLabelOnly => Some(Self::AllIcons),
            Self::AllIcons => Some(Self::FoldFiles),
            Self::FoldFiles => Some(Self::FoldFilesShell),
            Self::FoldFilesShell => Some(Self::FoldFilesShellChat),
            Self::FoldFilesShellChat => Some(Self::FoldSecondaryPanels),
            Self::FoldSecondaryPanels => None,
        }
    }

    pub fn band_min_width(self) -> f32 {
        match self {
            Self::AllLabels => 1100.0,
            Self::AgentLabelOnly => 900.0,
            Self::AllIcons
            | Self::FoldFiles
            | Self::FoldFilesShell
            | Self::FoldFilesShellChat
            | Self::FoldSecondaryPanels => 0.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaletteButtonStyle {
    FullPill,
    IconOnly,
    InMore,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordingDisplayStyle {
    Hidden,
    FullTimer, // 00:12:38 (tabular fixed width)
    CompactRec, // REC
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TakeoverDisplayStyle {
    Hidden,
    Full,    // [Owner] + [■ Take over · Esc]
    Compact, // [Owner] + [■] (>= 32 px)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelItemKind {
    Audio,
    Chat,
    Shell,
    Files,
    Agent,
    Fullscreen,
}

#[derive(Debug, Clone)]
pub struct TabLayoutInput {
    pub session_id: String,
    pub host_id: String,
    pub host_name: String,
    pub endpoint_hint: String,
    pub is_active: bool,
    pub last_focused_seq: u64,
    pub has_recording: bool,
    pub has_agent_activity: bool,
    pub has_pending_approval: bool,
    pub unread_chat: usize,
}

#[derive(Debug, Clone)]
pub struct ChromeLayoutInput {
    pub lang: ResolvedLanguage,
    pub client_width: f32,
    pub caption_width: f32,
    pub on_session: bool,
    pub active_mode_label: String,
    pub active_mode_is_watch: bool,
    pub active_scale_label: String,
    /// Full status text when transport is shown (e.g. "QUIC 3 ms", "High latency", "Reconnecting").
    pub status_full_text: String,
    /// Compact status text when transport is omitted (e.g. "3 ms", "High latency", "Reconnecting").
    pub status_compact_text: String,
    /// True when status is degraded/reconnecting/offline and must retain warning visibility.
    pub status_is_alert: bool,
    /// Optional agent owner label when an agent holds input / live run is active.
    pub live_owner_label: Option<String>,
    /// True while stopping/reclaiming control or retry is visible.
    pub takeover_label: Option<String>,
    /// True when recording indicator (Starting / 00:00:00 / Finishing / Failed) is visible.
    pub has_recording_pill: bool,
    /// Fixed/live text shown in recording pill when full (e.g. "00:12:38", "Starting…", "Finishing…").
    pub recording_full_text: String,
    /// Pending approval count badge if > 0.
    pub pending_approvals_count: usize,
    /// True if Privacy Curtain active pill is visible.
    pub curtain_active: bool,
    /// True if Vault Quick Lock button is eligible (non-DPAPI unlocked vault).
    pub vault_lock_eligible: bool,
    /// Background alert text when viewing Home with active background agent/recording/approval.
    pub home_background_alert: Option<String>,
    /// Panel badges (for reserving tabular counter width).
    pub chat_unread_count: usize,
    pub shell_live_tabs: usize,
    /// Ordered open sessions (source order).
    pub tabs: Vec<TabLayoutInput>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedTab {
    pub session_id: String,
    pub display_label: String,
    pub full_name: String,
    pub width: f32,
    pub is_active: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedTitlebarLayout {
    pub density: TitlebarDensity,
    pub control_gap: f32,
    pub group_gap: f32,
    pub show_wordmark: bool,
    pub show_status_transport: bool,
    pub mode_as_dropdown: bool,
    pub show_input_in_bar: bool,
    pub show_input_label: bool,
    pub show_scale_in_bar: bool,
    pub show_scale_label: bool,
    pub palette_style: PaletteButtonStyle,
    pub show_help_in_bar: bool,
    pub show_vault_lock_in_bar: bool,
    pub takeover_style: TakeoverDisplayStyle,
    pub recording_style: RecordingDisplayStyle,
    pub show_curtain_in_bar: bool,
    pub show_approvals_in_bar: bool,
    pub left_drag_width: f32,
    pub right_drag_width: f32,
    pub mode_centered: bool,
    pub used_width: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedSessionRowLayout {
    pub density: SessionPanelDensity,
    pub control_gap: f32,
    pub group_gap: f32,
    pub compact_home: bool,
    pub home_width: f32,
    pub visible_tabs: Vec<ResolvedTab>,
    pub hidden_session_ids: Vec<String>,
    pub overflow_picker_width: f32,
    pub visible_panels: Vec<PanelItemKind>,
    pub overflow_panels: Vec<PanelItemKind>,
    pub show_panel_labels: bool,
    pub show_agent_label: bool,
    pub right_group_width: f32,
    pub used_width: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedChromeLayout {
    pub client_width: f32,
    pub band: WidthBand,
    pub titlebar: ResolvedTitlebarLayout,
    pub session_row: ResolvedSessionRowLayout,
}

#[derive(Debug, Default)]
pub struct ChromeLayoutResolver {
    last_titlebar_density: Option<TitlebarDensity>,
    last_mode_collapsed_for_live: bool,
    last_had_live_items: bool,
    last_panel_density: Option<SessionPanelDensity>,
}

impl ChromeLayoutResolver {
    pub fn new() -> Self {
        Self::default()
    }

    /// Clears cached density hysteresis state (call on live language switch so newly measured
    /// labels resolve cleanly from their natural width band).
    pub fn invalidate(&mut self) {
        self.last_titlebar_density = None;
        self.last_mode_collapsed_for_live = false;
        self.last_had_live_items = false;
        self.last_panel_density = None;
    }

    pub fn resolve(
        &mut self,
        input: &ChromeLayoutInput,
        measurer: &mut dyn TextMeasurer,
    ) -> ResolvedChromeLayout {
        let client_w = input.client_width.max(MEASURED_MIN_CLIENT_WIDTH);
        let band = WidthBand::from_logical_width(client_w);

        let titlebar = self.resolve_titlebar(input, client_w, band, measurer);
        let session_row = self.resolve_session_row(input, client_w, band, measurer);

        ResolvedChromeLayout {
            client_width: client_w,
            band,
            titlebar,
            session_row,
        }
    }

    fn resolve_titlebar(
        &mut self,
        input: &ChromeLayoutInput,
        client_w: f32,
        band: WidthBand,
        measurer: &mut dyn TextMeasurer,
    ) -> ResolvedTitlebarLayout {
        let has_live_takeover = input.live_owner_label.is_some() || input.takeover_label.is_some();
        let has_live_items = has_live_takeover
            || input.has_recording_pill
            || input.pending_approvals_count > 0
            || input.curtain_active;

        let band_seed = TitlebarDensity::from_band(band);

        // If transient live actions (Take over / Recording / Approvals) just ended, clear stale
        // density hysteresis so the bar restores cleanly to its natural width band.
        if self.last_had_live_items && !has_live_items {
            self.last_titlebar_density = None;
            self.last_mode_collapsed_for_live = false;
        }

        // Apply +12 px hysteresis when promoting back toward a wider band density.
        let mut candidate = band_seed;
        if let Some(prev) = self.last_titlebar_density
            && candidate < prev
        {
            // Step upward from `prev` toward `band_seed` only if client_w has >= 12 px margin
            // above the promoted stage's band floor AND measured fit also has >= 12 px margin.
            let mut promoted = prev;
            for step in [
                TitlebarDensity::OverflowInput,
                TitlebarDensity::CompactLiveAndScale,
                TitlebarDensity::ModeDropdown,
                TitlebarDensity::CompactInputAndHelp,
                TitlebarDensity::CompactStatusAndPalette,
                TitlebarDensity::NoWordmark,
                TitlebarDensity::CompactGaps,
                TitlebarDensity::Full,
            ] {
                if step >= promoted || step < band_seed {
                    continue;
                }
                let floor_ok = step.band_min_width() <= 0.0
                    || client_w >= step.band_min_width() + HYSTERESIS_PX;
                if !floor_ok {
                    break;
                }
                let test_collapse_live = self.last_mode_collapsed_for_live && has_live_items;
                let probe =
                    measure_titlebar_candidate(input, client_w, step, test_collapse_live, measurer);
                if probe.spare_after_drag_floor >= HYSTERESIS_PX {
                    promoted = step;
                } else {
                    break;
                }
            }
            candidate = promoted;
        }

        // First: if live actions (Take over / Recording) are active on a session, check whether
        // collapsing ONLY the 4-mode strip -> [Mode ▾] lets us keep the current wide stage
        // (matching Spec Page 6 @ 1,240 px: VersyxDesk + QUIC 3 ms + Auto ▾ + Agent 1 + Take over + 00:12:38 + Input + Fit + Ctrl+K + ?).
        let mut collapse_mode_for_live = self.last_mode_collapsed_for_live && has_live_items;
        if input.on_session && has_live_items && candidate < TitlebarDensity::ModeDropdown {
            let probe_expanded =
                measure_titlebar_candidate(input, client_w, candidate, false, measurer);
            if probe_expanded.spare_after_drag_floor < 0.0 {
                collapse_mode_for_live = true;
            } else if collapse_mode_for_live
                && probe_expanded.spare_after_drag_floor >= HYSTERESIS_PX
            {
                collapse_mode_for_live = false;
            }
        } else if !has_live_items {
            collapse_mode_for_live = false;
        }

        // Now measure and collapse immediately if needed until the row fits cleanly.
        let mut measured = measure_titlebar_candidate(
            input,
            client_w,
            candidate,
            collapse_mode_for_live,
            measurer,
        );
        while measured.spare_after_drag_floor < 0.0 {
            if input.on_session
                && !collapse_mode_for_live
                && has_live_items
                && candidate < TitlebarDensity::ModeDropdown
            {
                collapse_mode_for_live = true;
                measured = measure_titlebar_candidate(
                    input,
                    client_w,
                    candidate,
                    collapse_mode_for_live,
                    measurer,
                );
                continue;
            }
            if let Some(next) = candidate.next_tighter() {
                candidate = next;
                measured = measure_titlebar_candidate(
                    input,
                    client_w,
                    candidate,
                    collapse_mode_for_live,
                    measurer,
                );
            } else {
                break;
            }
        }

        self.last_titlebar_density = Some(candidate);
        self.last_mode_collapsed_for_live = collapse_mode_for_live;
        self.last_had_live_items = has_live_items;
        measured.layout
    }

    fn resolve_session_row(
        &mut self,
        input: &ChromeLayoutInput,
        client_w: f32,
        band: WidthBand,
        measurer: &mut dyn TextMeasurer,
    ) -> ResolvedSessionRowLayout {
        let band_seed = SessionPanelDensity::from_band(band);

        // Apply +12 px hysteresis when promoting panel density back up.
        let mut candidate = band_seed;
        if let Some(prev) = self.last_panel_density
            && candidate < prev
        {
            let mut promoted = prev;
            for step in [
                SessionPanelDensity::FoldFilesShellChat,
                SessionPanelDensity::FoldFilesShell,
                SessionPanelDensity::FoldFiles,
                SessionPanelDensity::AllIcons,
                SessionPanelDensity::AgentLabelOnly,
                SessionPanelDensity::AllLabels,
            ] {
                if step >= promoted || step < band_seed {
                    continue;
                }
                let floor_ok = step.band_min_width() <= 0.0
                    || client_w >= step.band_min_width() + HYSTERESIS_PX;
                if !floor_ok {
                    break;
                }
                let (layout, spare_for_active) =
                    solve_session_row_candidate(input, client_w, step, measurer);
                let enough_room = if input.tabs.is_empty() {
                    spare_for_active >= HYSTERESIS_PX
                } else {
                    !layout.visible_tabs.is_empty() && spare_for_active >= HYSTERESIS_PX
                };
                if enough_room {
                    promoted = step;
                } else {
                    break;
                }
            }
            candidate = promoted;
        }

        let (mut resolved, mut spare_for_active) =
            solve_session_row_candidate(input, client_w, candidate, measurer);
        while spare_for_active < 0.0 {
            if let Some(next) = candidate.next_tighter() {
                candidate = next;
                let res = solve_session_row_candidate(input, client_w, candidate, measurer);
                resolved = res.0;
                spare_for_active = res.1;
            } else {
                break;
            }
        }

        self.last_panel_density = Some(candidate);
        resolved
    }
}

struct MeasuredTitlebar {
    layout: ResolvedTitlebarLayout,
    spare_after_drag_floor: f32,
}

fn measure_titlebar_candidate(
    input: &ChromeLayoutInput,
    client_w: f32,
    density: TitlebarDensity,
    collapse_mode_for_live: bool,
    measurer: &mut dyn TextMeasurer,
) -> MeasuredTitlebar {
    let compact_gaps = density >= TitlebarDensity::CompactGaps;
    let control_gap = if compact_gaps { 2.0 } else { 4.0 };
    let group_gap = if compact_gaps { 6.0 } else { 8.0 };

    let show_wordmark = matches!(density, TitlebarDensity::Full | TitlebarDensity::CompactGaps);
    let show_status_transport = density <= TitlebarDensity::NoWordmark
        || (input.status_is_alert && density < TitlebarDensity::ModeDropdown);
    let mode_as_dropdown =
        density >= TitlebarDensity::ModeDropdown || collapse_mode_for_live;
    let show_input_in_bar = input.on_session && density < TitlebarDensity::OverflowInput;
    let show_input_label = density <= TitlebarDensity::CompactStatusAndPalette;
    let show_scale_in_bar = input.on_session && density < TitlebarDensity::OverflowInputAndScale;
    let show_scale_label = density <= TitlebarDensity::ModeDropdown;
    let palette_style = match density {
        TitlebarDensity::Full
        | TitlebarDensity::CompactGaps
        | TitlebarDensity::NoWordmark => PaletteButtonStyle::FullPill,
        TitlebarDensity::CompactStatusAndPalette => PaletteButtonStyle::IconOnly,
        _ => PaletteButtonStyle::InMore,
    };
    let show_help_in_bar = density <= TitlebarDensity::CompactStatusAndPalette;
    let show_vault_lock_in_bar =
        input.vault_lock_eligible && density <= TitlebarDensity::CompactStatusAndPalette;

    let has_takeover = input.live_owner_label.is_some() || input.takeover_label.is_some();
    let takeover_style = if !has_takeover || !input.on_session {
        TakeoverDisplayStyle::Hidden
    } else if density >= TitlebarDensity::CompactLiveAndScale {
        TakeoverDisplayStyle::Compact
    } else {
        TakeoverDisplayStyle::Full
    };

    let recording_style = if !input.has_recording_pill || !input.on_session {
        RecordingDisplayStyle::Hidden
    } else if density >= TitlebarDensity::CompactLiveAndScale {
        RecordingDisplayStyle::CompactRec
    } else {
        RecordingDisplayStyle::FullTimer
    };

    let show_curtain_in_bar =
        input.on_session && input.curtain_active && density <= TitlebarDensity::ModeDropdown;
    let show_approvals_in_bar =
        input.on_session && input.pending_approvals_count > 0 && density <= TitlebarDensity::CompactLiveAndScale;

    // 1. Measure LEFT cluster (outer inset + brand cube + optional wordmark + connection health or Home alert)
    let mut left_w = OUTER_INSET + CTRL_MIN_WIDTH; // cube button 28 px
    if show_wordmark {
        let wm_w = measurer.measure_text(ChromeFontStyle::UiSemibold12, "VersyxDesk");
        left_w += 6.0 + wm_w;
    }
    if input.on_session {
        let status_txt = if show_status_transport {
            &input.status_full_text
        } else {
            &input.status_compact_text
        };
        let raw_status_w = (8.0
            + 16.0
            + 6.0
            + measurer.measure_text(ChromeFontStyle::MonoMedium11, status_txt)
            + 4.0
            + 12.0
            + 8.0)
            .max(CTRL_MIN_WIDTH);
        let status_w = if show_status_transport {
            raw_status_w
        } else {
            raw_status_w.min(96.0)
        };
        left_w += group_gap + status_w;
    } else if let Some(ref alert_txt) = input.home_background_alert {
        let max_alert_w = (client_w * 0.42).clamp(140.0, 320.0);
        let alert_w = (16.0
            + 6.0
            + measurer.measure_text(ChromeFontStyle::UiMedium12, alert_txt)
            + 16.0)
            .min(max_alert_w);
        left_w += group_gap + alert_w;
    }

    // 2. Measure CENTER cluster (Mode selector + live ownership/Take over + Recording + Approvals + Curtain)
    let mut center_w = 0.0f32;
    if input.on_session {
        let mode_w = if mode_as_dropdown {
            let eye_w = if input.active_mode_is_watch { 16.0 + 5.0 } else { 0.0 };
            let lbl_w = measurer.measure_text(ChromeFontStyle::UiSemibold12, &input.active_mode_label);
            (10.0 + eye_w + lbl_w + 6.0 + 12.0 + 8.0).clamp(76.0, 118.0)
        } else {
            let pad = if compact_gaps { 14.0 } else { 18.0 };
            let lbl_human = i18n::t(input.lang, MsgKey::ChromeModeHuman);
            let lbl_copilot = i18n::t(input.lang, MsgKey::ChromeModeCopilot);
            let lbl_auto = i18n::t(input.lang, MsgKey::ChromeModeAuto);
            let lbl_watch = i18n::t(input.lang, MsgKey::ChromeModeWatch);
            let w_human = measurer.measure_text(ChromeFontStyle::UiSemibold12, &lbl_human) + pad;
            let w_copilot =
                measurer.measure_text(ChromeFontStyle::UiSemibold12, &lbl_copilot) + pad;
            let w_auto = measurer.measure_text(ChromeFontStyle::UiSemibold12, &lbl_auto) + pad;
            let w_watch = 14.0
                + 4.0
                + measurer.measure_text(ChromeFontStyle::UiSemibold12, &lbl_watch)
                + pad;
            4.0 + w_human + w_copilot + w_auto + w_watch + control_gap * 3.0
        };
        center_w += mode_w;

        match takeover_style {
            TakeoverDisplayStyle::Hidden => {}
            TakeoverDisplayStyle::Full => {
                if let Some(ref owner) = input.live_owner_label {
                    // Matches titlebar `#tb-input-owner`: px(7)*2 + border(2) + dot(6) + gap(5) = 27 px.
                    let owner_w = (27.0
                        + measurer.measure_text(ChromeFontStyle::UiMedium12, owner))
                        .clamp(48.0, 104.0);
                    center_w += control_gap + owner_w;
                }
                let default_takeover = i18n::t(input.lang, MsgKey::ChromeTakeoverEsc);
                let btn_txt = input
                    .takeover_label
                    .as_deref()
                    .unwrap_or(default_takeover.as_ref());
                let btn_w = (10.0
                    + 12.0
                    + 6.0
                    + measurer.measure_text(ChromeFontStyle::UiSemibold12, btn_txt)
                    + 10.0)
                    .max(TAKEOVER_MIN_WIDTH);
                center_w += control_gap + btn_w;
            }
            TakeoverDisplayStyle::Compact => {
                if let Some(ref owner) = input.live_owner_label {
                    let owner_w = (27.0
                        + measurer.measure_text(ChromeFontStyle::UiMedium12, owner))
                        .clamp(42.0, 68.0);
                    center_w += control_gap + owner_w;
                }
                center_w += control_gap + TAKEOVER_MIN_WIDTH;
            }
        }

        match recording_style {
            RecordingDisplayStyle::Hidden => {}
            RecordingDisplayStyle::FullTimer => {
                // Reserve tabular "00:00:00" width so digits never shift neighbors.
                let ref_text = if input.recording_full_text.len() > 8 {
                    input.recording_full_text.as_str()
                } else {
                    "00:00:00"
                };
                let rec_w =
                    10.0 + 8.0 + 6.0 + measurer.measure_text(ChromeFontStyle::MonoMedium12, ref_text) + 10.0;
                center_w += group_gap + rec_w;
            }
            RecordingDisplayStyle::CompactRec => {
                let rec_lbl = i18n::t(input.lang, MsgKey::ChromeRecShort);
                let rec_ellipsis = i18n::t(input.lang, MsgKey::ChromeRecEllipsis);
                let text_w = measurer
                    .measure_text(ChromeFontStyle::MonoSemibold11, &rec_lbl)
                    .max(measurer.measure_text(ChromeFontStyle::UiMedium12, &rec_ellipsis));
                // Matches titlebar compact recording pill (capped at 72 px when compact).
                let rec_w = (9.0 + 13.0 + 6.0 + text_w + 9.0).min(72.0);
                center_w += control_gap + rec_w;
            }
        }

        if show_approvals_in_bar {
            let lbl = i18n::t_plural(
                input.lang,
                MsgKey::ChromePendingApprovals,
                input.pending_approvals_count as u64,
                &[],
            );
            let app_w =
                8.0 + 6.0 + 5.0 + measurer.measure_text(ChromeFontStyle::MonoSemibold11, &lbl) + 8.0;
            center_w += control_gap + app_w;
        }

        if show_curtain_in_bar {
            let cur_lbl = i18n::t(input.lang, MsgKey::ChromeCurtainShort);
            let cur_w =
                8.0 + 6.0 + 5.0 + measurer.measure_text(ChromeFontStyle::MonoMedium11, &cur_lbl) + 8.0;
            center_w += control_gap + cur_w;
        }
    }

    // 3. Measure RIGHT cluster (Input, Scaling, More, Palette, Vault Lock, Help, Captions)
    let mut right_w = input.caption_width;
    if input.caption_width > 0.0 {
        right_w += group_gap + 1.0; // separator before native caption buttons
    } else {
        right_w += OUTER_INSET;
    }

    let mut right_items = 0usize;
    let mut add_right_item = |w: f32, is_new_group: bool| {
        if right_items > 0 {
            right_w += if is_new_group { group_gap } else { control_gap };
        }
        right_w += w;
        right_items += 1;
    };

    if show_input_in_bar {
        let w = if show_input_label {
            let input_lbl = i18n::t(input.lang, MsgKey::ChromeInputLabel);
            8.0 + 16.0
                + 6.0
                + measurer.measure_text(ChromeFontStyle::UiMedium12, &input_lbl)
                + 4.0
                + 12.0
                + 6.0
        } else {
            CTRL_MIN_WIDTH
        };
        add_right_item(w, false);
    }

    if show_scale_in_bar {
        let w = if show_scale_label {
            8.0 + 16.0
                + 6.0
                + measurer.measure_text(ChromeFontStyle::UiMedium12, &input.active_scale_label)
                + 4.0
                + 12.0
                + 6.0
        } else {
            CTRL_MIN_WIDTH
        };
        add_right_item(w, false);
    }

    // More (···) is always present on a session, and also on Home if Help or Palette overflowed.
    if input.on_session || !show_help_in_bar || palette_style == PaletteButtonStyle::InMore {
        add_right_item(CTRL_MIN_WIDTH, false);
    }

    match palette_style {
        PaletteButtonStyle::FullPill => {
            let w = 8.0
                + 14.0
                + 6.0
                + measurer.measure_text(ChromeFontStyle::MonoMedium11, "Ctrl + K")
                + 10.0;
            add_right_item(w, true);
        }
        PaletteButtonStyle::IconOnly => {
            add_right_item(CTRL_MIN_WIDTH, true);
        }
        PaletteButtonStyle::InMore => {}
    }

    if show_vault_lock_in_bar {
        add_right_item(CTRL_MIN_WIDTH, false);
    }

    if show_help_in_bar {
        add_right_item(CTRL_MIN_WIDTH, false);
    }

    // Total required width with minimum 48 px contiguous drag floor + gap between center & right
    let min_center_right_gap = if center_w > 0.0 { group_gap } else { 0.0 };
    let required_min = left_w + DRAG_FLOOR_WIDTH + center_w + min_center_right_gap + right_w;
    let spare_after_drag_floor = client_w - required_min;

    // Distribute remaining width: keep ONE primary contiguous blank drag area (>= 48 px, 96 px preferred)
    // and center the mode selector in the remaining space when possible without colliding.
    let (left_drag_width, right_drag_width, mode_centered) = if !input.on_session || center_w <= 0.0
    {
        let drag = (client_w - left_w - right_w).max(DRAG_FLOOR_WIDTH);
        (drag, 0.0, false)
    } else {
        let free = (client_w - left_w - center_w - right_w).max(0.0);
        let target_center_x = (client_w - input.caption_width) * 0.5;
        let ideal_left_drag = (target_center_x - center_w * 0.5) - left_w;
        let ideal_right_drag = free - ideal_left_drag;

        if ideal_left_drag >= DRAG_FLOOR_WIDTH && ideal_right_drag >= group_gap {
            // Centering leaves both a >=48 px contiguous primary drag region AND clean right clearance.
            (ideal_left_drag, ideal_right_drag, true)
        } else if free >= DRAG_FLOOR_WIDTH + group_gap {
            // Shift mode selector gently so primary blank drag region gets priority (up to preferred 96 px, then all extra).
            let right_gap = group_gap.max((free - DRAG_PREFERRED_WIDTH) * 0.25).min(free - DRAG_FLOOR_WIDTH);
            let left_drag = (free - right_gap).max(DRAG_FLOOR_WIDTH);
            (left_drag, (free - left_drag).max(0.0), false)
        } else {
            (free.max(0.0), 0.0, false)
        }
    };

    let used_width = left_w + left_drag_width + center_w + right_drag_width + right_w;

    MeasuredTitlebar {
        layout: ResolvedTitlebarLayout {
            density,
            control_gap,
            group_gap,
            show_wordmark,
            show_status_transport,
            mode_as_dropdown,
            show_input_in_bar,
            show_input_label,
            show_scale_in_bar,
            show_scale_label,
            palette_style,
            show_help_in_bar,
            show_vault_lock_in_bar,
            takeover_style,
            recording_style,
            show_curtain_in_bar,
            show_approvals_in_bar,
            left_drag_width,
            right_drag_width,
            mode_centered,
            used_width,
        },
        spare_after_drag_floor,
    }
}

fn solve_session_row_candidate(
    input: &ChromeLayoutInput,
    client_w: f32,
    density: SessionPanelDensity,
    measurer: &mut dyn TextMeasurer,
) -> (ResolvedSessionRowLayout, f32) {
    let compact_gaps = density >= SessionPanelDensity::AllIcons;
    let control_gap = if compact_gaps { 2.0 } else { 4.0 };
    let group_gap = if compact_gaps { 6.0 } else { 8.0 };

    let show_panel_labels = density == SessionPanelDensity::AllLabels;
    let show_agent_label = matches!(
        density,
        SessionPanelDensity::AllLabels | SessionPanelDensity::AgentLabelOnly
    );
    let compact_home = density >= SessionPanelDensity::AllIcons;

    // 1. Determine visible vs overflowed right-hand panel controls.
    // On Home (no active session), ordinary remote panels (Audio/Chat/Shell/Files) are hidden;
    // Agent & Fullscreen remain anchored on the right.
    let mut visible_panels: Vec<PanelItemKind> = Vec::with_capacity(6);
    let mut overflow_panels: Vec<PanelItemKind> = Vec::new();

    if input.on_session {
        if density < SessionPanelDensity::FoldSecondaryPanels {
            visible_panels.push(PanelItemKind::Audio);
        } else {
            overflow_panels.push(PanelItemKind::Audio);
        }
        if density < SessionPanelDensity::FoldFilesShellChat {
            visible_panels.push(PanelItemKind::Chat);
        } else {
            overflow_panels.push(PanelItemKind::Chat);
        }
        if density < SessionPanelDensity::FoldFilesShell {
            visible_panels.push(PanelItemKind::Shell);
        } else {
            overflow_panels.push(PanelItemKind::Shell);
        }
        if density < SessionPanelDensity::FoldFiles {
            visible_panels.push(PanelItemKind::Files);
        } else {
            overflow_panels.push(PanelItemKind::Files);
        }
    }
    visible_panels.push(PanelItemKind::Agent);
    visible_panels.push(PanelItemKind::Fullscreen);

    // Measure right panel group (always anchored at fixed OUTER_INSET on the right).
    let mut right_group_width = OUTER_INSET;
    for (idx, panel) in visible_panels.iter().enumerate() {
        if idx > 0 {
            right_group_width += control_gap;
        }
        let w = match panel {
            PanelItemKind::Audio => CTRL_MIN_WIDTH,
            PanelItemKind::Fullscreen => CTRL_MIN_WIDTH,
            PanelItemKind::Chat => {
                let badge_w = if input.chat_unread_count > 0 { 18.0 } else { 0.0 };
                if show_panel_labels {
                    let lbl = i18n::t(input.lang, MsgKey::ChromePanelChat);
                    8.0 + 16.0
                        + 6.0
                        + measurer.measure_text(ChromeFontStyle::UiMedium12, &lbl)
                        + badge_w
                        + 8.0
                } else {
                    CTRL_MIN_WIDTH + badge_w
                }
            }
            PanelItemKind::Shell => {
                let badge_w = if input.shell_live_tabs > 0 { 16.0 } else { 0.0 };
                if show_panel_labels {
                    let lbl = i18n::t(input.lang, MsgKey::ChromePanelShell);
                    8.0 + 16.0
                        + 6.0
                        + measurer.measure_text(ChromeFontStyle::UiMedium12, &lbl)
                        + badge_w
                        + 8.0
                } else {
                    CTRL_MIN_WIDTH + badge_w
                }
            }
            PanelItemKind::Files => {
                if show_panel_labels {
                    let lbl = i18n::t(input.lang, MsgKey::ChromePanelFiles);
                    8.0 + 16.0
                        + 6.0
                        + measurer.measure_text(ChromeFontStyle::UiMedium12, &lbl)
                        + 8.0
                } else {
                    CTRL_MIN_WIDTH
                }
            }
            PanelItemKind::Agent => {
                if show_agent_label {
                    let lbl = i18n::t(input.lang, MsgKey::ChromePanelAgent);
                    8.0 + 16.0
                        + 6.0
                        + measurer.measure_text(ChromeFontStyle::UiMedium12, &lbl)
                        + 8.0
                } else {
                    CTRL_MIN_WIDTH
                }
            }
        };
        right_group_width += w;
    }

    // 2. Measure Home button and + New Session button.
    let home_width = if compact_home {
        CTRL_MIN_WIDTH
    } else {
        let home_lbl = i18n::t(input.lang, MsgKey::ChromeHomeLabel);
        8.0 + 16.0 + 6.0 + measurer.measure_text(ChromeFontStyle::UiMedium12, &home_lbl) + 8.0
    };
    let new_btn_width = CTRL_MIN_WIDTH;

    // Budget available strictly for the tab strip + optional "N more ▾" picker.
    let fixed_left = OUTER_INSET + home_width + control_gap + new_btn_width;
    let tab_area_budget = client_w - fixed_left - group_gap - right_group_width;

    if input.tabs.is_empty() {
        let used_width = fixed_left + right_group_width;
        return (
            ResolvedSessionRowLayout {
                density,
                control_gap,
                group_gap,
                compact_home,
                home_width,
                visible_tabs: Vec::new(),
                hidden_session_ids: Vec::new(),
                overflow_picker_width: 0.0,
                visible_panels,
                overflow_panels,
                show_panel_labels,
                show_agent_label,
                right_group_width,
                used_width,
            },
            tab_area_budget,
        );
    }

    // 3. Disambiguate similar/duplicate names across all open tabs.
    let base_names = build_unique_base_names(&input.tabs);

    // Measure preferred content width for every tab:
    // pl(9) + dot(6) + gap(6) + text + extra_badges + gap(6) + close(18) + pr(5) + 4px subpixel buffer = 54px.
    // Must be >= rendered chrome overhead so smart prefix…suffix disambiguation triggers BEFORE GPUI .truncate()!
    let tab_chrome_overhead = |t: &TabLayoutInput| -> f32 {
        let mut extra = 0.0;
        if t.has_recording {
            extra += 12.0;
        }
        if t.has_agent_activity || t.has_pending_approval {
            extra += 12.0;
        }
        if t.unread_chat > 0 {
            extra += 12.0;
        }
        54.0 + extra
    };

    let preferred_widths: Vec<f32> = input
        .tabs
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let style = if t.is_active {
                ChromeFontStyle::UiSemibold12
            } else {
                ChromeFontStyle::UiMedium12
            };
            let text_w = measurer.measure_text(style, &base_names[i]);
            let min_w = if t.is_active {
                TAB_MIN_ACTIVE_WIDTH
            } else {
                TAB_TYPICAL_MIN_WIDTH
            };
            (tab_chrome_overhead(t) + text_w).clamp(min_w, TAB_MAX_WIDTH)
        })
        .collect();

    let total_tabs = input.tabs.len();
    let active_idx = input.tabs.iter().position(|t| t.is_active);

    // Helper: check if a subset of indices fits inside `budget` and compute allocated widths.
    let fit_subset = |indices: &[usize], budget: f32| -> Option<Vec<f32>> {
        if indices.is_empty() {
            return Some(Vec::new());
        }
        let gaps = control_gap * (indices.len() as f32); // gap before each tab / before next item
        let avail = budget - gaps;
        if avail <= 0.0 {
            return None;
        }
        let min_widths: Vec<f32> = indices
            .iter()
            .map(|&i| {
                if input.tabs[i].is_active {
                    TAB_MIN_ACTIVE_WIDTH
                } else {
                    TAB_MIN_INACTIVE_WIDTH
                }
            })
            .collect();
        let min_sum: f32 = min_widths.iter().sum();
        if min_sum > avail {
            return None;
        }
        let pref_sum: f32 = indices.iter().map(|&i| preferred_widths[i]).sum();
        if pref_sum <= avail {
            return Some(indices.iter().map(|&i| preferred_widths[i]).collect());
        }
        // Keep active tab as close to preferred width as possible; shrink inactive tabs proportionally.
        let mut widths = min_widths;
        let mut remaining = avail - min_sum;
        // Pass 1: give active tab its preferred delta first.
        for (slot, &orig_idx) in indices.iter().enumerate() {
            if input.tabs[orig_idx].is_active {
                let want = (preferred_widths[orig_idx] - widths[slot]).max(0.0);
                let grant = want.min(remaining);
                widths[slot] += grant;
                remaining -= grant;
            }
        }
        // Pass 2: distribute remaining width proportionally across inactive tabs.
        let inactive_want: f32 = indices
            .iter()
            .enumerate()
            .filter(|&(_, &orig_idx)| !input.tabs[orig_idx].is_active)
            .map(|(slot, &orig_idx)| (preferred_widths[orig_idx] - widths[slot]).max(0.0))
            .sum();
        if inactive_want > 0.0 && remaining > 0.0 {
            let ratio = (remaining / inactive_want).min(1.0);
            for (slot, &orig_idx) in indices.iter().enumerate() {
                if !input.tabs[orig_idx].is_active {
                    let want = (preferred_widths[orig_idx] - widths[slot]).max(0.0);
                    widths[slot] += (want * ratio).floor();
                }
            }
        }
        Some(widths)
    };

    // Start with all tabs visible; if they don't fit, reserve "N more ▾" width and evict inactive
    // tabs furthest from the active tab (tie-break: least recently focused).
    let mut visible_indices: Vec<usize> = (0..total_tabs).collect();
    let mut hidden_indices: Vec<usize> = Vec::new();
    let mut overflow_picker_width = 0.0f32;

    let allocated_widths = if let Some(widths) = fit_subset(&visible_indices, tab_area_budget) {
        widths
    } else {
        // Build eviction priority order for inactive tabs:
        // 1. Furthest index distance from active tab (descending).
        // 2. Least recently focused (`last_focused_seq` ascending).
        // 3. Higher source index (rightmost first when on Home).
        let mut eviction_candidates: Vec<usize> = (0..total_tabs)
            .filter(|&i| Some(i) != active_idx)
            .collect();
        eviction_candidates.sort_by(|&a, &b| {
            let dist_a = active_idx.map(|act| act.abs_diff(a)).unwrap_or(a);
            let dist_b = active_idx.map(|act| act.abs_diff(b)).unwrap_or(b);
            dist_b
                .cmp(&dist_a)
                .then_with(|| input.tabs[a].last_focused_seq.cmp(&input.tabs[b].last_focused_seq))
                .then_with(|| b.cmp(&a))
        });

        let mut fitted: Option<Vec<f32>> = None;
        for evict_idx in eviction_candidates {
            hidden_indices.push(evict_idx);
            visible_indices.retain(|&i| i != evict_idx);
            let hidden_count = hidden_indices.len();
            let picker_label = i18n::t_plural(
                input.lang,
                MsgKey::ChromeTabsMore,
                hidden_count as u64,
                &[],
            );
            let any_hidden_alert = hidden_indices.iter().any(|&i| {
                let t = &input.tabs[i];
                t.has_recording || t.has_agent_activity || t.has_pending_approval
            });
            let alert_dot_w = if any_hidden_alert { 10.0 } else { 0.0 };
            // Matches session_row `#sr-overflow-picker`: px(8)*2 + border(2) + optional dot(6+4) + mono text + gap(4) + chevron(11).
            overflow_picker_width = 18.0
                + alert_dot_w
                + measurer.measure_text(ChromeFontStyle::MonoMedium12, &picker_label)
                + 4.0
                + 12.0;
            let budget_with_picker = tab_area_budget - overflow_picker_width - control_gap;
            if let Some(widths) = fit_subset(&visible_indices, budget_with_picker) {
                fitted = Some(widths);
                break;
            }
        }
        fitted.unwrap_or_else(|| {
            // Even with only the active tab (or 0 inactive tabs), clamp active tab to available budget.
            let budget_with_picker = tab_area_budget - overflow_picker_width - control_gap;
            visible_indices
                .iter()
                .map(|_| (budget_with_picker - control_gap).max(72.0))
                .collect()
        })
    };

    // Preserve source order for hidden IDs as well.
    hidden_indices.sort_unstable();
    let hidden_session_ids: Vec<String> = hidden_indices
        .iter()
        .map(|&i| input.tabs[i].session_id.clone())
        .collect();

    // Compute final disambiguated/truncated display labels for each visible tab.
    let visible_tabs: Vec<ResolvedTab> = visible_indices
        .iter()
        .zip(allocated_widths.iter())
        .map(|(&orig_idx, &w)| {
            let tab = &input.tabs[orig_idx];
            let style = if tab.is_active {
                ChromeFontStyle::UiSemibold12
            } else {
                ChromeFontStyle::UiMedium12
            };
            // Reserve a tiny 2px rounding buffer below max_text_w so GPUI's CSS truncation never
            // clips our already-disambiguated suffix (e.g. `BUILD-…-01` -> `BUILD-…-01`, never `BU.......`).
            let max_text_w = (w - tab_chrome_overhead(tab) - 2.0).max(24.0);
            let display_label = format_tab_display_label(
                &base_names[orig_idx],
                &base_names,
                orig_idx,
                max_text_w,
                style,
                measurer,
            );
            ResolvedTab {
                session_id: tab.session_id.clone(),
                display_label,
                full_name: tab.host_name.clone(),
                width: w,
                is_active: tab.is_active,
            }
        })
        .collect();

    let tabs_total_w: f32 = visible_tabs.iter().map(|t| t.width + control_gap).sum();
    let picker_total_w = if overflow_picker_width > 0.0 {
        overflow_picker_width + control_gap
    } else {
        0.0
    };
    let used_width = fixed_left + tabs_total_w + picker_total_w + right_group_width;

    // Spare room for the active tab (minimum required floor: active tab + picker if >1 tab).
    let active_floor_needed = if total_tabs > 1 {
        let min_picker_lbl = i18n::t_plural(
            input.lang,
            MsgKey::ChromeTabsMore,
            (total_tabs - 1) as u64,
            &[],
        );
        let any_inactive_alert = input.tabs.iter().any(|t| {
            !t.is_active && (t.has_recording || t.has_agent_activity || t.has_pending_approval)
        });
        let alert_dot_w = if any_inactive_alert { 10.0 } else { 0.0 };
        let min_picker = 18.0
            + alert_dot_w
            + measurer.measure_text(ChromeFontStyle::MonoMedium12, &min_picker_lbl)
            + 4.0
            + 12.0
            + control_gap;
        TAB_MIN_ACTIVE_WIDTH + control_gap + min_picker
    } else {
        TAB_MIN_ACTIVE_WIDTH + control_gap
    };
    let spare_for_active = tab_area_budget - active_floor_needed;

    (
        ResolvedSessionRowLayout {
            density,
            control_gap,
            group_gap,
            compact_home,
            home_width,
            visible_tabs,
            hidden_session_ids,
            overflow_picker_width,
            visible_panels,
            overflow_panels,
            show_panel_labels,
            show_agent_label,
            right_group_width,
            used_width,
        },
        spare_for_active,
    )
}

/// Generates unambiguous base labels for all open sessions:
/// - If different `host_id`s share the same `host_name` (case-insensitive) and have distinct
///   endpoints, appends the short endpoint hint (`HOMESERVER (192.0.2.10)`).
/// - If multiple sessions target the same `host_id` (or share an endpoint), appends a stable
///   ordinal alias (`HOMESERVER #1`, `HOMESERVER #2`).
fn build_unique_base_names(tabs: &[TabLayoutInput]) -> Vec<String> {
    let mut name_groups: HashMap<String, Vec<usize>> = HashMap::new();
    for (idx, t) in tabs.iter().enumerate() {
        name_groups
            .entry(t.host_name.to_lowercase())
            .or_default()
            .push(idx);
    }

    let mut result = vec![String::new(); tabs.len()];
    for indices in name_groups.values() {
        if indices.len() == 1 {
            let i = indices[0];
            result[i] = tabs[i].host_name.clone();
            continue;
        }
        let distinct_hosts: std::collections::HashSet<&str> = indices
            .iter()
            .map(|&i| tabs[i].host_id.as_str())
            .collect();
        let distinct_endpoints: std::collections::HashSet<&str> = indices
            .iter()
            .filter(|&&i| !tabs[i].endpoint_hint.is_empty())
            .map(|&i| tabs[i].endpoint_hint.as_str())
            .collect();
        let use_endpoint =
            distinct_hosts.len() == indices.len() && distinct_endpoints.len() == indices.len();
        for (ord, &i) in indices.iter().enumerate() {
            if use_endpoint {
                let short_ep = tabs[i]
                    .endpoint_hint
                    .split(':')
                    .next()
                    .unwrap_or(&tabs[i].endpoint_hint);
                result[i] = format!("{} ({short_ep})", tabs[i].host_name);
            } else {
                result[i] = format!("{} #{}", tabs[i].host_name, ord + 1);
            }
        }
    }
    result
}

/// Truncates `name` to fit `max_text_w` while preserving distinguishing prefix and suffix
/// characters whenever another open session shares a common prefix (e.g. `BUILD-…-01` / `BUILD-…-02`).
pub fn format_tab_display_label(
    name: &str,
    all_names: &[String],
    self_idx: usize,
    max_text_w: f32,
    style: ChromeFontStyle,
    measurer: &mut dyn TextMeasurer,
) -> String {
    if measurer.measure_text(style, name) <= max_text_w {
        return name.to_string();
    }
    let chars: Vec<char> = name.chars().collect();
    if chars.len() <= 3 {
        return name.to_string();
    }

    // Detect whether any sibling shares a leading prefix of >= 4 characters and compute the
    // longest common prefix among matching siblings so the kept suffix always includes the
    // differing tail characters (clamped to 3..=5 chars).
    let mut max_common_prefix = 0usize;
    for (idx, other) in all_names.iter().enumerate() {
        if idx == self_idx {
            continue;
        }
        let common = name
            .chars()
            .zip(other.chars())
            .take_while(|(a, b)| a.eq_ignore_ascii_case(b))
            .count();
        if common >= 4 {
            max_common_prefix = max_common_prefix.max(common);
        }
    }

    if max_common_prefix >= 4 {
        let diff_tail = chars.len().saturating_sub(max_common_prefix);
        let suffix_len = diff_tail.clamp(3, 5).min(chars.len().saturating_sub(1));
        let suffix: String = chars[chars.len() - suffix_len..].iter().collect();
        let mut best = format!("…{suffix}");
        for prefix_len in 1..chars.len().saturating_sub(suffix_len) {
            let prefix: String = chars[..prefix_len].iter().collect();
            let candidate = format!("{prefix}…{suffix}");
            if measurer.measure_text(style, &candidate) <= max_text_w {
                best = candidate;
            } else {
                break;
            }
        }
        return best;
    }

    // Standard tail ellipsis.
    let mut best = String::from("…");
    for take in 1..chars.len() {
        let candidate: String = chars[..take].iter().chain(std::iter::once(&'…')).collect();
        if measurer.measure_text(style, &candidate) <= max_text_w {
            best = candidate;
        } else {
            break;
        }
    }
    best
}

/// Computes a clamped horizontal `left` coordinate for a popover of width `popover_w` anchored at
/// `anchor_x` inside a window of logical width `client_w` (flipping/clamping near edges).
pub fn clamp_popover_left(anchor_x: f32, popover_w: f32, client_w: f32, align_right: bool) -> f32 {
    let margin = OUTER_INSET;
    let max_left = (client_w - popover_w - margin).max(margin);
    let desired = if align_right {
        anchor_x - popover_w
    } else {
        anchor_x
    };
    desired.clamp(margin, max_left)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_tabs(names: &[&str], active: usize) -> Vec<TabLayoutInput> {
        names
            .iter()
            .enumerate()
            .map(|(i, name)| TabLayoutInput {
                session_id: format!("sess-{i}"),
                host_id: format!("host-{i}"),
                host_name: (*name).to_string(),
                endpoint_hint: format!("192.0.2.{}:4685", i + 10),
                is_active: i == active,
                last_focused_seq: (i as u64) + 1,
                has_recording: false,
                has_agent_activity: false,
                has_pending_approval: false,
                unread_chat: 0,
            })
            .collect()
    }

    fn base_input(width: f32, tabs: Vec<TabLayoutInput>) -> ChromeLayoutInput {
        ChromeLayoutInput {
            lang: ResolvedLanguage::ENGLISH,
            client_width: width,
            caption_width: WINDOW_CAPTION_WIDTH,
            on_session: !tabs.is_empty(),
            active_mode_label: "Human".into(),
            active_mode_is_watch: false,
            active_scale_label: "Fit".into(),
            status_full_text: "QUIC 3 ms".into(),
            status_compact_text: "3 ms".into(),
            status_is_alert: false,
            live_owner_label: None,
            takeover_label: None,
            has_recording_pill: false,
            recording_full_text: "00:00:00".into(),
            pending_approvals_count: 0,
            curtain_active: false,
            vault_lock_eligible: false,
            home_background_alert: None,
            chat_unread_count: 0,
            shell_live_tabs: 0,
            tabs,
        }
    }

    #[test]
    fn acceptance_widths_and_breakpoints_fit_with_zero_overflow() {
        let mut measurer = DeterministicTextMeasurer;
        let widths = [
            1920.0, 1440.0, 1401.0, 1400.0, 1399.0, 1366.0, 1280.0, 1180.0, 1101.0, 1100.0,
            1099.0, 1093.0, 1024.0, 901.0, 900.0, 899.0, 800.0, 768.0, 701.0, 700.0, 699.0,
            640.0, 480.0,
        ];
        let names = [
            "HOMESERVER",
            "DEVBOX",
            "STUDIO",
            "LAB-01",
            "WORKSTATION",
            "BUILD",
            "NAS",
            "QA-PC",
        ];

        for &w in &widths {
            let mut resolver = ChromeLayoutResolver::new();
            let input = base_input(w, make_tabs(&names, 0));
            let res = resolver.resolve(&input, &mut measurer);

            assert!(
                res.titlebar.used_width <= w + 0.5,
                "titlebar overflow at {w}px: used={}px",
                res.titlebar.used_width
            );
            assert!(
                res.session_row.used_width <= w + 0.5,
                "session row overflow at {w}px: used={}px",
                res.session_row.used_width
            );
            assert!(
                res.titlebar.left_drag_width >= DRAG_FLOOR_WIDTH - 0.5,
                "drag floor violated at {w}px: drag={}px",
                res.titlebar.left_drag_width
            );
            assert_eq!(
                res.session_row.visible_tabs.len() + res.session_row.hidden_session_ids.len(),
                names.len(),
                "visible + hidden must equal total tabs at {w}px"
            );
            assert!(
                res.session_row.visible_tabs.iter().any(|t| t.is_active),
                "active tab must remain visible at {w}px"
            );
        }
    }

    #[test]
    fn hysteresis_prevents_oscillation_across_breakpoints() {
        let mut measurer = DeterministicTextMeasurer;
        let mut resolver = ChromeLayoutResolver::new();
        let tabs = make_tabs(&["HOMESERVER", "DEVBOX", "SANDBOX"], 0);

        // Start above 1400 -> Full
        let r_wide = resolver.resolve(&base_input(1420.0, tabs.clone()), &mut measurer);
        assert_eq!(r_wide.titlebar.density, TitlebarDensity::Full);

        // Drop 1 px below 1400 -> collapses immediately
        let r_drop = resolver.resolve(&base_input(1399.0, tabs.clone()), &mut measurer);
        assert_eq!(r_drop.titlebar.density, TitlebarDensity::CompactGaps);

        // Bounce back to 1400, 1405, 1411 -> must NOT oscillate back to Full yet (< 12 px hysteresis)
        for w in [1400.0, 1405.0, 1411.0] {
            let r = resolver.resolve(&base_input(w, tabs.clone()), &mut measurer);
            assert_eq!(
                r.titlebar.density,
                TitlebarDensity::CompactGaps,
                "should not promote at {w}px before +12px hysteresis"
            );
        }

        // At 1412 px (+12 px) -> promotes cleanly back to Full
        let r_prom = resolver.resolve(&base_input(1412.0, tabs.clone()), &mut measurer);
        assert_eq!(r_prom.titlebar.density, TitlebarDensity::Full);

        // Repeat ±1 px check around 900 px breakpoint
        let _ = resolver.resolve(&base_input(920.0, tabs.clone()), &mut measurer);
        let r_899 = resolver.resolve(&base_input(899.0, tabs.clone()), &mut measurer);
        assert_eq!(r_899.titlebar.density, TitlebarDensity::CompactInputAndHelp);
        let r_905 = resolver.resolve(&base_input(905.0, tabs.clone()), &mut measurer);
        assert_eq!(r_905.titlebar.density, TitlebarDensity::CompactInputAndHelp);
        let r_912 = resolver.resolve(&base_input(912.0, tabs), &mut measurer);
        assert_eq!(
            r_912.titlebar.density,
            TitlebarDensity::CompactStatusAndPalette
        );
    }

    #[test]
    fn right_panels_stay_anchored_across_1_3_and_15_hosts() {
        let mut measurer = DeterministicTextMeasurer;
        let host_15: Vec<String> = (1..=15).map(|i| format!("HOST-{i:02}")).collect();
        let refs_15: Vec<&str> = host_15.iter().map(String::as_str).collect();

        for width in [1440.0, 1180.0, 1024.0, 800.0] {
            let mut r1 = ChromeLayoutResolver::new();
            let res_1 = r1.resolve(&base_input(width, make_tabs(&refs_15[..1], 0)), &mut measurer);
            let mut r3 = ChromeLayoutResolver::new();
            let res_3 = r3.resolve(&base_input(width, make_tabs(&refs_15[..3], 1)), &mut measurer);
            let mut r15 = ChromeLayoutResolver::new();
            let res_15 =
                r15.resolve(&base_input(width, make_tabs(&refs_15, 7)), &mut measurer);

            assert_eq!(
                res_1.session_row.right_group_width, res_3.session_row.right_group_width,
                "panel group width drifted between 1 and 3 hosts at {width}px"
            );
            assert_eq!(
                res_3.session_row.right_group_width, res_15.session_row.right_group_width,
                "panel group width drifted between 3 and 15 hosts at {width}px"
            );
            assert!(res_15.session_row.visible_tabs.iter().any(|t| t.session_id == "sess-7"));
            assert_eq!(
                res_15.session_row.visible_tabs.len() + res_15.session_row.hidden_session_ids.len(),
                15
            );
            // Visible tabs must remain in source order.
            let vis_nums: Vec<usize> = res_15
                .session_row
                .visible_tabs
                .iter()
                .map(|t| t.session_id.strip_prefix("sess-").unwrap().parse().unwrap())
                .collect();
            assert!(vis_nums.windows(2).all(|w| w[0] < w[1]));
        }
    }

    #[test]
    fn similar_and_duplicate_host_names_disambiguate_cleanly() {
        let mut measurer = DeterministicTextMeasurer;
        let tabs = make_tabs(
            &[
                "BUILD-WIN11-NODE-01",
                "BUILD-WIN11-NODE-02",
                "HOMESERVER",
                "HOMESERVER",
            ],
            0,
        );
        let mut resolver = ChromeLayoutResolver::new();
        // Tight width forces truncation on the long BUILD-* names.
        let res = resolver.resolve(&base_input(760.0, tabs), &mut measurer);
        let labels: Vec<&str> = res
            .session_row
            .visible_tabs
            .iter()
            .map(|t| t.display_label.as_str())
            .collect();
        // Verify BUILD-…-01 and BUILD-…-02 keep distinguishing suffixes.
        let b1 = res
            .session_row
            .visible_tabs
            .iter()
            .find(|t| t.session_id == "sess-0")
            .unwrap();
        assert!(
            b1.display_label.ends_with("-01") || b1.display_label == "BUILD-WIN11-NODE-01",
            "expected distinguishing suffix on {}, got {}",
            b1.full_name,
            b1.display_label
        );
        // Verify duplicate disambiguation: same host_id -> #1/#2; distinct host_ids -> endpoint hint.
        let mut same_host_tabs = make_tabs(&["HOMESERVER", "HOMESERVER"], 0);
        same_host_tabs[1].host_id = same_host_tabs[0].host_id.clone();
        assert_eq!(
            build_unique_base_names(&same_host_tabs),
            vec!["HOMESERVER #1", "HOMESERVER #2"]
        );
        let diff_host_tabs = make_tabs(&["HOMESERVER", "HOMESERVER"], 0);
        assert_eq!(
            build_unique_base_names(&diff_host_tabs),
            vec!["HOMESERVER (192.0.2.10)", "HOMESERVER (192.0.2.11)"]
        );
        // All visible labels must be distinct.
        let set: std::collections::HashSet<&str> = labels.iter().copied().collect();
        assert_eq!(set.len(), labels.len());
    }

    #[test]
    fn live_agent_ownership_and_recording_collapse_mode_before_sacrificing_takeover() {
        let mut measurer = DeterministicTextMeasurer;
        let mut resolver = ChromeLayoutResolver::new();
        let mut input = base_input(1240.0, make_tabs(&["HOMESERVER", "DEVBOX"], 0));
        input.active_mode_label = "Auto".into();
        input.live_owner_label = Some("Agent 1".into());
        input.takeover_label = Some("Take over · Esc".into());
        input.has_recording_pill = true;
        input.recording_full_text = "00:12:38".into();

        let res = resolver.resolve(&input, &mut measurer);
        assert!(res.titlebar.mode_as_dropdown, "4-mode strip should collapse to dropdown when live takeover + recording need room");
        assert_eq!(res.titlebar.takeover_style, TakeoverDisplayStyle::Full);
        assert_eq!(res.titlebar.recording_style, RecordingDisplayStyle::FullTimer);
        assert!(res.titlebar.used_width <= 1240.5);

        // Even at 640 px, Take over and Recording cue stay visible!
        input.client_width = 640.0;
        let res_640 = resolver.resolve(&input, &mut measurer);
        assert_ne!(res_640.titlebar.takeover_style, TakeoverDisplayStyle::Hidden);
        assert_ne!(res_640.titlebar.recording_style, RecordingDisplayStyle::Hidden);
        assert!(res_640.titlebar.used_width <= 640.5);
    }

    #[test]
    fn popover_clamping_stays_inside_window_edges() {
        assert_eq!(clamp_popover_left(20.0, 280.0, 640.0, false), 20.0);
        assert_eq!(clamp_popover_left(600.0, 280.0, 640.0, false), 352.0);
        assert_eq!(clamp_popover_left(100.0, 280.0, 640.0, true), 8.0);
        assert_eq!(clamp_popover_left(620.0, 280.0, 640.0, true), 340.0);
    }

    #[test]
    fn measure_cache_invalidates_on_locale_and_scale_change() {
        let mut cache = ChromeMeasureCache::new();
        cache.sync_scale_and_locale(1.0, Locale::En);
        cache
            .widths
            .insert((ChromeFontStyle::UiMedium12, "Fit".into()), 18.0);
        assert_eq!(cache.widths.len(), 1);

        // Same scale + same locale keeps cache intact.
        cache.sync_scale_and_locale(1.0, Locale::En);
        assert_eq!(cache.widths.len(), 1);

        // Switching locale clears cached widths (DirectWrite fallback order changes).
        cache.sync_scale_and_locale(1.0, Locale::Ja);
        assert!(cache.widths.is_empty());

        cache
            .widths
            .insert((ChromeFontStyle::UiMedium12, "日本語".into()), 36.0);
        // Switching DPI scale also clears cached widths.
        cache.sync_scale_and_locale(1.5, Locale::Ja);
        assert!(cache.widths.is_empty());

        cache
            .widths
            .insert((ChromeFontStyle::UiMedium12, "Deutsch".into()), 48.0);
        cache.invalidate();
        assert!(cache.widths.is_empty());
    }

    #[test]
    fn estimate_text_width_accounts_for_fullwidth_cjk_glyphs() {
        let ja_w = estimate_text_width(ChromeFontStyle::UiMedium12, "日本語");
        let zh_w = estimate_text_width(ChromeFontStyle::UiMedium12, "简体中文");
        let ko_w = estimate_text_width(ChromeFontStyle::UiMedium12, "한국어");
        let latin_w = estimate_text_width(ChromeFontStyle::UiMedium12, "abc");

        assert_eq!(ja_w, 36.0);
        assert_eq!(zh_w, 48.0);
        assert_eq!(ko_w, 36.0);
        assert!(
            ja_w > latin_w * 1.5,
            "full-width CJK ({ja_w}) must measure materially wider than 3 Latin chars ({latin_w})"
        );
        // Mono CJK glyphs are also full-width (~1.0 em), wider than 0.61 em ASCII mono.
        let mono_ja = estimate_text_width(ChromeFontStyle::MonoMedium12, "日本語");
        let mono_en = estimate_text_width(ChromeFontStyle::MonoMedium12, "abc");
        assert!(mono_ja > mono_en * 1.4);
    }

    #[test]
    fn pseudo_locale_plus_35_expansion_fits_all_widths_and_preserves_drag_floor_and_hysteresis() {
        use versyxdesk_core::i18n::pseudo_localize;

        let mut measurer = DeterministicTextMeasurer;
        let tabs = make_tabs(&["HOMESERVER", "DEVBOX", "WORKSTATION", "LAB-01"], 0);

        // 1. Standard active session across the full acceptance range down to 480 px.
        let standard_widths = [1440.0, 1280.0, 1024.0, 900.0, 899.0, 768.0, 640.0, 480.0];
        for &w in &standard_widths {
            let mut input = base_input(w, tabs.clone());
            input.lang = ResolvedLanguage::pseudo();
            input.active_mode_label = pseudo_localize("Co-Pilot");
            input.active_scale_label = pseudo_localize("Fit");
            input.status_full_text = pseudo_localize("QUIC 4 ms");
            input.status_compact_text = pseudo_localize("4 ms");
            let mut resolver = ChromeLayoutResolver::new();
            let res = resolver.resolve(&input, &mut measurer);
            assert!(
                res.titlebar.used_width <= w + 0.5,
                "pseudo-locale standard titlebar overflow at {w}px: used={}px",
                res.titlebar.used_width
            );
            assert!(
                res.session_row.used_width <= w + 0.5,
                "pseudo-locale session row overflow at {w}px: used={}px",
                res.session_row.used_width
            );
            assert!(
                res.titlebar.left_drag_width >= DRAG_FLOOR_WIDTH - 0.5,
                "pseudo-locale drag floor violated at {w}px: drag={}px",
                res.titlebar.left_drag_width
            );
            assert!(
                res.session_row.visible_tabs.iter().any(|t| t.is_active),
                "active tab must stay visible under pseudo-locale at {w}px"
            );
        }

        // 1b. Worst-case Watch mode + verbose mode label + alert status + hidden tab alerts at 480 px.
        {
            let mut alert_tabs = tabs.clone();
            alert_tabs[2].has_recording = true;
            let mut watch_input = base_input(480.0, alert_tabs);
            watch_input.lang = ResolvedLanguage::pseudo();
            watch_input.active_mode_is_watch = true;
            // Deliberately saturate the mode dropdown width cap (e.g. German/Russian verbose labels).
            watch_input.active_mode_label = pseudo_localize("Beobachten / Watch Mode");
            watch_input.active_scale_label = pseudo_localize("Fit");
            watch_input.status_full_text = pseudo_localize("Reconnecting 3/22");
            watch_input.status_compact_text = pseudo_localize("Reconnecting");
            watch_input.status_is_alert = true;
            let mut resolver = ChromeLayoutResolver::new();
            let res = resolver.resolve(&watch_input, &mut measurer);
            assert!(
                res.titlebar.used_width <= 480.5,
                "pseudo-locale worst-case Watch alert titlebar overflow at 480px: used={}px",
                res.titlebar.used_width
            );
            assert!(
                res.titlebar.left_drag_width >= DRAG_FLOOR_WIDTH - 0.5,
                "pseudo-locale worst-case Watch alert drag floor violated at 480px: drag={}px",
                res.titlebar.left_drag_width
            );
            assert!(
                res.session_row.used_width <= 480.5,
                "pseudo-locale session row overflow with hidden alert dot at 480px: used={}px",
                res.session_row.used_width
            );
        }

        // 2. Live agent + takeover + recording across 1440 px down to 640 px.
        let live_widths = [1440.0, 1280.0, 1024.0, 900.0, 768.0, 640.0];
        for &w in &live_widths {
            let mut input = base_input(w, tabs.clone());
            input.lang = ResolvedLanguage::pseudo();
            input.active_mode_label = pseudo_localize("Co-Pilot");
            input.active_scale_label = pseudo_localize("Fit");
            input.status_full_text = pseudo_localize("QUIC 4 ms");
            input.status_compact_text = pseudo_localize("4 ms");
            input.live_owner_label = Some(pseudo_localize("Agent 1"));
            input.takeover_label = Some(pseudo_localize("Take over · Esc"));
            input.has_recording_pill = true;
            input.recording_full_text = "00:12:38".into();
            let mut resolver = ChromeLayoutResolver::new();
            let res = resolver.resolve(&input, &mut measurer);
            assert!(
                res.titlebar.used_width <= w + 0.5,
                "pseudo-locale live titlebar overflow at {w}px: used={}px",
                res.titlebar.used_width
            );
            assert!(
                res.titlebar.left_drag_width >= DRAG_FLOOR_WIDTH - 0.5,
                "pseudo-locale live drag floor violated at {w}px: drag={}px",
                res.titlebar.left_drag_width
            );
            assert_ne!(
                res.titlebar.takeover_style,
                TakeoverDisplayStyle::Hidden,
                "Take over must stay visible under pseudo-locale at {w}px"
            );
            assert_ne!(
                res.titlebar.recording_style,
                RecordingDisplayStyle::Hidden,
                "Recording cue must stay visible under pseudo-locale at {w}px"
            );
        }

        // 3. Verify 12 px hysteresis still holds under +35% expanded labels and resets on invalidate().
        let mut resolver = ChromeLayoutResolver::new();
        let mut quiet = base_input(1440.0, tabs);
        quiet.lang = ResolvedLanguage::pseudo();
        quiet.active_mode_label = pseudo_localize("Co-Pilot");
        quiet.active_scale_label = pseudo_localize("Fit");
        quiet.status_full_text = pseudo_localize("QUIC 4 ms");
        quiet.status_compact_text = pseudo_localize("4 ms");

        let _ = resolver.resolve(&quiet, &mut measurer);
        quiet.client_width = 899.0;
        let d_899 = resolver.resolve(&quiet, &mut measurer).titlebar.density;
        quiet.client_width = 906.0;
        let d_906 = resolver.resolve(&quiet, &mut measurer).titlebar.density;
        assert_eq!(d_899, d_906, "hysteresis must block premature promotion at 906px");

        resolver.invalidate();
        quiet.client_width = 1440.0;
        let d_reset = resolver.resolve(&quiet, &mut measurer).titlebar.density;
        assert_eq!(d_reset, TitlebarDensity::Full);
    }

    #[test]
    fn european_verbose_locales_fit_all_widths_and_preserve_drag_floor_and_hysteresis() {
        let mut measurer = DeterministicTextMeasurer;
        let tabs = make_tabs(&["HOMESERVER", "DEVBOX", "WORKSTATION", "LAB-01"], 0);
        let european_locales = [
            Locale::De,
            Locale::Fr,
            Locale::Es,
            Locale::It,
            Locale::PtBr,
            Locale::Pl,
            Locale::Ru,
            Locale::Uk,
        ];
        let widths = [1440.0, 1280.0, 1024.0, 900.0, 899.0, 768.0, 640.0, 480.0];

        for loc in european_locales {
            let lang = ResolvedLanguage::new(loc);
            // 1. Standard active session + curtain + approvals across 1440 px down to 480 px.
            for &w in &widths {
                let mut input = base_input(w, tabs.clone());
                input.lang = lang;
                input.active_mode_label = i18n::t(lang, MsgKey::ChromeModeCopilot).into_owned();
                input.active_scale_label = i18n::t(lang, MsgKey::ChromeScaleFit).into_owned();
                input.status_full_text = "QUIC 4 ms".into();
                input.status_compact_text = "4 ms".into();
                input.curtain_active = true;
                input.pending_approvals_count = 2;
                let mut resolver = ChromeLayoutResolver::new();
                let res = resolver.resolve(&input, &mut measurer);
                assert!(
                    res.titlebar.used_width <= w + 0.5,
                    "{loc:?} titlebar overflow at {w}px: used={}px",
                    res.titlebar.used_width
                );
                assert!(
                    res.session_row.used_width <= w + 0.5,
                    "{loc:?} session row overflow at {w}px: used={}px",
                    res.session_row.used_width
                );
                assert!(
                    res.titlebar.left_drag_width >= DRAG_FLOOR_WIDTH - 0.5,
                    "{loc:?} drag floor violated at {w}px: drag={}px",
                    res.titlebar.left_drag_width
                );
                assert!(
                    res.session_row.visible_tabs.iter().any(|t| t.is_active),
                    "{loc:?} active tab hidden at {w}px"
                );
            }

            // 2. Live agent + localized Take over · Esc + Recording across 1440..640 px.
            for &w in &[1440.0, 1024.0, 900.0, 768.0, 640.0] {
                let mut input = base_input(w, tabs.clone());
                input.lang = lang;
                input.active_mode_label = i18n::t(lang, MsgKey::ChromeModeWatch).into_owned();
                input.active_mode_is_watch = true;
                input.active_scale_label = i18n::t(lang, MsgKey::ChromeScaleFit).into_owned();
                input.live_owner_label = Some(format!(
                    "{} 1",
                    i18n::t(lang, MsgKey::ChromePanelAgent)
                ));
                input.takeover_label = Some(i18n::t(lang, MsgKey::ChromeTakeoverEsc).into_owned());
                input.has_recording_pill = true;
                input.recording_full_text = "00:12:38".into();
                let mut resolver = ChromeLayoutResolver::new();
                let res = resolver.resolve(&input, &mut measurer);
                assert!(
                    res.titlebar.used_width <= w + 0.5,
                    "{loc:?} live titlebar overflow at {w}px: used={}px",
                    res.titlebar.used_width
                );
                assert!(
                    res.session_row.used_width <= w + 0.5,
                    "{loc:?} live session row overflow at {w}px: used={}px",
                    res.session_row.used_width
                );
                assert!(
                    res.titlebar.left_drag_width >= DRAG_FLOOR_WIDTH - 0.5,
                    "{loc:?} live drag floor violated at {w}px: drag={}px",
                    res.titlebar.left_drag_width
                );
                assert_ne!(
                    res.titlebar.takeover_style,
                    TakeoverDisplayStyle::Hidden,
                    "{loc:?} Take over must remain visible at {w}px"
                );
                assert_ne!(
                    res.titlebar.recording_style,
                    RecordingDisplayStyle::Hidden,
                    "{loc:?} Recording pill must remain visible at {w}px"
                );
            }

            // 3. Stateful 12 px hysteresis and invalidate() reset under real European strings.
            let mut resolver = ChromeLayoutResolver::new();
            let mut quiet = base_input(1440.0, tabs.clone());
            quiet.lang = lang;
            quiet.active_mode_label = i18n::t(lang, MsgKey::ChromeModeCopilot).into_owned();
            quiet.active_scale_label = i18n::t(lang, MsgKey::ChromeScaleFit).into_owned();
            quiet.status_full_text = "QUIC 4 ms".into();
            quiet.status_compact_text = "4 ms".into();

            let d_1440 = resolver.resolve(&quiet, &mut measurer).titlebar.density;
            assert_eq!(d_1440, TitlebarDensity::Full, "{loc:?} expected Full at 1440px");

            quiet.client_width = 899.0;
            let d_899 = resolver.resolve(&quiet, &mut measurer).titlebar.density;
            assert!(
                d_899 > TitlebarDensity::Full,
                "{loc:?} must collapse below Full at 899px"
            );

            // Widening by +7 px (< 12 px HYSTERESIS_PX) must retain collapsed density.
            quiet.client_width = 906.0;
            let d_906 = resolver.resolve(&quiet, &mut measurer).titlebar.density;
            assert_eq!(
                d_899, d_906,
                "{loc:?} hysteresis must block premature promotion at 906px"
            );

            // Invalidating on locale switch resets hysteresis cleanly back to Full at 1440 px.
            resolver.invalidate();
            quiet.client_width = 1440.0;
            let d_reset = resolver.resolve(&quiet, &mut measurer).titlebar.density;
            assert_eq!(
                d_reset,
                TitlebarDensity::Full,
                "{loc:?} invalidate() must restore Full at 1440px"
            );
        }
    }

    #[test]
    fn cjk_locales_fit_all_widths_and_preserve_drag_floor_and_hysteresis() {
        let mut measurer = DeterministicTextMeasurer;
        let tabs = make_tabs(&["HOMESERVER", "DEVBOX", "WORKSTATION", "LAB-01"], 0);
        let cjk_locales = [Locale::Ja, Locale::ZhCn, Locale::Ko];
        let widths = [1440.0, 1280.0, 1024.0, 900.0, 899.0, 768.0, 640.0, 480.0];

        for loc in cjk_locales {
            let lang = ResolvedLanguage::new(loc);
            // 1. Active session + curtain + approvals across 1440 px down to 480 px.
            for &w in &widths {
                let mut input = base_input(w, tabs.clone());
                input.lang = lang;
                input.active_mode_label = i18n::t(lang, MsgKey::ChromeModeCopilot).into_owned();
                input.active_scale_label = i18n::t(lang, MsgKey::ChromeScaleFit).into_owned();
                input.status_full_text = "QUIC 4 ms".into();
                input.status_compact_text = "4 ms".into();
                input.curtain_active = true;
                input.pending_approvals_count = 2;
                let mut resolver = ChromeLayoutResolver::new();
                let res = resolver.resolve(&input, &mut measurer);
                assert!(
                    res.titlebar.used_width <= w + 0.5,
                    "{loc:?} titlebar overflow at {w}px: used={}px",
                    res.titlebar.used_width
                );
                assert!(
                    res.session_row.used_width <= w + 0.5,
                    "{loc:?} session row overflow at {w}px: used={}px",
                    res.session_row.used_width
                );
                assert!(
                    res.titlebar.left_drag_width >= DRAG_FLOOR_WIDTH - 0.5,
                    "{loc:?} drag floor violated at {w}px: drag={}px",
                    res.titlebar.left_drag_width
                );
                assert!(
                    res.session_row.visible_tabs.iter().any(|t| t.is_active),
                    "{loc:?} active tab hidden at {w}px"
                );
            }

            // 2. Live agent + localized Take over · Esc + Recording across 1440..640 px.
            for &w in &[1440.0, 1024.0, 900.0, 768.0, 640.0] {
                let mut input = base_input(w, tabs.clone());
                input.lang = lang;
                input.active_mode_label = i18n::t(lang, MsgKey::ChromeModeWatch).into_owned();
                input.active_mode_is_watch = true;
                input.active_scale_label = i18n::t(lang, MsgKey::ChromeScaleFit).into_owned();
                input.live_owner_label =
                    Some(format!("{} 1", i18n::t(lang, MsgKey::ChromePanelAgent)));
                input.takeover_label = Some(i18n::t(lang, MsgKey::ChromeTakeoverEsc).into_owned());
                input.has_recording_pill = true;
                input.recording_full_text = "00:12:38".into();
                let mut resolver = ChromeLayoutResolver::new();
                let res = resolver.resolve(&input, &mut measurer);
                assert!(
                    res.titlebar.used_width <= w + 0.5,
                    "{loc:?} live titlebar overflow at {w}px: used={}px",
                    res.titlebar.used_width
                );
                assert!(
                    res.session_row.used_width <= w + 0.5,
                    "{loc:?} live session row overflow at {w}px: used={}px",
                    res.session_row.used_width
                );
                assert!(
                    res.titlebar.left_drag_width >= DRAG_FLOOR_WIDTH - 0.5,
                    "{loc:?} live drag floor violated at {w}px: drag={}px",
                    res.titlebar.left_drag_width
                );
                assert_ne!(
                    res.titlebar.takeover_style,
                    TakeoverDisplayStyle::Hidden,
                    "{loc:?} Take over must remain visible at {w}px"
                );
                assert_ne!(
                    res.titlebar.recording_style,
                    RecordingDisplayStyle::Hidden,
                    "{loc:?} Recording pill must remain visible at {w}px"
                );
            }

            // 3. Stateful 12 px hysteresis and invalidate() reset under full-width CJK strings.
            let mut resolver = ChromeLayoutResolver::new();
            let mut quiet = base_input(1440.0, tabs.clone());
            quiet.lang = lang;
            quiet.active_mode_label = i18n::t(lang, MsgKey::ChromeModeCopilot).into_owned();
            quiet.active_scale_label = i18n::t(lang, MsgKey::ChromeScaleFit).into_owned();
            quiet.status_full_text = "QUIC 4 ms".into();
            quiet.status_compact_text = "4 ms".into();

            let d_1440 = resolver.resolve(&quiet, &mut measurer).titlebar.density;
            assert_eq!(d_1440, TitlebarDensity::Full, "{loc:?} expected Full at 1440px");

            quiet.client_width = 899.0;
            let d_899 = resolver.resolve(&quiet, &mut measurer).titlebar.density;
            assert!(
                d_899 > TitlebarDensity::Full,
                "{loc:?} must collapse below Full at 899px"
            );

            quiet.client_width = 906.0;
            let d_906 = resolver.resolve(&quiet, &mut measurer).titlebar.density;
            assert_eq!(
                d_899, d_906,
                "{loc:?} hysteresis must block premature promotion at 906px"
            );

            resolver.invalidate();
            quiet.client_width = 1440.0;
            let d_reset = resolver.resolve(&quiet, &mut measurer).titlebar.density;
            assert_eq!(
                d_reset,
                TitlebarDensity::Full,
                "{loc:?} invalidate() must restore Full at 1440px"
            );

            // 4. Full-width CJK host tab names truncate cleanly on UTF-8 boundaries down to 480 px.
            let cjk_tabs = make_tabs(
                &[
                    "東京ワークステーション-01",
                    "北京服务器主机-01",
                    "서울워크스테이션-01",
                    "ラボ端末-02",
                ],
                0,
            );
            for &w in &[1024.0, 640.0, 480.0] {
                let mut input = base_input(w, cjk_tabs.clone());
                input.lang = lang;
                input.active_mode_label = i18n::t(lang, MsgKey::ChromeModeCopilot).into_owned();
                input.active_scale_label = i18n::t(lang, MsgKey::ChromeScaleFit).into_owned();
                input.status_full_text = "QUIC 4 ms".into();
                input.status_compact_text = "4 ms".into();
                let mut cjk_resolver = ChromeLayoutResolver::new();
                let res = cjk_resolver.resolve(&input, &mut measurer);
                assert!(
                    res.session_row.used_width <= w + 0.5,
                    "{loc:?} CJK tab labels overflowed at {w}px: used={}px",
                    res.session_row.used_width
                );
                assert!(
                    res.titlebar.left_drag_width >= DRAG_FLOOR_WIDTH - 0.5,
                    "{loc:?} CJK tab drag floor violated at {w}px: drag={}px",
                    res.titlebar.left_drag_width
                );
                assert!(
                    res.session_row
                        .visible_tabs
                        .iter()
                        .all(|t| !t.display_label.trim().is_empty()),
                    "{loc:?} truncated CJK tab produced empty label at {w}px"
                );
            }
        }
    }
}
