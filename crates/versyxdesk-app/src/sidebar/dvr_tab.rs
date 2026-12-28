use crate::assets::VersyxIcon;
use crate::state::{VersyxDeskWorkbench, ViewportDrawTarget};
use crate::theme;
use versyxdesk_core::i18n::{self, MsgKey, ResolvedLanguage};
use versyxdesk_core::types::{
    ActionSource, DvrExportFormat, SessionInfo, TimelineActionHighlight,
};
use gpui::{
    AnyElement, Context, Corners, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window, canvas, div,
    prelude::FluentBuilder as _, px, rgba,
};
use gpui_component::Disableable as _;
use gpui_component::Sizable as _;
use gpui_component::checkbox::Checkbox;
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::tooltip::Tooltip;
use gpui_component::{Icon, IconName};

const DVR_EXPORT_FORMATS: [(DvrExportFormat, &str); 4] = [
    (DvrExportFormat::Webp, "WebP"),
    (DvrExportFormat::Gif, "GIF"),
    (DvrExportFormat::Mp4, "MP4"),
    (DvrExportFormat::Markdown, "Markdown"),
];

const DVR_EXPORT_PACES: [u32; 3] = [500, 850, 1200];

const DVR_EXPORT_RESOLUTIONS: [(u32, &str, MsgKey); 3] = [
    (640, "640w", MsgKey::SidebarDvrResCompactTip),
    (1280, "1280w", MsgKey::SidebarDvrResHdTip),
    (1920, "1920w", MsgKey::SidebarDvrResFhdTip),
];

fn format_pace_seconds(delay_ms: u32, lang: ResolvedLanguage) -> String {
    if delay_ms.is_multiple_of(1000) {
        return i18n::format_integer(lang.locale, (delay_ms / 1000) as u64);
    }
    let formatted = i18n::format_decimal(lang.locale, delay_ms as f64 / 1000.0, 2);
    formatted
        .trim_end_matches('0')
        .trim_end_matches(['.', ','])
        .to_string()
}

fn format_action_source_label(source: ActionSource, lang: ResolvedLanguage) -> String {
    match source {
        ActionSource::Human => i18n::t(lang, MsgKey::CoreDvrSourceHuman).into_owned(),
        ActionSource::Agent => i18n::t(lang, MsgKey::CoreDvrSourceAgent).into_owned(),
        ActionSource::Api => "API".to_string(),
        ActionSource::Mcp => "MCP".to_string(),
    }
}

/// Formats a DVR frame's recorded click/drag/scroll highlight as a compact mono coordinate badge.
pub fn format_highlight_badge_localized(
    hl: &TimelineActionHighlight,
    lang: ResolvedLanguage,
) -> String {
    let x = hl.x.to_string();
    let y = hl.y.to_string();
    if let (Some(fx), Some(fy)) = (hl.from_x, hl.from_y) {
        let fx_s = fx.to_string();
        let fy_s = fy.to_string();
        return i18n::t_fmt(
            lang,
            MsgKey::SidebarDvrHlDrag,
            &[("fx", &fx_s), ("fy", &fy_s), ("x", &x), ("y", &y)],
        );
    }
    let key = match hl.kind.as_str() {
        "right_click" => MsgKey::SidebarDvrHlRight,
        "double_click" => MsgKey::SidebarDvrHlDouble,
        "scroll" => MsgKey::SidebarDvrHlScroll,
        _ => MsgKey::SidebarDvrHlClick,
    };
    i18n::t_fmt(lang, key, &[("x", &x), ("y", &y)])
}

#[cfg(test)]
pub fn format_highlight_badge(hl: &TimelineActionHighlight) -> String {
    format_highlight_badge_localized(hl, ResolvedLanguage::ENGLISH)
}

/// Returns the primary Export Replay button label for the active format & busy state.
pub fn format_export_cta_label_localized(
    format: DvrExportFormat,
    exporting: bool,
    lang: ResolvedLanguage,
) -> String {
    let key = if exporting {
        MsgKey::SidebarDvrExportBusy
    } else {
        match format {
            DvrExportFormat::Webp => MsgKey::SidebarDvrExportWebp,
            DvrExportFormat::Gif => MsgKey::SidebarDvrExportGif,
            DvrExportFormat::Mp4 => MsgKey::SidebarDvrExportMp4,
            DvrExportFormat::Markdown => MsgKey::SidebarDvrExportMd,
        }
    };
    i18n::t(lang, key).into_owned()
}

#[cfg(test)]
pub fn format_export_cta_label(format: DvrExportFormat, exporting: bool) -> String {
    format_export_cta_label_localized(format, exporting, ResolvedLanguage::ENGLISH)
}

/// Formats the compact subline describing what the export action will produce.
pub fn format_export_summary_localized(
    format: DvrExportFormat,
    delay_ms: u32,
    max_width: u32,
    crop_region_name: Option<&str>,
    include_md: bool,
    redact_text: bool,
    lang: ResolvedLanguage,
) -> String {
    if format == DvrExportFormat::Markdown {
        return i18n::t(
            lang,
            if redact_text {
                MsgKey::SidebarDvrSummaryMdRedacted
            } else {
                MsgKey::SidebarDvrSummaryMdFull
            },
        )
        .into_owned();
    }

    let pace = format_pace_seconds(delay_ms, lang);
    let max_width_str = max_width.to_string();
    let base_key = match format {
        DvrExportFormat::Webp => MsgKey::SidebarDvrSummaryWebp,
        DvrExportFormat::Gif => MsgKey::SidebarDvrSummaryGif,
        DvrExportFormat::Mp4 => MsgKey::SidebarDvrSummaryMp4,
        DvrExportFormat::Markdown => unreachable!(),
    };
    let mut parts = vec![i18n::t_fmt(
        lang,
        base_key,
        &[("pace", &pace), ("max_width", &max_width_str)],
    )];
    if let Some(name) = crop_region_name.map(str::trim).filter(|s| !s.is_empty()) {
        parts.push(i18n::t_fmt(lang, MsgKey::SidebarDvrSummaryCrop, &[("name", name)]));
    }
    if include_md && format.is_animated() {
        parts.push(i18n::t(lang, MsgKey::SidebarDvrSummarySidecar).into_owned());
    }
    if redact_text {
        parts.push(i18n::t(lang, MsgKey::SidebarDvrSummaryRedacted).into_owned());
    }
    parts.join(" · ")
}

#[cfg(test)]
pub fn format_export_summary(
    format: DvrExportFormat,
    delay_ms: u32,
    max_width: u32,
    crop_region_name: Option<&str>,
    include_md: bool,
    redact_text: bool,
) -> String {
    format_export_summary_localized(
        format,
        delay_ms,
        max_width,
        crop_region_name,
        include_md,
        redact_text,
        ResolvedLanguage::ENGLISH,
    )
}

