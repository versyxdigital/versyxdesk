use crate::state::VersyxDeskWorkbench;
use crate::theme;
use gpui::{
    AnyElement, Context, Corners, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window, canvas, div,
    prelude::FluentBuilder as _, px, rgba,
};
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::{Icon, IconName};

pub fn render_dvr_tab(
    wb: &VersyxDeskWorkbench,
    _window: &mut Window,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement {
    let total = wb.timeline_frames.len();
    let sel_idx = wb
        .dvr_selected_index
        .filter(|&i| i < total)
        .or_else(|| total.checked_sub(1));
    let active_frame = sel_idx.and_then(|i| wb.timeline_frames.get(i));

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
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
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
                                        .child("Session DVR Timeline"),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .truncate()
                                .text_size(px(theme::TEXT_XS))
                                .text_color(theme::text_muted())
                                .child(format!(
                                    "Visual action checkpoints captured automatically ({total}/120)"
                                )),
                        ),
                )
                .when(total > 0, |hdr| {
                    hdr.child(
                        div()
                            .id("dvr-clear")
                            .flex_none()
                            .px(px(8.))
                            .py(px(4.))
                            .rounded_md()
                            .text_size(px(theme::TEXT_XS))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(theme::rose_300())
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::rose_bg()).text_color(theme::rose_200()))
                            .on_click(cx.listener(|this, _, window, cx| {
                                if let Some(ref s) = this.active_session {
                                    s.clear_timeline();
                                    this.dvr_selected_index = None;
                                    this.dvr_playing = false;
                                    this.dvr_zoom_open = false;
                                    this.dvr_preview_id = None;
                                    this.dvr_preview_loading_id = None;
                                    this.pending_dvr_preview = None;
                                    if let Some(prev) = this.dvr_preview_image.take() {
                                        let _ = window.drop_image(prev);
                                    }
                                    this.refresh_all_snapshots(cx);
                                }
                            }))
                            .child("Clear"),
                    )
                }),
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
                                .when(total == 0, |col| {
                                    col.child(
                                        div()
                                            .rounded(px(14.))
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
                                                    .child("No DVR frames captured yet"),
                                            )
                                            .child(
                                                div()
                                                    .text_center()
                                                    .text_size(px(theme::TEXT_XS))
                                                    .text_color(theme::text_dim())
                                                    .child("Frames are captured automatically on agent actions, MCP calls, and screenshots."),
                                            ),
                                    )
                                })
                                // Active Frame Player Card
                                .when_some(active_frame, |col, frame| {
                                    let idx = sel_idx.unwrap_or(0);
                                    let src_label = format!("{:?}", frame.source).to_uppercase();
                                    let preview_opt = wb.dvr_preview_image.clone();
                                    col.child(
                                        div()
                                            .rounded(px(14.))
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
                                                        } else if this.active_session.is_some() {
                                                            window.focus(&this.viewport_focus);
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
                                                                    .px(px(6.))
                                                                    .py(px(2.))
                                                                    .rounded_md()
                                                                    .bg(theme::bg_pill())
                                                                    .border_1()
                                                                    .border_color(theme::border_hairline())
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
                                                                    .min_w_0()
                                                                    .truncate()
                                                                    .child(frame.timestamp.clone()),
                                                            )
                                                            .child(
                                                                div()
                                                                    .flex_none()
                                                                    .child(format!("{} / {}", idx + 1, total)),
                                                            ),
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
                                                                    .px(px(10.))
                                                                    .py(px(6.))
                                                                    .rounded_lg()
                                                                    .bg(theme::bg_pill())
                                                                    .border_1()
                                                                    .border_color(theme::border_hairline())
                                                                    .text_size(px(theme::TEXT_XS))
                                                                    .text_color(if can_prev {
                                                                        theme::text_secondary()
                                                                    } else {
                                                                        theme::text_dim()
                                                                    })
                                                                    .when(can_prev, |b| {
                                                                        b.cursor_pointer().hover(|s| {
                                                                            s.bg(theme::bg_pill_hover())
                                                                                .border_color(theme::border_strong())
                                                                                .text_color(theme::text_primary())
                                                                        })
                                                                    })
                                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                                        if !can_prev {
                                                                            return;
                                                                        }
                                                                        this.dvr_playing = false;
                                                                        this.dvr_selected_index =
                                                                            Some(idx.saturating_sub(1));
                                                                        cx.notify();
                                                                    }))
                                                                    .child("◀ Prev"),
                                                            )
                                                            .child(
                                                                div()
                                                                    .id("dvr-play")
                                                                    .flex_1()
                                                                    .py(px(6.))
                                                                    .rounded_lg()
                                                                    .bg(if wb.dvr_playing {
                                                                        theme::amber_bg()
                                                                    } else if can_play {
                                                                        theme::btn_elevated_bg()
                                                                    } else {
                                                                        theme::bg_pill()
                                                                    })
                                                                    .border_1()
                                                                    .border_color(if wb.dvr_playing {
                                                                        theme::amber_border()
                                                                    } else if can_play {
                                                                        theme::btn_elevated_border()
                                                                    } else {
                                                                        theme::border_subtle()
                                                                    })
                                                                    .text_center()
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
                                                                                    .border_color(theme::btn_elevated_border_hover())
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
                                                                    .child(if wb.dvr_playing {
                                                                        "❚❚  Pause"
                                                                    } else {
                                                                        "▶  Play Replay"
                                                                    }),
                                                            )
                                                            .child(
                                                                div()
                                                                    .id("dvr-next")
                                                                    .flex_none()
                                                                    .px(px(10.))
                                                                    .py(px(6.))
                                                                    .rounded_lg()
                                                                    .bg(theme::bg_pill())
                                                                    .border_1()
                                                                    .border_color(theme::border_hairline())
                                                                    .text_size(px(theme::TEXT_XS))
                                                                    .text_color(if can_next {
                                                                        theme::text_secondary()
                                                                    } else {
                                                                        theme::text_dim()
                                                                    })
                                                                    .when(can_next, |b| {
                                                                        b.cursor_pointer().hover(|s| {
                                                                            s.bg(theme::bg_pill_hover())
                                                                                .border_color(theme::border_strong())
                                                                                .text_color(theme::text_primary())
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
                                                                    .child("Next ▶"),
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
                                                    .child("CAPTURED FRAMES"),
                                            )
                                            .children(wb.timeline_frames.iter().enumerate().rev().map(
                                                |(ix, frame)| {
                                                    let selected = sel_idx == Some(ix);
                                                    div()
                                                        .id(("dvr-row", ix))
                                                        .px(px(10.))
                                                        .py(px(7.))
                                                        .rounded_lg()
                                                        .bg(if selected {
                                                            theme::bg_tab_active()
                                                        } else {
                                                            theme::bg_card()
                                                        })
                                                        .border_1()
                                                        .border_color(if selected {
                                                            theme::border_strong()
                                                        } else {
                                                            theme::border_subtle()
                                                        })
                                                        .flex()
                                                        .items_center()
                                                        .justify_between()
                                                        .gap_2()
                                                        .cursor_pointer()
                                                        .hover(|s| s.bg(theme::bg_card_hover()))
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
                                                                .font_family(theme::MONO_FONT)
                                                                .text_size(px(theme::TEXT_2XS))
                                                                .text_color(theme::text_dim())
                                                                .child(format!("{:?}", frame.source)),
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
    let preview_opt = wb.dvr_preview_image.clone();
    let total = wb.timeline_frames.len();
    let sel_idx = wb
        .dvr_selected_index
        .filter(|&i| i < total)
        .or_else(|| total.checked_sub(1));
    let caption = sel_idx
        .and_then(|i| wb.timeline_frames.get(i).map(|f| (i, f)))
        .map(|(i, f)| {
            format!(
                "#{} / {} · {} — Click anywhere or press Esc to close",
                i + 1,
                total,
                f.label
            )
        })
        .unwrap_or_else(|| "Click anywhere or press Esc to close".to_string());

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
                    if this.active_session.is_some() {
                        window.focus(&this.viewport_focus);
                    }
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, window, cx| {
                    this.dvr_zoom_open = false;
                    if this.active_session.is_some() {
                        window.focus(&this.viewport_focus);
                    }
                    cx.notify();
                }),
            )
            .child(
                div()
                    .w_full()
                    .flex_1()
                    .min_h(px(0.))
                    .max_w(px(1200.))
                    .rounded(px(14.))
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
