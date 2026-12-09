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
                                        .text_color(theme::text_primary()),
                                )
                                .child(
                                    div()
                                        .text_size(px(theme::TEXT_SM))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(theme::text_white())
                                        .child("Session DVR Timeline"),
                                ),
                        )
                        .child(
                            div()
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
                            .px(px(9.))
                            .py(px(5.))
                            .rounded_md()
                            .bg(theme::rose_bg())
                            .border_1()
                            .border_color(theme::rose_border())
                            .text_size(px(theme::TEXT_XS))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(theme::rose_300())
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(ref s) = this.active_session {
                                    s.clear_timeline();
                                    this.dvr_selected_index = None;
                                    this.dvr_playing = false;
                                    this.dvr_zoom_open = false;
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
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.dvr_zoom_open = !this.dvr_zoom_open;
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
                                                            .font_family(theme::MONO_FONT)
                                                            .text_size(px(theme::TEXT_XS))
                                                            .text_color(theme::text_dim())
                                                            .child(frame.timestamp.clone())
                                                            .child(format!("{} / {}", idx + 1, total)),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(6.))
                                                            .child(
                                                                div()
                                                                    .id("dvr-prev")
                                                                    .px(px(10.))
                                                                    .py(px(6.))
                                                                    .rounded_lg()
                                                                    .bg(theme::bg_pill())
                                                                    .border_1()
                                                                    .border_color(theme::border_hairline())
                                                                    .text_size(px(theme::TEXT_XS))
                                                                    .text_color(theme::text_secondary())
                                                                    .cursor_pointer()
                                                                    .hover(|s| s.bg(theme::bg_pill_hover()))
                                                                    .on_click(cx.listener(move |this, _, _, cx| {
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
                                                                    } else {
                                                                        theme::accent_solid()
                                                                    })
                                                                    .border_1()
                                                                    .border_color(if wb.dvr_playing {
                                                                        theme::amber_border()
                                                                    } else {
                                                                        theme::accent_solid()
                                                                    })
                                                                    .text_center()
                                                                    .text_size(px(theme::TEXT_XS))
                                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                                    .text_color(if wb.dvr_playing {
                                                                        theme::amber_200()
                                                                    } else {
                                                                        theme::accent_fg()
                                                                    })
                                                                    .cursor_pointer()
                                                                    .on_click(cx.listener(move |this, _, _, cx| {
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
                                                                    .px(px(10.))
                                                                    .py(px(6.))
                                                                    .rounded_lg()
                                                                    .bg(theme::bg_pill())
                                                                    .border_1()
                                                                    .border_color(theme::border_hairline())
                                                                    .text_size(px(theme::TEXT_XS))
                                                                    .text_color(theme::text_secondary())
                                                                    .cursor_pointer()
                                                                    .hover(|s| s.bg(theme::bg_pill_hover()))
                                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                                        this.dvr_playing = false;
                                                                        let max_i = this.timeline_frames.len().saturating_sub(1);
                                                                        this.dvr_selected_index = Some((idx + 1).min(max_i));
                                                                        cx.notify();
                                                                    }))
                                                                    .child("Next ▶"),
                                                            ),
                                                    ),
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
                                                                .flex()
                                                                .items_center()
                                                                .gap_2()
                                                                .min_w_0()
                                                                .child(
                                                                    div()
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
                cx.listener(|this, _, _, cx| {
                    this.dvr_zoom_open = false;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    this.dvr_zoom_open = false;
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
                    .child("Click anywhere to close DVR preview"),
            )
            .into_any_element(),
    )
}