pub fn render_dvr_tab(
    wb: &VersyxDeskWorkbench,
    active_info: Option<&SessionInfo>,
    _window: &mut Window,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement {
    let lang = wb.resolved_language;
    let total = wb.timeline_frames.len();
    let sel_idx = wb
        .dvr_selected_index
        .filter(|&i| i < total)
        .or_else(|| total.checked_sub(1));
    let active_frame = sel_idx.and_then(|i| wb.timeline_frames.get(i));
    let session_connected = active_info.is_some_and(|s| s.connected);
    let can_snap = session_connected && !wb.dvr_capturing_snapshot;
    let can_toggle_export = total > 0 || wb.dvr_export_panel_open;
    let snap_tooltip = i18n::t(
        lang,
        if wb.dvr_capturing_snapshot {
            MsgKey::SidebarDvrSnapBusyTip
        } else if !session_connected {
            MsgKey::SidebarDvrSnapConnectTip
        } else {
            MsgKey::SidebarDvrSnapReadyTip
        },
    )
    .into_owned();
    let export_tooltip = i18n::t(
        lang,
        if wb.dvr_exporting {
            MsgKey::SidebarDvrExportBusyTip
        } else if !can_toggle_export {
            MsgKey::SidebarDvrExportEmptyTip
        } else {
            MsgKey::SidebarDvrExportReadyTip
        },
    )
    .into_owned();
    let total_str = i18n::format_integer(lang.locale, total as u64);
    let max_str = i18n::format_integer(lang.locale, 120);
    let checkpoints_label = i18n::t_fmt(
        lang,
        MsgKey::SidebarDvrCheckpoints,
        &[("total", &total_str), ("max", &max_str)],
    );

    div()
        .relative()
        .size_full()
        .flex()
        .flex_col()
        .overflow_hidden()
        // Header bar
        .child(
            div()
                .flex_none()
                .px(px(12.))
                .py(px(10.))
                .border_b_1()
                .border_color(theme::border_hairline())
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(100.))
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    Icon::new(IconName::GalleryVerticalEnd)
                                        .size(px(14.))
                                        .flex_none()
                                        .text_color(theme::text_primary()),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(theme::TEXT_SM))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(theme::text_white())
                                        .child(i18n::t(lang, MsgKey::SidebarDvrTitle)),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .truncate()
                                .text_size(px(theme::TEXT_XS))
                                .text_color(theme::text_muted())
                                .child(checkpoints_label),
                        ),
                )
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(4.))
                        .child(
                            div()
                                .id("dvr-snap")
                                .flex_none()
                                .whitespace_nowrap()
                                .px(px(7.))
                                .py(px(3.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(if can_snap {
                                    theme::bg_pill()
                                } else {
                                    rgba(0x00000000).into()
                                })
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(if can_snap {
                                    theme::text_primary()
                                } else {
                                    theme::text_dim()
                                })
                                .when(can_snap, |btn| {
                                    btn.cursor_pointer().hover(|s| {
                                        s.bg(theme::bg_pill_hover())
                                            .text_color(theme::text_white())
                                    })
                                })
                                .tooltip(move |window, cx| {
                                    Tooltip::new(snap_tooltip.clone()).build(window, cx)
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if can_snap {
                                        this.capture_manual_dvr_snapshot(cx);
                                    }
                                }))
                                .child(
                                    Icon::new(if wb.dvr_capturing_snapshot {
                                        IconName::LoaderCircle
                                    } else {
                                        IconName::Plus
                                    })
                                    .size(px(11.))
                                    .text_color(if can_snap {
                                        theme::text_secondary()
                                    } else {
                                        theme::text_dim()
                                    }),
                                )
                                .child(i18n::t(lang, MsgKey::SidebarDvrSnapBtn)),
                        )
                        .child(
                            div()
                                .id("dvr-export-toggle")
                                .flex_none()
                                .whitespace_nowrap()
                                .px(px(7.))
                                .py(px(3.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(if wb.dvr_export_panel_open || wb.dvr_exporting {
                                    theme::bg_selected()
                                } else if can_toggle_export {
                                    theme::bg_pill()
                                } else {
                                    rgba(0x00000000).into()
                                })
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(if wb.dvr_export_panel_open || wb.dvr_exporting {
                                    theme::text_white()
                                } else if can_toggle_export {
                                    theme::text_primary()
                                } else {
                                    theme::text_dim()
                                })
                                .when(can_toggle_export, |btn| {
                                    btn.cursor_pointer().hover(|s| {
                                        if wb.dvr_export_panel_open || wb.dvr_exporting {
                                            s
                                        } else {
                                            s.bg(theme::bg_pill_hover())
                                                .text_color(theme::text_white())
                                        }
                                    })
                                })
                                .tooltip(move |window, cx| {
                                    Tooltip::new(export_tooltip.clone()).build(window, cx)
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if can_toggle_export {
                                        this.toggle_dvr_export_panel(cx);
                                    }
                                }))
                                .child(if wb.dvr_exporting {
                                    Icon::new(IconName::LoaderCircle)
                                        .size(px(11.))
                                        .text_color(theme::text_white())
                                        .into_any_element()
                                } else {
                                    Icon::new(VersyxIcon::Download)
                                        .size(px(11.))
                                        .text_color(if wb.dvr_export_panel_open {
                                            theme::text_white()
                                        } else if can_toggle_export {
                                            theme::text_secondary()
                                        } else {
                                            theme::text_dim()
                                        })
                                        .into_any_element()
                                })
                                .child(i18n::t(lang, MsgKey::SidebarDvrExportBtn)),
                        )
                        .when(total > 0, |hdr| {
                            hdr.child(
                                div()
                                    .id("dvr-clear")
                                    .flex_none()
                                    .whitespace_nowrap()
                                    .px(px(6.))
                                    .py(px(3.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .text_size(px(theme::TEXT_XS))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::rose_300())
                                    .cursor_pointer()
                                    .hover(|s| {
                                        s.bg(theme::rose_bg()).text_color(theme::rose_200())
                                    })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        if let Some(ref s) = this.active_session {
                                            s.clear_timeline();
                                            this.dvr_selected_index = None;
                                            this.dvr_playing = false;
                                            this.dvr_zoom_open = false;
                                            this.dvr_export_panel_open = false;
                                            this.dvr_preview_id = None;
                                            this.dvr_preview_loading_id = None;
                                            this.pending_dvr_preview = None;
                                            if let Some(prev) = this.dvr_preview_image.take() {
                                                let _ = window.drop_image(prev);
                                            }
                                            this.refresh_all_snapshots(cx);
                                        }
                                    }))
                                    .child(i18n::t(lang, MsgKey::CommonClear)),
                            )
                        }),
                ),
        )
        // Body (explicit Flex wrapper prevents Display::Block Taffy cache bugs)
        .child(
            div()
                .flex_1()
                .min_h(px(0.))
                .w_full()
                .flex()
                .flex_col()
                .overflow_hidden()
                .child(
                    div()
                        .id("dvr-scroll")
                        .size_full()
                        .overflow_y_scrollbar()
                        .child(
                            div()
                                .w_full()
                                .p(px(12.))
                                .flex()
                                .flex_col()
                                .gap(px(12.))
                                // Collapsible Inline Export Replay Card
                                .when(wb.dvr_export_panel_open, |col| {
                                    col.child(render_dvr_export_card(
                                        wb,
                                        total,
                                        session_connected,
                                        cx,
                                    ))
                                })
                                .when(total == 0, |col| {
                                    col.child(
                                        div()
                                            .rounded(px(theme::RADIUS_MD))
                                            .bg(theme::bg_card())
                                            .border_1()
                                            .border_color(theme::border_hairline())
                                            .p(px(20.))
                                            .flex()
                                            .flex_col()
                                            .items_center()
                                            .gap_2()
                                            .child(
                                                Icon::new(IconName::GalleryVerticalEnd)
                                                    .size(px(22.))
                                                    .text_color(theme::text_dim()),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(theme::TEXT_SM))
                                                    .font_weight(gpui::FontWeight::MEDIUM)
                                                    .text_color(theme::text_secondary())
                                                    .child(i18n::t(
                                                        lang,
                                                        MsgKey::SidebarDvrEmptyTitle,
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .text_center()
                                                    .text_size(px(theme::TEXT_XS))
                                                    .text_color(theme::text_dim())
                                                    .child(i18n::t(
                                                        lang,
                                                        MsgKey::SidebarDvrEmptyDesc,
                                                    )),
                                            ),
                                    )
                                })
                                // Active Frame Player Card
                                .when_some(active_frame, |col, frame| {
                                    let idx = sel_idx.unwrap_or(0);
                                    let src_label =
                                        format_action_source_label(frame.source, lang)
                                            .to_uppercase();
                                    let preview_opt = wb.dvr_preview_image.clone();
                                    col.child(
                                        div()
                                            .rounded(px(theme::RADIUS_MD))
                                            .bg(theme::bg_card())
                                            .border_1()
                                            .border_color(theme::border_hairline())
                                            .overflow_hidden()
                                            .flex()
                                            .flex_col()
                                            // Preview viewport: strictly clipped + manual aspect-preserving contain paint
                                            // (eliminates gpui::Img aspect_ratio overflow over buttons at >=400px sidebar width!)
                                            .child(
                                                div()
                                                    .id("dvr-preview-box")
                                                    .relative()
                                                    .w_full()
                                                    .h(px(196.))
                                                    .overflow_hidden()
                                                    .bg(rgba(0x000000ff))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                        let next = !this.dvr_zoom_open;
                                                        this.dvr_zoom_open = next;
                                                        if next {
                                                            this.release_held_modifiers(cx);
                                                        } else {
                                                            this.restore_viewport_focus_if_unblocked(
                                                                window, cx,
                                                            );
                                                        }
                                                        cx.notify();
                                                    }))
                                                    .when_some(preview_opt, |box_el, preview| {
                                                        box_el.child(
                                                            canvas(
                                                                |bounds, _, _| bounds,
                                                                move |bounds, _, window, _cx| {
                                                                    let sz = preview.size(0);
                                                                    let dst = theme::contain_rect(
                                                                        bounds,
                                                                        sz.width.0 as f32,
                                                                        sz.height.0 as f32,
                                                                    );
                                                                    let _ = window.paint_image(
                                                                        dst,
                                                                        dst,
                                                                        Corners::default(),
                                                                        preview.clone(),
                                                                        0,
                                                                        false,
                                                                    );
                                                                },
                                                            )
                                                            .size_full(),
                                                        )
                                                    }),
                                            )
                                            // Frame metadata + transport controls
                                            .child(
                                                div()
                                                    .p(px(10.))
                                                    .flex()
                                                    .flex_col()
                                                    .gap(px(8.))
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .justify_between()
                                                            .gap_2()
                                                            .child(
                                                                div()
                                                                    .flex_1()
                                                                    .min_w_0()
                                                                    .truncate()
                                                                    .text_size(px(theme::TEXT_SM))
                                                                    .font_weight(gpui::FontWeight::MEDIUM)
                                                                    .text_color(theme::text_primary())
                                                                    .child(frame.label.clone()),
                                                            )
                                                            .child(
                                                                div()
                                                                    .flex_none()
                                                                    .px(px(5.))
                                                                    .py(px(1.))
                                                                    .rounded(px(theme::RADIUS_XS))
                                                                    .bg(theme::bg_selected())
                                                                    .font_family(theme::MONO_FONT)
                                                                    .text_size(px(theme::TEXT_2XS))
                                                                    .text_color(theme::text_secondary())
                                                                    .child(src_label),
                                                            ),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .justify_between()
                                                            .gap_2()
                                                            .font_family(theme::MONO_FONT)
                                                            .text_size(px(theme::TEXT_XS))
                                                            .text_color(theme::text_dim())
                                                            .child(
                                                                div()
                                                                    .flex_1()
                                                                    .min_w_0()
                                                                    .truncate()
                                                                    .child(frame.timestamp.clone()),
                                                            )
                                                            .child(
                                                                div()
                                                                    .flex_none()
                                                                    .whitespace_nowrap()
                                                                    .child(format!(
                                                                        "{} / {}",
                                                                        idx + 1,
                                                                        total
                                                                    )),
                                                            ),
                                                    )
                                                    .when_some(
                                                        frame.highlight.as_ref(),
                                                        |meta_col, hl| {
                                                            let dims_opt = frame
                                                                .desktop_width
                                                                .zip(frame.desktop_height);
                                                            meta_col.child(
                                                                div()
                                                                    .flex()
                                                                    .items_center()
                                                                    .justify_between()
                                                                    .gap(px(6.))
                                                                    .child(
                                                                        div()
                                                                            .min_w_0()
                                                                            .max_w_full()
                                                                            .whitespace_nowrap()
                                                                            .truncate()
                                                                            .px(px(6.))
                                                                            .py(px(1.5))
                                                                            .rounded(px(
                                                                                theme::RADIUS_XS,
                                                                            ))
                                                                            .bg(theme::sky_bg())
                                                                            .border_1()
                                                                            .border_color(
                                                                                theme::sky_border(),
                                                                            )
                                                                            .font_family(
                                                                                theme::MONO_FONT,
                                                                            )
                                                                            .text_size(px(
                                                                                theme::TEXT_2XS,
                                                                            ))
                                                                            .text_color(
                                                                                theme::sky_200(),
                                                                            )
                                                                            .child(
                                                                                format_highlight_badge_localized(
                                                                                    hl, lang,
                                                                                ),
                                                                            ),
                                                                    )
                                                                    .when_some(
                                                                        dims_opt,
                                                                        |row, (dw, dh)| {
                                                                            row.child(
                                                                                div()
                                                                                    .flex_none()
                                                                                    .whitespace_nowrap()
                                                                                    .font_family(
                                                                                        theme::MONO_FONT,
                                                                                    )
                                                                                    .text_size(px(
                                                                                        theme::TEXT_2XS,
                                                                                    ))
                                                                                    .text_color(
                                                                                        theme::text_dim(),
                                                                                    )
                                                                                    .child(format!(
                                                                                        "{dw}×{dh}"
                                                                                    )),
                                                                            )
                                                                        },
                                                                    ),
                                                            )
                                                        },
                                                    )
                                                    .child({
                                                        let can_prev = idx > 0;
                                                        let can_next = idx + 1 < total;
                                                        let can_play = total > 1;
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(6.))
                                                            .child(
                                                                div()
                                                                    .id("dvr-prev")
                                                                    .flex_none()
                                                                    .px(px(9.))
                                                                    .py(px(5.))
                                                                    .rounded(px(theme::RADIUS_SM))
                                                                    .text_size(px(theme::TEXT_XS))
                                                                    .text_color(if can_prev {
                                                                        theme::text_secondary()
                                                                    } else {
                                                                        theme::text_dim()
                                                                    })
                                                                    .when(can_prev, |b| {
                                                                        b.cursor_pointer().hover(|s| {
                                                                            s.bg(theme::bg_hover())
                                                                                .text_color(theme::text_white())
                                                                        })
                                                                    })
                                                                    .whitespace_nowrap()
                                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                                        if !can_prev {
                                                                            return;
                                                                        }
                                                                        this.dvr_playing = false;
                                                                        this.dvr_selected_index =
                                                                            Some(idx.saturating_sub(1));
                                                                        cx.notify();
                                                                    }))
                                                                    .child(i18n::t(
                                                                        lang,
                                                                        MsgKey::SidebarDvrPrev,
                                                                    )),
                                                            )
                                                            .child(
                                                                div()
                                                                    .id("dvr-play")
                                                                    .flex_1()
                                                                    .min_w_0()
                                                                    .flex()
                                                                    .items_center()
                                                                    .justify_center()
                                                                    .px(px(6.))
                                                                    .py(px(5.))
                                                                    .rounded(px(theme::RADIUS_SM))
                                                                    .bg(if wb.dvr_playing {
                                                                        theme::amber_bg()
                                                                    } else if can_play {
                                                                        theme::btn_elevated_bg()
                                                                    } else {
                                                                        theme::bg_pill()
                                                                    })
                                                                    .text_size(px(theme::TEXT_XS))
                                                                    .font_weight(gpui::FontWeight::MEDIUM)
                                                                    .text_color(if wb.dvr_playing {
                                                                        theme::amber_300()
                                                                    } else if can_play {
                                                                        theme::text_white()
                                                                    } else {
                                                                        theme::text_dim()
                                                                    })
                                                                    .when(can_play, |b| {
                                                                        b.cursor_pointer().hover(|s| {
                                                                            if wb.dvr_playing {
                                                                                s.bg(rgba(0xf59e0b36))
                                                                            } else {
                                                                                s.bg(theme::btn_elevated_hover())
                                                                            }
                                                                        })
                                                                    })
                                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                                        if !can_play {
                                                                            return;
                                                                        }
                                                                        this.dvr_playing = !this.dvr_playing;
                                                                        if this.dvr_playing
                                                                            && idx + 1 >= this.timeline_frames.len()
                                                                        {
                                                                            this.dvr_selected_index = Some(0);
                                                                        }
                                                                        this.dvr_last_tick = std::time::Instant::now();
                                                                        cx.notify();
                                                                    }))
                                                                    .child(
                                                                        div()
                                                                            .min_w_0()
                                                                            .truncate()
                                                                            .child(i18n::t(
                                                                                lang,
                                                                                if wb.dvr_playing {
                                                                                    MsgKey::SidebarDvrPause
                                                                                } else {
                                                                                    MsgKey::SidebarDvrPlay
                                                                                },
                                                                            )),
                                                                    ),
                                                            )
                                                            .child(
                                                                div()
                                                                    .id("dvr-next")
                                                                    .flex_none()
                                                                    .whitespace_nowrap()
                                                                    .px(px(9.))
                                                                    .py(px(5.))
                                                                    .rounded(px(theme::RADIUS_SM))
                                                                    .text_size(px(theme::TEXT_XS))
                                                                    .text_color(if can_next {
                                                                        theme::text_secondary()
                                                                    } else {
                                                                        theme::text_dim()
                                                                    })
                                                                    .when(can_next, |b| {
                                                                        b.cursor_pointer().hover(|s| {
                                                                            s.bg(theme::bg_hover())
                                                                                .text_color(theme::text_white())
                                                                        })
                                                                    })
                                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                                        if !can_next {
                                                                            return;
                                                                        }
                                                                        this.dvr_playing = false;
                                                                        let max_i = this.timeline_frames.len().saturating_sub(1);
                                                                        this.dvr_selected_index = Some((idx + 1).min(max_i));
                                                                        cx.notify();
                                                                    }))
                                                                    .child(i18n::t(
                                                                        lang,
                                                                        MsgKey::SidebarDvrNext,
                                                                    )),
                                                            )
                                                    }),
                                            ),
                                    )
                                })
                                // History Frame Strip
                                .when(total > 0, |col| {
                                    col.child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(4.))
                                            .child(
                                                div()
                                                    .font_family(theme::MONO_FONT)
                                                    .text_size(px(theme::TEXT_2XS))
                                                    .font_weight(gpui::FontWeight::MEDIUM)
                                                    .text_color(theme::text_muted())
                                                    .child(i18n::t(
                                                        lang,
                                                        MsgKey::SidebarDvrCapturedFrames,
                                                    )),
                                            )
                                            .children(wb.timeline_frames.iter().enumerate().rev().map(
                                                |(ix, frame)| {
                                                    let selected = sel_idx == Some(ix);
                                                    div()
                                                        .id(("dvr-row", ix))
                                                        .px(px(9.))
                                                        .py(px(6.))
                                                        .rounded(px(theme::RADIUS_SM))
                                                        .bg(if selected {
                                                            theme::bg_selected()
                                                        } else {
                                                            rgba(0x00000000).into()
                                                        })
                                                        .flex()
                                                        .items_center()
                                                        .justify_between()
                                                        .gap_2()
                                                        .cursor_pointer()
                                                        .hover(|s| {
                                                            if selected {
                                                                s
                                                            } else {
                                                                s.bg(theme::bg_hover())
                                                            }
                                                        })
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.dvr_playing = false;
                                                            this.dvr_selected_index = Some(ix);
                                                            cx.notify();
                                                        }))
                                                        .child(
                                                            div()
                                                                .flex_1()
                                                                .flex()
                                                                .items_center()
                                                                .gap_2()
                                                                .min_w_0()
                                                                .child(
                                                                    div()
                                                                        .flex_none()
                                                                        .font_family(theme::MONO_FONT)
                                                                        .text_size(px(theme::TEXT_XS))
                                                                        .text_color(if selected {
                                                                            theme::text_white()
                                                                        } else {
                                                                            theme::text_dim()
                                                                        })
                                                                        .child(format!("#{}", ix + 1)),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .truncate()
                                                                        .text_size(px(theme::TEXT_XS))
                                                                        .text_color(theme::text_primary())
                                                                        .child(frame.label.clone()),
                                                                ),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex_none()
                                                                .flex()
                                                                .items_center()
                                                                .gap(px(5.))
                                                                .when_some(
                                                                    frame.highlight.as_ref(),
                                                                    |row, hl| {
                                                                        row.child(
                                                                            div()
                                                                                .font_family(
                                                                                    theme::MONO_FONT,
                                                                                )
                                                                                .text_size(px(
                                                                                    theme::TEXT_2XS,
                                                                                ))
                                                                                .text_color(
                                                                                    theme::sky_300(),
                                                                                )
                                                                                .child(format!(
                                                                                    "({},{})",
                                                                                    hl.x, hl.y
                                                                                )),
                                                                        )
                                                                    },
                                                                )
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
                                                                        .child(
                                                                            format_action_source_label(
                                                                                frame.source,
                                                                                lang,
                                                                            ),
                                                                        ),
                                                                ),
                                                        )
                                                },
                                            )),
                                    )
                                }),
                        ),
                ),
        )
}

