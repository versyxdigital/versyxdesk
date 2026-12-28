//! Opt-in Remote File Browser modal for Versyx Native `v0.1.28+` hosts (`versyxdesk-app`).
//!
//! Strictly human-only and Owner-scoped:
//! - Quick Places (`Transfers`, `Desktop`, `Downloads`, `Documents`, `Home`) & local drives
//! - Clickable Windows path breadcrumbs + Up / Refresh + live search filter
//! - Upload Files Here, Upload Folder Here, Pull File, Pull Folder, New Folder, Rename,
//!   and two-click armed Delete
//! - Open Shell Here integration when `remote_shell_allowed` is enabled
//! - Clear visual badge & action disabling for NTFS junctions / symlinks (`is_reparse`)

use crate::assets::VersyxIcon;
use crate::state::VersyxDeskWorkbench;
use crate::theme;
use crate::{ViewportShiftTab, ViewportTab};
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px, rgba,
};
use gpui_component::input::Input;
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::tooltip::Tooltip;
use gpui_component::{Icon, IconName};
use std::time::Instant;
use versyxdesk_core::desktop::native_proto::{
    RemoteBrowseEntry, RemoteBrowseRootKind, TokenRole,
};
use versyxdesk_core::i18n::{
    MsgKey, ResolvedLanguage, format_datetime_short, format_decimal, format_integer, t, t_fmt,
    t_plural,
};
use versyxdesk_core::types::{HostProtocol, SessionInfo};

/// Splits a normalized Windows directory path (`C:\Users\Alice\Desktop`) into clickable
/// `(label, full_path)` breadcrumb segments.
pub fn split_windows_breadcrumbs(path: &str) -> Vec<(String, String)> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let normalized = trimmed.replace('/', "\\");
    let bytes = normalized.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        let drive = format!("{}:\\", (bytes[0] as char).to_ascii_uppercase());
        let mut out = vec![(drive.clone(), drive.clone())];
        let rest = normalized[2..].trim_matches('\\');
        if rest.is_empty() {
            return out;
        }
        let mut acc = drive;
        for seg in rest.split('\\').filter(|s| !s.is_empty()) {
            if !acc.ends_with('\\') {
                acc.push('\\');
            }
            acc.push_str(seg);
            out.push((seg.to_string(), acc.clone()));
        }
        return out;
    }
    vec![(normalized.clone(), normalized)]
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BreadcrumbItem {
    Segment { label: String, full_path: String },
    Ellipsis,
}

/// Collapses deep breadcrumb chains (`> 4` segments) into `[drive, …, last 3 segments]` so the
/// active folder and its immediate parents always remain visible without right-edge clipping.
pub fn collapse_breadcrumbs(crumbs: Vec<(String, String)>) -> Vec<BreadcrumbItem> {
    if crumbs.len() <= 4 {
        return crumbs
            .into_iter()
            .map(|(label, full_path)| BreadcrumbItem::Segment { label, full_path })
            .collect();
    }
    let mut out = Vec::with_capacity(5);
    let (first_label, first_path) = crumbs[0].clone();
    out.push(BreadcrumbItem::Segment {
        label: first_label,
        full_path: first_path,
    });
    out.push(BreadcrumbItem::Ellipsis);
    for (label, full_path) in crumbs.into_iter().rev().take(3).collect::<Vec<_>>().into_iter().rev()
    {
        out.push(BreadcrumbItem::Segment { label, full_path });
    }
    out
}

/// Safely joins a Windows parent directory (`C:\` or `C:\Users`) with a single entry name.
pub fn join_windows_child_path(parent: &str, child: &str) -> String {
    let p = parent.trim().trim_end_matches(['\\', '/']);
    let c = child.trim().trim_matches(['\\', '/']);
    if p.is_empty() {
        return c.to_string();
    }
    if p.len() == 2 && p.as_bytes()[1] == b':' {
        format!("{p}\\{c}")
    } else if c.is_empty() {
        p.to_string()
    } else {
        format!("{p}\\{c}")
    }
}

/// Filters remote directory entries case-insensitively and sorts folders ahead of files.
pub fn filter_and_sort_browse_entries(
    entries: &[RemoteBrowseEntry],
    query: &str,
) -> Vec<RemoteBrowseEntry> {
    let q = query.trim().to_lowercase();
    let mut out: Vec<RemoteBrowseEntry> = entries
        .iter()
        .filter(|e| q.is_empty() || e.name.to_lowercase().contains(&q))
        .cloned()
        .collect();
    out.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
    out
}

pub fn format_browse_bytes_for_locale(bytes: u64, lang: ResolvedLanguage) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    if bytes as f64 >= GB {
        format!("{} GB", format_decimal(lang.locale, bytes as f64 / GB, 2))
    } else if bytes as f64 >= MB {
        format!("{} MB", format_decimal(lang.locale, bytes as f64 / MB, 1))
    } else if bytes as f64 >= KB {
        format!("{} KB", format_decimal(lang.locale, bytes as f64 / KB, 1))
    } else {
        format!("{} B", format_integer(lang.locale, bytes))
    }
}

pub fn format_browse_modified_ms_for_locale(ms: i64, lang: ResolvedLanguage) -> String {
    if ms <= 0 {
        return "—".to_string();
    }
    chrono::DateTime::from_timestamp_millis(ms)
        .map(|dt| format_datetime_short(lang.locale, dt.with_timezone(&chrono::Local).naive_local()))
        .unwrap_or_else(|| "—".to_string())
}

fn root_kind_badge(kind: RemoteBrowseRootKind, lang: ResolvedLanguage) -> Option<String> {
    match kind {
        RemoteBrowseRootKind::Transfers => Some(t(lang, MsgKey::FilesBadgeDefault).into_owned()),
        RemoteBrowseRootKind::Desktop
        | RemoteBrowseRootKind::Downloads
        | RemoteBrowseRootKind::Documents
        | RemoteBrowseRootKind::Home
        | RemoteBrowseRootKind::Drive => None,
    }
}

fn localized_root_label(
    kind: RemoteBrowseRootKind,
    raw_label: &str,
    lang: ResolvedLanguage,
) -> String {
    match kind {
        RemoteBrowseRootKind::Transfers => t(lang, MsgKey::FilesRootTransfers).into_owned(),
        RemoteBrowseRootKind::Desktop => t(lang, MsgKey::FilesRootDesktop).into_owned(),
        RemoteBrowseRootKind::Downloads => t(lang, MsgKey::FilesRootDownloads).into_owned(),
        RemoteBrowseRootKind::Documents => t(lang, MsgKey::FilesRootDocuments).into_owned(),
        RemoteBrowseRootKind::Home => t(lang, MsgKey::FilesRootHome).into_owned(),
        RemoteBrowseRootKind::Drive => raw_label.to_string(),
    }
}

