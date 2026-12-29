//! Global `Ctrl+K` Command Palette for VersyxDesk.
//!
//! Pure-Rust fuzzy matcher (`score_command_match`) + dynamic command builder spanning:
//! - Open Sessions (attach / switch / return to Mission Control)
//! - Saved Targets (connect + 1-click Wake-on-LAN for MAC-configured hosts)
//! - Live Session Controls (Video Recording, Laser/Draw/Clear, Host Chat, Privacy Curtain,
//!   Grid Overlay, Keyboard Grab, Relative Mouse, Scale Mode, Control Mode, Fullscreen, Audio,
//!   Keyframe, Match Viewport Resolution, Reconnect)
//! - Custom Key Deck Chords (global + active host overrides)
//! - Playbooks (global + active host scoped)
//! - Workbench Navigation & Utilities (Add PC, Fleet Playbook, Sidebar tabs, Reachability,
//!   Security Vault, Updates, Help & Docs)

use crate::assets::VersyxIcon;
use crate::state::{AnnotationToolMode, VaultModalTab, VersyxDeskWorkbench, format_host_port};
use crate::theme::{self, ScaleMode, SidebarTab};
use crate::topbar::commands::{
    ChromeCommandId, CommandEvalContext, HELP_GUIDES_DISPLAY_URL, dispatch_command,
    evaluate_command,
};
use crate::{ViewportShiftTab, ViewportTab};
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, point,
    prelude::FluentBuilder as _, px, rgba,
};
use gpui_component::input::Input;
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::{Icon, IconName};
use versyxdesk_core::desktop::keysyms::format_key_deck_combo;
use versyxdesk_core::desktop::native_proto::{RemoteShellKind, TokenRole};
use versyxdesk_core::desktop::session_manager::SESSION_MANAGER;
use versyxdesk_core::i18n::{
    self, LanguagePreference, Locale, MsgKey, ResolvedLanguage, english_name,
    format_language_picker_label, localized_name, native_name,
};
use versyxdesk_core::types::{
    ControlMode, HostProtocol, HostReachabilityState, Playbook, SessionInfo,
};

pub const PALETTE_ROW_HEIGHT: f32 = 44.0;
pub const PALETTE_LIST_MAX_HEIGHT: f32 = 380.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaletteCategory {
    Session,
    Target,
    Control,
    KeyDeck,
    Playbook,
    Workbench,
}

impl PaletteCategory {
    pub fn localized_badge(self, lang: ResolvedLanguage) -> std::borrow::Cow<'static, str> {
        let key = match self {
            Self::Session => MsgKey::PaletteCatSession,
            Self::Target => MsgKey::PaletteCatTarget,
            Self::Control => MsgKey::PaletteCatControl,
            Self::KeyDeck => MsgKey::PaletteCatKeyDeck,
            Self::Playbook => MsgKey::PaletteCatPlaybook,
            Self::Workbench => MsgKey::PaletteCatWorkbench,
        };
        i18n::t(lang, key)
    }
}

#[derive(Debug, Clone)]
pub enum PaletteAction {
    AttachSession(String),
    DetachToMissionControl,
    ConnectHost(String),
    WakeHost(String),
    ToggleVideoRecording,
    EnterAnnotation(AnnotationToolMode),
    ExitAnnotation,
    ClearAnnotations,
    ToggleSupportChat,
    ToggleRemoteShell,
    OpenRemoteShell(RemoteShellKind),
    OpenRemoteFileBrowser,
    UploadFolderToRemote,
    TogglePrivacyCurtain,
    ToggleGridOverlay,
    ToggleKeyboardGrab,
    ToggleRelativeMouse,
    CycleScaleMode,
    SetControlMode(ControlMode),
    ToggleFullscreen,
    ToggleAudioMute,
    RequestKeyframe,
    ChromeCommand(ChromeCommandId),
    DisconnectActiveSession,
    SendKeyDeckChord { keys: Vec<String> },
    TriggerPlaybook(Box<Playbook>),
    OpenAddHost,
    OpenFleetPlaybook,
    ToggleSidebar,
    SelectSidebarTab(SidebarTab),
    RefreshReachability,
    OpenVaultModal,
    OpenCompanionBridge,
    SetLanguagePreference(LanguagePreference),
    CheckUpdates,
    OpenHelpDocs,
}

#[derive(Debug, Clone)]
pub struct PaletteItem {
    pub id: String,
    pub category: PaletteCategory,
    pub title: String,
    pub subtitle: String,
    pub keywords: String,
    pub shortcut_hint: Option<String>,
    pub badge_override: Option<String>,
    pub reachability: Option<HostReachabilityState>,
    pub action: PaletteAction,
}

/// Pure-Rust case-insensitive tokenized fuzzy matcher.
///
/// - Empty/whitespace query matches every item with score `0` (preserving natural section order).
/// - Every whitespace-separated query token must match `title`, `subtitle`, or `keywords`.
/// - Prefers exact prefix > word-boundary prefix > contiguous substring > ordered subsequence,
///   with a 2× bonus for matches inside `title`.
pub fn score_command_match(
    query: &str,
    title: &str,
    subtitle: &str,
    keywords: &str,
) -> Option<i32> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Some(0);
    }

    let title_l = title.to_lowercase();
    let sub_l = subtitle.to_lowercase();
    let kw_l = keywords.to_lowercase();

    let mut total = 0i32;
    for tok in trimmed.split_whitespace() {
        let tok_l = tok.to_lowercase();
        if tok_l.is_empty() {
            continue;
        }
        let s_title = score_token_in_field(&tok_l, &title_l).map(|s| s * 2 + 25);
        let s_sub = score_token_in_field(&tok_l, &sub_l);
        let s_kw = score_token_in_field(&tok_l, &kw_l).map(|s| s - 10);
        let best = [s_title, s_sub, s_kw].into_iter().flatten().max()?;
        total = total.saturating_add(best);
    }
    Some(total)
}

fn score_token_in_field(token: &str, field: &str) -> Option<i32> {
    if field.is_empty() {
        return None;
    }
    if field == token {
        return Some(200);
    }
    if field.starts_with(token) {
        return Some(140);
    }
    if let Some(pos) = field.find(token) {
        let prev = field[..pos].chars().next_back();
        let boundary = prev.is_none_or(|c| !c.is_alphanumeric());
        let base = if boundary { 105 } else { 70 };
        let pos_penalty = (pos as i32).min(40);
        return Some(base - pos_penalty);
    }
    // Ordered subsequence fuzzy match
    let mut t_chars = token.chars();
    let mut current = t_chars.next()?;
    let mut first_hit: Option<usize> = None;
    let mut prev_hit: Option<usize> = None;
    let mut gap_sum = 0usize;
    let mut consecutive_bonus = 0i32;
    for (idx, ch) in field.chars().enumerate() {
        if ch == current {
            if first_hit.is_none() {
                first_hit = Some(idx);
            }
            if let Some(p) = prev_hit {
                let gap = idx.saturating_sub(p + 1);
                if gap == 0 {
                    consecutive_bonus += 6;
                } else {
                    gap_sum = gap_sum.saturating_add(gap);
                }
            }
            prev_hit = Some(idx);
            match t_chars.next() {
                Some(next) => current = next,
                None => {
                    let score = 36 + consecutive_bonus
                        - (gap_sum as i32 * 2).min(30)
                        - (first_hit.unwrap_or(0) as i32).min(15);
                    return Some(score.max(4));
                }
            }
        }
    }
    None
}