/// Full-window DVR Zoom lightbox rendered at the root workbench level (fixes cramped sidebar zoom!).
pub fn render_dvr_zoom_modal(
    wb: &VersyxDeskWorkbench,
    _window: &mut Window,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> Option<AnyElement> {
    if !wb.dvr_zoom_open {
        return None;
    }
    let lang = wb.resolved_language;
    let preview_opt = wb.dvr_preview_image.clone();
    let total = wb.timeline_frames.len();
    let sel_idx = wb
        .dvr_selected_index
        .filter(|&i| i < total)
        .or_else(|| total.checked_sub(1));
    let caption = sel_idx
        .and_then(|i| wb.timeline_frames.get(i).map(|f| (i, f)))
        .map(|(i, f)| {
            let idx_str = i18n::format_integer(lang.locale, (i + 1) as u64);
            let total_str = i18n::format_integer(lang.locale, total as u64);
            i18n::t_fmt(
                lang,
                MsgKey::SidebarDvrZoomCaption,
                &[
                    ("index", &idx_str),
                    ("total", &total_str),
                    ("label", &f.label),
                ],
            )
        })
        .unwrap_or_else(|| i18n::t(lang, MsgKey::SidebarDvrZoomFallback).into_owned());

    Some(
        div()
            .id("dvr-zoom-backdrop")
            .absolute()
            .inset_0()
            .bg(rgba(0x000000dc))
            .p_8()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.dvr_zoom_open = false;
                    this.restore_viewport_focus_if_unblocked(window, cx);
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, window, cx| {
                    this.dvr_zoom_open = false;
                    this.restore_viewport_focus_if_unblocked(window, cx);
                    cx.notify();
                }),
            )
            .child(
                div()
                    .w_full()
                    .flex_1()
                    .min_h(px(0.))
                    .max_w(px(1200.))
                    .rounded(px(theme::RADIUS_MD))
                    .bg(rgba(0x060606ff))
                    .border_1()
                    .border_color(theme::border_hairline())
                    .overflow_hidden()
                    .when_some(preview_opt, |el, preview| {
                        el.child(
                            canvas(
                                |bounds, _, _| bounds,
                                move |bounds, _, window, _cx| {
                                    let sz = preview.size(0);
                                    let dst = theme::contain_rect(
                                        bounds,
                                        sz.width.0 as f32,
                                        sz.height.0 as f32,
                                    );
                                    let _ = window.paint_image(
                                        dst,
                                        dst,
                                        Corners::default(),
                                        preview.clone(),
                                        0,
                                        false,
                                    );
                                },
                            )
                            .size_full(),
                        )
                    }),
            )
            .child(
                div()
                    .font_family(theme::MONO_FONT)
                    .text_size(px(theme::TEXT_XS))
                    .text_color(theme::text_muted())
                    .child(caption),
            )
            .into_any_element(),
    )
}