/// Renders the opt-in Remote File Browser modal when `wb.file_browser_open` is `true`.
pub fn render_file_browser_modal(
    wb: &VersyxDeskWorkbench,
    active_info: Option<&SessionInfo>,
    _window: &mut Window,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> Option<AnyElement> {
    if !wb.file_browser_open {
        return None;
    }

    let info = active_info?;
    if info.protocol != HostProtocol::Native {
        return None;
    }

    let lang = wb.resolved_language;
    let is_owner = !matches!(info.token_role, Some(role) if role != TokenRole::Owner);
    let can_browse =
        info.connected && info.file_browser_supported && is_owner && info.file_browser_allowed;
    let can_open_shell_here = can_browse
        && info.remote_shell_supported
        && info.remote_shell_allowed
        && wb.file_browser_current_path.is_some();

    let current_path = wb.file_browser_current_path.clone();
    let parent_path = wb.file_browser_parent_path.clone();
    let breadcrumbs = current_path
        .as_deref()
        .map(split_windows_breadcrumbs)
        .map(collapse_breadcrumbs)
        .unwrap_or_default();
    let filter_query = wb.file_browser_filter_input.read(cx).value().to_string();
    let filtered_entries = filter_and_sort_browse_entries(&wb.file_browser_entries, &filter_query);
    let total_entries = wb.file_browser_entries.len();
    let shown_entries = filtered_entries.len();
    let now = Instant::now();
    let active_xfer_count = wb
        .active_transfers
        .iter()
        .filter(|t| t.status.is_active() || t.status.is_paused())
        .count();

    let quick_places: Vec<_> = wb
        .file_browser_roots
        .iter()
        .filter(|r| r.kind != RemoteBrowseRootKind::Drive)
        .cloned()
        .collect();
    let drives: Vec<_> = wb
        .file_browser_roots
        .iter()
        .filter(|r| r.kind == RemoteBrowseRootKind::Drive)
        .cloned()
        .collect();

    Some(
        div()
            .id("file-browser-backdrop")
            .occlude()
            .cursor_default()
            .absolute()
            .inset_0()
            .bg(rgba(0x000000b8))
            .flex()
            .items_center()
            .justify_center()
            .p(px(20.))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.close_remote_file_browser(window, cx);
                    cx.stop_propagation();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, window, cx| {
                    this.close_remote_file_browser(window, cx);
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
                    .id("file-browser-card")
                    .w(px(880.))
                    .max_w_full()
                    .h(px(600.))
                    .max_h_full()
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
                    // ---------------- HEADER ----------------
                    .child(
                        div()
                            .flex_none()
                            .w_full()
                            .px(px(14.))
                            .py(px(10.))
                            .bg(theme::bg_topbar())
                            .border_b_1()
                            .border_color(theme::border_hairline())
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(10.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(
                                        Icon::new(VersyxIcon::Folder)
                                            .size(px(15.))
                                            .text_color(theme::text_white()),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(theme::TEXT_SM))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme::text_white())
                                            .child(t_fmt(
                                                lang,
                                                MsgKey::FilesTitle,
                                                &[("host", info.host_name.as_str())],
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .when(can_open_shell_here, |row| {
                                        let cwd_clone = current_path.clone();
                                        row.child(
                                            div()
                                                .id("fb-open-shell-here")
                                                .flex_none()
                                                .whitespace_nowrap()
                                                .h(px(26.))
                                                .px(px(8.))
                                                .rounded(px(theme::RADIUS_SM))
                                                .bg(theme::bg_card())
                                                .border_1()
                                                .border_color(theme::border_hairline())
                                                .flex()
                                                .items_center()
                                                .gap(px(5.))
                                                .text_size(px(theme::TEXT_XS))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(theme::text_primary())
                                                .cursor_pointer()
                                                .hover(|s| {
                                                    s.bg(theme::bg_hover())
                                                        .text_color(theme::text_white())
                                                })
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    let dir = cwd_clone.clone();
                                                    this.close_remote_file_browser(window, cx);
                                                    this.open_remote_shell_tab(
                                                        versyxdesk_core::desktop::native_proto::RemoteShellKind::PowerShell,
                                                        dir,
                                                        window,
                                                        cx,
                                                    );
                                                }))
                                                .child(
                                                    Icon::new(IconName::SquareTerminal)
                                                        .size(px(12.)),
                                                )
                                                .child(
                                                    t(lang, MsgKey::FilesOpenShellHere)
                                                        .into_owned(),
                                                ),
                                        )
                                    })
                                    .child(
                                        div()
                                            .id("fb-close")
                                            .flex_none()
                                            .size(px(26.))
                                            .rounded(px(theme::RADIUS_SM))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_color(theme::text_muted())
                                            .cursor_pointer()
                                            .hover(|s| {
                                                s.bg(theme::bg_hover())
                                                    .text_color(theme::text_white())
                                            })
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.close_remote_file_browser(window, cx);
                                            }))
                                            .child(Icon::new(IconName::Close).size(px(13.))),
                                    ),
                            ),
                    )
                    // ---------------- BODY ----------------
                    .child(if !info.connected {
                        render_fb_gate(
                            t(lang, MsgKey::CommonSessionDisconnected).into_owned(),
                            t(lang, MsgKey::FilesDisconnectedBody).into_owned(),
                            None,
                        )
                    } else if !info.file_browser_supported {
                        render_fb_gate(
                            t(lang, MsgKey::CommonHostUpgradeRequired).into_owned(),
                            t(lang, MsgKey::FilesUpgradeBody).into_owned(),
                            None,
                        )
                    } else if !is_owner {
                        render_fb_gate(
                            t(lang, MsgKey::CommonOwnerTokenRequired).into_owned(),
                            t(lang, MsgKey::FilesOwnerOnlyBody).into_owned(),
                            None,
                        )
                    } else if !info.file_browser_allowed {
                        render_fb_gate(
                            t(lang, MsgKey::FilesDisabledTitle).into_owned(),
                            t(lang, MsgKey::FilesDisabledBody).into_owned(),
                            wb.file_browser_error.clone(),
                        )
                    } else {
                        // Main split view: Left Roots Sidebar (scrollable) + Right Directory Pane
                        div()
                            .flex_1()
                            .min_h(px(0.))
                            .w_full()
                            .flex()
                            .flex_row()
                            .overflow_hidden()
                            // Left Sidebar: Quick Places & Drives (strict flex_col + overflow_hidden scroll wrapper)
                            .child(
                                div()
                                    .flex_none()
                                    .w(px(196.))
                                    .h_full()
                                    .bg(theme::bg_topbar())
                                    .border_r_1()
                                    .border_color(theme::border_subtle())
                                    .flex()
                                    .flex_col()
                                    .overflow_hidden()
                                    .relative()
                                    .child(
                                        div()
                                            .id("fb-roots-scroll")
                                            .size_full()
                                            .overflow_y_scroll()
                                            .track_scroll(&wb.file_browser_roots_scroll)
                                            .child(
                                                div()
                                                    .w_full()
                                                    .p(px(8.))
                                                    .flex()
                                                    .flex_col()
                                                    .gap(px(10.))
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .flex_col()
                                                            .gap(px(2.))
                                            .child(
                                                div()
                                                    .px(px(6.))
                                                    .py(px(3.))
                                                    .font_family(theme::MONO_FONT)
                                                    .text_size(px(10.))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(theme::text_dim())
                                                    .child(
                                                        t(lang, MsgKey::FilesQuickPlaces)
                                                            .into_owned(),
                                                    ),
                                            )
                                            .children(quick_places.into_iter().enumerate().map(
                                                |(ix, root)| {
                                                    let active = current_path
                                                        .as_deref()
                                                        .is_some_and(|p| {
                                                            p.eq_ignore_ascii_case(&root.path)
                                                        });
                                                    let target_path = root.path.clone();
                                                    let badge = root_kind_badge(root.kind, lang);
                                                    let display_label = localized_root_label(
                                                        root.kind,
                                                        &root.label,
                                                        lang,
                                                    );
                                                    div()
                                                        .id(("fb-quick", ix))
                                                        .w_full()
                                                        .px(px(8.))
                                                        .py(px(5.))
                                                        .rounded(px(theme::RADIUS_SM))
                                                        .bg(if active {
                                                            theme::bg_selected()
                                                        } else {
                                                            rgba(0x00000000).into()
                                                        })
                                                        .flex()
                                                        .items_center()
                                                        .justify_between()
                                                        .gap(px(6.))
                                                        .cursor_pointer()
                                                        .hover(|s| {
                                                            if active {
                                                                s
                                                            } else {
                                                                s.bg(theme::bg_hover())
                                                            }
                                                        })
                                                        .on_click(cx.listener(
                                                            move |this, _, window, cx| {
                                                                this.browse_remote_dir_async(
                                                                    target_path.clone(),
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
                                                                .gap(px(6.))
                                                                .child(
                                                                    Icon::new(VersyxIcon::Folder)
                                                                        .size(px(12.5))
                                                                        .text_color(if active {
                                                                            theme::text_white()
                                                                        } else {
                                                                            theme::text_muted()
                                                                        }),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .flex_1()
                                                                        .min_w_0()
                                                                        .truncate()
                                                                        .text_size(px(theme::TEXT_XS))
                                                                        .text_color(if active {
                                                                            theme::text_white()
                                                                        } else {
                                                                            theme::text_secondary()
                                                                        })
                                                                        .child(display_label),
                                                                ),
                                                        )
                                                        .when_some(badge, |r, badge_text| {
                                                            r.child(
                                                                div()
                                                                    .flex_none()
                                                                    .whitespace_nowrap()
                                                                    .font_family(theme::MONO_FONT)
                                                                    .text_size(px(9.))
                                                                    .text_color(theme::text_dim())
                                                                    .child(badge_text),
                                                            )
                                                        })
                                                },
                                            )),
                                    )
                                    .when(!drives.is_empty(), |col| {
                                        col.child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap(px(2.))
                                                .child(
                                                    div()
                                                        .px(px(6.))
                                                        .py(px(3.))
                                                        .font_family(theme::MONO_FONT)
                                                        .text_size(px(10.))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(theme::text_dim())
                                                        .child(
                                                            t(lang, MsgKey::FilesLocalDrives)
                                                                .into_owned(),
                                                        ),
                                                )
                                                .children(drives.into_iter().enumerate().map(
                                                    |(ix, root)| {
                                                        let active = current_path
                                                            .as_deref()
                                                            .is_some_and(|p| {
                                                                p.eq_ignore_ascii_case(&root.path)
                                                            });
                                                        let target_path = root.path.clone();
                                                        div()
                                                            .id(("fb-drive", ix))
                                                            .w_full()
                                                            .px(px(8.))
                                                            .py(px(5.))
                                                            .rounded(px(theme::RADIUS_SM))
                                                            .bg(if active {
                                                                theme::bg_selected()
                                                            } else {
                                                                rgba(0x00000000).into()
                                                            })
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(6.))
                                                            .cursor_pointer()
                                                            .hover(|s| {
                                                                if active {
                                                                    s
                                                                } else {
                                                                    s.bg(theme::bg_hover())
                                                                }
                                                            })
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    this.browse_remote_dir_async(
                                                                        target_path.clone(),
                                                                        window,
                                                                        cx,
                                                                    );
                                                                },
                                                            ))
                                                            .child(
                                                                div()
                                                                    .font_family(theme::MONO_FONT)
                                                                    .text_size(px(theme::TEXT_XS))
                                                                    .text_color(if active {
                                                                        theme::text_white()
                                                                    } else {
                                                                        theme::text_secondary()
                                                                    })
                                                                    .child(root.label),
                                                            )
                                                    },
                                                )),
                                        )
                                    }),
                                            ),
                                    )
                                    .vertical_scrollbar(&wb.file_browser_roots_scroll),
                            )
                            // Right Pane: Breadcrumbs + Toolbar + Directory Listing
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .min_h(px(0.))
                                    .flex()
                                    .flex_col()
                                    .overflow_hidden()
                                    // Breadcrumb & Navigation bar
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
                                            .gap(px(6.))
                                            .child({
                                                let has_parent = parent_path.is_some();
                                                let parent_clone = parent_path.clone();
                                                div()
                                                    .id("fb-up")
                                                    .flex_none()
                                                    .size(px(26.))
                                                    .rounded(px(theme::RADIUS_SM))
                                                    .bg(theme::bg_card())
                                                    .border_1()
                                                    .border_color(theme::border_subtle())
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .text_color(if has_parent {
                                                        theme::text_primary()
                                                    } else {
                                                        theme::text_dim()
                                                    })
                                                    .when(has_parent, |btn| {
                                                        btn.cursor_pointer()
                                                            .hover(|s| {
                                                                s.bg(theme::bg_hover())
                                                                    .text_color(theme::text_white())
                                                            })
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    if let Some(p) =
                                                                        parent_clone.clone()
                                                                    {
                                                                        this.browse_remote_dir_async(
                                                                            p, window, cx,
                                                                        );
                                                                    }
                                                                },
                                                            ))
                                                    })
                                                    .tooltip({
                                                        let parent_tip =
                                                            t(lang, MsgKey::FilesParentFolderTip)
                                                                .into_owned();
                                                        move |window, cx| {
                                                            Tooltip::new(parent_tip.clone())
                                                                .build(window, cx)
                                                        }
                                                    })
                                                    .child(
                                                        Icon::new(VersyxIcon::ArrowUp).size(px(12.)),
                                                    )
                                            })
                                            // Breadcrumb segments (collapses middle segments so deep current folders stay visible)
                                            .child({
                                                let tip_full_path = current_path.clone();
                                                div()
                                                    .id("fb-breadcrumb-bar")
                                                    .flex_1()
                                                    .min_w_0()
                                                    .h(px(26.))
                                                    .px(px(8.))
                                                    .rounded(px(theme::RADIUS_SM))
                                                    .bg(theme::bg_input())
                                                    .border_1()
                                                    .border_color(theme::border_subtle())
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(3.))
                                                    .overflow_hidden()
                                                    .when_some(tip_full_path, |bar, full| {
                                                        bar.tooltip(move |window, cx| {
                                                            Tooltip::new(SharedString::from(
                                                                full.clone(),
                                                            ))
                                                            .build(window, cx)
                                                        })
                                                    })
                                                    .children(breadcrumbs.into_iter().enumerate().map(
                                                        |(ix, item)| match item {
                                                            BreadcrumbItem::Ellipsis => div()
                                                                .flex_none()
                                                                .flex()
                                                                .items_center()
                                                                .gap(px(3.))
                                                                .child(
                                                                    div()
                                                                        .font_family(
                                                                            theme::MONO_FONT,
                                                                        )
                                                                        .text_size(px(
                                                                            theme::TEXT_2XS,
                                                                        ))
                                                                        .text_color(
                                                                            theme::text_dim(),
                                                                        )
                                                                        .child("›"),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .px(px(3.))
                                                                        .font_family(
                                                                            theme::MONO_FONT,
                                                                        )
                                                                        .text_size(px(
                                                                            theme::TEXT_2XS,
                                                                        ))
                                                                        .text_color(
                                                                            theme::text_muted(),
                                                                        )
                                                                        .child("…"),
                                                                )
                                                                .into_any_element(),
                                                            BreadcrumbItem::Segment {
                                                                label: seg_label,
                                                                full_path: full_p,
                                                            } => div()
                                                                .flex_none()
                                                                .flex()
                                                                .items_center()
                                                                .gap(px(3.))
                                                                .when(ix > 0, |r| {
                                                                    r.child(
                                                                        div()
                                                                            .font_family(
                                                                                theme::MONO_FONT,
                                                                            )
                                                                            .text_size(px(
                                                                                theme::TEXT_2XS,
                                                                            ))
                                                                            .text_color(
                                                                                theme::text_dim(),
                                                                            )
                                                                            .child("›"),
                                                                    )
                                                                })
                                                                .child(
                                                                    div()
                                                                        .id(("fb-crumb", ix))
                                                                        .px(px(4.))
                                                                        .py(px(1.))
                                                                        .rounded(px(
                                                                            theme::RADIUS_XS,
                                                                        ))
                                                                        .font_family(
                                                                            theme::MONO_FONT,
                                                                        )
                                                                        .text_size(px(
                                                                            theme::TEXT_2XS,
                                                                        ))
                                                                        .text_color(
                                                                            theme::text_primary(),
                                                                        )
                                                                        .cursor_pointer()
                                                                        .hover(|s| {
                                                                            s.bg(theme::bg_hover())
                                                                                .text_color(
                                                                                    theme::text_white(),
                                                                                )
                                                                        })
                                                                        .on_click(cx.listener(
                                                                            move |this,
                                                                                  _,
                                                                                  window,
                                                                                  cx| {
                                                                                this.browse_remote_dir_async(
                                                                                    full_p.clone(),
                                                                                    window,
                                                                                    cx,
                                                                                );
                                                                            },
                                                                        ))
                                                                        .child(seg_label),
                                                                )
                                                                .into_any_element(),
                                                        },
                                                    ))
                                            })
                                            .child(
                                                div()
                                                    .id("fb-refresh")
                                                    .flex_none()
                                                    .size(px(26.))
                                                    .rounded(px(theme::RADIUS_SM))
                                                    .bg(theme::bg_card())
                                                    .border_1()
                                                    .border_color(theme::border_subtle())
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .text_color(theme::text_secondary())
                                                    .cursor_pointer()
                                                    .hover(|s| {
                                                        s.bg(theme::bg_hover())
                                                            .text_color(theme::text_white())
                                                    })
                                                    .tooltip({
                                                        let refresh_tip =
                                                            t(lang, MsgKey::FilesRefreshFolderTip)
                                                                .into_owned();
                                                        move |window, cx| {
                                                            Tooltip::new(refresh_tip.clone())
                                                                .build(window, cx)
                                                        }
                                                    })
                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                        this.refresh_remote_file_browser(window, cx);
                                                    }))
                                                    .child(
                                                        Icon::new(if wb.file_browser_loading {
                                                            IconName::LoaderCircle
                                                        } else {
                                                            IconName::RefreshCw
                                                        })
                                                        .size(px(12.)),
                                                    ),
                                            ),
                                    )
                                    // Filter + Action toolbar
                                    .child(
                                        div()
                                            .flex_none()
                                            .w_full()
                                            .px(px(12.))
                                            .py(px(7.))
                                            .border_b_1()
                                            .border_color(theme::border_subtle())
                                            .flex()
                                            .flex_wrap()
                                            .items_center()
                                            .gap(px(6.))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w(px(140.))
                                                    .child(
                                                        <Input as gpui::Styled>::h(
                                                            Input::new(
                                                                &wb.file_browser_filter_input,
                                                            ),
                                                            px(26.),
                                                        )
                                                        .bg(theme::bg_input())
                                                        .text_size(px(theme::TEXT_XS))
                                                        .text_color(theme::text_primary()),
                                                    ),
                                            )
                                            .child({
                                                let has_dir = current_path.is_some();
                                                div()
                                                    .id("fb-new-folder-btn")
                                                    .flex_none()
                                                    .whitespace_nowrap()
                                                    .h(px(26.))
                                                    .px(px(8.))
                                                    .rounded(px(theme::RADIUS_SM))
                                                    .bg(if wb.file_browser_new_folder_open {
                                                        theme::bg_selected()
                                                    } else {
                                                        theme::bg_card()
                                                    })
                                                    .border_1()
                                                    .border_color(theme::border_subtle())
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(4.))
                                                    .text_size(px(theme::TEXT_2XS))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(if has_dir {
                                                        theme::text_primary()
                                                    } else {
                                                        theme::text_dim()
                                                    })
                                                    .when(has_dir, |btn| {
                                                        btn.cursor_pointer()
                                                            .hover(|s| s.bg(theme::bg_hover()))
                                                            .on_click(cx.listener(
                                                                |this, _, window, cx| {
                                                                    this.toggle_remote_new_folder_input(
                                                                        window, cx,
                                                                    );
                                                                },
                                                            ))
                                                    })
                                                    .child(
                                                        Icon::new(VersyxIcon::FolderPlus)
                                                            .size(px(12.)),
                                                    )
                                                    .child(
                                                        t(lang, MsgKey::FilesNewFolder)
                                                            .into_owned(),
                                                    )
                                            })
                                            .child({
                                                let has_dir =
                                                    current_path.is_some() && info.files_allowed;
                                                let dir_clone = current_path.clone();
                                                div()
                                                    .id("fb-upload-files")
                                                    .flex_none()
                                                    .whitespace_nowrap()
                                                    .h(px(26.))
                                                    .px(px(8.))
                                                    .rounded(px(theme::RADIUS_SM))
                                                    .bg(theme::bg_card())
                                                    .border_1()
                                                    .border_color(theme::border_subtle())
                                                    .flex()
                                                    .items_center()
                                                    .text_size(px(theme::TEXT_2XS))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(if has_dir {
                                                        theme::text_primary()
                                                    } else {
                                                        theme::text_dim()
                                                    })
                                                    .when(has_dir, |btn| {
                                                        btn.cursor_pointer()
                                                            .hover(|s| s.bg(theme::bg_hover()))
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    this.pick_and_upload_files_to_dir(
                                                                        dir_clone.clone(),
                                                                        cx,
                                                                    );
                                                                },
                                                            ))
                                                    })
                                                    .child(
                                                        t(lang, MsgKey::FilesUploadFiles)
                                                            .into_owned(),
                                                    )
                                            })
                                            .child({
                                                let has_dir = current_path.is_some()
                                                    && info.files_allowed
                                                    && info.file_transfer_v2_supported;
                                                let dir_clone = current_path.clone();
                                                div()
                                                    .id("fb-upload-folder")
                                                    .flex_none()
                                                    .whitespace_nowrap()
                                                    .h(px(26.))
                                                    .px(px(8.))
                                                    .rounded(px(theme::RADIUS_SM))
                                                    .bg(theme::btn_primary_bg())
                                                    .border_1()
                                                    .border_color(theme::btn_primary_border())
                                                    .flex()
                                                    .items_center()
                                                    .text_size(px(theme::TEXT_2XS))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(if has_dir {
                                                        theme::text_white()
                                                    } else {
                                                        theme::text_dim()
                                                    })
                                                    .when(has_dir, |btn| {
                                                        btn.cursor_pointer()
                                                            .hover(|s| {
                                                                s.bg(theme::btn_primary_hover())
                                                            })
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    this.pick_and_upload_folder_to_dir(
                                                                        dir_clone.clone(),
                                                                        cx,
                                                                    );
                                                                },
                                                            ))
                                                    })
                                                    .child(
                                                        t(lang, MsgKey::FilesUploadFolder)
                                                            .into_owned(),
                                                    )
                                            }),
                                    )
                                    // Inline New Folder composer
                                    .when(wb.file_browser_new_folder_open, |pane| {
                                        pane.child(
                                            div()
                                                .flex_none()
                                                .w_full()
                                                .px(px(12.))
                                                .py(px(6.))
                                                .bg(theme::bg_elevated())
                                                .border_b_1()
                                                .border_color(theme::border_subtle())
                                                .flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .child(
                                                            <Input as gpui::Styled>::h(
                                                                Input::new(
                                                                    &wb.file_browser_new_folder_input,
                                                                ),
                                                                px(26.),
                                                            )
                                                            .bg(theme::bg_input())
                                                            .text_size(px(theme::TEXT_XS))
                                                            .text_color(theme::text_primary()),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .id("fb-create-folder-confirm")
                                                        .flex_none()
                                                        .whitespace_nowrap()
                                                        .h(px(26.))
                                                        .px(px(10.))
                                                        .rounded(px(theme::RADIUS_SM))
                                                        .bg(theme::btn_primary_bg())
                                                        .border_1()
                                                        .border_color(theme::btn_primary_border())
                                                        .flex()
                                                        .items_center()
                                                        .text_size(px(theme::TEXT_2XS))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(theme::text_white())
                                                        .cursor_pointer()
                                                        .hover(|s| s.bg(theme::btn_primary_hover()))
                                                        .on_click(cx.listener(
                                                            |this, _, window, cx| {
                                                                this.submit_remote_create_dir(
                                                                    window, cx,
                                                                );
                                                            },
                                                        ))
                                                        .child(t(lang, MsgKey::CommonCreate).into_owned()),
                                                )
                                                .child(
                                                    div()
                                                        .id("fb-create-folder-cancel")
                                                        .flex_none()
                                                        .whitespace_nowrap()
                                                        .h(px(26.))
                                                        .px(px(8.))
                                                        .rounded(px(theme::RADIUS_SM))
                                                        .flex()
                                                        .items_center()
                                                        .text_size(px(theme::TEXT_2XS))
                                                        .text_color(theme::text_muted())
                                                        .cursor_pointer()
                                                        .hover(|s| {
                                                            s.bg(theme::bg_hover())
                                                                .text_color(theme::text_white())
                                                        })
                                                        .on_click(cx.listener(
                                                            |this, _, window, cx| {
                                                                this.file_browser_new_folder_open =
                                                                    false;
                                                                this.file_browser_new_folder_input
                                                                    .update(cx, |inp, cx| {
                                                                        inp.set_value(
                                                                            "", window, cx,
                                                                        );
                                                                    });
                                                                cx.notify();
                                                            },
                                                        ))
                                                        .child(t(lang, MsgKey::CommonCancel).into_owned()),
                                                ),
                                        )
                                    })
                                    // Error banner
                                    .when_some(wb.file_browser_error.clone(), |pane, err| {
                                        pane.child(
                                            div()
                                                .flex_none()
                                                .w_full()
                                                .px(px(12.))
                                                .py(px(6.))
                                                .bg(theme::amber_bg_dark())
                                                .border_b_1()
                                                .border_color(theme::amber_border())
                                                .font_family(theme::MONO_FONT)
                                                .text_size(px(theme::TEXT_2XS))
                                                .text_color(theme::amber_200())
                                                .child(err),
                                        )
                                    })
                                    // Scrollable Directory Entries (strict GPUI/Taffy flex_col + overflow_hidden wrapper)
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
                                                    .id("fb-entries-scroll")
                                                    .size_full()
                                                    .overflow_y_scroll()
                                                    .track_scroll(&wb.file_browser_scroll)
                                                    .child(if wb.file_browser_loading
                                                        && filtered_entries.is_empty()
                                                    {
                                                        div()
                                                            .w_full()
                                                            .py(px(48.))
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .gap(px(8.))
                                                            .child(
                                                                Icon::new(IconName::LoaderCircle)
                                                                    .size(px(15.))
                                                                    .text_color(theme::text_muted()),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(px(theme::TEXT_XS))
                                                                    .text_color(theme::text_muted())
                                                                    .child(
                                                                        t(
                                                                            lang,
                                                                            MsgKey::FilesLoadingDir,
                                                                        )
                                                                        .into_owned(),
                                                                    ),
                                                            )
                                                            .into_any_element()
                                                    } else if filtered_entries.is_empty() {
                                                        div()
                                                            .w_full()
                                                            .py(px(48.))
                                                            .flex()
                                                            .flex_col()
                                                            .items_center()
                                                            .gap(px(4.))
                                                            .child(
                                                                div()
                                                                    .text_size(px(theme::TEXT_SM))
                                                                    .text_color(
                                                                        theme::text_secondary(),
                                                                    )
                                                                    .child(
                                                                        t(
                                                                            lang,
                                                                            if filter_query
                                                                                .trim()
                                                                                .is_empty()
                                                                            {
                                                                                MsgKey::FilesEmptyFolder
                                                                            } else {
                                                                                MsgKey::FilesNoMatches
                                                                            },
                                                                        )
                                                                        .into_owned(),
                                                                    ),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(px(theme::TEXT_2XS))
                                                                    .text_color(theme::text_dim())
                                                                    .child(
                                                                        t(
                                                                            lang,
                                                                            MsgKey::FilesEmptyHint,
                                                                        )
                                                                        .into_owned(),
                                                                    ),
                                                            )
                                                            .into_any_element()
                                                    } else {
                                                        div()
                                                            .w_full()
                                                            .p(px(6.))
                                                            .flex()
                                                            .flex_col()
                                                            .gap(px(2.))
                                                            .children(
                                                                filtered_entries
                                                                    .into_iter()
                                                                    .enumerate()
                                                                    .map(|(ix, entry)| {
                                                                        render_browse_entry_row(
                                                                            wb,
                                                                            ix,
                                                                            entry,
                                                                            current_path.as_deref(),
                                                                            info.files_allowed
                                                                                && info.file_transfer_v2_supported,
                                                                            now,
                                                                            cx,
                                                                        )
                                                                    }),
                                                            )
                                                            .into_any_element()
                                                    }),
                                            )
                                            .vertical_scrollbar(&wb.file_browser_scroll),
                                    ),
                            )
                            .into_any_element()
                    })
                    // ---------------- FOOTER ----------------
                    .child(
                        div()
                            .flex_none()
                            .w_full()
                            .px(px(14.))
                            .py(px(7.))
                            .bg(theme::bg_topbar())
                            .border_t_1()
                            .border_color(theme::border_subtle())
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
                                    .child(if let Some(ref op) = wb.file_browser_busy_op {
                                        op.clone()
                                    } else if can_browse {
                                        if shown_entries == total_entries {
                                            t_plural(
                                                lang,
                                                if wb.file_browser_truncated {
                                                    MsgKey::FilesFooterItemsTrunc
                                                } else {
                                                    MsgKey::FilesFooterItems
                                                },
                                                total_entries as u64,
                                                &[],
                                            )
                                        } else {
                                            let shown_str =
                                                format_integer(lang.locale, shown_entries as u64);
                                            t_plural(
                                                lang,
                                                if wb.file_browser_truncated {
                                                    MsgKey::FilesFooterFilteredTrunc
                                                } else {
                                                    MsgKey::FilesFooterFiltered
                                                },
                                                total_entries as u64,
                                                &[("shown", shown_str.as_str())],
                                            )
                                        }
                                    } else {
                                        t(lang, MsgKey::FilesFooterScope).into_owned()
                                    }),
                            )
                            .when(active_xfer_count > 0, |bar| {
                                bar.child(
                                    div()
                                        .id("fb-view-transfers")
                                        .flex_none()
                                        .whitespace_nowrap()
                                        .px(px(8.))
                                        .py(px(2.))
                                        .rounded(px(theme::RADIUS_XS))
                                        .bg(theme::sky_bg())
                                        .border_1()
                                        .border_color(theme::sky_border())
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(theme::TEXT_2XS))
                                        .text_color(theme::sky_200())
                                        .cursor_pointer()
                                        .hover(|s| s.bg(theme::sky_bg_hover()))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.close_remote_file_browser(window, cx);
                                            this.show_sidebar = true;
                                            this.sidebar_tab = theme::SidebarTab::Controls;
                                            cx.notify();
                                        }))
                                        .child(t_plural(
                                            lang,
                                            MsgKey::FilesActiveTransfers,
                                            active_xfer_count as u64,
                                            &[],
                                        )),
                                )
                            }),
                    ),
            )
            .into_any_element(),
    )
}