/// Filters and ranks a slice of `PaletteItem`s against `query`, preserving original order on ties.
pub fn filter_palette_items(items: Vec<PaletteItem>, query: &str) -> Vec<PaletteItem> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return items;
    }
    let mut scored: Vec<(i32, usize, PaletteItem)> = items
        .into_iter()
        .enumerate()
        .filter_map(|(ix, item)| {
            score_command_match(trimmed, &item.title, &item.subtitle, &item.keywords)
                .map(|score| (score, ix, item))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    scored.into_iter().map(|(_, _, item)| item).collect()
}

/// Builds the full dynamic Command Palette catalog for the current workbench & session state.
///
/// Displays localized `title` and `subtitle` in `wb.resolved_language` while always retaining
/// canonical English search terms in `keywords` so bilingual queries work in every language.
pub fn build_palette_items(
    wb: &VersyxDeskWorkbench,
    active_info: Option<&SessionInfo>,
) -> Vec<PaletteItem> {
    let lang = wb.resolved_language;
    let mut items: Vec<PaletteItem> = Vec::with_capacity(64);

    // 1. Open Sessions
    if let Some(info) = active_info {
        items.push(PaletteItem {
            id: "sess:detach".into(),
            category: PaletteCategory::Session,
            title: i18n::t(lang, MsgKey::PaletteDetachTitle).into_owned(),
            subtitle: i18n::t_fmt(
                lang,
                MsgKey::PaletteDetachSub,
                &[("host", info.host_name.as_str())],
            ),
            keywords: "return home launcher mission control detach sessions overview".into(),
            shortcut_hint: None,
            badge_override: None,
            reachability: None,
            action: PaletteAction::DetachToMissionControl,
        });
    }
    for sess in &wb.sessions {
        if active_info.is_some_and(|a| a.id == sess.id) {
            continue;
        }
        let status = i18n::t(
            lang,
            if sess.connected {
                MsgKey::CommonConnected
            } else if sess.reconnect.is_some() {
                MsgKey::CommonReconnecting
            } else {
                MsgKey::CommonDisconnected
            },
        );
        let unread = wb.support_chat_unread.get(&sess.id).copied().unwrap_or(0);
        let w_s = sess.width.to_string();
        let h_s = sess.height.to_string();
        let subtitle = if unread > 0 {
            i18n::t_plural(
                lang,
                MsgKey::PaletteSwitchSubUnread,
                unread as u64,
                &[
                    ("status", status.as_ref()),
                    ("width", w_s.as_str()),
                    ("height", h_s.as_str()),
                ],
            )
        } else {
            format!("{status} · {}×{} · {}", sess.width, sess.height, sess.id)
        };
        items.push(PaletteItem {
            id: format!("sess:attach:{}", sess.id),
            category: PaletteCategory::Session,
            title: i18n::t_fmt(
                lang,
                MsgKey::PaletteSwitchTitle,
                &[("host", sess.host_name.as_str())],
            ),
            subtitle,
            keywords: format!("session switch tab attach {} {}", sess.host_name, sess.id),
            shortcut_hint: Some("Ctrl+Tab".into()),
            badge_override: Some(i18n::t(lang, MsgKey::PaletteBadgeOpen).into_owned()),
            reachability: Some(if sess.connected {
                HostReachabilityState::Online
            } else {
                HostReachabilityState::Offline
            }),
            action: PaletteAction::AttachSession(sess.id.clone()),
        });
    }

    // 2. Live Session Controls (only when attached — evaluated via shared topbar::commands registry
    //    so toolbar buttons, overflow menus, and Command Palette always agree on availability!)
    if let Some(info) = active_info {
        let is_native = info.protocol == HostProtocol::Native;
        let eval_ctx = CommandEvalContext::from_workbench(wb, Some(info), wb.is_fullscreen);

        if evaluate_command(ChromeCommandId::TakeOverSession, &eval_ctx).enabled {
            items.push(PaletteItem {
                id: "ctrl:takeover".into(),
                category: PaletteCategory::Control,
                title: i18n::t_fmt(
                    lang,
                    MsgKey::PaletteTakeoverTitle,
                    &[("host", info.host_name.as_str())],
                ),
                subtitle: i18n::t(lang, MsgKey::PaletteTakeoverSub).into_owned(),
                keywords: "take over control stop agent emergency reclaim input esc".into(),
                shortcut_hint: Some("Esc".into()),
                badge_override: Some(i18n::t(lang, MsgKey::PaletteBadgeStop).into_owned()),
                reachability: None,
                action: PaletteAction::ChromeCommand(ChromeCommandId::TakeOverSession),
            });
        }

        for (cmd, id, title_key, sub_key, kw, sc) in [
            (
                ChromeCommandId::SendWin,
                "ctrl:input-win",
                MsgKey::PaletteSendWinTitle,
                MsgKey::PaletteSendWinSub,
                "send windows key input win start menu hotkey",
                Some("Win"),
            ),
            (
                ChromeCommandId::SendRun,
                "ctrl:input-run",
                MsgKey::PaletteSendRunTitle,
                MsgKey::PaletteSendRunSub,
                "send run dialog input win+r hotkey",
                Some("Win+R"),
            ),
            (
                ChromeCommandId::SendCad,
                "ctrl:input-cad",
                MsgKey::PaletteSendCadTitle,
                MsgKey::PaletteSendCadSub,
                "send input cad ctrl alt del security screen rdp",
                Some("CAD"),
            ),
            (
                ChromeCommandId::OpenClipboard,
                "ctrl:input-clipboard",
                MsgKey::PaletteClipboardTitle,
                MsgKey::PaletteClipboardSub,
                "open clipboard copy paste sync image text",
                None,
            ),
            (
                ChromeCommandId::SavePng,
                "ctrl:capture-png",
                MsgKey::PaletteSavePngTitle,
                MsgKey::PaletteSavePngSub,
                "capture png screenshot snapshot save image",
                None,
            ),
            (
                ChromeCommandId::OpenZonesSettings,
                "ctrl:overlays-zones",
                MsgKey::PaletteZonesTitle,
                MsgKey::PaletteZonesSub,
                "overlays zones regions protected no-click draw",
                None,
            ),
            (
                ChromeCommandId::ToggleSideBySide,
                "ctrl:side-by-side",
                MsgKey::PaletteSideBySideTitle,
                MsgKey::PaletteSideBySideSub,
                "monitors multi display side by side view",
                None,
            ),
            (
                ChromeCommandId::OpenAudioOptions,
                "ctrl:audio-options",
                MsgKey::PaletteAudioOptionsTitle,
                MsgKey::PaletteAudioOptionsSub,
                "audio volume slider options sound speaker mute",
                None,
            ),
        ] {
            if evaluate_command(cmd, &eval_ctx).enabled {
                items.push(PaletteItem {
                    id: id.into(),
                    category: PaletteCategory::Control,
                    title: i18n::t(lang, title_key).into_owned(),
                    subtitle: i18n::t(lang, sub_key).into_owned(),
                    keywords: kw.into(),
                    shortcut_hint: sc.map(str::to_string),
                    badge_override: None,
                    reachability: None,
                    action: PaletteAction::ChromeCommand(cmd),
                });
            }
        }

        if evaluate_command(ChromeCommandId::ToggleVideoRecording, &eval_ctx).enabled {
            let recording = info.video_recording.as_ref().is_some_and(|r| r.recording);
            let ext = wb.recording_format.extension().to_uppercase();
            items.push(PaletteItem {
                id: "ctrl:record-video".into(),
                category: PaletteCategory::Control,
                title: if recording {
                    i18n::t(lang, MsgKey::PaletteRecStopTitle).into_owned()
                } else {
                    i18n::t_fmt(lang, MsgKey::PaletteRecStartTitle, &[("format", ext.as_str())])
                },
                subtitle: i18n::t(lang, MsgKey::PaletteRecSub).into_owned(),
                keywords: "start stop record video recording mp4 mkv rec capture stream save".into(),
                shortcut_hint: None,
                badge_override: if recording {
                    Some(i18n::t(lang, MsgKey::ChromeRecShort).into_owned())
                } else {
                    None
                },
                reachability: None,
                action: PaletteAction::ToggleVideoRecording,
            });
        }

        if is_native && info.connected && info.annotations_supported && info.annotations_allowed {
            if wb.annotation_mode.is_some() {
                items.push(PaletteItem {
                    id: "ctrl:annot-exit".into(),
                    category: PaletteCategory::Control,
                    title: i18n::t(lang, MsgKey::PaletteAnnotExitTitle).into_owned(),
                    subtitle: i18n::t(lang, MsgKey::PaletteAnnotExitSub).into_owned(),
                    keywords: "laser pointer annotate annotation draw stop exit".into(),
                    shortcut_hint: Some("Esc".into()),
                    badge_override: None,
                    reachability: None,
                    action: PaletteAction::ExitAnnotation,
                });
            }
            items.push(PaletteItem {
                id: "ctrl:annot-laser".into(),
                category: PaletteCategory::Control,
                title: i18n::t(lang, MsgKey::PaletteAnnotLaserTitle).into_owned(),
                subtitle: i18n::t(lang, MsgKey::PaletteAnnotLaserSub).into_owned(),
                keywords: "laser pointer annotate overlay attended support highlight".into(),
                shortcut_hint: None,
                badge_override: None,
                reachability: None,
                action: PaletteAction::EnterAnnotation(AnnotationToolMode::Laser),
            });
            items.push(PaletteItem {
                id: "ctrl:annot-draw".into(),
                category: PaletteCategory::Control,
                title: i18n::t(lang, MsgKey::PaletteAnnotDrawTitle).into_owned(),
                subtitle: i18n::t(lang, MsgKey::PaletteAnnotDrawSub).into_owned(),
                keywords: "freehand draw ink pen annotate annotation callout attended support".into(),
                shortcut_hint: None,
                badge_override: None,
                reachability: None,
                action: PaletteAction::EnterAnnotation(AnnotationToolMode::Draw),
            });
            items.push(PaletteItem {
                id: "ctrl:annot-clear".into(),
                category: PaletteCategory::Control,
                title: i18n::t(lang, MsgKey::PaletteAnnotClearTitle).into_owned(),
                subtitle: i18n::t(lang, MsgKey::PaletteAnnotClearSub).into_owned(),
                keywords: "clear erase annotations laser draw".into(),
                shortcut_hint: None,
                badge_override: None,
                reachability: None,
                action: PaletteAction::ClearAnnotations,
            });
        }

        if is_native
            && info.connected
            && info.support_chat_supported
            && (info.support_chat_allowed || wb.support_chat_open)
        {
            items.push(PaletteItem {
                id: "ctrl:support-chat".into(),
                category: PaletteCategory::Control,
                title: i18n::t(
                    lang,
                    if wb.support_chat_open {
                        MsgKey::PaletteChatCloseTitle
                    } else {
                        MsgKey::PaletteChatOpenTitle
                    },
                )
                .into_owned(),
                subtitle: i18n::t(lang, MsgKey::PaletteChatSub).into_owned(),
                keywords: "open close chat message support talk host card".into(),
                shortcut_hint: None,
                badge_override: None,
                reachability: None,
                action: PaletteAction::ToggleSupportChat,
            });
        }

        items.extend(build_m15_session_palette_items(
            info,
            wb.shell_drawer_open,
            lang,
        ));

        if is_native
            && info.connected
            && info.privacy_curtain_supported
            && info.privacy_curtain_allowed
        {
            items.push(PaletteItem {
                id: "ctrl:curtain".into(),
                category: PaletteCategory::Control,
                title: i18n::t(
                    lang,
                    if info.privacy_curtain_active {
                        MsgKey::PaletteCurtainDisableTitle
                    } else {
                        MsgKey::PaletteCurtainEnableTitle
                    },
                )
                .into_owned(),
                subtitle: i18n::t(lang, MsgKey::PaletteCurtainSub).into_owned(),
                keywords: "enable disable privacy curtain blackout blank screen shield".into(),
                shortcut_hint: None,
                badge_override: None,
                reachability: None,
                action: PaletteAction::TogglePrivacyCurtain,
            });
        }

        items.push(PaletteItem {
            id: "ctrl:grid".into(),
            category: PaletteCategory::Control,
            title: i18n::t(
                lang,
                if wb.show_grid {
                    MsgKey::PaletteGridHideTitle
                } else {
                    MsgKey::PaletteGridShowTitle
                },
            )
            .into_owned(),
            subtitle: i18n::t(lang, MsgKey::PaletteGridSub).into_owned(),
            keywords: "show hide coordinate grid coordinates vision overlay ruler".into(),
            shortcut_hint: None,
            badge_override: None,
            reachability: None,
            action: PaletteAction::ToggleGridOverlay,
        });

        items.push(PaletteItem {
            id: "ctrl:grab".into(),
            category: PaletteCategory::Control,
            title: i18n::t(
                lang,
                if wb.keyboard_grab_enabled {
                    MsgKey::PaletteGrabDisableTitle
                } else {
                    MsgKey::PaletteGrabEnableTitle
                },
            )
            .into_owned(),
            subtitle: i18n::t(lang, MsgKey::PaletteGrabSub).into_owned(),
            keywords: "enable disable keyboard grab all keys alt tab win shortcut".into(),
            shortcut_hint: None,
            badge_override: None,
            reachability: None,
            action: PaletteAction::ToggleKeyboardGrab,
        });

        if is_native
            && info.connected
            && info.relative_mouse_supported
            && (info.input_allowed || wb.relative_mouse_locked)
        {
            items.push(PaletteItem {
                id: "ctrl:rel-mouse".into(),
                category: PaletteCategory::Control,
                title: i18n::t(
                    lang,
                    if wb.relative_mouse_locked {
                        MsgKey::PaletteRelMouseUnlockTitle
                    } else {
                        MsgKey::PaletteRelMouseLockTitle
                    },
                )
                .into_owned(),
                subtitle: i18n::t(lang, MsgKey::PaletteRelMouseSub).into_owned(),
                keywords: "relative mouse lock unlock raw 3d cad fps game".into(),
                shortcut_hint: None,
                badge_override: None,
                reachability: None,
                action: PaletteAction::ToggleRelativeMouse,
            });
        }

        let next_scale = i18n::t(
            lang,
            match wb.scale_mode {
                ScaleMode::Fit => MsgKey::ChromeScaleFill,
                ScaleMode::Fill => MsgKey::PaletteScaleNativeLong,
                ScaleMode::Native => MsgKey::ChromeScaleFit,
            },
        );
        let cur_scale = crate::topbar::scale_mode_label(wb.scale_mode, lang);
        items.push(PaletteItem {
            id: "ctrl:scale".into(),
            category: PaletteCategory::Control,
            title: i18n::t_fmt(
                lang,
                MsgKey::PaletteScaleCycleTitle,
                &[("next", next_scale.as_ref())],
            ),
            subtitle: i18n::t_fmt(
                lang,
                MsgKey::PaletteScaleCycleSub,
                &[("current", cur_scale.as_ref())],
            ),
            keywords: "cycle scale fit fill 1:1 native zoom viewport".into(),
            shortcut_hint: None,
            badge_override: None,
            reachability: None,
            action: PaletteAction::CycleScaleMode,
        });
        for (cmd, id, title_key, kw) in [
            (
                ChromeCommandId::SetScaleFit,
                "ctrl:scale-fit",
                MsgKey::PaletteScaleFitTitle,
                "scale fit window",
            ),
            (
                ChromeCommandId::SetScaleFill,
                "ctrl:scale-fill",
                MsgKey::PaletteScaleFillTitle,
                "scale fill window",
            ),
            (
                ChromeCommandId::SetScaleNative,
                "ctrl:scale-1to1",
                MsgKey::PaletteScaleNativeTitle,
                "scale 1:1 native pixels",
            ),
        ] {
            if !evaluate_command(cmd, &eval_ctx).active {
                items.push(PaletteItem {
                    id: id.into(),
                    category: PaletteCategory::Control,
                    title: i18n::t(lang, title_key).into_owned(),
                    subtitle: i18n::t(lang, MsgKey::PaletteScaleSwitchSub).into_owned(),
                    keywords: kw.into(),
                    shortcut_hint: None,
                    badge_override: None,
                    reachability: None,
                    action: PaletteAction::ChromeCommand(cmd),
                });
            }
        }

        for (mode, title_key, desc_key, en_kw) in [
            (
                ControlMode::Human,
                MsgKey::PaletteModeHumanTitle,
                MsgKey::PaletteModeHumanSub,
                "control mode human input",
            ),
            (
                ControlMode::Copilot,
                MsgKey::PaletteModeCopilotTitle,
                MsgKey::PaletteModeCopilotSub,
                "control mode co-pilot copilot ai",
            ),
            (
                ControlMode::Watch,
                MsgKey::PaletteModeWatchTitle,
                MsgKey::PaletteModeWatchSub,
                "control mode watch view-only",
            ),
            (
                ControlMode::Autonomous,
                MsgKey::PaletteModeAutoTitle,
                MsgKey::PaletteModeAutoSub,
                "control mode autonomous auto ai agent",
            ),
        ] {
            if info.control_mode != mode && (mode == ControlMode::Watch || info.input_allowed) {
                items.push(PaletteItem {
                    id: format!("ctrl:mode:{mode:?}"),
                    category: PaletteCategory::Control,
                    title: i18n::t(lang, title_key).into_owned(),
                    subtitle: i18n::t(lang, desc_key).into_owned(),
                    keywords: en_kw.into(),
                    shortcut_hint: None,
                    badge_override: None,
                    reachability: None,
                    action: PaletteAction::SetControlMode(mode),
                });
            }
        }

        items.push(PaletteItem {
            id: "ctrl:fullscreen".into(),
            category: PaletteCategory::Control,
            title: i18n::t(
                lang,
                if wb.is_fullscreen {
                    MsgKey::PaletteFullscreenExitTitle
                } else {
                    MsgKey::PaletteFullscreenEnterTitle
                },
            )
            .into_owned(),
            subtitle: i18n::t(lang, MsgKey::PaletteFullscreenSub).into_owned(),
            keywords: "enter exit fullscreen f11 maximize".into(),
            shortcut_hint: Some("F11".into()),
            badge_override: None,
            reachability: None,
            action: PaletteAction::ToggleFullscreen,
        });

        if info.audio_supported {
            let vol = wb.audio_volume_percent.to_string();
            items.push(PaletteItem {
                id: "ctrl:audio".into(),
                category: PaletteCategory::Control,
                title: i18n::t(
                    lang,
                    if wb.audio_muted {
                        MsgKey::PaletteAudioUnmuteTitle
                    } else {
                        MsgKey::PaletteAudioMuteTitle
                    },
                )
                .into_owned(),
                subtitle: i18n::t_fmt(lang, MsgKey::PaletteAudioSub, &[("volume", vol.as_str())]),
                keywords: "audio sound mute unmute volume speaker".into(),
                shortcut_hint: None,
                badge_override: None,
                reachability: None,
                action: PaletteAction::ToggleAudioMute,
            });
        }

        if is_native && info.connected {
            items.push(PaletteItem {
                id: "ctrl:keyframe".into(),
                category: PaletteCategory::Control,
                title: i18n::t(lang, MsgKey::PaletteKeyframeTitle).into_owned(),
                subtitle: i18n::t(lang, MsgKey::PaletteKeyframeSub).into_owned(),
                keywords: "request keyframe idr refresh frame screen video".into(),
                shortcut_hint: None,
                badge_override: None,
                reachability: None,
                action: PaletteAction::RequestKeyframe,
            });
            if evaluate_command(ChromeCommandId::MatchViewportResolution, &eval_ctx).enabled {
                items.push(PaletteItem {
                    id: "ctrl:match-res".into(),
                    category: PaletteCategory::Control,
                    title: i18n::t(lang, MsgKey::PaletteMatchResTitle).into_owned(),
                    subtitle: i18n::t(lang, MsgKey::PaletteMatchResSub).into_owned(),
                    keywords: "display resolution resize match viewport dpi".into(),
                    shortcut_hint: None,
                    badge_override: None,
                    reachability: None,
                    action: PaletteAction::ChromeCommand(
                        ChromeCommandId::MatchViewportResolution,
                    ),
                });
            }
        }

        if evaluate_command(ChromeCommandId::ReconnectSession, &eval_ctx).enabled {
            items.push(PaletteItem {
                id: "ctrl:reconnect".into(),
                category: PaletteCategory::Control,
                title: i18n::t_fmt(
                    lang,
                    MsgKey::PaletteReconnectTitle,
                    &[("host", info.host_name.as_str())],
                ),
                subtitle: i18n::t(lang, MsgKey::PaletteReconnectSub).into_owned(),
                keywords: format!("reconnect restart connection refresh {}", info.host_name),
                shortcut_hint: None,
                badge_override: None,
                reachability: None,
                action: PaletteAction::ChromeCommand(ChromeCommandId::ReconnectSession),
            });
        }
        items.push(PaletteItem {
            id: "ctrl:disconnect".into(),
            category: PaletteCategory::Session,
            title: i18n::t_fmt(
                lang,
                MsgKey::PaletteDisconnectTitle,
                &[("host", info.host_name.as_str())],
            ),
            subtitle: i18n::t(lang, MsgKey::PaletteDisconnectSub).into_owned(),
            keywords: format!("disconnect close end session tab {}", info.host_name),
            shortcut_hint: None,
            badge_override: None,
            reachability: None,
            action: PaletteAction::DisconnectActiveSession,
        });
    }

    // 3. Saved Windows Targets (+ 1-click Wake-on-LAN)
    for host in &wb.hosts {
        if host.protocol == HostProtocol::Sandbox && !wb.is_sandbox_enabled() {
            continue;
        }
        let reach = wb
            .host_reachability
            .get(&host.id)
            .map(|r| r.state);
        let tags_joined = host
            .tags
            .as_deref()
            .map(|t| t.join(", "))
            .unwrap_or_default();
        let tags_hash_kw = host
            .tags
            .as_deref()
            .map(|t| {
                t.iter()
                    .map(|tag| format!("#{tag}"))
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .unwrap_or_default();
        let addr = if host.protocol == HostProtocol::Sandbox {
            i18n::t(lang, MsgKey::ChromePickerSandboxLabel).into_owned()
        } else {
            format_host_port(&host.hostname, host.port)
        };
        let proto_lbl = i18n::t(
            lang,
            match host.protocol {
                HostProtocol::Native => MsgKey::CommonProtoNative,
                HostProtocol::Rdp => MsgKey::CommonProtoRdp,
                HostProtocol::Vnc => MsgKey::CommonProtoVnc,
                HostProtocol::Sandbox => MsgKey::CommonProtoSandbox,
            },
        );
        let subtitle = if tags_joined.is_empty() {
            format!("{proto_lbl} · {addr}")
        } else {
            format!("{proto_lbl} · {addr} · [{tags_joined}]")
        };
        items.push(PaletteItem {
            id: format!("host:connect:{}", host.id),
            category: PaletteCategory::Target,
            title: i18n::t_fmt(
                lang,
                MsgKey::PaletteConnectHostTitle,
                &[("host", host.name.as_str())],
            ),
            subtitle,
            keywords: format!(
                "connect host pc target {} {} {} {} {} {:?}",
                host.name,
                host.hostname,
                addr,
                tags_joined,
                tags_hash_kw,
                host.protocol
            ),
            shortcut_hint: None,
            badge_override: reach.and_then(|st| match st {
                HostReachabilityState::Online => {
                    Some(i18n::t(lang, MsgKey::PaletteBadgeOnline).into_owned())
                }
                HostReachabilityState::Sleeping => {
                    Some(i18n::t(lang, MsgKey::PaletteBadgeSleeping).into_owned())
                }
                HostReachabilityState::Offline => {
                    Some(i18n::t(lang, MsgKey::PaletteBadgeOffline).into_owned())
                }
                HostReachabilityState::Unknown => None,
            }),
            reachability: reach,
            action: PaletteAction::ConnectHost(host.id.clone()),
        });

        if host.protocol != HostProtocol::Sandbox && host.mac_address.is_some() {
            items.push(PaletteItem {
                id: format!("host:wake:{}", host.id),
                category: PaletteCategory::Target,
                title: i18n::t_fmt(
                    lang,
                    MsgKey::PaletteWakeHostTitle,
                    &[("host", host.name.as_str())],
                ),
                subtitle: i18n::t_fmt(
                    lang,
                    MsgKey::PaletteWakeHostSub,
                    &[("host", host.name.as_str())],
                ),
                keywords: format!(
                    "wake wol wake-on-lan power on magic packet {} {} {}",
                    host.name, tags_joined, tags_hash_kw
                ),
                shortcut_hint: None,
                badge_override: Some("WOL".into()),
                reachability: reach,
                action: PaletteAction::WakeHost(host.id.clone()),
            });
        }
    }

    // 4. Custom Key Deck Chords (when connected to an active session in a human input mode)
    if let Some(info) = active_info
        && info.connected
        && info.input_allowed
        && VersyxDeskWorkbench::is_human_input_mode(info.control_mode)
    {
        for (entry, is_host_override) in wb.effective_key_deck_entries() {
            let combo = format_key_deck_combo(&entry.keys);
            let scope_tag = i18n::t(
                lang,
                if is_host_override {
                    MsgKey::PaletteKeyDeckScopeHost
                } else {
                    MsgKey::PaletteKeyDeckScopeGlobal
                },
            );
            let subtitle = match entry.description.as_deref().filter(|d| !d.is_empty()) {
                Some(d) => format!("{scope_tag} · {d}"),
                None => i18n::t_fmt(
                    lang,
                    MsgKey::PaletteKeyDeckSubDefault,
                    &[
                        ("scope", scope_tag.as_ref()),
                        ("combo", combo.as_str()),
                        ("host", info.host_name.as_str()),
                    ],
                ),
            };
            items.push(PaletteItem {
                id: format!(
                    "keydeck:{}:{}",
                    if is_host_override { "host" } else { "global" },
                    entry.id
                ),
                category: PaletteCategory::KeyDeck,
                title: i18n::t_fmt(
                    lang,
                    MsgKey::PaletteKeyDeckTitle,
                    &[("label", entry.label.as_str())],
                ),
                subtitle,
                keywords: format!("send key deck hotkey shortcut chord {} {combo}", entry.label),
                shortcut_hint: Some(combo),
                badge_override: None,
                reachability: None,
                action: PaletteAction::SendKeyDeckChord { keys: entry.keys },
            });
        }
    }

    // 5. Playbooks (global + active host scoped when attached)
    let active_host_id = wb.active_session.as_ref().map(|s| s.host.id.as_str());
    for pb in &wb.playbooks {
        if let Some(ref hid) = pb.host_id
            && active_host_id != Some(hid.as_str())
        {
            continue;
        }
        let localized_pb = versyxdesk_core::playbooks::localize_builtin_playbook_display(pb, lang);
        let tags_kw = pb.tags.join(" ");
        items.push(PaletteItem {
            id: format!("pb:{}", pb.id),
            category: PaletteCategory::Playbook,
            title: i18n::t_fmt(
                lang,
                MsgKey::PalettePlaybookTitle,
                &[("name", localized_pb.name.as_str())],
            ),
            subtitle: localized_pb
                .description
                .filter(|d| !d.is_empty())
                .unwrap_or_else(|| {
                    i18n::t(lang, MsgKey::PalettePlaybookSubDefault).into_owned()
                }),
            keywords: format!(
                "playbook macro workflow run {} {} {tags_kw}",
                pb.name, localized_pb.name
            ),
            shortcut_hint: None,
            badge_override: None,
            reachability: None,
            action: PaletteAction::TriggerPlaybook(Box::new(pb.clone())),
        });
    }

    // 6. Workbench Navigation & Utilities
    items.push(PaletteItem {
        id: "wb:add-host".into(),
        category: PaletteCategory::Workbench,
        title: i18n::t(lang, MsgKey::PaletteAddHostTitle).into_owned(),
        subtitle: i18n::t(lang, MsgKey::PaletteAddHostSub).into_owned(),
        keywords: "add new windows pc host target pair rdp vnc native".into(),
        shortcut_hint: None,
        badge_override: None,
        reachability: None,
        action: PaletteAction::OpenAddHost,
    });
    items.push(PaletteItem {
        id: "wb:fleet".into(),
        category: PaletteCategory::Workbench,
        title: i18n::t(lang, MsgKey::PaletteFleetTitle).into_owned(),
        subtitle: i18n::t(lang, MsgKey::PaletteFleetSub).into_owned(),
        keywords: "fleet multi host batch playbook dispatch".into(),
        shortcut_hint: None,
        badge_override: None,
        reachability: None,
        action: PaletteAction::OpenFleetPlaybook,
    });
    items.push(PaletteItem {
        id: "wb:sidebar-toggle".into(),
        category: PaletteCategory::Workbench,
        title: i18n::t(
            lang,
            if wb.show_sidebar {
                MsgKey::PaletteSidebarHideTitle
            } else {
                MsgKey::PaletteSidebarShowTitle
            },
        )
        .into_owned(),
        subtitle: i18n::t(lang, MsgKey::PaletteSidebarSub).into_owned(),
        keywords: "show hide sidebar panel toggle ai copilot".into(),
        shortcut_hint: None,
        badge_override: None,
        reachability: None,
        action: PaletteAction::ToggleSidebar,
    });
    for (tab, title_key, kw) in [
        (
            SidebarTab::Agent,
            MsgKey::PaletteTabAgentTitle,
            "open agent ai chat playbooks",
        ),
        (
            SidebarTab::Dvr,
            MsgKey::PaletteTabDvrTitle,
            "open dvr replay timeline export",
        ),
        (
            SidebarTab::Controls,
            MsgKey::PaletteTabControlsTitle,
            "open controls key deck recording display regions zones",
        ),
        (
            SidebarTab::Providers,
            MsgKey::PaletteTabProvidersTitle,
            "open providers models mcp ollama anthropic openai gemini",
        ),
    ] {
        items.push(PaletteItem {
            id: format!("wb:tab:{tab:?}"),
            category: PaletteCategory::Workbench,
            title: i18n::t(lang, title_key).into_owned(),
            subtitle: i18n::t(lang, MsgKey::PaletteTabSub).into_owned(),
            keywords: format!("sidebar tab {kw}"),
            shortcut_hint: None,
            badge_override: None,
            reachability: None,
            action: PaletteAction::SelectSidebarTab(tab),
        });
    }
    items.push(PaletteItem {
        id: "wb:reachability".into(),
        category: PaletteCategory::Workbench,
        title: i18n::t(lang, MsgKey::PaletteReachabilityTitle).into_owned(),
        subtitle: i18n::t(lang, MsgKey::PaletteReachabilitySub).into_owned(),
        keywords: "reachability probe ping online sleeping offline refresh status".into(),
        shortcut_hint: None,
        badge_override: None,
        reachability: None,
        action: PaletteAction::RefreshReachability,
    });
    items.push(PaletteItem {
        id: "wb:vault".into(),
        category: PaletteCategory::Workbench,
        title: i18n::t(lang, MsgKey::PaletteVaultTitle).into_owned(),
        subtitle: i18n::t(lang, MsgKey::PaletteVaultSub).into_owned(),
        keywords: "open vault security lock password passphrase hello backup export import vxdbackup".into(),
        shortcut_hint: None,
        badge_override: None,
        reachability: None,
        action: PaletteAction::OpenVaultModal,
    });
    items.push(PaletteItem {
        id: "wb:companion".into(),
        category: PaletteCategory::Workbench,
        title: i18n::t(lang, MsgKey::CmdCompanionBridge).into_owned(),
        subtitle: i18n::t(lang, MsgKey::CmdCompanionBridgeDesc).into_owned(),
        keywords: "mobile companion bridge qr tls pair ios android copilot approvals revoke".into(),
        shortcut_hint: None,
        badge_override: None,
        reachability: None,
        action: PaletteAction::OpenCompanionBridge,
    });
    items.push(PaletteItem {
        id: "wb:updates".into(),
        category: PaletteCategory::Workbench,
        title: i18n::t(lang, MsgKey::PaletteUpdatesTitle).into_owned(),
        subtitle: i18n::t(lang, MsgKey::PaletteUpdatesSub).into_owned(),
        keywords: "check update updates upgrade version release github".into(),
        shortcut_hint: None,
        badge_override: None,
        reachability: None,
        action: PaletteAction::CheckUpdates,
    });
    items.push(PaletteItem {
        id: "wb:help".into(),
        category: PaletteCategory::Workbench,
        title: i18n::t(lang, MsgKey::PaletteHelpTitle).into_owned(),
        subtitle: i18n::t(lang, MsgKey::PaletteHelpSub).into_owned(),
        keywords: "open help docs keyboard shortcuts diagnostics mcp".into(),
        shortcut_hint: None,
        badge_override: None,
        reachability: None,
        action: PaletteAction::OpenHelpDocs,
    });
    items.push(help_guides_palette_item(lang));
    items.extend(build_language_palette_items(
        wb.language_pref,
        wb.os_detected_locale,
        wb.resolved_language,
        i18n::is_dev_locale_preview_enabled(),
        i18n::is_pseudo_locale_allowed(),
    ));

    items
}

/// Builds `Ctrl+K` Command Palette items for opening the Language Picker dropdown and switching
/// directly to `System Default`, any selectable locale, or dev/QA Pseudo-Locale.
pub fn build_language_palette_items(
    current_pref: LanguagePreference,
    os_locale: Locale,
    resolved: ResolvedLanguage,
    allow_preview: bool,
    allow_pseudo: bool,
) -> Vec<PaletteItem> {
    let mut items = Vec::new();
    let current_label =
        crate::language_picker::preference_display_label(current_pref, os_locale, resolved);

    items.push(PaletteItem {
        id: "wb:language".into(),
        category: PaletteCategory::Workbench,
        title: i18n::t(resolved, MsgKey::LangPaletteOpenTitle).into_owned(),
        subtitle: i18n::t_fmt(
            resolved,
            MsgKey::LangPaletteOpenSubtitle,
            &[("current", current_label.as_str())],
        ),
        keywords: "language locale display translate i18n picker switch".into(),
        shortcut_hint: None,
        badge_override: Some(
            crate::language_picker::language_badge_code(resolved).to_ascii_uppercase(),
        ),
        reachability: None,
        action: PaletteAction::ChromeCommand(ChromeCommandId::OpenLanguagePicker),
    });

    let os_name = localized_name(os_locale, resolved.locale);
    items.push(PaletteItem {
        id: "wb:language:system".into(),
        category: PaletteCategory::Workbench,
        title: i18n::t(resolved, MsgKey::LangPaletteSystemTitle).into_owned(),
        subtitle: i18n::t_fmt(
            resolved,
            MsgKey::LangPaletteSystemSubtitle,
            &[("language", os_name)],
        ),
        keywords: format!(
            "language locale system default os windows auto {} {}",
            os_locale.bcp47(),
            english_name(os_locale)
        ),
        shortcut_hint: None,
        badge_override: Some(
            i18n::t(
                resolved,
                if current_pref == LanguagePreference::System {
                    MsgKey::CommonActive
                } else {
                    MsgKey::CommonSystem
                },
            )
            .into_owned(),
        ),
        reachability: None,
        action: PaletteAction::SetLanguagePreference(LanguagePreference::System),
    });

    let switch_sub = i18n::t(resolved, MsgKey::LangPaletteSwitchSubtitle).into_owned();
    for loc in Locale::selectable_locales(allow_preview) {
        let label = format_language_picker_label(loc, resolved.locale);
        let title = i18n::t_fmt(
            resolved,
            MsgKey::LangPaletteSwitchTitle,
            &[("label", label.as_str())],
        );
        let is_active = current_pref == LanguagePreference::Locale(loc);
        items.push(PaletteItem {
            id: format!("wb:language:{}", loc.bcp47()),
            category: PaletteCategory::Workbench,
            title,
            subtitle: switch_sub.clone(),
            keywords: format!(
                "language locale {} {} {} {}",
                loc.bcp47(),
                native_name(loc),
                english_name(loc),
                localized_name(loc, resolved.locale),
            ),
            shortcut_hint: None,
            badge_override: Some(if is_active {
                i18n::t(resolved, MsgKey::CommonActive).into_owned()
            } else {
                loc.bcp47().to_ascii_uppercase()
            }),
            reachability: None,
            action: PaletteAction::SetLanguagePreference(LanguagePreference::Locale(loc)),
        });
    }

    if allow_pseudo {
        let pseudo_label = i18n::t(resolved, MsgKey::LangPickerPseudoLabel).into_owned();
        let is_active = current_pref == LanguagePreference::Pseudo;
        items.push(PaletteItem {
            id: "wb:language:qps-ploc".into(),
            category: PaletteCategory::Workbench,
            title: i18n::t_fmt(
                resolved,
                MsgKey::LangPaletteSwitchTitle,
                &[("label", pseudo_label.as_str())],
            ),
            subtitle: switch_sub,
            keywords: "language locale pseudo qps-ploc qa expansion 35 stress test".into(),
            shortcut_hint: None,
            badge_override: Some(if is_active {
                i18n::t(resolved, MsgKey::CommonActive).into_owned()
            } else {
                i18n::t(resolved, MsgKey::LangPickerPseudoBadge).into_owned()
            }),
            reachability: None,
            action: PaletteAction::SetLanguagePreference(LanguagePreference::Pseudo),
        });
    }

    items
}

/// Builds the Command Palette entry for opening online VersyxDesk Help Guides via the
/// shared topbar command registry (`ChromeCommandId::OpenHelpGuides`).
pub fn help_guides_palette_item(lang: ResolvedLanguage) -> PaletteItem {
    PaletteItem {
        id: "wb:help-guides".into(),
        category: PaletteCategory::Workbench,
        title: i18n::t(lang, MsgKey::ChromeHelpGuides).into_owned(),
        subtitle: i18n::t_fmt(
            lang,
            MsgKey::PaletteHelpGuidesSub,
            &[("url", HELP_GUIDES_DISPLAY_URL)],
        ),
        keywords: format!(
            "help guides documentation docs manual online web browser {HELP_GUIDES_DISPLAY_URL}"
        ),
        shortcut_hint: None,
        badge_override: None,
        reachability: None,
        action: PaletteAction::ChromeCommand(ChromeCommandId::OpenHelpGuides),
    }
}

/// Builds Milestone 15 session commands (ConPTY Remote Shell, Remote File Browser, Recursive
/// Folder Upload) strictly gated by Native protocol, connection state, capability flags, and
/// primary Owner token role.
pub fn build_m15_session_palette_items(
    info: &SessionInfo,
    shell_drawer_open: bool,
    lang: ResolvedLanguage,
) -> Vec<PaletteItem> {
    let mut items = Vec::new();
    let is_native = info.protocol == HostProtocol::Native;
    if !is_native || !info.connected {
        return items;
    }
    let is_owner = !matches!(info.token_role, Some(role) if role != TokenRole::Owner);
    if info.remote_shell_supported && is_owner {
        items.push(PaletteItem {
            id: "ctrl:shell-toggle".into(),
            category: PaletteCategory::Control,
            title: i18n::t(
                lang,
                if shell_drawer_open {
                    MsgKey::PaletteShellHideTitle
                } else {
                    MsgKey::PaletteShellToggleTitle
                },
            )
            .into_owned(),
            subtitle: i18n::t(
                lang,
                if info.remote_shell_allowed {
                    MsgKey::PaletteShellSubAllowed
                } else {
                    MsgKey::PaletteShellSubOptIn
                },
            )
            .into_owned(),
            keywords: "toggle hide remote shell terminal drawer conpty powershell cmd console cli".into(),
            shortcut_hint: Some("Ctrl+`".into()),
            badge_override: None,
            reachability: None,
            action: PaletteAction::ToggleRemoteShell,
        });
        if info.remote_shell_allowed {
            items.push(PaletteItem {
                id: "ctrl:shell-ps".into(),
                category: PaletteCategory::Control,
                title: i18n::t(lang, MsgKey::PaletteShellPsTitle).into_owned(),
                subtitle: i18n::t(lang, MsgKey::PaletteShellPsSub).into_owned(),
                keywords: "open remote shell powershell pwsh terminal conpty new tab".into(),
                shortcut_hint: None,
                badge_override: None,
                reachability: None,
                action: PaletteAction::OpenRemoteShell(RemoteShellKind::PowerShell),
            });
            items.push(PaletteItem {
                id: "ctrl:shell-cmd".into(),
                category: PaletteCategory::Control,
                title: i18n::t(lang, MsgKey::PaletteShellCmdTitle).into_owned(),
                subtitle: i18n::t(lang, MsgKey::PaletteShellCmdSub).into_owned(),
                keywords: "open remote shell cmd command prompt terminal conpty new tab".into(),
                shortcut_hint: None,
                badge_override: None,
                reachability: None,
                action: PaletteAction::OpenRemoteShell(RemoteShellKind::Cmd),
            });
        }
    }

    if info.file_browser_supported && is_owner {
        items.push(PaletteItem {
            id: "ctrl:file-browser".into(),
            category: PaletteCategory::Control,
            title: i18n::t(lang, MsgKey::PaletteFilesOpenTitle).into_owned(),
            subtitle: i18n::t(
                lang,
                if info.file_browser_allowed {
                    MsgKey::PaletteFilesSubAllowed
                } else {
                    MsgKey::PaletteFilesSubOptIn
                },
            )
            .into_owned(),
            keywords: "open remote file browser explorer folder directory pull upload files".into(),
            shortcut_hint: None,
            badge_override: None,
            reachability: None,
            action: PaletteAction::OpenRemoteFileBrowser,
        });
    }

    if info.file_transfer_v2_supported && info.file_browser_supported && info.files_allowed {
        items.push(PaletteItem {
            id: "ctrl:upload-folder".into(),
            category: PaletteCategory::Control,
            title: i18n::t(lang, MsgKey::PaletteUploadFolderTitle).into_owned(),
            subtitle: i18n::t(lang, MsgKey::PaletteUploadFolderSub).into_owned(),
            keywords: "upload folder directory send recursive sync transfer".into(),
            shortcut_hint: None,
            badge_override: None,
            reachability: None,
            action: PaletteAction::UploadFolderToRemote,
        });
    }

    items
}

/// Executes a selected `PaletteAction` on the workbench after dismissing the Command Palette.
pub fn execute_palette_action(
    wb: &mut VersyxDeskWorkbench,
    action: PaletteAction,
    window: &mut Window,
    cx: &mut Context<VersyxDeskWorkbench>,
) {
    // Dismiss palette flags first without eagerly restoring viewport focus or re-arming
    // `WH_KEYBOARD_LL` grab before the target action (which may switch to Watch/Autonomous or
    // open another modal) finishes updating state.
    wb.command_palette_open = false;
    wb.command_palette_selected = 0;
    let mut deferred_restore_focus = true;
    match action {
        PaletteAction::AttachSession(sid) => {
            if let Some(s) = SESSION_MANAGER.get_session(&sid) {
                wb.attach_session(s, window, cx);
                deferred_restore_focus = false;
            }
        }
        PaletteAction::DetachToMissionControl => {
            wb.detach_session(window, cx);
            deferred_restore_focus = false;
        }
        PaletteAction::ConnectHost(hid) => {
            wb.launch_host(&hid, window, cx);
            deferred_restore_focus = false;
        }
        PaletteAction::WakeHost(hid) => {
            wb.wake_saved_host(&hid, cx);
        }
        PaletteAction::ToggleVideoRecording => {
            wb.toggle_session_video_recording(cx);
        }
        PaletteAction::EnterAnnotation(tool) => {
            if wb.annotation_mode.is_none() {
                wb.toggle_annotation_mode(window, cx);
            }
            if wb.annotation_mode.is_some() {
                wb.set_annotation_tool(tool, cx);
            }
        }
        PaletteAction::ExitAnnotation => {
            if wb.annotation_mode.is_some() {
                wb.exit_annotation_mode(window, cx);
            }
        }
        PaletteAction::ClearAnnotations => {
            let sid = wb.active_session_id.clone();
            dispatch_command(wb, ChromeCommandId::ClearAnnotations, sid.as_deref(), window, cx);
        }
        PaletteAction::ToggleSupportChat => {
            wb.toggle_support_chat(window, cx);
            deferred_restore_focus = false;
        }
        PaletteAction::ToggleRemoteShell => {
            wb.toggle_remote_shell_drawer(window, cx);
            deferred_restore_focus = false;
        }
        PaletteAction::OpenRemoteShell(kind) => {
            wb.open_remote_shell_tab(kind, None, window, cx);
            deferred_restore_focus = false;
        }
        PaletteAction::OpenRemoteFileBrowser => {
            wb.open_remote_file_browser(window, cx);
            deferred_restore_focus = false;
        }
        PaletteAction::UploadFolderToRemote => {
            wb.pick_and_upload_folder_to_dir(None, cx);
        }
        PaletteAction::TogglePrivacyCurtain => {
            wb.toggle_privacy_curtain(cx);
        }
        PaletteAction::ToggleGridOverlay => {
            wb.show_grid = !wb.show_grid;
        }
        PaletteAction::ToggleKeyboardGrab => {
            wb.toggle_keyboard_grab(window, cx);
        }
        PaletteAction::ToggleRelativeMouse => {
            wb.toggle_relative_mouse_lock(window, cx);
        }
        PaletteAction::CycleScaleMode => {
            wb.scale_mode = match wb.scale_mode {
                ScaleMode::Fit => ScaleMode::Fill,
                ScaleMode::Fill => ScaleMode::Native,
                ScaleMode::Native => ScaleMode::Fit,
            };
        }
        PaletteAction::SetControlMode(mode) => {
            if let Some(s) = wb.active_session.clone() {
                if mode != ControlMode::Watch && !s.get_info().input_allowed {
                    wb.show_toast(
                        i18n::t(
                            wb.resolved_language,
                            MsgKey::ChromeCmdReasonViewOnlyWatchLock,
                        )
                        .into_owned(),
                        "warning",
                        cx,
                    );
                } else {
                    if !VersyxDeskWorkbench::is_human_input_mode(mode) {
                        wb.disarm_keyboard_grab_and_release(cx);
                    }
                    s.set_control_mode(mode);
                    wb.refresh_all_snapshots(cx);
                }
            }
        }
        PaletteAction::ToggleFullscreen => {
            wb.toggle_fullscreen_mode(window, cx);
        }
        PaletteAction::ToggleAudioMute => {
            wb.toggle_audio_mute(cx);
        }
        PaletteAction::RequestKeyframe => {
            if let Some(ref s) = wb.active_session
                && s.request_keyframe()
            {
                wb.show_toast(
                    i18n::t(wb.resolved_language, MsgKey::PaletteToastKeyframeRequested)
                        .into_owned(),
                    "info",
                    cx,
                );
            }
        }
        PaletteAction::ChromeCommand(cmd) => {
            let sid = wb.active_session_id.clone();
            dispatch_command(wb, cmd, sid.as_deref(), window, cx);
            if matches!(
                cmd,
                ChromeCommandId::OpenClipboard
                    | ChromeCommandId::OpenGridSettings
                    | ChromeCommandId::OpenZonesSettings
                    | ChromeCommandId::OpenAudioOptions
                    | ChromeCommandId::ToggleSupportChat
                    | ChromeCommandId::ToggleRemoteShell
                    | ChromeCommandId::ToggleFileBrowser
                    | ChromeCommandId::ReconnectSession
                    | ChromeCommandId::OpenHelpGuides
                    | ChromeCommandId::OpenLanguagePicker
            ) {
                deferred_restore_focus = false;
            }
        }
        PaletteAction::DisconnectActiveSession => {
            if let Some(sid) = wb.active_session_id.clone() {
                wb.request_close_session_tab(&sid, None, window, cx);
                deferred_restore_focus = false;
            }
        }
        PaletteAction::SendKeyDeckChord { keys } => {
            wb.send_human_hotkey_strings(&keys, cx);
        }
        PaletteAction::TriggerPlaybook(pb) => {
            wb.show_sidebar = true;
            wb.sidebar_tab = SidebarTab::Agent;
            wb.trigger_playbook(&pb, window, cx);
            deferred_restore_focus = false;
        }
        PaletteAction::OpenAddHost => {
            wb.open_new_host_modal(window, cx);
            deferred_restore_focus = false;
        }
        PaletteAction::OpenFleetPlaybook => {
            if wb.active_session.is_some() {
                wb.detach_session(window, cx);
            }
            wb.open_fleet_dispatch(None, window, cx);
            deferred_restore_focus = false;
        }
        PaletteAction::ToggleSidebar => {
            wb.show_sidebar = !wb.show_sidebar;
            if !wb.show_sidebar {
                wb.hovered_overlay = None;
            }
        }
        PaletteAction::SelectSidebarTab(tab) => {
            wb.show_sidebar = true;
            wb.sidebar_tab = tab;
        }
        PaletteAction::RefreshReachability => {
            wb.refresh_host_reachability_async(true, cx);
        }
        PaletteAction::OpenVaultModal => {
            wb.open_vault_modal(VaultModalTab::VaultLock, window, cx);
            deferred_restore_focus = false;
        }
        PaletteAction::OpenCompanionBridge => {
            wb.open_vault_modal(VaultModalTab::MobileCompanion, window, cx);
            deferred_restore_focus = false;
        }
        PaletteAction::SetLanguagePreference(pref) => {
            wb.set_language_preference(pref, window, cx);
            deferred_restore_focus = false;
        }
        PaletteAction::CheckUpdates => {
            wb.open_update_modal_from_menu(window, cx);
            deferred_restore_focus = false;
        }
        PaletteAction::OpenHelpDocs => {
            wb.open_help_drawer(crate::state::HelpDrawerTab::About, window, cx);
            deferred_restore_focus = false;
        }
    }
    if deferred_restore_focus {
        wb.restore_viewport_focus_if_unblocked(window, cx);
    }
    wb.sync_keyboard_grab_arming(window);
    cx.notify();
}

const PALETTE_LIST_PAD_Y: f32 = 4.0;

/// Ensures the currently selected Command Palette row stays inside the visible scroll window.
pub fn scroll_palette_selection_into_view(
    scroll: &gpui::ScrollHandle,
    selected: usize,
    total_items: usize,
) {
    if total_items == 0 {
        scroll.set_offset(point(px(0.), px(0.)));
        return;
    }
    let idx = selected.min(total_items.saturating_sub(1));
    let viewport_h_raw: f32 = scroll.bounds().size.height.into();
    let viewport_h = if viewport_h_raw > 1.0 {
        viewport_h_raw
    } else {
        PALETTE_LIST_MAX_HEIGHT
    };
    let row_top = PALETTE_LIST_PAD_Y + idx as f32 * PALETTE_ROW_HEIGHT;
    let row_bottom = row_top + PALETTE_ROW_HEIGHT;
    let current_offset_y: f32 = scroll.offset().y.into();
    let visible_top = (-current_offset_y).max(0.0);
    let visible_bottom = visible_top + viewport_h;
    if row_top < visible_top {
        let next_top = if idx == 0 { 0.0 } else { row_top };
        scroll.set_offset(point(px(0.), px(-next_top)));
    } else if row_bottom > visible_bottom {
        let next_top = (row_bottom + PALETTE_LIST_PAD_Y - viewport_h).max(0.0);
        scroll.set_offset(point(px(0.), px(-next_top)));
    }
}

pub fn render_command_palette(
    wb: &VersyxDeskWorkbench,
    active_info: Option<&SessionInfo>,
    _window: &mut Window,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> Option<AnyElement> {
    if !wb.command_palette_open {
        return None;
    }

    let lang = wb.resolved_language;
    let query = wb.command_palette_input.read(cx).value().to_string();
    let all_items = build_palette_items(wb, active_info);
    let filtered = filter_palette_items(all_items, &query);
    let total = filtered.len();
    let selected_idx = if total == 0 {
        0
    } else {
        wb.command_palette_selected.min(total - 1)
    };

    Some(
        div()
            .id("command-palette-backdrop")
            .occlude()
            .absolute()
            .inset_0()
            .bg(rgba(0x000000b8))
            .flex()
            .flex_col()
            .items_center()
            .pt(px(68.))
            .px(px(16.))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.close_command_palette(window, cx);
                    cx.stop_propagation();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, window, cx| {
                    this.close_command_palette(window, cx);
                    cx.stop_propagation();
                }),
            )
            .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
            .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_up(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_mouse_up(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_action(|_: &ViewportTab, _, cx| cx.stop_propagation())
            .on_action(|_: &ViewportShiftTab, _, cx| cx.stop_propagation())
            .child(
                div()
                    .id("command-palette-card")
                    .w(px(580.))
                    .max_w_full()
                    .max_h(px(500.))
                    .rounded(px(theme::RADIUS_MD))
                    .bg(theme::bg_modal())
                    .border_1()
                    .border_color(theme::border_strong())
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    // Search header
                    .child(
                        div()
                            .flex_none()
                            .w_full()
                            .px(px(12.))
                            .py(px(8.))
                            .border_b_1()
                            .border_color(theme::border_hairline())
                            .bg(theme::bg_topbar())
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                Icon::new(IconName::Search)
                                    .size(px(15.))
                                    .text_color(theme::text_muted()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        <Input as gpui::Styled>::h(
                                            Input::new(&wb.command_palette_input)
                                                .appearance(false),
                                            px(30.),
                                        )
                                        .text_size(px(theme::TEXT_BASE))
                                        .text_color(theme::text_white()),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .px(px(6.))
                                    .py(px(2.))
                                    .rounded(px(theme::RADIUS_XS))
                                    .bg(theme::bg_card())
                                    .border_1()
                                    .border_color(theme::border_subtle())
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(theme::TEXT_2XS))
                                    .text_color(theme::text_dim())
                                    .child("ESC"),
                            ),
                    )
                    // Results scroll area (critical GPUI/Taffy flex_col + overflow_hidden wrapper)
                    .child(
                        div()
                            .flex_1()
                            .min_h(px(0.))
                            .max_h(px(PALETTE_LIST_MAX_HEIGHT))
                            .w_full()
                            .flex()
                            .flex_col()
                            .overflow_hidden()
                            .relative()
                            .child(
                                div()
                                    .id("command-palette-scroll")
                                    .size_full()
                                    .overflow_y_scroll()
                                    .track_scroll(&wb.command_palette_scroll)
                                    .child(if filtered.is_empty() {
                                        div()
                                            .w_full()
                                            .px(px(20.))
                                            .py(px(32.))
                                            .flex()
                                            .flex_col()
                                            .items_center()
                                            .gap(px(4.))
                                            .child(
                                                div()
                                                    .text_size(px(theme::TEXT_SM))
                                                    .font_weight(gpui::FontWeight::MEDIUM)
                                                    .text_color(theme::text_secondary())
                                                    .child(
                                                        i18n::t(lang, MsgKey::PaletteEmptyTitle)
                                                            .into_owned(),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(theme::TEXT_XS))
                                                    .text_color(theme::text_dim())
                                                    .child(
                                                        i18n::t(lang, MsgKey::PaletteEmptySubtitle)
                                                            .into_owned(),
                                                    ),
                                            )
                                            .into_any_element()
                                    } else {
                                        div()
                                            .w_full()
                                            .py(px(4.))
                                            .flex()
                                            .flex_col()
                                            .children(filtered.into_iter().enumerate().map(
                                                |(ix, item)| {
                                                    let is_selected = ix == selected_idx;
                                                    let action = item.action.clone();
                                                    let is_external = matches!(
                                                        item.action,
                                                        PaletteAction::ChromeCommand(
                                                            ChromeCommandId::OpenHelpGuides
                                                        )
                                                    );
                                                    let badge_text = item
                                                        .badge_override
                                                        .clone()
                                                        .unwrap_or_else(|| {
                                                            item.category
                                                                .localized_badge(lang)
                                                                .into_owned()
                                                        });
                                                    let dot_col = item.reachability.map(|r| match r {
                                                        HostReachabilityState::Online => {
                                                            theme::signal_live()
                                                        }
                                                        HostReachabilityState::Sleeping => {
                                                            theme::amber_400()
                                                        }
                                                        HostReachabilityState::Offline => {
                                                            theme::text_dim()
                                                        }
                                                        HostReachabilityState::Unknown => {
                                                            theme::border_strong()
                                                        }
                                                    });

                                                    div()
                                                        .id(SharedString::from(format!(
                                                            "cmd-pal-{}",
                                                            item.id
                                                        )))
                                                        .w_full()
                                                        .h(px(PALETTE_ROW_HEIGHT))
                                                        .px(px(12.))
                                                        .bg(if is_selected {
                                                            theme::bg_selected()
                                                        } else {
                                                            rgba(0x00000000).into()
                                                        })
                                                        .border_l_2()
                                                        .border_color(if is_selected {
                                                            theme::text_white()
                                                        } else {
                                                            rgba(0x00000000).into()
                                                        })
                                                        .flex()
                                                        .items_center()
                                                        .justify_between()
                                                        .gap(px(10.))
                                                        .cursor_pointer()
                                                        .hover(|s| {
                                                            if is_selected {
                                                                s
                                                            } else {
                                                                s.bg(theme::bg_hover())
                                                            }
                                                        })
                                                        .on_mouse_move(cx.listener(
                                                            move |this, _, _, cx| {
                                                                if this.command_palette_selected != ix
                                                                {
                                                                    this.command_palette_selected = ix;
                                                                    cx.notify();
                                                                }
                                                            },
                                                        ))
                                                        .on_click(cx.listener(
                                                            move |this, _, window, cx| {
                                                                execute_palette_action(
                                                                    this,
                                                                    action.clone(),
                                                                    window,
                                                                    cx,
                                                                );
                                                            },
                                                        ))
                                                        .child(
                                                            div()
                                                                .flex_1()
                                                                .min_w_0()
                                                                .flex()
                                                                .items_center()
                                                                .gap(px(9.))
                                                                .child(render_category_icon(
                                                                    item.category,
                                                                    is_selected,
                                                                ))
                                                                .child(
                                                                    div()
                                                                        .flex_1()
                                                                        .min_w_0()
                                                                        .flex()
                                                                        .flex_col()
                                                                        .gap(px(1.))
                                                                        .child({
                                                                            let title_locale = match item.action {
                                                                                PaletteAction::SetLanguagePreference(
                                                                                    LanguagePreference::Locale(loc),
                                                                                ) => Some(loc),
                                                                                _ => None,
                                                                            };
                                                                            div()
                                                                                .w_full()
                                                                                .truncate()
                                                                                .when_some(
                                                                                    title_locale,
                                                                                    |el, loc| {
                                                                                        el.font(
                                                                                            theme::ui_font_for_locale(
                                                                                                loc,
                                                                                            ),
                                                                                        )
                                                                                    },
                                                                                )
                                                                                .text_size(px(
                                                                                    theme::TEXT_SM,
                                                                                ))
                                                                                .font_weight(
                                                                                    if is_selected {
                                                                                        gpui::FontWeight::SEMIBOLD
                                                                                    } else {
                                                                                        gpui::FontWeight::MEDIUM
                                                                                    },
                                                                                )
                                                                                .text_color(
                                                                                    if is_selected {
                                                                                        theme::text_white()
                                                                                    } else {
                                                                                        theme::text_primary()
                                                                                    },
                                                                                )
                                                                                .child(item.title)
                                                                        })
                                                                        .child(
                                                                            div()
                                                                                .w_full()
                                                                                .truncate()
                                                                                .text_size(px(
                                                                                    theme::TEXT_2XS,
                                                                                ))
                                                                                .text_color(
                                                                                    theme::text_dim(),
                                                                                )
                                                                                .child(item.subtitle),
                                                                        ),
                                                                ),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex_none()
                                                                .flex()
                                                                .items_center()
                                                                .gap(px(6.))
                                                                .when_some(
                                                                    item.shortcut_hint,
                                                                    |row, hint| {
                                                                        row.child(
                                                                            div()
                                                                                .px(px(5.))
                                                                                .py(px(1.5))
                                                                                .rounded(px(
                                                                                    theme::RADIUS_XS,
                                                                                ))
                                                                                .bg(theme::bg_input())
                                                                                .border_1()
                                                                                .border_color(
                                                                                    theme::border_subtle(),
                                                                                )
                                                                                .font_family(
                                                                                    theme::MONO_FONT,
                                                                                )
                                                                                .text_size(px(9.5))
                                                                                .text_color(
                                                                                    theme::text_secondary(),
                                                                                )
                                                                                .child(hint),
                                                                        )
                                                                    },
                                                                )
                                                                .when_some(dot_col, |row, col| {
                                                                    row.child(
                                                                        div()
                                                                            .size(px(6.))
                                                                            .rounded_full()
                                                                            .bg(col),
                                                                    )
                                                                })
                                                                .when(is_external, |row| {
                                                                    row.child(
                                                                        div()
                                                                            .flex_none()
                                                                            .flex()
                                                                            .items_center()
                                                                            .child(
                                                                                Icon::new(
                                                                                    IconName::ExternalLink,
                                                                                )
                                                                                .size(px(12.))
                                                                                .text_color(
                                                                                    if is_selected {
                                                                                        theme::text_secondary()
                                                                                    } else {
                                                                                        theme::text_muted()
                                                                                    },
                                                                                ),
                                                                            ),
                                                                    )
                                                                })
                                                                .child(
                                                                    div()
                                                                        .px(px(5.))
                                                                        .py(px(1.5))
                                                                        .rounded(px(
                                                                            theme::RADIUS_XS,
                                                                        ))
                                                                        .bg(theme::bg_card())
                                                                        .border_1()
                                                                        .border_color(
                                                                            theme::border_subtle(),
                                                                        )
                                                                        .font_family(
                                                                            theme::MONO_FONT,
                                                                        )
                                                                        .text_size(px(9.))
                                                                        .text_color(
                                                                            theme::text_muted(),
                                                                        )
                                                                        .child(badge_text),
                                                                ),
                                                        )
                                                },
                                            ))
                                            .into_any_element()
                                    }),
                            )
                            .vertical_scrollbar(&wb.command_palette_scroll),
                    )
                    // Keyboard hint footer
                    .child(
                        div()
                            .flex_none()
                            .w_full()
                            .px(px(12.))
                            .py(px(6.))
                            .border_t_1()
                            .border_color(theme::border_subtle())
                            .bg(theme::bg_topbar())
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(theme::TEXT_2XS))
                                    .text_color(theme::text_dim())
                                    .child(i18n::t(lang, MsgKey::PaletteFooterHints).into_owned()),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(theme::TEXT_2XS))
                                    .text_color(theme::text_dim())
                                    .child(i18n::t_plural(
                                        lang,
                                        MsgKey::PaletteCommandCount,
                                        total as u64,
                                        &[],
                                    )),
                            ),
                    ),
            )
            .into_any_element(),
    )
}