fn render_dvr_export_card(
    wb: &VersyxDeskWorkbench,
    total_frames: usize,
    session_connected: bool,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement {
    let lang = wb.resolved_language;
    let format = wb.dvr_export_format;
    let is_animated = format.is_animated();
    let mp4_blocked = format == DvrExportFormat::Mp4 && !wb.dvr_ffmpeg_available;
    let can_export = total_frames > 0 && !wb.dvr_exporting && !mp4_blocked;
    let active_crop_name = wb.active_dvr_export_region().map(|r| r.name.clone());
    let summary = format_export_summary_localized(
        format,
        wb.dvr_export_delay_ms,
        wb.dvr_export_max_width,
        active_crop_name.as_deref(),
        wb.dvr_export_include_markdown,
        wb.dvr_export_redact_text,
        lang,
    );
    let cta_label = format_export_cta_label_localized(format, wb.dvr_exporting, lang);
    let busy = wb.dvr_exporting;
    let saved_regions = wb.active_host_regions.clone();
    let frame_count_badge = i18n::t_plural(lang, MsgKey::SidebarDvrFrameCount, total_frames as u64, &[]);
    let ffmpeg_tip = i18n::t(lang, MsgKey::SidebarDvrFfmpegTip).into_owned();

    div()
        .w_full()
        .min_w_0()
        .rounded(px(theme::RADIUS_MD))
        .bg(theme::bg_card())
        .border_1()
        .border_color(theme::border_strong())
        .p(px(10.))
        .flex()
        .flex_col()
        .gap(px(9.))
        // Card header
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .truncate()
                                .text_size(px(theme::TEXT_SM))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text_white())
                                .child(i18n::t(lang, MsgKey::SidebarDvrCardTitle)),
                        )
                        .child(
                            div()
                                .flex_none()
                                .whitespace_nowrap()
                                .px(px(5.))
                                .py(px(1.))
                                .rounded(px(theme::RADIUS_XS))
                                .bg(theme::bg_input())
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_2XS))
                                .text_color(theme::text_muted())
                                .child(frame_count_badge),
                        ),
                )
                .child(
                    div()
                        .id("dvr-export-close")
                        .flex_none()
                        .p(px(3.))
                        .rounded(px(theme::RADIUS_SM))
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::bg_hover()))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.dvr_export_panel_open = false;
                            cx.notify();
                        }))
                        .child(
                            Icon::new(IconName::Close)
                                .size(px(12.))
                                .text_color(theme::text_muted()),
                        ),
                ),
        )
        // Format segmented selector (WebP | GIF | MP4 | Markdown)
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .font_family(theme::MONO_FONT)
                        .text_size(px(theme::TEXT_2XS))
                        .text_color(theme::text_dim())
                        .child(i18n::t(lang, MsgKey::SidebarDvrFormatLabel)),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .children(DVR_EXPORT_FORMATS.into_iter().enumerate().map(
                            |(ix, (fmt, label))| {
                                let mp4_missing =
                                    fmt == DvrExportFormat::Mp4 && !wb.dvr_ffmpeg_available;
                                let disabled = mp4_missing || busy;
                                let selected = !mp4_missing && format == fmt;
                                let tip_clone = ffmpeg_tip.clone();
                                div()
                                    .id(("dvr-fmt", ix))
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .overflow_hidden()
                                    .py(px(4.))
                                    .px(px(4.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(if selected {
                                        theme::bg_selected()
                                    } else {
                                        theme::bg_input()
                                    })
                                    .border_1()
                                    .border_color(if selected {
                                        theme::border_strong()
                                    } else {
                                        theme::border_subtle()
                                    })
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(theme::TEXT_2XS))
                                    .font_weight(if selected {
                                        gpui::FontWeight::SEMIBOLD
                                    } else {
                                        gpui::FontWeight::MEDIUM
                                    })
                                    .text_color(if mp4_missing || (busy && !selected) {
                                        theme::text_dim()
                                    } else if selected {
                                        theme::text_white()
                                    } else {
                                        theme::text_secondary()
                                    })
                                    .when(!disabled, |btn| {
                                        btn.cursor_pointer().hover(move |s| {
                                            if selected {
                                                s
                                            } else {
                                                s.bg(theme::bg_card_hover())
                                                    .text_color(theme::text_white())
                                            }
                                        })
                                    })
                                    .when(mp4_missing && !busy, |btn| btn.cursor_pointer())
                                    .when(mp4_missing, |btn| {
                                        btn.tooltip(move |window, cx| {
                                            Tooltip::new(tip_clone.clone()).build(window, cx)
                                        })
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if this.dvr_exporting {
                                            return;
                                        }
                                        if fmt == DvrExportFormat::Mp4 && !this.dvr_ffmpeg_available
                                        {
                                            this.recheck_ffmpeg_and_select_mp4(cx);
                                            return;
                                        }
                                        this.dvr_ffmpeg_select_mp4_pending = false;
                                        this.dvr_export_format = fmt;
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .min_w_0()
                                            .max_w_full()
                                            .truncate()
                                            .child(label),
                                    )
                            },
                        )),
                ),
        )
        // Resolution & Frame Pace selectors + optional Crop Region (only for animated formats)
        .when(is_animated, |card| {
            card.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_none()
                            .font_family(theme::MONO_FONT)
                            .text_size(px(theme::TEXT_2XS))
                            .text_color(theme::text_dim())
                            .child(i18n::t(lang, MsgKey::SidebarDvrResLabel)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .children(DVR_EXPORT_RESOLUTIONS.into_iter().enumerate().map(
                                |(ix, (mw, lbl, tip_key))| {
                                    let selected = wb.dvr_export_max_width == mw;
                                    let tip = i18n::t(lang, tip_key).into_owned();
                                    div()
                                        .id(("dvr-res", ix))
                                        .whitespace_nowrap()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .px(px(7.))
                                        .py(px(3.))
                                        .rounded(px(theme::RADIUS_SM))
                                        .bg(if selected {
                                            theme::bg_selected()
                                        } else {
                                            theme::bg_input()
                                        })
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(theme::TEXT_2XS))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(if busy && !selected {
                                            theme::text_dim()
                                        } else if selected {
                                            theme::text_white()
                                        } else {
                                            theme::text_muted()
                                        })
                                        .when(!busy, |btn| {
                                            btn.cursor_pointer().hover(move |s| {
                                                if selected {
                                                    s
                                                } else {
                                                    s.bg(theme::bg_card_hover())
                                                        .text_color(theme::text_white())
                                                }
                                            })
                                        })
                                        .tooltip(move |window, cx| {
                                            Tooltip::new(tip.clone()).build(window, cx)
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if this.dvr_exporting {
                                                return;
                                            }
                                            this.dvr_export_max_width = mw;
                                            cx.notify();
                                        }))
                                        .child(lbl)
                                },
                            )),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_none()
                            .font_family(theme::MONO_FONT)
                            .text_size(px(theme::TEXT_2XS))
                            .text_color(theme::text_dim())
                            .child(i18n::t(lang, MsgKey::SidebarDvrPaceLabel)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .children(DVR_EXPORT_PACES.into_iter().enumerate().map(|(ix, ms)| {
                                let selected = wb.dvr_export_delay_ms == ms;
                                let sec_str = format_pace_seconds(ms, lang);
                                let lbl = i18n::t_fmt(
                                    lang,
                                    MsgKey::SidebarAgentDurSec,
                                    &[("sec", &sec_str)],
                                );
                                div()
                                    .id(("dvr-pace", ix))
                                    .whitespace_nowrap()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .px(px(8.))
                                    .py(px(3.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(if selected {
                                        theme::bg_selected()
                                    } else {
                                        theme::bg_input()
                                    })
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(theme::TEXT_2XS))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(if busy && !selected {
                                        theme::text_dim()
                                    } else if selected {
                                        theme::text_white()
                                    } else {
                                        theme::text_muted()
                                    })
                                    .when(!busy, |btn| {
                                        btn.cursor_pointer().hover(move |s| {
                                            if selected {
                                                s
                                            } else {
                                                s.bg(theme::bg_card_hover())
                                                    .text_color(theme::text_white())
                                            }
                                        })
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if this.dvr_exporting {
                                            return;
                                        }
                                        this.dvr_export_delay_ms = ms;
                                        cx.notify();
                                    }))
                                    .child(lbl)
                            })),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap(px(6.))
                            .child(
                                div()
                                    .flex_none()
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(theme::TEXT_2XS))
                                    .text_color(theme::text_dim())
                                    .child(i18n::t(lang, MsgKey::SidebarDvrCropLabel)),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .when(saved_regions.is_empty(), |row| {
                                        row.child(
                                            div()
                                                .font_family(theme::MONO_FONT)
                                                .text_size(px(theme::TEXT_2XS))
                                                .text_color(theme::text_muted())
                                                .child(i18n::t(
                                                    lang,
                                                    MsgKey::SidebarDvrCropFullScreen,
                                                )),
                                        )
                                    })
                                    .child({
                                        let can_draw_region = !busy && session_connected;
                                        let draw_tip = i18n::t(
                                            lang,
                                            if !session_connected {
                                                MsgKey::SidebarDvrCropDrawConnectTip
                                            } else {
                                                MsgKey::SidebarDvrCropDrawTip
                                            },
                                        )
                                        .into_owned();
                                        div()
                                            .id("dvr-crop-draw")
                                            .whitespace_nowrap()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .px(px(6.))
                                            .py(px(2.))
                                            .rounded(px(theme::RADIUS_SM))
                                            .bg(theme::bg_input())
                                            .border_1()
                                            .border_color(theme::border_subtle())
                                            .font_family(theme::MONO_FONT)
                                            .text_size(px(theme::TEXT_2XS))
                                            .text_color(if !can_draw_region {
                                                theme::text_dim()
                                            } else {
                                                theme::text_secondary()
                                            })
                                            .when(can_draw_region, |btn| {
                                                btn.cursor_pointer().hover(|s| {
                                                    s.bg(theme::bg_card_hover())
                                                        .border_color(theme::border_strong())
                                                        .text_color(theme::text_white())
                                                })
                                            })
                                            .tooltip(move |window, cx| {
                                                Tooltip::new(draw_tip.clone()).build(window, cx)
                                            })
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                if this.dvr_exporting || !can_draw_region {
                                                    return;
                                                }
                                                this.start_viewport_draw(
                                                    ViewportDrawTarget::SavedRegion {
                                                        editing_name: None,
                                                    },
                                                    window,
                                                    cx,
                                                );
                                            }))
                                            .child(i18n::t(lang, MsgKey::SidebarDvrCropDrawBtn))
                                    }),
                            ),
                    )
                    .when(!saved_regions.is_empty(), |col| {
                        let full_selected = active_crop_name.is_none();
                        col.child(
                            div()
                                .w_full()
                                .min_w_0()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .id("dvr-crop-full")
                                        .whitespace_nowrap()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .px(px(7.))
                                        .py(px(3.))
                                        .rounded(px(theme::RADIUS_SM))
                                        .bg(if full_selected {
                                            theme::bg_selected()
                                        } else {
                                            theme::bg_input()
                                        })
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(theme::TEXT_2XS))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(if busy && !full_selected {
                                            theme::text_dim()
                                        } else if full_selected {
                                            theme::text_white()
                                        } else {
                                            theme::text_muted()
                                        })
                                        .when(!busy, |btn| {
                                            btn.cursor_pointer().hover(move |s| {
                                                if full_selected {
                                                    s
                                                } else {
                                                    s.bg(theme::bg_card_hover())
                                                        .text_color(theme::text_white())
                                                }
                                            })
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if this.dvr_exporting {
                                                return;
                                            }
                                            this.dvr_export_region_name = None;
                                            cx.notify();
                                        }))
                                        .child(i18n::t(lang, MsgKey::SidebarDvrCropFullBtn)),
                                )
                                .children(saved_regions.into_iter().enumerate().map(|(ix, reg)| {
                                    let reg_lower = reg.name.to_lowercase();
                                    let selected = active_crop_name
                                        .as_deref()
                                        .is_some_and(|sel| sel.to_lowercase() == reg_lower);
                                    let name_for_click = reg.name.clone();
                                    let w_s = reg.width.to_string();
                                    let h_s = reg.height.to_string();
                                    let x_s = reg.x.to_string();
                                    let y_s = reg.y.to_string();
                                    let tip = i18n::t_fmt(
                                        lang,
                                        MsgKey::SidebarDvrCropRegionTip,
                                        &[
                                            ("name", &reg.name),
                                            ("width", &w_s),
                                            ("height", &h_s),
                                            ("x", &x_s),
                                            ("y", &y_s),
                                        ],
                                    );
                                    div()
                                        .id(("dvr-crop-reg", ix))
                                        .max_w(px(140.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .overflow_hidden()
                                        .px(px(7.))
                                        .py(px(3.))
                                        .rounded(px(theme::RADIUS_SM))
                                        .bg(if selected {
                                            theme::bg_selected()
                                        } else {
                                            theme::bg_input()
                                        })
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(theme::TEXT_2XS))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(if busy && !selected {
                                            theme::text_dim()
                                        } else if selected {
                                            theme::text_white()
                                        } else {
                                            theme::text_muted()
                                        })
                                        .when(!busy, |btn| {
                                            btn.cursor_pointer().hover(move |s| {
                                                if selected {
                                                    s
                                                } else {
                                                    s.bg(theme::bg_card_hover())
                                                        .text_color(theme::text_white())
                                                }
                                            })
                                        })
                                        .tooltip(move |window, cx| {
                                            Tooltip::new(tip.clone()).build(window, cx)
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if this.dvr_exporting {
                                                return;
                                            }
                                            this.dvr_export_region_name =
                                                Some(name_for_click.clone());
                                            cx.notify();
                                        }))
                                        .child(
                                            div()
                                                .min_w_0()
                                                .max_w_full()
                                                .truncate()
                                                .child(reg.name),
                                        )
                                })),
                        )
                    }),
            )
        })
        // Export option checkboxes: aligned 2×2 grid for animated formats (4 options) across all
        // sidebar widths (350px–600px), and full-width single row for Markdown (1 option).
        // Never add `.overflow_hidden()` on auto-height CSS Grid containers/cells.
        .child({
            let redact_chk = Checkbox::new("dvr-opt-redact")
                .small()
                .items_center()
                .text_size(px(theme::TEXT_XS))
                .checked(wb.dvr_export_redact_text)
                .disabled(busy)
                .label(i18n::t(lang, MsgKey::SidebarDvrOptRedact).into_owned())
                .on_click(cx.listener(|this, v: &bool, _, cx| {
                    if !this.dvr_exporting {
                        this.dvr_export_redact_text = *v;
                        cx.notify();
                    }
                }));

            if is_animated {
                div()
                    .w_full()
                    .grid()
                    .grid_cols(2)
                    .gap_x(px(8.))
                    .gap_y(px(6.))
                    .child(
                        div().min_w_0().child(
                            Checkbox::new("dvr-opt-highlights")
                                .small()
                                .items_center()
                                .text_size(px(theme::TEXT_XS))
                                .checked(wb.dvr_export_highlights)
                                .disabled(busy)
                                .label(i18n::t(lang, MsgKey::SidebarDvrOptHighlights).into_owned())
                                .on_click(cx.listener(|this, v: &bool, _, cx| {
                                    if !this.dvr_exporting {
                                        this.dvr_export_highlights = *v;
                                        cx.notify();
                                    }
                                })),
                        ),
                    )
                    .child(
                        div().min_w_0().child(
                            Checkbox::new("dvr-opt-hud")
                                .small()
                                .items_center()
                                .text_size(px(theme::TEXT_XS))
                                .checked(wb.dvr_export_hud)
                                .disabled(busy)
                                .label(i18n::t(lang, MsgKey::SidebarDvrOptHud).into_owned())
                                .on_click(cx.listener(|this, v: &bool, _, cx| {
                                    if !this.dvr_exporting {
                                        this.dvr_export_hud = *v;
                                        cx.notify();
                                    }
                                })),
                        ),
                    )
                    .child(
                        div().min_w_0().child(
                            Checkbox::new("dvr-opt-md-sidecar")
                                .small()
                                .items_center()
                                .text_size(px(theme::TEXT_XS))
                                .checked(wb.dvr_export_include_markdown)
                                .disabled(busy)
                                .label(i18n::t(lang, MsgKey::SidebarDvrOptSidecar).into_owned())
                                .on_click(cx.listener(|this, v: &bool, _, cx| {
                                    if !this.dvr_exporting {
                                        this.dvr_export_include_markdown = *v;
                                        cx.notify();
                                    }
                                })),
                        ),
                    )
                    .child(div().min_w_0().child(redact_chk))
                    .into_any_element()
            } else {
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .child(redact_chk)
                    .into_any_element()
            }
        })
        // Summary subline (wraps cleanly on 350px-420px sidebars)
        .child(
            div()
                .w_full()
                .min_w_0()
                .font_family(theme::MONO_FONT)
                .text_size(px(theme::TEXT_2XS))
                .text_color(theme::text_dim())
                .child(if total_frames == 0 {
                    i18n::t(lang, MsgKey::SidebarDvrEmptyExportHint).into_owned()
                } else {
                    summary
                }),
        )
        // Primary Export CTA button
        .child(
            div()
                .id("dvr-export-run")
                .w_full()
                .h(px(30.))
                .rounded(px(theme::RADIUS_SM))
                .bg(if can_export {
                    theme::btn_primary_bg()
                } else {
                    theme::bg_pill()
                })
                .border_1()
                .border_color(if can_export {
                    theme::btn_primary_border()
                } else {
                    theme::border_subtle()
                })
                .flex()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .when(can_export, |btn| {
                    btn.cursor_pointer().hover(|s| {
                        s.bg(theme::btn_primary_hover())
                            .border_color(theme::btn_primary_border_hover())
                    })
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    if can_export {
                        this.export_dvr_replay_to_disk(cx);
                    }
                }))
                .child(if wb.dvr_exporting {
                    Icon::new(IconName::LoaderCircle)
                        .size(px(12.))
                        .text_color(theme::text_secondary())
                        .into_any_element()
                } else {
                    Icon::new(VersyxIcon::Download)
                        .size(px(12.))
                        .text_color(if can_export {
                            theme::text_white()
                        } else {
                            theme::text_dim()
                        })
                        .into_any_element()
                })
                .child(
                    div()
                        .text_size(px(theme::TEXT_XS))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(if can_export {
                            theme::text_white()
                        } else {
                            theme::text_dim()
                        })
                        .child(cta_label),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::{
        format_export_cta_label, format_export_cta_label_localized, format_export_summary,
        format_export_summary_localized, format_highlight_badge, format_highlight_badge_localized,
    };
    use crate::state::ensure_export_extension;
    use std::path::Path;
    use versyxdesk_core::i18n::ResolvedLanguage;
    use versyxdesk_core::types::{DvrExportFormat, TimelineActionHighlight};

    #[test]
    fn format_highlight_badge_covers_all_action_kinds() {
        assert_eq!(
            format_highlight_badge(&TimelineActionHighlight {
                kind: "click".into(),
                x: 120,
                y: 340,
                from_x: None,
                from_y: None,
            }),
            "click (120,340)"
        );
        assert_eq!(
            format_highlight_badge(&TimelineActionHighlight {
                kind: "double_click".into(),
                x: 40,
                y: 50,
                from_x: None,
                from_y: None,
            }),
            "2× (40,50)"
        );
        assert_eq!(
            format_highlight_badge(&TimelineActionHighlight {
                kind: "right_click".into(),
                x: 88,
                y: 99,
                from_x: None,
                from_y: None,
            }),
            "right (88,99)"
        );
        assert_eq!(
            format_highlight_badge(&TimelineActionHighlight {
                kind: "scroll".into(),
                x: 640,
                y: 360,
                from_x: None,
                from_y: None,
            }),
            "scroll (640,360)"
        );
        assert_eq!(
            format_highlight_badge(&TimelineActionHighlight {
                kind: "drag".into(),
                x: 400,
                y: 250,
                from_x: Some(100),
                from_y: Some(120),
            }),
            "drag (100,120)→(400,250)"
        );
    }

    #[test]
    fn ensure_export_extension_preserves_dots_and_case_insensitive_matches() {
        assert_eq!(
            ensure_export_extension(Path::new("C:\\tmp\\demo"), DvrExportFormat::Webp),
            Path::new("C:\\tmp\\demo.webp")
        );
        assert_eq!(
            ensure_export_extension(Path::new("C:\\tmp\\qa.run1"), DvrExportFormat::Gif),
            Path::new("C:\\tmp\\qa.run1.gif")
        );
        assert_eq!(
            ensure_export_extension(Path::new("C:\\tmp\\demo.WEBP"), DvrExportFormat::Webp),
            Path::new("C:\\tmp\\demo.WEBP")
        );
        assert_eq!(
            ensure_export_extension(Path::new("C:\\tmp\\report.md"), DvrExportFormat::Markdown),
            Path::new("C:\\tmp\\report.md")
        );
        assert_eq!(
            ensure_export_extension(Path::new("C:\\tmp\\clip"), DvrExportFormat::Mp4),
            Path::new("C:\\tmp\\clip.mp4")
        );
        // Trailing dots collapse cleanly instead of producing `demo..webp`
        assert_eq!(
            ensure_export_extension(Path::new("C:\\tmp\\demo."), DvrExportFormat::Webp),
            Path::new("C:\\tmp\\demo.webp")
        );
        // Mismatched extension appends expected extension without clobbering stem
        assert_eq!(
            ensure_export_extension(Path::new("C:\\tmp\\clip.gif"), DvrExportFormat::Webp),
            Path::new("C:\\tmp\\clip.gif.webp")
        );
        // Empty, root, and trailing-separator directory paths are left unchanged
        assert_eq!(
            ensure_export_extension(Path::new(""), DvrExportFormat::Webp),
            Path::new("")
        );
        assert_eq!(
            ensure_export_extension(Path::new("C:\\"), DvrExportFormat::Webp),
            Path::new("C:\\")
        );
        assert_eq!(
            ensure_export_extension(Path::new("C:\\tmp\\"), DvrExportFormat::Webp),
            Path::new("C:\\tmp\\")
        );
    }

    #[test]
    fn dvr_export_cta_and_summary_helpers_reflect_format_and_sidecar() {
        assert_eq!(
            format_export_cta_label(DvrExportFormat::Webp, false),
            "Export WebP Replay…"
        );
        assert_eq!(
            format_export_cta_label(DvrExportFormat::Gif, false),
            "Export GIF Replay…"
        );
        assert_eq!(
            format_export_cta_label(DvrExportFormat::Mp4, false),
            "Export MP4 Replay…"
        );
        assert_eq!(
            format_export_cta_label(DvrExportFormat::Mp4, true),
            "Exporting replay…"
        );
        assert_eq!(
            format_export_cta_label(DvrExportFormat::Markdown, false),
            "Export Markdown Audit…"
        );

        let webp_with_md = format_export_summary(DvrExportFormat::Webp, 850, 1280, None, true, false);
        assert!(webp_with_md.contains("0.85s/frame"));
        assert!(webp_with_md.contains("≤1280px"));
        assert!(webp_with_md.contains("+ paired -audit.md"));
        assert!(!webp_with_md.contains("redacted"));

        let gif_int_pace =
            format_export_summary(DvrExportFormat::Gif, 1000, 640, Some("terminal"), false, true);
        assert!(gif_int_pace.contains("1s/frame"));
        assert!(gif_int_pace.contains("≤640px"));
        assert!(gif_int_pace.contains("crop: terminal"));
        assert!(!gif_int_pace.contains("-audit.md"));
        assert!(gif_int_pace.contains("typed text redacted"));

        let mp4_summary = format_export_summary(DvrExportFormat::Mp4, 1200, 1920, None, true, false);
        assert!(mp4_summary.contains("H.264 MP4"));
        assert!(mp4_summary.contains("1.2s/frame"));
        assert!(mp4_summary.contains("≤1920px"));
        assert!(mp4_summary.contains("+ paired -audit.md"));

        let md_unredacted = format_export_summary(DvrExportFormat::Markdown, 850, 1280, None, true, false);
        assert!(!md_unredacted.contains("-audit.md"));
        assert!(md_unredacted.contains("typed text included"));

        let md_redacted = format_export_summary(DvrExportFormat::Markdown, 850, 1280, None, true, true);
        assert!(md_redacted.contains("typed text & clipboard redacted"));

        let pseudo = ResolvedLanguage::pseudo();
        let pseudo_cta = format_export_cta_label_localized(DvrExportFormat::Mp4, false, pseudo);
        assert!(pseudo_cta.starts_with('[') && pseudo_cta.ends_with(']'));
        assert!(pseudo_cta.contains("MP4"));
        let pseudo_busy = format_export_cta_label_localized(DvrExportFormat::Webp, true, pseudo);
        assert!(pseudo_busy.starts_with('[') && pseudo_busy.ends_with(']'));
        assert_ne!(
            pseudo_busy,
            format_export_cta_label_localized(DvrExportFormat::Webp, true, ResolvedLanguage::ENGLISH)
        );

        let pseudo_summary = format_export_summary_localized(
            DvrExportFormat::Gif,
            1000,
            640,
            Some("terminal"),
            false,
            true,
            pseudo,
        );
        assert!(pseudo_summary.contains("terminal"));
        assert!(pseudo_summary.contains("640"));
        assert!(pseudo_summary.contains('[') && pseudo_summary.contains(']'));

        let pseudo_badge = format_highlight_badge_localized(
            &TimelineActionHighlight {
                kind: "drag".into(),
                x: 400,
                y: 250,
                from_x: Some(100),
                from_y: Some(120),
            },
            pseudo,
        );
        assert!(pseudo_badge.contains("(100,120)→(400,250)"));
        assert!(pseudo_badge.contains('[') && pseudo_badge.contains(']'));
    }
}