fn render_browse_entry_row(
    wb: &VersyxDeskWorkbench,
    ix: usize,
    entry: RemoteBrowseEntry,
    current_path: Option<&str>,
    files_allowed: bool,
    now: Instant,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> AnyElement {
    let lang = wb.resolved_language;
    let is_renaming = wb.file_browser_renaming_entry.as_deref() == Some(entry.name.as_str());
    let is_delete_armed = wb
        .file_browser_pending_delete
        .as_ref()
        .is_some_and(|(name, exp)| name == &entry.name && now < *exp);
    let can_act = !entry.is_reparse && current_path.is_some();
    let entry_name = entry.name.clone();
    let full_child_path = current_path.map(|p| join_windows_child_path(p, &entry.name));
    let dir_for_pull = current_path.map(str::to_string);

    if is_renaming {
        return div()
            .id(("fb-row-rename", ix))
            .w_full()
            .px(px(8.))
            .py(px(5.))
            .rounded(px(theme::RADIUS_SM))
            .bg(theme::bg_elevated())
            .border_1()
            .border_color(theme::border_strong())
            .flex()
            .items_center()
            .gap(px(6.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        <Input as gpui::Styled>::h(
                            Input::new(&wb.file_browser_rename_input),
                            px(24.),
                        )
                        .bg(theme::bg_input())
                        .text_size(px(theme::TEXT_XS))
                        .text_color(theme::text_primary()),
                    ),
            )
            .child(
                div()
                    .id(("fb-rename-save", ix))
                    .flex_none()
                    .whitespace_nowrap()
                    .px(px(8.))
                    .py(px(3.))
                    .rounded(px(theme::RADIUS_XS))
                    .bg(theme::btn_primary_bg())
                    .text_size(px(theme::TEXT_2XS))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::text_white())
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::btn_primary_hover()))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.submit_remote_rename_entry(window, cx);
                    }))
                    .child(t(lang, MsgKey::CommonSave).into_owned()),
            )
            .child(
                div()
                    .id(("fb-rename-cancel", ix))
                    .flex_none()
                    .whitespace_nowrap()
                    .px(px(6.))
                    .py(px(3.))
                    .rounded(px(theme::RADIUS_XS))
                    .text_size(px(theme::TEXT_2XS))
                    .text_color(theme::text_muted())
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_white()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.file_browser_renaming_entry = None;
                        cx.notify();
                    }))
                    .child(t(lang, MsgKey::CommonCancel).into_owned()),
            )
            .into_any_element();
    }

    let open_path = (entry.is_dir && can_act).then(|| full_child_path.clone()).flatten();

    div()
        .id(("fb-entry", ix))
        .w_full()
        .px(px(8.))
        .py(px(5.))
        .rounded(px(theme::RADIUS_SM))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.))
        .hover(|s| s.bg(theme::bg_hover()))
        // Left: Icon + Name + Reparse badge
        .child(
            div()
                .id(("fb-open", ix))
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(7.))
                .when_some(open_path, |r, target| {
                    r.cursor_pointer().on_click(cx.listener(move |this, _, window, cx| {
                        this.browse_remote_dir_async(target.clone(), window, cx);
                    }))
                })
                .child(if entry.is_dir {
                    Icon::new(VersyxIcon::Folder)
                        .size(px(13.))
                        .text_color(if entry.is_reparse {
                            theme::amber_300()
                        } else {
                            theme::text_white()
                        })
                        .into_any_element()
                } else {
                    Icon::new(IconName::File)
                        .size(px(13.))
                        .text_color(if entry.is_reparse {
                            theme::amber_300()
                        } else {
                            theme::text_muted()
                        })
                        .into_any_element()
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_family(theme::MONO_FONT)
                        .text_size(px(theme::TEXT_XS))
                        .font_weight(if entry.is_dir {
                            FontWeight::MEDIUM
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(if entry.is_reparse {
                            theme::text_muted()
                        } else if entry.is_dir {
                            theme::text_white()
                        } else {
                            theme::text_primary()
                        })
                        .child(entry_name.clone()),
                )
                .when(entry.is_reparse, |r| {
                    r.child(
                        div()
                            .flex_none()
                            .px(px(4.))
                            .py(px(1.))
                            .rounded(px(theme::RADIUS_XS))
                            .bg(theme::amber_bg())
                            .border_1()
                            .border_color(theme::amber_border())
                            .font_family(theme::MONO_FONT)
                            .text_size(px(9.))
                            .text_color(theme::amber_200())
                            .child(t(lang, MsgKey::FilesBadgeLink).into_owned()),
                    )
                }),
        )
        // Middle: Size + Modified
        .child(
            div()
                .flex_none()
                .w(px(224.))
                .flex()
                .items_center()
                .justify_end()
                .gap(px(10.))
                .child(
                    div()
                        .w(px(74.))
                        .truncate()
                        .text_right()
                        .font_family(theme::MONO_FONT)
                        .text_size(px(theme::TEXT_2XS))
                        .text_color(theme::text_dim())
                        .child(if entry.is_dir {
                            t(lang, MsgKey::FilesFolderType).into_owned()
                        } else {
                            format_browse_bytes_for_locale(entry.size, lang)
                        }),
                )
                .child(
                    div()
                        .w(px(140.))
                        .truncate()
                        .text_right()
                        .font_family(theme::MONO_FONT)
                        .text_size(px(theme::TEXT_2XS))
                        .text_color(theme::text_dim())
                        .child(format_browse_modified_ms_for_locale(
                            entry.modified_ms,
                            lang,
                        )),
                ),
        )
        // Right: Pull / Rename / Delete
        .child(
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(4.))
                .when(can_act && files_allowed, |row| {
                    let pull_name = entry_name.clone();
                    let pull_dir = dir_for_pull.clone();
                    let is_dir = entry.is_dir;
                    row.child(
                        div()
                            .id(("fb-pull", ix))
                            .whitespace_nowrap()
                            .px(px(6.))
                            .py(px(2.))
                            .rounded(px(theme::RADIUS_XS))
                            .bg(theme::btn_elevated_bg())
                            .text_size(px(theme::TEXT_2XS))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::text_white())
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::btn_elevated_hover()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if is_dir {
                                    this.pull_remote_folder(
                                        pull_dir.clone(),
                                        pull_name.clone(),
                                        cx,
                                    );
                                } else {
                                    this.pull_remote_file_from_dir(
                                        pull_name.clone(),
                                        pull_dir.clone(),
                                        cx,
                                    );
                                }
                            }))
                            .child(
                                t(
                                    lang,
                                    if is_dir {
                                        MsgKey::FilesPullDir
                                    } else {
                                        MsgKey::FilesPull
                                    },
                                )
                                .into_owned(),
                            ),
                    )
                })
                .when(can_act, |row| {
                    let rename_name = entry_name.clone();
                    let delete_name = entry_name.clone();
                    row.child(
                        div()
                            .id(("fb-rename", ix))
                            .whitespace_nowrap()
                            .px(px(6.))
                            .py(px(2.))
                            .rounded(px(theme::RADIUS_XS))
                            .text_size(px(theme::TEXT_2XS))
                            .text_color(theme::text_secondary())
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::bg_white_06()).text_color(theme::text_white()))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.start_remote_rename_entry(rename_name.clone(), window, cx);
                            }))
                            .child(t(lang, MsgKey::CommonRename).into_owned()),
                    )
                    .child(
                        div()
                            .id(("fb-delete", ix))
                            .whitespace_nowrap()
                            .px(px(6.))
                            .py(px(2.))
                            .rounded(px(theme::RADIUS_XS))
                            .bg(if is_delete_armed {
                                theme::rose_bg()
                            } else {
                                rgba(0x00000000).into()
                            })
                            .border_1()
                            .border_color(if is_delete_armed {
                                theme::rose_border()
                            } else {
                                rgba(0x00000000).into()
                            })
                            .text_size(px(theme::TEXT_2XS))
                            .font_weight(if is_delete_armed {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(if is_delete_armed {
                                theme::rose_200()
                            } else {
                                theme::text_muted()
                            })
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::rose_bg()).text_color(theme::rose_200()))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.arm_or_delete_remote_entry(delete_name.clone(), window, cx);
                            }))
                            .child(
                                t(
                                    lang,
                                    if is_delete_armed {
                                        MsgKey::CommonConfirmQuestion
                                    } else {
                                        MsgKey::CommonDelete
                                    },
                                )
                                .into_owned(),
                            ),
                    )
                }),
        )
        .into_any_element()
}