fn render_category_icon(cat: PaletteCategory, selected: bool) -> AnyElement {
    let col = if selected {
        theme::text_white()
    } else {
        theme::text_muted()
    };
    match cat {
        PaletteCategory::Session => Icon::new(IconName::Globe)
            .size(px(13.))
            .text_color(col)
            .into_any_element(),
        PaletteCategory::Target => Icon::new(IconName::LayoutDashboard)
            .size(px(13.))
            .text_color(col)
            .into_any_element(),
        PaletteCategory::Control => Icon::new(IconName::Settings2)
            .size(px(13.))
            .text_color(col)
            .into_any_element(),
        PaletteCategory::KeyDeck => Icon::new(VersyxIcon::Keyboard)
            .size(px(13.))
            .text_color(col)
            .into_any_element(),
        PaletteCategory::Playbook => Icon::new(IconName::Bot)
            .size(px(13.))
            .text_color(col)
            .into_any_element(),
        PaletteCategory::Workbench => Icon::new(IconName::SquareTerminal)
            .size(px(13.))
            .text_color(col)
            .into_any_element(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fuzzy_score_ranks_prefix_over_substring_over_subsequence_and_multi_token() {
        assert_eq!(score_command_match("", "Connect to Prod", "sub", "kw"), Some(0));
        assert_eq!(score_command_match("   ", "Connect to Prod", "sub", "kw"), Some(0));

        let exact_prefix = score_command_match("laser", "Laser Pointer", "sub", "").unwrap();
        let word_boundary = score_command_match("pointer", "Laser Pointer", "sub", "").unwrap();
        let subsequence = score_command_match("lsrp", "Laser Pointer", "sub", "").unwrap();
        assert!(exact_prefix > word_boundary);
        assert!(word_boundary > subsequence);

        // Multi-token AND matching across title + #tags/keywords
        assert!(score_command_match("prod wol", "Wake Prod-GPU", "Send Magic Packet", "wol prod #prod").is_some());
        assert!(score_command_match("#prod wol", "Wake Prod-GPU", "Send Magic Packet", "wol prod #prod").is_some());
        assert!(score_command_match("prod nonexistent", "Wake Prod-GPU", "Send Magic Packet", "wol prod #prod").is_none());
    }

    #[test]
    fn filter_palette_items_matches_tags_keywords_and_preserves_order_on_empty_query() {
        let mk = |id: &str, title: &str, kw: &str| PaletteItem {
            id: id.into(),
            category: PaletteCategory::Target,
            title: title.into(),
            subtitle: "Native · 192.0.2.10:4685".into(),
            keywords: kw.into(),
            shortcut_hint: None,
            badge_override: None,
            reachability: None,
            action: PaletteAction::OpenAddHost,
        };
        let items = vec![
            mk("1", "Connect to Lab-A", "gpu lab"),
            mk("2", "Connect to Prod-DB", "prod database"),
            mk("3", "Laser Pointer", "annotate laser"),
        ];

        let all = filter_palette_items(items.clone(), "");
        assert_eq!(all.len(), 3);
        assert_eq!(all[0].id, "1");
        assert_eq!(all[2].id, "3");

        let by_tag = filter_palette_items(items.clone(), "database");
        assert_eq!(by_tag.len(), 1);
        assert_eq!(by_tag[0].id, "2");

        let by_subseq = filter_palette_items(items, "lsrptr");
        assert_eq!(by_subseq.len(), 1);
        assert_eq!(by_subseq[0].id, "3");
    }

    #[test]
    fn m15_palette_commands_enforce_owner_role_and_opt_in_policies() {
        let mut info: SessionInfo = serde_json::from_value(serde_json::json!({
            "id": "s1",
            "hostId": "h1",
            "hostName": "Lab-PC",
            "protocol": "native",
            "width": 1920,
            "height": 1080,
            "connected": true,
            "browserAttached": false,
            "headlessReady": true,
            "controlMode": "human",
            "mcpApprovalMode": "auto",
            "monitorPreset": "primary",
            "createdAt": "2026-12-25T00:00:00Z",
            "lastActivityAt": "2026-12-25T00:00:00Z",
            "clipboardText": "",
            "recordedActionCount": 0,
            "timelineCount": 0,
            "fileTransferV2Supported": true,
            "filesAllowed": true,
            "remoteShellSupported": true,
            "remoteShellAllowed": true,
            "fileBrowserSupported": true,
            "fileBrowserAllowed": true,
            "tokenRole": "owner"
        }))
        .expect("valid SessionInfo");

        let owner_ids: Vec<_> =
            build_m15_session_palette_items(&info, false, ResolvedLanguage::ENGLISH)
                .into_iter()
                .map(|i| i.id)
                .collect();
        assert_eq!(
            owner_ids,
            vec![
                "ctrl:shell-toggle",
                "ctrl:shell-ps",
                "ctrl:shell-cmd",
                "ctrl:file-browser",
                "ctrl:upload-folder"
            ]
        );

        // Opt-in disabled on host keeps drawer/browser guidance toggles but hides PS/CMD launchers
        info.remote_shell_allowed = false;
        info.file_browser_allowed = false;
        let optin_ids: Vec<_> =
            build_m15_session_palette_items(&info, true, ResolvedLanguage::ENGLISH)
                .into_iter()
                .map(|i| i.id)
                .collect();
        assert_eq!(
            optin_ids,
            vec!["ctrl:shell-toggle", "ctrl:file-browser", "ctrl:upload-folder"]
        );

        // Non-owner tokens (SupportGuest / AiAgent / ViewOnly) MUST NOT expose Shell or File Browser
        info.remote_shell_allowed = true;
        info.file_browser_allowed = true;
        info.token_role = Some(TokenRole::SupportGuest);
        let guest_ids: Vec<_> =
            build_m15_session_palette_items(&info, false, ResolvedLanguage::ENGLISH)
                .into_iter()
                .map(|i| i.id)
                .collect();
        assert_eq!(guest_ids, vec!["ctrl:upload-folder"]);

        // Disconnected or non-Native yields zero M15 commands
        info.connected = false;
        assert!(build_m15_session_palette_items(&info, false, ResolvedLanguage::ENGLISH).is_empty());

        // Verify bilingual search works under pseudo-locale (canonical English keywords still match!)
        info.connected = true;
        info.token_role = Some(TokenRole::Owner);
        let pseudo_items =
            build_m15_session_palette_items(&info, false, ResolvedLanguage::pseudo());
        assert_ne!(pseudo_items[0].title, "Toggle Integrated Remote Shell Drawer");
        let shell_hits = filter_palette_items(pseudo_items.clone(), "powershell");
        assert_eq!(shell_hits.first().map(|i| i.id.as_str()), Some("ctrl:shell-ps"));
        let files_hits = filter_palette_items(pseudo_items, "file browser");
        assert_eq!(
            files_hits.first().map(|i| i.id.as_str()),
            Some("ctrl:file-browser")
        );
    }

    #[test]
    fn help_guides_palette_item_matches_registry_and_fuzzy_queries() {
        let guides = help_guides_palette_item(ResolvedLanguage::ENGLISH);
        assert_eq!(guides.id, "wb:help-guides");
        assert_eq!(guides.category, PaletteCategory::Workbench);
        assert_eq!(guides.title, "Help Guides");
        assert!(guides.subtitle.contains(HELP_GUIDES_DISPLAY_URL));
        assert!(matches!(
            guides.action,
            PaletteAction::ChromeCommand(ChromeCommandId::OpenHelpGuides)
        ));

        let catalog = vec![
            PaletteItem {
                id: "wb:help".into(),
                category: PaletteCategory::Workbench,
                title: "Open Help & Keyboard Shortcuts".into(),
                subtitle: "View docs, MCP setup snippets, and diagnostics bundle export".into(),
                keywords: "help docs shortcuts diagnostics mcp".into(),
                shortcut_hint: None,
                badge_override: None,
                reachability: None,
                action: PaletteAction::OpenHelpDocs,
            },
            guides,
            PaletteItem {
                id: "wb:updates".into(),
                category: PaletteCategory::Workbench,
                title: "Check for VersyxDesk Updates".into(),
                subtitle: "Query official GitHub Releases and verify SHA-256 checksums".into(),
                keywords: "update upgrade version release".into(),
                shortcut_hint: None,
                badge_override: None,
                reachability: None,
                action: PaletteAction::CheckUpdates,
            },
        ];

        for query in ["help guides", "guides", "versyx.digital", "online docs"] {
            let hits = filter_palette_items(catalog.clone(), query);
            assert!(
                !hits.is_empty(),
                "expected Help Guides match for query '{query}'"
            );
            assert_eq!(
                hits[0].id, "wb:help-guides",
                "expected Help Guides ranked first for query '{query}'"
            );
        }

        // Bilingual lookup under pseudo-locale still finds Help Guides via canonical English keywords.
        let pseudo_guides = help_guides_palette_item(ResolvedLanguage::pseudo());
        assert_ne!(pseudo_guides.title, "Help Guides");
        assert_eq!(
            filter_palette_items(vec![pseudo_guides], "guides").len(),
            1
        );
    }

    #[test]
    fn language_palette_items_respect_gates_and_match_native_localized_and_bcp47_queries() {
        // Production gating: picker opener + System Default + all 12 production locales
        // (`qps-ploc` stays gated until explicitly enabled for QA).
        let prod = build_language_palette_items(
            LanguagePreference::System,
            Locale::En,
            ResolvedLanguage::ENGLISH,
            false,
            false,
        );
        let prod_ids: Vec<&str> = prod.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(
            prod_ids,
            vec![
                "wb:language",
                "wb:language:system",
                "wb:language:en",
                "wb:language:de",
                "wb:language:es",
                "wb:language:fr",
                "wb:language:it",
                "wb:language:pl",
                "wb:language:pt-BR",
                "wb:language:ru",
                "wb:language:uk",
                "wb:language:ja",
                "wb:language:zh-CN",
                "wb:language:ko",
            ]
        );

        // Dev preview + pseudo-locale exposes all 12 scripts plus qps-ploc.
        let dev = build_language_palette_items(
            LanguagePreference::Locale(Locale::En),
            Locale::De,
            ResolvedLanguage::ENGLISH,
            true,
            true,
        );
        assert_eq!(dev.len(), 2 + Locale::ALL.len() + 1);
        assert!(dev.iter().any(|i| i.id == "wb:language:qps-ploc"));

        // Verify fuzzy lookup matches native endonyms, English exonyms, and BCP-47 tags.
        let de_hit = filter_palette_items(dev.clone(), "deutsch");
        assert_eq!(de_hit.first().map(|i| i.id.as_str()), Some("wb:language:de"));

        let ja_hit = filter_palette_items(dev.clone(), "日本語");
        assert_eq!(ja_hit.first().map(|i| i.id.as_str()), Some("wb:language:ja"));

        let zh_hit = filter_palette_items(dev.clone(), "zh-cn");
        assert_eq!(zh_hit.first().map(|i| i.id.as_str()), Some("wb:language:zh-CN"));

        let ko_hit = filter_palette_items(dev.clone(), "korean");
        assert_eq!(ko_hit.first().map(|i| i.id.as_str()), Some("wb:language:ko"));

        let pseudo_hit = filter_palette_items(dev, "qps-ploc");
        assert_eq!(
            pseudo_hit.first().map(|i| i.id.as_str()),
            Some("wb:language:qps-ploc")
        );
    }

    #[test]
    fn european_locales_support_bilingual_command_palette_search() {
        let info: SessionInfo = serde_json::from_value(serde_json::json!({
            "id": "sess-eu",
            "hostId": "h-eu",
            "hostName": "WORKSTATION",
            "protocol": "native",
            "width": 1920,
            "height": 1080,
            "connected": true,
            "browserAttached": false,
            "headlessReady": true,
            "controlMode": "copilot",
            "mcpApprovalMode": "auto",
            "monitorPreset": "primary",
            "createdAt": "2026-12-28T00:00:00Z",
            "lastActivityAt": "2026-12-28T00:00:00Z",
            "clipboardText": "",
            "recordedActionCount": 0,
            "timelineCount": 0,
            "fileTransferV2Supported": true,
            "filesAllowed": true,
            "remoteShellSupported": true,
            "remoteShellAllowed": true,
            "fileBrowserSupported": true,
            "fileBrowserAllowed": true,
            "tokenRole": "owner"
        }))
        .expect("valid SessionInfo");

        for loc in [
            Locale::De,
            Locale::Fr,
            Locale::Es,
            Locale::It,
            Locale::PtBr,
            Locale::Pl,
            Locale::Ru,
            Locale::Uk,
        ] {
            let lang = ResolvedLanguage::new(loc);

            // Session controls match canonical English keywords AND their own localized titles.
            let m15 = build_m15_session_palette_items(&info, false, lang);
            assert_ne!(
                m15[0].title, "Toggle Integrated Remote Shell Drawer",
                "{loc:?} should translate Remote Shell palette title"
            );
            assert_eq!(
                filter_palette_items(m15.clone(), "powershell")
                    .first()
                    .map(|i| i.id.as_str()),
                Some("ctrl:shell-ps"),
                "{loc:?} must match English 'powershell'"
            );
            assert_eq!(
                filter_palette_items(m15.clone(), "file browser")
                    .first()
                    .map(|i| i.id.as_str()),
                Some("ctrl:file-browser"),
                "{loc:?} must match English 'file browser'"
            );
            let localized_fb_title = m15
                .iter()
                .find(|i| i.id == "ctrl:file-browser")
                .unwrap()
                .title
                .clone();
            assert_eq!(
                filter_palette_items(m15, &localized_fb_title)
                    .first()
                    .map(|i| i.id.as_str()),
                Some("ctrl:file-browser"),
                "{loc:?} must match localized File Browser title"
            );

            // Help Guides matches both localized title and canonical English 'guides'.
            let guides = help_guides_palette_item(lang);
            assert_ne!(guides.title, "Help Guides");
            assert_eq!(filter_palette_items(vec![guides.clone()], "guides").len(), 1);
            assert_eq!(
                filter_palette_items(vec![guides.clone()], &guides.title).len(),
                1
            );

            // Language switcher items match native endonym, active exonym, English exonym, and Unicode case-folding.
            let lang_items = build_language_palette_items(
                LanguagePreference::Locale(loc),
                Locale::En,
                lang,
                false,
                false,
            );
            assert_eq!(
                filter_palette_items(lang_items.clone(), "ukrainian")
                    .first()
                    .map(|i| i.id.as_str()),
                Some("wb:language:uk")
            );
            assert_eq!(
                filter_palette_items(lang_items.clone(), "українська")
                    .first()
                    .map(|i| i.id.as_str()),
                Some("wb:language:uk")
            );
            assert_eq!(
                filter_palette_items(lang_items.clone(), "УКРАЇНСЬКА")
                    .first()
                    .map(|i| i.id.as_str()),
                Some("wb:language:uk"),
                "{loc:?} must support Unicode case-folding on native Cyrillic endonym"
            );
            let active_exonym = versyxdesk_core::i18n::localized_name(Locale::Uk, loc);
            assert_eq!(
                filter_palette_items(lang_items, active_exonym)
                    .first()
                    .map(|i| i.id.as_str()),
                Some("wb:language:uk"),
                "{loc:?} must match active locale exonym '{active_exonym}'"
            );
        }
    }

    #[test]
    fn cjk_locales_support_bilingual_command_palette_search() {
        let info: SessionInfo = serde_json::from_value(serde_json::json!({
            "id": "sess-cjk",
            "hostId": "h-cjk",
            "hostName": "WORKSTATION",
            "protocol": "native",
            "width": 1920,
            "height": 1080,
            "connected": true,
            "browserAttached": false,
            "headlessReady": true,
            "controlMode": "copilot",
            "mcpApprovalMode": "auto",
            "monitorPreset": "primary",
            "createdAt": "2026-12-28T00:00:00Z",
            "lastActivityAt": "2026-12-28T00:00:00Z",
            "clipboardText": "",
            "recordedActionCount": 0,
            "timelineCount": 0,
            "fileTransferV2Supported": true,
            "filesAllowed": true,
            "remoteShellSupported": true,
            "remoteShellAllowed": true,
            "fileBrowserSupported": true,
            "fileBrowserAllowed": true,
            "tokenRole": "owner"
        }))
        .expect("valid SessionInfo");

        for (loc, active_de_exonym, native_query, expected_id) in [
            (Locale::Ja, "ドイツ語", "日本語", "wb:language:ja"),
            (Locale::ZhCn, "德语", "简体中文", "wb:language:zh-CN"),
            (Locale::Ko, "독일어", "한국어", "wb:language:ko"),
        ] {
            let lang = ResolvedLanguage::new(loc);

            let m15 = build_m15_session_palette_items(&info, false, lang);
            assert_ne!(
                m15[0].title, "Toggle Integrated Remote Shell Drawer",
                "{loc:?} should translate Remote Shell palette title"
            );
            assert_eq!(
                filter_palette_items(m15.clone(), "powershell")
                    .first()
                    .map(|i| i.id.as_str()),
                Some("ctrl:shell-ps"),
                "{loc:?} must match English 'powershell'"
            );
            assert_eq!(
                filter_palette_items(m15.clone(), "file browser")
                    .first()
                    .map(|i| i.id.as_str()),
                Some("ctrl:file-browser"),
                "{loc:?} must match English 'file browser'"
            );
            let localized_fb_title = m15
                .iter()
                .find(|i| i.id == "ctrl:file-browser")
                .unwrap()
                .title
                .clone();
            assert_eq!(
                filter_palette_items(m15, &localized_fb_title)
                    .first()
                    .map(|i| i.id.as_str()),
                Some("ctrl:file-browser"),
                "{loc:?} must match localized CJK File Browser title"
            );

            let guides = help_guides_palette_item(lang);
            assert_ne!(guides.title, "Help Guides");
            assert_eq!(filter_palette_items(vec![guides.clone()], "guides").len(), 1);
            assert_eq!(
                filter_palette_items(vec![guides.clone()], &guides.title).len(),
                1
            );

            let lang_items = build_language_palette_items(
                LanguagePreference::Locale(loc),
                Locale::En,
                lang,
                false,
                false,
            );
            assert_eq!(
                lang_items.len(),
                2 + Locale::ALL.len(),
                "production Command Palette must expose all 12 locales"
            );
            assert_eq!(
                filter_palette_items(lang_items.clone(), native_query)
                    .first()
                    .map(|i| i.id.as_str()),
                Some(expected_id),
                "{loc:?} must match native CJK endonym '{native_query}'"
            );
            assert_eq!(
                filter_palette_items(lang_items.clone(), active_de_exonym)
                    .first()
                    .map(|i| i.id.as_str()),
                Some("wb:language:de"),
                "{loc:?} must match active CJK exonym '{active_de_exonym}' for German"
            );
            assert_eq!(
                filter_palette_items(lang_items, "korean")
                    .first()
                    .map(|i| i.id.as_str()),
                Some("wb:language:ko"),
                "{loc:?} must match canonical English exonym 'korean'"
            );
        }
    }
}
