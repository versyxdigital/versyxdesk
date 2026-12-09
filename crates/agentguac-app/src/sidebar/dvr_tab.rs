use crate::state::AgentGuacWorkbench;
use crate::theme::{
    accent_cyan, bg_card, bg_elevated, border_subtle, text_muted, text_primary,
};
use agentguac_core::types::ActionSource;
use gpui::{
    Context, ImageSource, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, StyledImage as _, Window, div, img,
    prelude::FluentBuilder as _, px,
};
use gpui_component::Disableable as _;
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::Sizable as _;

pub fn render_dvr_tab(
    wb: &AgentGuacWorkbench,
    _window: &mut Window,
    cx: &mut Context<AgentGuacWorkbench>,
) -> impl IntoElement {
    let frames = &wb.timeline_frames;
    let total = frames.len();
    let active_idx = wb
        .dvr_selected_index
        .filter(|&i| i < total)
        .or_else(|| total.checked_sub(1));
    let selected = active_idx.and_then(|i| frames.get(i));

    div()
        .id("dvr-tab-scroll")
        .size_full()
        .p_3()
        .overflow_y_scrollbar()
        .flex()
        .flex_col()
        .gap_3()
        .child(
            div()
                .p_2p5()
                .rounded_md()
                .bg(bg_card())
                .border_1()
                .border_color(border_subtle())
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(text_primary())
                                .child(format!("Session DVR ({total} frames)")),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(
                                    Button::new("dvr-snap")
                                        .label("Snap")
                                        .xsmall()
                                        .ghost()
                                        .disabled(wb.active_session.is_none())
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if let Some(sess) = this.active_session.clone() {
                                                let rt = this.tokio_rt.clone();
                                                let weak = cx.entity().downgrade();
                                                cx.spawn(async move |_, cx| {
                                                    let _ = rt
                                                        .spawn(async move {
                                                            sess.record_timeline_snapshot(
                                                                ActionSource::Human,
                                                                "snapshot",
                                                                "Manual DVR Frame",
                                                                true,
                                                            )
                                                            .await
                                                        })
                                                        .await;
                                                    let _ = weak.update(cx, |this, cx| {
                                                        this.dvr_selected_index = None;
                                                        this.refresh_all_snapshots(cx);
                                                    });
                                                })
                                                .detach();
                                            }
                                        })),
                                )
                                .child(
                                    Button::new("dvr-clear")
                                        .label("Clear")
                                        .xsmall()
                                        .danger()
                                        .disabled(total == 0)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.dvr_playing = false;
                                            this.dvr_selected_index = None;
                                            if let Some(ref s) = this.active_session {
                                                s.clear_timeline();
                                            }
                                            this.refresh_all_snapshots(cx);
                                        })),
                                ),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(
                            Button::new("dvr-prev")
                                .label("Prev")
                                .xsmall()
                                .ghost()
                                .disabled(total == 0)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.dvr_playing = false;
                                    let len = this.timeline_frames.len();
                                    if len > 0 {
                                        let cur = this.dvr_selected_index.unwrap_or(len - 1);
                                        this.dvr_selected_index = Some(cur.saturating_sub(1));
                                        cx.notify();
                                    }
                                })),
                        )
                        .child(
                            Button::new("dvr-play")
                                .label(if wb.dvr_playing { "Pause" } else { "Play" })
                                .xsmall()
                                .primary()
                                .disabled(total == 0)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.dvr_playing = !this.dvr_playing;
                                    if this.dvr_playing && this.dvr_selected_index.is_none() {
                                        this.dvr_selected_index = Some(0);
                                    }
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("dvr-next")
                                .label("Next")
                                .xsmall()
                                .ghost()
                                .disabled(total == 0)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.dvr_playing = false;
                                    let len = this.timeline_frames.len();
                                    if len > 0 {
                                        let cur = this.dvr_selected_index.unwrap_or(len - 1);
                                        this.dvr_selected_index = Some((cur + 1).min(len - 1));
                                        cx.notify();
                                    }
                                })),
                        ),
                )
                .when_some(wb.dvr_preview_image.clone(), |el, preview| {
                    el.child(
                        div()
                            .w_full()
                            .h(px(190.))
                            .rounded_sm()
                            .overflow_hidden()
                            .bg(bg_elevated())
                            .border_1()
                            .border_color(border_subtle())
                            .child(img(ImageSource::Render(preview)).size_full().object_fit(gpui::ObjectFit::Contain)),
                    )
                })
                .when_some(selected, |el, frame| {
                    el.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(text_primary())
                                    .child(frame.label.clone()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(text_muted())
                                    .child(format!(
                                        "{} · {} · Frame {}/{}",
                                        frame.action_type,
                                        frame.timestamp,
                                        active_idx.unwrap_or(0) + 1,
                                        total
                                    )),
                            ),
                    )
                }),
        )
        .when(total == 0, |col| {
            col.child(
                div()
                    .p_3()
                    .rounded_md()
                    .bg(bg_card())
                    .border_1()
                    .border_color(border_subtle())
                    .text_xs()
                    .text_color(text_muted())
                    .child("Visual checkpoints automatically record here as AI/API/MCP actions modify the remote desktop."),
            )
        })
        .when(total > 0, |col| {
            col.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .children(frames.iter().enumerate().rev().map(|(ix, f)| {
                        let is_sel = active_idx == Some(ix);
                        div()
                            .id(("dvr-row", ix))
                            .cursor_pointer()
                            .p_2()
                            .rounded_sm()
                            .bg(if is_sel { bg_elevated() } else { bg_card() })
                            .border_1()
                            .border_color(if is_sel { accent_cyan() } else { border_subtle() })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.dvr_playing = false;
                                this.dvr_selected_index = Some(ix);
                                cx.notify();
                            }))
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(text_primary())
                                    .child(format!("#{} · {}", ix + 1, f.label)),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(text_muted())
                                    .child(f.action_type.clone()),
                            )
                    })),
            )
        })
}