fn render_fb_gate(
    title: String,
    body: String,
    error_banner: Option<String>,
) -> AnyElement {
    div()
        .flex_1()
        .min_h(px(0.))
        .w_full()
        .p(px(32.))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(10.))
        .child(
            Icon::new(VersyxIcon::Folder)
                .size(px(26.))
                .text_color(theme::text_muted()),
        )
        .child(
            div()
                .text_size(px(theme::TEXT_BASE))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme::text_white())
                .child(title),
        )
        .child(
            div()
                .max_w(px(480.))
                .text_center()
                .text_size(px(theme::TEXT_XS))
                .text_color(theme::text_muted())
                .child(body),
        )
        .when_some(error_banner, |col, err| {
            col.child(
                div()
                    .max_w(px(480.))
                    .px(px(10.))
                    .py(px(5.))
                    .rounded(px(theme::RADIUS_SM))
                    .bg(theme::amber_bg_dark())
                    .border_1()
                    .border_color(theme::amber_border())
                    .font_family(theme::MONO_FONT)
                    .text_size(px(theme::TEXT_2XS))
                    .text_color(theme::amber_200())
                    .child(err),
            )
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_windows_breadcrumbs_handles_drive_roots_and_nested_paths() {
        assert_eq!(
            split_windows_breadcrumbs("C:\\"),
            vec![("C:\\".to_string(), "C:\\".to_string())]
        );
        assert_eq!(
            split_windows_breadcrumbs("c:/Users/Alice/Desktop/"),
            vec![
                ("C:\\".to_string(), "C:\\".to_string()),
                ("Users".to_string(), "C:\\Users".to_string()),
                ("Alice".to_string(), "C:\\Users\\Alice".to_string()),
                ("Desktop".to_string(), "C:\\Users\\Alice\\Desktop".to_string()),
            ]
        );
        assert!(split_windows_breadcrumbs("   ").is_empty());

        let deep = split_windows_breadcrumbs("C:\\Users\\Alice\\Projects\\Versyx\\Logs\\2026");
        let collapsed = collapse_breadcrumbs(deep);
        assert_eq!(collapsed.len(), 5);
        assert_eq!(
            collapsed[0],
            BreadcrumbItem::Segment {
                label: "C:\\".to_string(),
                full_path: "C:\\".to_string()
            }
        );
        assert_eq!(collapsed[1], BreadcrumbItem::Ellipsis);
        assert_eq!(
            collapsed[4],
            BreadcrumbItem::Segment {
                label: "2026".to_string(),
                full_path: "C:\\Users\\Alice\\Projects\\Versyx\\Logs\\2026".to_string()
            }
        );
    }

    #[test]
    fn join_windows_child_path_avoids_double_separators() {
        assert_eq!(join_windows_child_path("C:\\", "Temp"), "C:\\Temp");
        assert_eq!(join_windows_child_path("C:\\Users\\", "Alice"), "C:\\Users\\Alice");
        assert_eq!(join_windows_child_path("C:\\Users", "notes.txt"), "C:\\Users\\notes.txt");
    }

    #[test]
    fn filter_and_sort_browse_entries_orders_folders_first_case_insensitively() {
        let mk = |name: &str, is_dir: bool| RemoteBrowseEntry {
            name: name.to_string(),
            is_dir,
            size: 0,
            modified_ms: 0,
            readonly: false,
            is_reparse: false,
        };
        let entries = vec![
            mk("zeta.txt", false),
            mk("Alpha.txt", false),
            mk("logs", true),
            mk("Assets", true),
        ];

        let all = filter_and_sort_browse_entries(&entries, "");
        let names: Vec<_> = all.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, vec!["Assets", "logs", "Alpha.txt", "zeta.txt"]);

        let filtered = filter_and_sort_browse_entries(&entries, "AL");
        let f_names: Vec<_> = filtered.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(f_names, vec!["Alpha.txt"]);
    }

    #[test]
    fn localized_browse_formatters_and_root_labels_respect_locale_and_pseudo() {
        use versyxdesk_core::i18n::Locale;

        let en = ResolvedLanguage::ENGLISH;
        let de = ResolvedLanguage::new(Locale::De);
        let pseudo = ResolvedLanguage::pseudo();

        assert_eq!(format_browse_bytes_for_locale(512, en), "512 B");
        assert_eq!(format_browse_bytes_for_locale(1_536, en), "1.5 KB");
        assert_eq!(format_browse_bytes_for_locale(1_536, de), "1,5 KB");
        assert_eq!(format_browse_bytes_for_locale(2_621_440, de), "2,5 MB");
        assert_eq!(format_browse_bytes_for_locale(1_610_612_736, en), "1.50 GB");
        assert_eq!(format_browse_bytes_for_locale(1_610_612_736, de), "1,50 GB");

        assert_eq!(format_browse_modified_ms_for_locale(0, en), "—");
        let ts_ms = 1_766_925_240_000_i64; // 2025-12-28T12:34:00Z
        let en_ts = format_browse_modified_ms_for_locale(ts_ms, en);
        let de_ts = format_browse_modified_ms_for_locale(ts_ms, de);
        assert!(en_ts.contains("AM") || en_ts.contains("PM"));
        assert!(de_ts.contains('.'));

        assert_eq!(
            localized_root_label(RemoteBrowseRootKind::Desktop, "Desktop", en),
            "Desktop"
        );
        assert!(
            localized_root_label(RemoteBrowseRootKind::Downloads, "Downloads", pseudo)
                .starts_with('[')
        );
        assert_eq!(
            localized_root_label(RemoteBrowseRootKind::Drive, "C:\\", pseudo),
            "C:\\"
        );
    }
}
