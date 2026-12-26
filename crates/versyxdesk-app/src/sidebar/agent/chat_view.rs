use crate::assets::VersyxIcon;
use crate::markdown::{MarkdownVariant, render_copy_response_button, render_markdown};
use crate::sidebar::agent::{
    format_duration_ms, format_relative_short, format_time_hhmm, run_total_duration_ms,
    short_model_display, short_provider_badge_label, stable_hash_id,
};
use crate::state::{ComposerMentionOption, VersyxDeskWorkbench};
use crate::theme::{self, ProvidersSubTab, SidebarTab};
use crate::{
    AgentChatBranchContextMessage, AgentChatCopyContextRun, AgentChatCopyConversation,
    AgentChatReplyContextMessage,
};
use gpui::{
    Context, Focusable as _, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px, relative, rgba,
};
use gpui_component::input::Copy as TextCopyAction;
use gpui_component::label::Label;
use gpui_component::native_menu::NativeMenu;
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::tooltip::Tooltip;
use gpui_component::{ElementExt as _, GlobalState, Icon, IconName};
use versyxdesk_core::agent::threads::DEFAULT_THREAD_TITLE;
use versyxdesk_core::desktop::coop::sanitize_single_line_text;
use versyxdesk_core::types::{
    AgentRunState, AgentRunStatus, AutonomyMode, ConversationThread, PlaybookKind, ProviderId,
    SessionInfo, ThreadMessage, ThreadMessageRole,
};

fn show_thread_message_context_menu(
    this: &mut VersyxDeskWorkbench,
    message_id: Option<String>,
    run_id: Option<String>,
    position: gpui::Point<gpui::Pixels>,
    window: &mut Window,
    cx: &mut Context<VersyxDeskWorkbench>,
) {
    window.focus(&this.agent_feed_focus, cx);
    this.agent_chat_context_message_id = message_id.clone();
    this.agent_chat_context_run_id = run_id.clone();
    let has_selection = !gpui_base::TextSelection::selected_text(window, cx)
        .trim()
        .is_empty();
    let has_messages = match this.active_thread() {
        Some(t) => !t.messages.is_empty(),
        None => !this.visible_agent_runs().is_empty(),
    };
    let readonly = this.is_viewing_readonly_other_host_thread();

    let mut menu = NativeMenu::new().menu_with_disabled(
        "Copy Selection",
        !has_selection,
        Box::new(TextCopyAction),
    );
    if message_id.is_some() {
        menu = menu
            .menu_with_disabled(
                "Reply to Message",
                readonly,
                Box::new(AgentChatReplyContextMessage),
            )
            .menu("Branch Thread Here", Box::new(AgentChatBranchContextMessage))
            .menu("Copy This Message", Box::new(AgentChatCopyContextRun));
    } else if run_id.is_some() {
        menu = menu.menu("Copy This Turn", Box::new(AgentChatCopyContextRun));
    }
    menu = menu.separator().menu_with_disabled(
        "Copy Whole Thread",
        !has_messages,
        Box::new(AgentChatCopyConversation),
    );
    menu.show(position, window, cx);
}

pub fn render_chat_view(
    wb: &VersyxDeskWorkbench,
    active_info: Option<&SessionInfo>,
    session_live_runs: &[&AgentRunState],
    window: &mut Window,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement {
    let has_session = active_info.is_some();
    let readonly_other_host = wb.is_viewing_readonly_other_host_thread();
    let active_thread = wb.active_thread();
    let active_thread_id = active_thread.map(|t| t.id.clone());
    let active_thread_title = active_thread
        .map(|t| t.title.clone())
        .unwrap_or_else(|| DEFAULT_THREAD_TITLE.to_string());
    let is_renaming = wb
        .thread_rename_id
        .as_deref()
        .is_some_and(|rid| wb.threads_cache.iter().any(|t| t.id == rid && !t.archived));
    let renaming_other_thread = is_renaming && wb.thread_rename_id != active_thread_id;

    let parent_thread_meta: Option<(String, String, bool)> = active_thread
        .and_then(|t| t.parent_thread_id.as_ref().map(|pid| (pid, t.parent_thread_title.as_deref())))
        .map(|(pid, stored_title)| {
            if let Some(parent) = wb.threads_cache.iter().find(|t| t.id == *pid && !t.archived) {
                (pid.clone(), parent.title.clone(), true)
            } else {
                let fallback = stored_title
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("parent thread")
                    .to_string();
                (pid.clone(), fallback, false)
            }
        });

    let other_host_banner: Option<(String, String)> = if readonly_other_host {
        let viewed_host = active_thread
            .map(|t| host_display_name(wb, &t.host_id))
            .unwrap_or_else(|| "another host".to_string());
        let connected_host = active_info
            .map(|i| sanitize_single_line_text(&i.host_name, 22))
            .unwrap_or_else(|| "Active Host".to_string());
        Some((viewed_host, connected_host))
    } else {
        None
    };

    let live_count = session_live_runs.len();
    let max_agents = wb.max_agents_per_session() as usize;
    let at_agent_cap = live_count >= max_agents;
    let is_running = live_count > 0;
    let steering_live = wb.is_composer_steering_live_agent(cx);
    let can_send = has_session && !readonly_other_host;

    let composer_focused = wb
        .agent_goal_input
        .read(cx)
        .focus_handle(cx)
        .is_focused(window);
    let provider_badge = short_provider_badge_label(wb);
    let active_provider = wb.sanitized_config.agent.active_provider;
    let autonomy_label = match wb.agent_autonomy_mode {
        AutonomyMode::Autonomous => "Auto",
        AutonomyMode::Confirm => "Confirm",
        AutonomyMode::Ask => "Ask",
    };

    let slash_items = if wb.composer_slash_query.is_some() {
        wb.filtered_composer_slash_playbooks()
    } else {
        Vec::new()
    };
    let mention_items = if wb.composer_mention_range.is_some() {
        wb.filtered_composer_mentions()
    } else {
        Vec::new()
    };

    let show_new_messages_pill = !wb.chat_pinned_to_bottom
        && wb.chat_has_unread_below
        && active_thread.is_some_and(|t| !t.messages.is_empty());

    let messages: Vec<ThreadMessage> = active_thread
        .map(|t| t.messages.clone())
        .unwrap_or_default();

    let feed_scroll_el = div()
        .id("agent-feed-scroll")
        .key_context("AgentChatFeed")
        .track_focus(&wb.agent_feed_focus)
        .on_action(cx.listener(|this, _: &AgentChatCopyContextRun, _, cx| {
            if let Some(mid) = this.agent_chat_context_message_id.clone() {
                this.copy_thread_message_by_id(&mid, cx);
            } else if let Some(run_id) = this.agent_chat_context_run_id.clone() {
                this.copy_agent_run_by_id(&run_id, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &AgentChatCopyConversation, _, cx| {
            this.copy_visible_agent_conversation(cx);
        }))
        .on_action(
            cx.listener(|this, _: &AgentChatReplyContextMessage, window, cx| {
                if let Some(mid) = this.agent_chat_context_message_id.clone() {
                    this.set_reply_target_message(&mid, window, cx);
                }
            }),
        )
        .on_action(
            cx.listener(|this, _: &AgentChatBranchContextMessage, window, cx| {
                if let (Some(tid), Some(mid)) = (
                    this.active_thread().map(|t| t.id.clone()),
                    this.agent_chat_context_message_id.clone(),
                ) {
                    this.branch_thread_from_message(&tid, &mid, window, cx);
                }
            }),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(|this, evt: &MouseDownEvent, window, cx| {
                show_thread_message_context_menu(this, None, None, evt.position, window, cx);
                cx.stop_propagation();
            }),
        )
        .size_full()
        .flex()
        .flex_col()
        .overflow_y_scroll()
        .track_scroll(&wb.agent_feed_scroll)
        .px(px(12.))
        .py(px(12.))
        .gap(px(14.))
        .when(messages.is_empty(), |feed| {
            feed.child(render_empty_chat_state(wb, has_session, cx))
        })
        .when(!messages.is_empty(), |feed| {
            let tid_for_msgs = active_thread_id.clone().unwrap_or_default();
            feed.children(messages.iter().enumerate().map(|(ix, msg)| {
                render_thread_message_item(wb, &tid_for_msgs, ix, msg, readonly_other_host, cx)
            }))
        })
        .contain_text_selection("agent-chat-thread");

    div()
        .size_full()
        .relative()
        .flex()
        .flex_col()
        .overflow_hidden()
        // ---------------- 1. THREAD BAR (36px) ----------------
        .child(
            div()
                .w_full()
                .h(px(36.))
                .flex_none()
                .bg(theme::bg_topbar())
                .border_b_1()
                .border_color(theme::border_hairline())
                .px(px(10.))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.))
                .child(if is_renaming {
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .when(renaming_other_thread, |row| {
                            row.child(
                                div()
                                    .flex_none()
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(10.))
                                    .text_color(theme::text_dim())
                                    .child("Rename"),
                            )
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(theme::styled_compact_input(&wb.thread_rename_input)),
                        )
                        .child(
                            div()
                                .id("thr-rename-save")
                                .flex_none()
                                .size(px(24.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(theme::signal_live_bg())
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_color(theme::signal_live_text())
                                .cursor_pointer()
                                .hover(|s| s.bg(rgba(0x22c55e33)))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.commit_rename_thread(window, cx);
                                }))
                                .child(Icon::new(IconName::Check).size(px(12.))),
                        )
                        .child(
                            div()
                                .id("thr-rename-cancel")
                                .flex_none()
                                .size(px(24.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(theme::bg_pill())
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_color(theme::text_muted())
                                .cursor_pointer()
                                .hover(|s| {
                                    s.bg(theme::bg_pill_hover()).text_color(theme::text_white())
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.thread_rename_id = None;
                                    cx.notify();
                                }))
                                .child(Icon::new(IconName::Close).size(px(11.))),
                        )
                        .into_any_element()
                } else {
                    let rename_tid = active_thread_id.clone();
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .child(
                            div()
                                .id("thr-selector-btn")
                                .flex_1()
                                .min_w_0()
                                .px(px(6.))
                                .py(px(4.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(if wb.thread_dropdown_open {
                                    theme::bg_selected()
                                } else {
                                    rgba(0x00000000).into()
                                })
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::bg_hover()))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let next = !this.thread_dropdown_open;
                                    this.close_agent_popovers();
                                    this.thread_dropdown_open = next;
                                    cx.notify();
                                }))
                                .child(
                                    Icon::new(VersyxIcon::Clock)
                                        .size(px(13.))
                                        .flex_none()
                                        .text_color(theme::text_dim()),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(theme::TEXT_SM))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(theme::text_white())
                                        .child(active_thread_title.clone()),
                                )
                                .child(
                                    Icon::new(IconName::ChevronDown)
                                        .size(px(12.))
                                        .flex_none()
                                        .text_color(theme::text_dim()),
                                ),
                        )
                        .when_some(rename_tid, |row, tid| {
                            row.child(
                                div()
                                    .id("thr-inline-rename-btn")
                                    .flex_none()
                                    .size(px(22.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_color(theme::text_dim())
                                    .cursor_pointer()
                                    .hover(|s| {
                                        s.bg(theme::bg_hover()).text_color(theme::text_white())
                                    })
                                    .tooltip(|window, cx| {
                                        Tooltip::new("Rename thread").build(window, cx)
                                    })
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.start_rename_thread(tid.clone(), window, cx);
                                    }))
                                    .child(Icon::new(VersyxIcon::Pencil).size(px(11.))),
                            )
                        })
                        .into_any_element()
                })
                .when(!is_renaming, |bar| {
                    bar.child(
                        div()
                            .id("thr-new-btn")
                            .flex_none()
                            .h(px(26.))
                            .px(px(8.))
                            .rounded(px(theme::RADIUS_SM))
                            .bg(theme::bg_pill())
                            .border_1()
                            .border_color(theme::border_hairline())
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .text_size(px(theme::TEXT_XS))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(theme::text_primary())
                            .cursor_pointer()
                            .hover(|s| {
                                s.bg(theme::bg_pill_hover())
                                    .border_color(theme::border_strong())
                                    .text_color(theme::text_white())
                            })
                            .tooltip(|window, cx| {
                                Tooltip::new("Start new thread (Ctrl+Shift+N)").build(window, cx)
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.create_new_thread(window, cx);
                            }))
                            .child(Icon::new(IconName::Plus).size(px(11.5)))
                            .child("New thread"),
                    )
                }),
        )
        // ---------------- 2. OPTIONAL READ-ONLY CROSS-HOST BANNER ----------------
        .when_some(other_host_banner, |root, (viewed_host, active_host)| {
            root.child(
                div()
                    .w_full()
                    .flex_none()
                    .bg(theme::amber_bg_dark())
                    .border_b_1()
                    .border_color(theme::amber_border())
                    .px(px(10.))
                    .py(px(5.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(11.))
                            .text_color(theme::amber_200())
                            .child(format!("Viewing {viewed_host} thread (read-only)")),
                    )
                    .child(
                        div()
                            .id("thr-exit-ro")
                            .flex_none()
                            .px(px(7.))
                            .py(px(2.))
                            .rounded(px(theme::RADIUS_XS))
                            .bg(theme::bg_pill())
                            .text_size(px(10.5))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(theme::text_white())
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::bg_pill_hover()))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.exit_readonly_other_host_thread(window, cx);
                            }))
                            .child(format!("← {active_host}")),
                    ),
            )
        })
        // ---------------- 3. OPTIONAL BRANCH PROVENANCE BAR ----------------
        .when_some(parent_thread_meta, |root, (pid, parent_title, exists)| {
            root.child(
                div()
                    .w_full()
                    .flex_none()
                    .bg(theme::bg_card())
                    .border_b_1()
                    .border_color(theme::border_subtle())
                    .px(px(12.))
                    .py(px(4.5))
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .child(
                        Icon::new(VersyxIcon::GitBranch)
                            .size(px(11.))
                            .flex_none()
                            .text_color(theme::signal_live_text()),
                    )
                    .child(
                        div()
                            .id("thr-branch-origin")
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(11.))
                            .text_color(if exists {
                                theme::text_secondary()
                            } else {
                                theme::text_dim()
                            })
                            .when(exists, |el| {
                                el.cursor_pointer()
                                    .hover(|s| s.text_color(theme::text_white()))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.select_thread(pid.clone(), window, cx);
                                    }))
                            })
                            .child(format!("Branched from \"{parent_title}\"")),
                    ),
            )
        })
        // ---------------- 4. CHRONOLOGICAL MESSAGE FEED + FLOATING PILL ----------------
        .child(
            div()
                .flex_1()
                .min_h(px(0.))
                .w_full()
                .flex()
                .flex_col()
                .overflow_hidden()
                .relative()
                .child(feed_scroll_el)
                .vertical_scrollbar(&wb.agent_feed_scroll)
                .when(show_new_messages_pill, |container| {
                    container.child(
                        div()
                            .absolute()
                            .bottom(px(10.))
                            .left_0()
                            .right_0()
                            .flex()
                            .justify_center()
                            .child(
                                div()
                                    .id("chat-scroll-new-pill")
                                    .px(px(10.))
                                    .py(px(4.5))
                                    .rounded(px(999.))
                                    .bg(theme::bg_elevated())
                                    .border_1()
                                    .border_color(theme::signal_live_border())
                                    .shadow_md()
                                    .flex()
                                    .items_center()
                                    .gap(px(5.))
                                    .text_size(px(theme::TEXT_XS))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::signal_live_text())
                                    .cursor_pointer()
                                    .hover(|s| {
                                        s.bg(theme::bg_pill_hover()).text_color(theme::text_white())
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.scroll_chat_to_bottom(cx);
                                    }))
                                    .child(Icon::new(VersyxIcon::ArrowDown).size(px(11.5)))
                                    .child("New messages"),
                            ),
                    )
                }),
        )
        // ---------------- 5. ANCHORED COMPOSER ----------------
        .when(!readonly_other_host, |root| {
            root.child(
                div()
                    .w_full()
                    .flex_none()
                    .bg(theme::bg_composer())
                    .border_t_1()
                    .border_color(theme::border_hairline())
                    .px(px(12.))
                    .pt(px(8.))
                    .pb(px(10.))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    // `/` Slash Playbook Popover (docked directly above composer box)
                    .when(!slash_items.is_empty(), |col| {
                        let sel_ix = wb.composer_slash_index.min(slash_items.len() - 1);
                        col.child(
                            div()
                                .w_full()
                                .rounded(px(theme::RADIUS_MD))
                                .bg(theme::bg_elevated())
                                .border_1()
                                .border_color(theme::border_strong())
                                .p(px(4.))
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .px(px(6.))
                                        .py(px(2.))
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(9.5))
                                        .text_color(theme::text_dim())
                                        .child("PLAYBOOKS · ↑↓ Enter to insert"),
                                )
                                .children(slash_items.iter().enumerate().map(|(ix, pb)| {
                                    let selected = ix == sel_ix;
                                    let is_seq =
                                        matches!(pb.kind, PlaybookKind::ActionSequence { .. });
                                    let desc = pb
                                        .description
                                        .as_deref()
                                        .map(|d| sanitize_single_line_text(d, 48))
                                        .filter(|d| !d.is_empty());
                                    div()
                                        .id(("comp-slash-opt", ix))
                                        .w_full()
                                        .px(px(7.))
                                        .py(px(5.))
                                        .rounded(px(theme::RADIUS_SM))
                                        .bg(if selected {
                                            theme::bg_selected()
                                        } else {
                                            rgba(0x00000000).into()
                                        })
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(6.))
                                        .cursor_pointer()
                                        .hover(|s| s.bg(theme::bg_hover()))
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation()
                                        })
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.apply_composer_slash_playbook(ix, window, cx);
                                        }))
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
                                                        .text_size(px(theme::TEXT_XS))
                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                        .text_color(theme::text_white())
                                                        .child(pb.name.clone()),
                                                )
                                                .when_some(desc, |dcol, d| {
                                                    dcol.child(
                                                        div()
                                                            .w_full()
                                                            .truncate()
                                                            .text_size(px(10.5))
                                                            .text_color(theme::text_dim())
                                                            .child(d),
                                                    )
                                                }),
                                        )
                                        .child(
                                            div()
                                                .flex_none()
                                                .px(px(4.))
                                                .py(px(0.5))
                                                .rounded(px(theme::RADIUS_XS))
                                                .bg(if is_seq {
                                                    theme::amber_bg()
                                                } else {
                                                    theme::bg_pill()
                                                })
                                                .font_family(theme::MONO_FONT)
                                                .text_size(px(9.))
                                                .text_color(if is_seq {
                                                    theme::amber_200()
                                                } else {
                                                    theme::text_muted()
                                                })
                                                .child(if is_seq { "SEQ" } else { "PROMPT" }),
                                        )
                                })),
                        )
                    })
                    // `@` Co-Agent Mention Popover
                    .when(!mention_items.is_empty(), |col| {
                        let sel_ix = wb.composer_mention_index.min(mention_items.len() - 1);
                        col.child(
                            div()
                                .w_full()
                                .rounded(px(theme::RADIUS_MD))
                                .bg(theme::bg_elevated())
                                .border_1()
                                .border_color(theme::border_strong())
                                .p(px(4.))
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .px(px(6.))
                                        .py(px(2.))
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(9.5))
                                        .text_color(theme::text_dim())
                                        .child("ADDRESS CO-AGENT · ↑↓ Enter"),
                                )
                                .children(mention_items.iter().enumerate().map(|(ix, opt)| {
                                    let selected = ix == sel_ix;
                                    match opt {
                                        ComposerMentionOption::LiveAgent { label, color, .. } => {
                                            let dot =
                                                theme::agent_color_hsla(Some(color.as_str()), 0xff);
                                            div()
                                                .id(("comp-mention-opt", ix))
                                                .w_full()
                                                .px(px(7.))
                                                .py(px(5.))
                                                .rounded(px(theme::RADIUS_SM))
                                                .bg(if selected {
                                                    theme::bg_selected()
                                                } else {
                                                    rgba(0x00000000).into()
                                                })
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .gap(px(6.))
                                                .cursor_pointer()
                                                .hover(|s| s.bg(theme::bg_hover()))
                                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                    cx.stop_propagation()
                                                })
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.apply_composer_mention(ix, window, cx);
                                                }))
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
                                                                .bg(dot),
                                                        )
                                                        .child(
                                                            div()
                                                                .min_w_0()
                                                                .truncate()
                                                                .text_size(px(theme::TEXT_XS))
                                                                .font_weight(
                                                                    gpui::FontWeight::MEDIUM,
                                                                )
                                                                .text_color(theme::text_white())
                                                                .child(format!("@{label}")),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .flex_none()
                                                        .font_family(theme::MONO_FONT)
                                                        .text_size(px(9.5))
                                                        .text_color(theme::signal_live_text())
                                                        .child("STEER"),
                                                )
                                                .into_any_element()
                                        }
                                        ComposerMentionOption::NewCoAgent => div()
                                            .id(("comp-mention-opt", ix))
                                            .w_full()
                                            .px(px(7.))
                                            .py(px(5.))
                                            .rounded(px(theme::RADIUS_SM))
                                            .bg(if selected {
                                                theme::bg_selected()
                                            } else {
                                                rgba(0x00000000).into()
                                            })
                                            .flex()
                                            .items_center()
                                            .gap(px(6.))
                                            .cursor_pointer()
                                            .hover(|s| s.bg(theme::bg_hover()))
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation()
                                            })
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.apply_composer_mention(ix, window, cx);
                                            }))
                                            .child(
                                                Icon::new(IconName::Plus)
                                                    .size(px(11.5))
                                                    .text_color(theme::signal_live_text()),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(theme::TEXT_XS))
                                                    .font_weight(gpui::FontWeight::MEDIUM)
                                                    .text_color(theme::text_primary())
                                                    .child("Spawn New Co-Agent…"),
                                            )
                                            .into_any_element(),
                                    }
                                })),
                        )
                    })
                    // Active Reply Quote Strip (`↩ Replying to Agent 1: "..." [×]`)
                    .when_some(wb.reply_target.as_ref(), |col, rt| {
                        col.child(
                            div()
                                .w_full()
                                .px(px(8.))
                                .py(px(4.5))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(theme::bg_card())
                                .border_1()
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
                                        .gap(px(5.))
                                        .child(
                                            div()
                                                .flex_none()
                                                .w(px(2.))
                                                .h(px(14.))
                                                .rounded(px(1.))
                                                .bg(theme::signal_live()),
                                        )
                                        .child(
                                            Icon::new(VersyxIcon::Reply)
                                                .size(px(11.))
                                                .flex_none()
                                                .text_color(theme::text_dim()),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .text_size(px(11.))
                                                .text_color(theme::text_secondary())
                                                .child(format!(
                                                    "{}: {}",
                                                    rt.author_label, rt.preview
                                                )),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("comp-reply-clear")
                                        .flex_none()
                                        .size(px(18.))
                                        .rounded(px(theme::RADIUS_XS))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_color(theme::text_dim())
                                        .cursor_pointer()
                                        .hover(|s| {
                                            s.bg(theme::bg_hover()).text_color(theme::text_white())
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.reply_target = None;
                                            cx.notify();
                                        }))
                                        .child(Icon::new(IconName::Close).size(px(10.))),
                                ),
                        )
                    })
                    // Active `@Agent` Target Chip
                    .when_some(wb.composer_target_agent.as_ref(), |col, tgt| {
                        col.child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .gap(px(5.))
                                .child(
                                    div()
                                        .px(px(7.))
                                        .py(px(2.))
                                        .rounded(px(theme::RADIUS_SM))
                                        .bg(theme::signal_live_bg())
                                        .border_1()
                                        .border_color(theme::signal_live_border())
                                        .flex()
                                        .items_center()
                                        .gap(px(5.))
                                        .child(
                                            div()
                                                .font_family(theme::MONO_FONT)
                                                .text_size(px(10.5))
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(theme::signal_live_text())
                                                .child(format!("Steering @{tgt}")),
                                        )
                                        .child(
                                            div()
                                                .id("comp-target-clear")
                                                .size(px(14.))
                                                .rounded(px(theme::RADIUS_XS))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .text_color(theme::signal_live_text())
                                                .cursor_pointer()
                                                .hover(|s| s.text_color(theme::text_white()))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.composer_target_agent = None;
                                                    cx.notify();
                                                }))
                                                .child(Icon::new(IconName::Close).size(px(9.5))),
                                        ),
                                ),
                        )
                    })
                    // Unified Dark Rounded Composer Box
                    .child(
                        div()
                            .w_full()
                            .rounded(px(8.))
                            .bg(theme::bg_composer_box())
                            .border_1()
                            .border_color(if composer_focused {
                                theme::border_strong()
                            } else {
                                theme::border_hairline()
                            })
                            .flex()
                            .flex_col()
                            .overflow_hidden()
                            .child(theme::styled_composer_textarea(
                                &wb.agent_goal_input,
                                58.,
                            ))
                            // Bottom controls bar inside composer box
                            .child(
                                div()
                                    .w_full()
                                    .px(px(8.))
                                    .pb(px(7.))
                                    .pt(px(3.))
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
                                            .gap(px(4.))
                                            // Provider switch pill
                                            .child(
                                                div()
                                                    .id("comp-provider-btn")
                                                    .min_w_0()
                                                    .px(px(6.))
                                                    .py(px(3.))
                                                    .rounded(px(theme::RADIUS_SM))
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(5.))
                                                    .cursor_pointer()
                                                    .hover(|s| {
                                                        s.bg(theme::bg_hover())
                                                            .text_color(theme::text_white())
                                                    })
                                                    .tooltip(|window, cx| {
                                                        Tooltip::new("Switch AI provider & model")
                                                            .build(window, cx)
                                                    })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.save_current_thread_scroll_offset();
                                                        this.close_agent_popovers();
                                                        let subtab = match active_provider {
                                                            ProviderId::Anthropic => {
                                                                ProvidersSubTab::Anthropic
                                                            }
                                                            ProviderId::OpenAISub => {
                                                                ProvidersSubTab::OpenAISub
                                                            }
                                                            ProviderId::Gemini => {
                                                                ProvidersSubTab::Gemini
                                                            }
                                                            ProviderId::OpenAICompat => {
                                                                ProvidersSubTab::OpenAICompat
                                                            }
                                                            ProviderId::LocalHarness => {
                                                                ProvidersSubTab::LocalHarness
                                                            }
                                                            ProviderId::Ollama => {
                                                                ProvidersSubTab::Ollama
                                                            }
                                                        };
                                                        this.sidebar_tab = SidebarTab::Providers;
                                                        this.select_provider_card(
                                                            subtab,
                                                            active_provider,
                                                            cx,
                                                        );
                                                    }))
                                                    .child(
                                                        Icon::new(IconName::Bot)
                                                            .size(px(13.))
                                                            .flex_none()
                                                            .text_color(theme::text_muted()),
                                                    )
                                                    .child(
                                                        div()
                                                            .min_w_0()
                                                            .truncate()
                                                            .text_size(px(theme::TEXT_XS))
                                                            .font_weight(gpui::FontWeight::MEDIUM)
                                                            .text_color(theme::text_secondary())
                                                            .child(provider_badge),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .flex_none()
                                                    .w(px(1.))
                                                    .h(px(13.))
                                                    .bg(theme::toolbar_divider()),
                                            )
                                            // `[⚡ Auto ▾]` Autonomy + Grid + UI Tree + Max Steps popover trigger
                                            .child(
                                                div()
                                                    .id("comp-mode-btn")
                                                    .flex_none()
                                                    .px(px(6.))
                                                    .py(px(3.))
                                                    .rounded(px(theme::RADIUS_SM))
                                                    .bg(if wb.composer_mode_popover_open {
                                                        theme::bg_selected()
                                                    } else {
                                                        rgba(0x00000000).into()
                                                    })
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(4.))
                                                    .cursor_pointer()
                                                    .hover(|s| s.bg(theme::bg_hover()))
                                                    .tooltip(|window, cx| {
                                                        Tooltip::new(
                                                            "Autonomy mode, vision grid, UI tree & max steps",
                                                        )
                                                        .build(window, cx)
                                                    })
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        let next = !this.composer_mode_popover_open;
                                                        this.close_agent_popovers();
                                                        this.composer_mode_popover_open = next;
                                                        cx.notify();
                                                    }))
                                                    .child(
                                                        Icon::new(VersyxIcon::Zap)
                                                            .size(px(12.))
                                                            .flex_none()
                                                            .text_color(
                                                                if wb.agent_autonomy_mode
                                                                    == AutonomyMode::Confirm
                                                                {
                                                                    theme::amber_300()
                                                                } else {
                                                                    theme::text_muted()
                                                                },
                                                            ),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(theme::TEXT_XS))
                                                            .font_weight(gpui::FontWeight::MEDIUM)
                                                            .text_color(
                                                                if wb.agent_autonomy_mode
                                                                    == AutonomyMode::Confirm
                                                                {
                                                                    theme::amber_200()
                                                                } else {
                                                                    theme::text_secondary()
                                                                },
                                                            )
                                                            .child(autonomy_label),
                                                    )
                                                    .child(
                                                        Icon::new(IconName::ChevronDown)
                                                            .size(px(11.))
                                                            .flex_none()
                                                            .text_color(theme::text_dim()),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex_none()
                                            .flex()
                                            .items_center()
                                            .gap(px(8.))
                                            .child(
                                                div()
                                                    .text_size(px(11.))
                                                    .text_color(theme::text_dim())
                                                    .child(if can_send {
                                                        "Ctrl + Enter"
                                                    } else {
                                                        "No session"
                                                    }),
                                            )
                                            .child(if at_agent_cap && is_running && !steering_live {
                                                div()
                                                    .id("ag-stop-btn")
                                                    .size(px(28.))
                                                    .rounded(px(6.))
                                                    .bg(theme::rose_bg())
                                                    .border_1()
                                                    .border_color(theme::rose_border())
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .text_size(px(11.))
                                                    .text_color(theme::rose_200())
                                                    .cursor_pointer()
                                                    .hover(|s| {
                                                        s.bg(rgba(0xef444444))
                                                            .text_color(theme::text_white())
                                                    })
                                                    .tooltip(|window, cx| {
                                                        Tooltip::new("Stop active execution (Esc)")
                                                            .build(window, cx)
                                                    })
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        if let Some(sid) =
                                                            this.active_session_id.clone()
                                                        {
                                                            this.stop_agent_run_for_session(
                                                                &sid, false, cx,
                                                            );
                                                        }
                                                    }))
                                                    .child("■")
                                                    .into_any_element()
                                            } else {
                                                div()
                                                    .id("ag-run-btn")
                                                    .size(px(28.))
                                                    .rounded(px(6.))
                                                    .bg(if can_send {
                                                        theme::bg_send_cta()
                                                    } else {
                                                        theme::bg_pill()
                                                    })
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .when(can_send, |b| {
                                                        b.cursor_pointer().hover(|s| {
                                                            s.bg(theme::bg_send_cta_hover())
                                                        })
                                                    })
                                                    .tooltip(move |window, cx| {
                                                        Tooltip::new(if steering_live {
                                                            "Steer live co-agent (Ctrl+Enter)"
                                                        } else {
                                                            "Send message (Ctrl+Enter)"
                                                        })
                                                        .build(window, cx)
                                                    })
                                                    .on_click(cx.listener(
                                                        |this, _, window, cx| {
                                                            if this.active_session.is_none() {
                                                                this.show_toast(
                                                                    "Connect to a Windows target first",
                                                                    "warning",
                                                                    cx,
                                                                );
                                                                return;
                                                            }
                                                            this.start_agent_run(window, cx);
                                                        },
                                                    ))
                                                    .child(
                                                        Icon::new(VersyxIcon::ArrowUp)
                                                            .size(px(14.))
                                                            .text_color(if can_send {
                                                                theme::text_white()
                                                            } else {
                                                                theme::text_dim()
                                                            }),
                                                    )
                                                    .into_any_element()
                                            }),
                                    ),
                            ),
                    ),
            )
        })
}

fn host_display_name(wb: &VersyxDeskWorkbench, host_id: &str) -> String {
    if let Some(h) = wb.hosts.iter().find(|h| h.id == host_id) {
        return sanitize_single_line_text(&h.name, 22);
    }
    if let Some(s) = wb.sessions.iter().find(|s| s.host_id == host_id) {
        return sanitize_single_line_text(&s.host_name, 22);
    }
    sanitize_single_line_text(host_id, 16)
}

fn render_empty_chat_state(
    wb: &VersyxDeskWorkbench,
    has_session: bool,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement + use<> {
    let active_hid = wb.active_session.as_ref().map(|s| s.host.id.as_str());
    let quick_playbooks: Vec<_> = wb
        .playbooks
        .iter()
        .filter(|pb| {
            pb.params.is_empty()
                && match (pb.host_id.as_deref(), active_hid) {
                    (None, _) => true,
                    (Some(hid), Some(cur)) => hid == cur,
                    (Some(_), None) => false,
                }
        })
        .take(3)
        .cloned()
        .collect();

    div()
        .w_full()
        .py(px(28.))
        .px(px(8.))
        .flex()
        .flex_col()
        .items_center()
        .gap(px(10.))
        .child(
            div()
                .size(px(34.))
                .rounded(px(8.))
                .bg(theme::signal_live_bg())
                .border_1()
                .border_color(theme::signal_live_border())
                .flex()
                .items_center()
                .justify_center()
                .child(
                    Icon::new(IconName::Bot)
                        .size(px(17.))
                        .text_color(theme::signal_live_text()),
                ),
        )
        .child(
            div()
                .text_size(px(theme::TEXT_SM))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(theme::text_white())
                .child(if has_session {
                    "Start a task thread"
                } else {
                    "Connect to a Windows host"
                }),
        )
        .child(
            div()
                .max_w(px(290.))
                .text_size(px(theme::TEXT_XS))
                .line_height(px(18.))
                .text_color(theme::text_muted())
                .child(if has_session {
                    "Each thread keeps its own conversation history and context. Type / for playbooks or @ to steer a co-agent."
                } else if wb.is_sandbox_enabled() {
                    "Launch the built-in Sandbox or connect a remote Windows PC to collaborate with your AI agent."
                } else {
                    "Connect a remote Windows PC to start a conversation thread with your AI agent."
                }),
        )
        .when(has_session && !quick_playbooks.is_empty(), |col| {
            col.child(
                div()
                    .w_full()
                    .pt(px(6.))
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .children(quick_playbooks.into_iter().enumerate().map(|(ix, pb)| {
                        let pb_click = pb.clone();
                        div()
                            .id(("chat-quick-pb", ix))
                            .w_full()
                            .px(px(10.))
                            .py(px(7.))
                            .rounded(px(theme::RADIUS_MD))
                            .bg(theme::bg_card())
                            .border_1()
                            .border_color(theme::border_subtle())
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(6.))
                            .cursor_pointer()
                            .hover(|s| {
                                s.bg(theme::bg_card_hover())
                                    .border_color(theme::border_hairline())
                            })
                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                GlobalState::suppress_text_selection(cx);
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.trigger_playbook(&pb_click, window, cx);
                            }))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(theme::TEXT_XS))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::text_primary())
                                    .child(pb.name),
                            )
                            .child(
                                Icon::new(IconName::ChevronRight)
                                    .size(px(12.))
                                    .flex_none()
                                    .text_color(theme::text_dim()),
                            )
                    })),
            )
        })
}

fn render_thread_message_item(
    wb: &VersyxDeskWorkbench,
    thread_id: &str,
    ix: usize,
    msg: &ThreadMessage,
    readonly: bool,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement + use<> {
    let msg_hash = stable_hash_id(&format!("{}:{}:{}", thread_id, msg.id, ix));
    let is_highlighted = wb
        .highlighted_message_id
        .as_ref()
        .is_some_and(|(id, _)| id == &msg.id);

    match msg.role {
        ThreadMessageRole::User => {
            render_user_message_bubble(wb, thread_id, msg_hash, msg, is_highlighted, readonly, cx)
                .into_any_element()
        }
        ThreadMessageRole::Assistant => render_assistant_turn(
            wb,
            thread_id,
            msg_hash,
            msg,
            is_highlighted,
            readonly,
            cx,
        )
        .into_any_element(),
        ThreadMessageRole::System => div()
            .w_full()
            .px(px(8.))
            .py(px(5.))
            .rounded(px(theme::RADIUS_SM))
            .bg(theme::bg_card())
            .border_1()
            .border_color(theme::border_subtle())
            .text_size(px(theme::TEXT_XS))
            .text_color(theme::text_muted())
            .child(msg.content.clone())
            .into_any_element(),
    }
}

fn render_user_message_bubble(
    wb: &VersyxDeskWorkbench,
    thread_id: &str,
    msg_hash: usize,
    msg: &ThreadMessage,
    is_highlighted: bool,
    readonly: bool,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement + use<> {
    let msg_id_ctx = msg.id.clone();
    let run_id_ctx = msg.run_id.clone();
    let msg_id_reply = msg.id.clone();
    let msg_id_branch = msg.id.clone();
    let tid_branch = thread_id.to_string();
    let msg_id_copy = msg.id.clone();
    let content_save = msg.content.clone();
    let msg_id_menu = msg.id.clone();
    let run_id_menu = msg.run_id.clone();
    let copied = wb.is_copied(&format!("msg:{}", msg.id));

    let reply_quote = msg
        .reply_quote_preview
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|preview| (msg.reply_to_message_id.clone(), preview.to_string()));

    let target_agent = msg
        .target_agent_label
        .as_deref()
        .map(|s| sanitize_single_line_text(s, 24))
        .filter(|s| !s.is_empty());

    let has_backticks = msg.content.contains('`');

    div()
        .w_full()
        .flex()
        .flex_col()
        .items_end()
        .gap(px(4.))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, evt: &MouseDownEvent, window, cx| {
                show_thread_message_context_menu(
                    this,
                    Some(msg_id_ctx.clone()),
                    run_id_ctx.clone(),
                    evt.position,
                    window,
                    cx,
                );
                cx.stop_propagation();
            }),
        )
        .child(
            div()
                .max_w(relative(0.88))
                .min_w_0()
                .rounded(px(8.))
                .bg(theme::bg_user_bubble())
                .border_1()
                .border_color(if is_highlighted {
                    theme::signal_live_border()
                } else {
                    theme::border_user_bubble()
                })
                .px(px(12.))
                .py(px(8.5))
                .flex()
                .flex_col()
                .gap(px(6.))
                // Optional quoted reply reference (`| ↩ Should I try a backup first?`)
                .when_some(reply_quote, |bubble, (target_mid, quote_txt)| {
                    bubble.child(
                        div()
                            .id(("msg-quote-jump", msg_hash))
                            .w_full()
                            .min_w_0()
                            .pl(px(8.))
                            .py(px(1.))
                            .border_l_2()
                            .border_color(theme::signal_live())
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .when(target_mid.is_some(), |el| {
                                el.cursor_pointer().hover(|s| s.bg(theme::bg_white_03()))
                            })
                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                GlobalState::suppress_text_selection(cx);
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(ref mid) = target_mid {
                                    this.jump_to_thread_message(mid, cx);
                                }
                            }))
                            .child(
                                Icon::new(VersyxIcon::Reply)
                                    .size(px(10.5))
                                    .flex_none()
                                    .text_color(theme::text_dim()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(11.5))
                                    .text_color(theme::text_muted())
                                    .child(quote_txt),
                            ),
                    )
                })
                // Optional `@Agent` badge
                .when_some(target_agent, |bubble, tgt| {
                    bubble.child(
                        div()
                            .flex()
                            .items_center()
                            .child(
                                div()
                                    .px(px(5.))
                                    .py(px(0.5))
                                    .rounded(px(theme::RADIUS_XS))
                                    .bg(theme::signal_live_bg())
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(10.))
                                    .text_color(theme::signal_live_text())
                                    .child(format!("@{tgt}")),
                            ),
                    )
                })
                // Selectable user message content (inline backtick code rendered cleanly!)
                .child(if has_backticks {
                    div()
                        .w_full()
                        .min_w_0()
                        .child(render_markdown(
                            msg_hash,
                            &msg.content,
                            MarkdownVariant::Response,
                        ))
                        .into_any_element()
                } else {
                    div()
                        .w_full()
                        .min_w_0()
                        .cursor_text()
                        .child(
                            Label::new(msg.content.clone())
                                .id(("msg-user-txt", msg_hash))
                                .selectable(true)
                                .w_full()
                                .min_w_0()
                                .text_size(px(theme::TEXT_SM))
                                .line_height(px(19.5))
                                .text_color(theme::text_white()),
                        )
                        .into_any_element()
                }),
        )
        // Compact hover-friendly action row under user bubble
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(4.))
                .when(!readonly, |row| {
                    row.child(
                        div()
                            .id(("msg-u-reply", msg_hash))
                            .px(px(5.))
                            .py(px(1.5))
                            .rounded(px(theme::RADIUS_XS))
                            .flex()
                            .items_center()
                            .gap(px(3.))
                            .text_size(px(10.5))
                            .text_color(theme::text_dim())
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_primary()))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                GlobalState::suppress_text_selection(cx);
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.set_reply_target_message(&msg_id_reply, window, cx);
                            }))
                            .child(Icon::new(VersyxIcon::Reply).size(px(10.5)))
                            .child("Reply"),
                    )
                })
                .child(
                    div()
                        .id(("msg-u-branch", msg_hash))
                        .px(px(5.))
                        .py(px(1.5))
                        .rounded(px(theme::RADIUS_XS))
                        .flex()
                        .items_center()
                        .gap(px(3.))
                        .text_size(px(10.5))
                        .text_color(theme::text_dim())
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_primary()))
                        .tooltip(|window, cx| {
                            Tooltip::new("Branch a new thread from this message").build(window, cx)
                        })
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            GlobalState::suppress_text_selection(cx);
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.branch_thread_from_message(&tid_branch, &msg_id_branch, window, cx);
                        }))
                        .child(Icon::new(VersyxIcon::GitBranch).size(px(10.5)))
                        .child("Branch"),
                )
                .child(
                    div()
                        .id(("msg-u-copy", msg_hash))
                        .size(px(20.))
                        .rounded(px(theme::RADIUS_XS))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(if copied {
                            theme::signal_live_text()
                        } else {
                            theme::text_dim()
                        })
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_primary()))
                        .tooltip(|window, cx| Tooltip::new("Copy message").build(window, cx))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            GlobalState::suppress_text_selection(cx);
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.copy_thread_message_by_id(&msg_id_copy, cx);
                        }))
                        .child(
                            Icon::new(if copied {
                                IconName::Check
                            } else {
                                IconName::Copy
                            })
                            .size(px(10.5)),
                        ),
                )
                .child(
                    div()
                        .id(("msg-u-pb", msg_hash))
                        .size(px(20.))
                        .rounded(px(theme::RADIUS_XS))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(theme::text_dim())
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_primary()))
                        .tooltip(|window, cx| {
                            Tooltip::new("Save prompt as Playbook").build(window, cx)
                        })
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            GlobalState::suppress_text_selection(cx);
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let title: String = content_save
                                .chars()
                                .take(40)
                                .collect::<String>()
                                .trim()
                                .to_string();
                            this.open_new_playbook_editor(
                                Some(content_save.clone()),
                                (!title.is_empty()).then_some(title),
                                window,
                                cx,
                            );
                        }))
                        .child(Icon::new(IconName::Plus).size(px(10.5))),
                )
                .child(
                    div()
                        .id(("msg-u-more", msg_hash))
                        .size(px(20.))
                        .rounded(px(theme::RADIUS_XS))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(theme::text_dim())
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_primary()))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, evt: &MouseDownEvent, window, cx| {
                                GlobalState::suppress_text_selection(cx);
                                show_thread_message_context_menu(
                                    this,
                                    Some(msg_id_menu.clone()),
                                    run_id_menu.clone(),
                                    evt.position,
                                    window,
                                    cx,
                                );
                                cx.stop_propagation();
                            }),
                        )
                        .child(Icon::new(VersyxIcon::Ellipsis).size(px(11.))),
                ),
        )
}

fn render_assistant_turn(
    wb: &VersyxDeskWorkbench,
    thread_id: &str,
    msg_hash: usize,
    msg: &ThreadMessage,
    is_highlighted: bool,
    readonly: bool,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement + use<> {
    let linked_run = msg.run_id.as_deref().and_then(|rid| {
        wb.active_runs
            .iter()
            .chain(wb.run_history.iter())
            .find(|r| r.run_id == rid)
    });
    let is_live = linked_run.is_some_and(|r| r.status.is_live());

    let agent_name = msg
        .agent_label
        .as_deref()
        .or_else(|| linked_run.and_then(|r| r.agent_label.as_deref()))
        .map(|s| sanitize_single_line_text(s, 24))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Agent".to_string());
    let model_name = msg
        .model
        .as_deref()
        .or_else(|| linked_run.map(|r| r.model.as_str()))
        .map(short_model_display)
        .filter(|s| !s.is_empty());
    let time_hhmm = format_time_hhmm(&msg.created_at);

    let agent_color_hex = msg
        .agent_color
        .as_deref()
        .or_else(|| linked_run.and_then(|r| r.agent_color.as_deref()));
    let icon_fg = theme::agent_color_hsla(agent_color_hex, 0xff);
    let icon_bg = theme::agent_color_hsla(agent_color_hex, 0x20);
    let icon_border = theme::agent_color_hsla(agent_color_hex, 0x55);

    let body_text = if !msg.content.trim().is_empty() {
        Some(msg.content.clone())
    } else {
        linked_run.and_then(|r| {
            r.final_summary
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        })
    };

    let error_text = msg
        .execution_summary
        .as_ref()
        .and_then(|s| s.error.as_deref())
        .or_else(|| linked_run.and_then(|r| r.error.as_deref()))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let live_progress_text: Option<String> = if is_live {
        linked_run.map(|r| {
            if r.status == AgentRunStatus::AwaitingApproval {
                "Waiting for your approval…".to_string()
            } else if let Some(last_step) = r.steps.last() {
                let act = last_step
                    .action_summary
                    .as_deref()
                    .unwrap_or("Thinking…");
                if r.tool_call_count > 0 {
                    format!(
                        "{act} ({} tool{})…",
                        r.tool_call_count,
                        if r.tool_call_count == 1 { "" } else { "s" }
                    )
                } else {
                    format!("Step {} · {act}…", last_step.step_number)
                }
            } else if r.tool_call_count > 0 {
                format!(
                    "Running ({} tool{})…",
                    r.tool_call_count,
                    if r.tool_call_count == 1 { "" } else { "s" }
                )
            } else {
                "Thinking…".to_string()
            }
        })
    } else {
        None
    };

    // Execution summary pill (`✓ 6 steps · 57.3s ›` / `✓ 6 tools · 57.3s ›`)
    let exec_summary_display: Option<(String, IconName, gpui::Hsla, String)> = {
        let target_run_id = msg
            .execution_summary
            .as_ref()
            .map(|s| s.run_id.clone())
            .or_else(|| msg.run_id.clone());
        target_run_id.map(|rid| {
            let (status, steps, tools, dur_ms) = if let Some(ref s) = msg.execution_summary {
                let live_tools = linked_run.map(|r| r.tool_call_count).unwrap_or(0);
                let live_steps = linked_run.map(|r| r.steps.len() as u32).unwrap_or(0);
                let dur = s.duration_ms.or_else(|| linked_run.and_then(run_total_duration_ms));
                (
                    linked_run.map(|r| r.status).unwrap_or(s.status),
                    s.step_count.max(live_steps),
                    s.tool_call_count.max(live_tools),
                    dur,
                )
            } else if let Some(r) = linked_run {
                (
                    r.status,
                    r.steps.len() as u32,
                    r.tool_call_count,
                    run_total_duration_ms(r),
                )
            } else {
                (AgentRunStatus::Completed, 0, 0, None)
            };

            let (icon, col) = match status {
                AgentRunStatus::Completed => (IconName::CircleCheck, theme::signal_live_text()),
                AgentRunStatus::Error => (IconName::CircleX, theme::rose_300()),
                AgentRunStatus::Stopped => (IconName::CircleX, theme::text_muted()),
                AgentRunStatus::AwaitingApproval => (IconName::TriangleAlert, theme::amber_300()),
                AgentRunStatus::Running | AgentRunStatus::Paused => {
                    (IconName::LoaderCircle, theme::signal_live())
                }
            };

            let unit_part = if tools > 0 && steps <= 1 {
                format!("{tools} tool{}", if tools == 1 { "" } else { "s" })
            } else if steps > 0 {
                format!("{steps} step{}", if steps == 1 { "" } else { "s" })
            } else if tools > 0 {
                format!("{tools} tool{}", if tools == 1 { "" } else { "s" })
            } else if status.is_live() {
                "Running".to_string()
            } else {
                match status {
                    AgentRunStatus::Error => "Failed".to_string(),
                    AgentRunStatus::Stopped => "Stopped".to_string(),
                    _ => "Activity".to_string(),
                }
            };

            let label = match dur_ms.map(format_duration_ms) {
                Some(dur) => format!("{unit_part} · {dur}"),
                None => unit_part,
            };
            (rid, icon, col, label)
        })
    };

    let msg_id_ctx = msg.id.clone();
    let run_id_ctx = msg.run_id.clone();
    let msg_id_reply = msg.id.clone();
    let msg_id_branch = msg.id.clone();
    let tid_branch = thread_id.to_string();
    let msg_id_copy = msg.id.clone();
    let msg_id_menu = msg.id.clone();
    let run_id_menu = msg.run_id.clone();
    let copied = wb.is_copied(&format!("msg:{}", msg.id));

    div()
        .w_full()
        .min_w_0()
        .when(is_highlighted, |el| {
            el.pl(px(8.))
                .border_l_2()
                .border_color(theme::signal_live())
        })
        .flex()
        .flex_col()
        .gap(px(5.))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, evt: &MouseDownEvent, window, cx| {
                show_thread_message_context_menu(
                    this,
                    Some(msg_id_ctx.clone()),
                    run_id_ctx.clone(),
                    evt.position,
                    window,
                    cx,
                );
                cx.stop_propagation();
            }),
        )
        // Row 1: Identity header (`[Bot] Agent 1  Codex · 13:17`   `↩ Reply  [Copy] [⑂]`)
        .child(
            div()
                .w_full()
                .min_w_0()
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
                        .gap(px(7.))
                        .child(
                            div()
                                .flex_none()
                                .size(px(22.))
                                .rounded(px(5.))
                                .bg(icon_bg)
                                .border_1()
                                .border_color(icon_border)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(Icon::new(IconName::Bot).size(px(13.)).text_color(icon_fg)),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_size(px(theme::TEXT_SM))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(theme::text_white())
                                .child(agent_name),
                        )
                        .when_some(model_name, |row, model| {
                            row.child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(theme::TEXT_XS))
                                    .text_color(theme::text_muted())
                                    .child(model),
                            )
                        })
                        .when(!time_hhmm.is_empty(), |row| {
                            row.child(
                                div()
                                    .flex_none()
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(11.))
                                    .text_color(theme::text_dim())
                                    .child(format!("· {time_hhmm}")),
                            )
                        }),
                )
                // Right-aligned hover/quick actions (`↩ Reply`, `Copy`, `Branch`, `...`)
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(2.))
                        .when(!readonly, |row| {
                            row.child(
                                div()
                                    .id(("msg-a-reply", msg_hash))
                                    .px(px(5.))
                                    .py(px(2.))
                                    .rounded(px(theme::RADIUS_XS))
                                    .flex()
                                    .items_center()
                                    .gap(px(3.5))
                                    .text_size(px(11.))
                                    .text_color(theme::text_muted())
                                    .cursor_pointer()
                                    .hover(|s| {
                                        s.bg(theme::bg_hover()).text_color(theme::text_white())
                                    })
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        GlobalState::suppress_text_selection(cx);
                                    })
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.set_reply_target_message(&msg_id_reply, window, cx);
                                    }))
                                    .child(Icon::new(VersyxIcon::Reply).size(px(11.)))
                                    .child("Reply"),
                            )
                        })
                        .child(
                            div()
                                .id(("msg-a-copy", msg_hash))
                                .size(px(21.))
                                .rounded(px(theme::RADIUS_XS))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_color(if copied {
                                    theme::signal_live_text()
                                } else {
                                    theme::text_dim()
                                })
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_white()))
                                .tooltip(|window, cx| {
                                    Tooltip::new("Copy response").build(window, cx)
                                })
                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    GlobalState::suppress_text_selection(cx);
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.copy_thread_message_by_id(&msg_id_copy, cx);
                                }))
                                .child(
                                    Icon::new(if copied {
                                        IconName::Check
                                    } else {
                                        IconName::Copy
                                    })
                                    .size(px(11.)),
                                ),
                        )
                        .child(
                            div()
                                .id(("msg-a-branch", msg_hash))
                                .size(px(21.))
                                .rounded(px(theme::RADIUS_XS))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_color(theme::text_dim())
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_white()))
                                .tooltip(|window, cx| {
                                    Tooltip::new("Branch a new thread from here").build(window, cx)
                                })
                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    GlobalState::suppress_text_selection(cx);
                                })
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.branch_thread_from_message(
                                        &tid_branch,
                                        &msg_id_branch,
                                        window,
                                        cx,
                                    );
                                }))
                                .child(Icon::new(VersyxIcon::GitBranch).size(px(11.))),
                        )
                        .child(
                            div()
                                .id(("msg-a-more", msg_hash))
                                .size(px(21.))
                                .rounded(px(theme::RADIUS_XS))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_color(theme::text_dim())
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_white()))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, evt: &MouseDownEvent, window, cx| {
                                        GlobalState::suppress_text_selection(cx);
                                        show_thread_message_context_menu(
                                            this,
                                            Some(msg_id_menu.clone()),
                                            run_id_menu.clone(),
                                            evt.position,
                                            window,
                                            cx,
                                        );
                                        cx.stop_propagation();
                                    }),
                                )
                                .child(Icon::new(VersyxIcon::Ellipsis).size(px(11.5))),
                        ),
                ),
        )
        // Row 2: Borderless response body, indented neatly beneath `Agent 1`
        .child(
            div()
                .w_full()
                .min_w_0()
                .pl(px(29.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .when_some(body_text, |col, txt| {
                    col.child(
                        div()
                            .w_full()
                            .min_w_0()
                            .child(render_markdown(msg_hash, &txt, MarkdownVariant::Response)),
                    )
                })
                .when_some(live_progress_text, |col, prog| {
                    col.child(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                Icon::new(IconName::LoaderCircle)
                                    .size(px(12.))
                                    .flex_none()
                                    .text_color(theme::signal_live()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(theme::TEXT_XS))
                                    .text_color(theme::text_muted())
                                    .child(prog),
                            ),
                    )
                })
                .when_some(error_text, |col, err| {
                    let err_copy_tag = format!("msg-err:{}", msg.id);
                    let err_for_copy = err.clone();
                    col.child(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(theme::rose_bg())
                                    .border_1()
                                    .border_color(theme::rose_border())
                                    .p(px(8.))
                                    .cursor_text()
                                    .child(
                                        Label::new(err)
                                            .id(("msg-a-err", msg_hash))
                                            .selectable(true)
                                            .w_full()
                                            .min_w_0()
                                            .text_size(px(theme::TEXT_XS))
                                            .line_height(px(17.))
                                            .text_color(theme::rose_200()),
                                    ),
                            )
                            .child(
                                div().flex().items_center().child(render_copy_response_button(
                                    wb,
                                    ("msg-copy-err", msg_hash),
                                    err_copy_tag,
                                    err_for_copy,
                                    cx,
                                )),
                            ),
                    )
                })
                // Clickable Execution Summary (`✓ 6 steps · 57.3s ›`) -> opens Activity filtered to run_id
                .when_some(exec_summary_display, |col, (rid, icon, col_hsla, label)| {
                    col.child(
                        div()
                            .flex()
                            .items_center()
                            .child(
                                div()
                                    .id(("msg-exec-sum", msg_hash))
                                    .px(px(5.))
                                    .py(px(2.5))
                                    .ml(px(-5.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .flex()
                                    .items_center()
                                    .gap(px(5.))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::bg_hover()))
                                    .tooltip(|window, cx| {
                                        Tooltip::new("Inspect tool calls & steps in Activity")
                                            .build(window, cx)
                                    })
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        GlobalState::suppress_text_selection(cx);
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.open_activity_for_run(rid.clone(), cx);
                                    }))
                                    .child(
                                        Icon::new(icon)
                                            .size(px(12.5))
                                            .flex_none()
                                            .text_color(col_hsla),
                                    )
                                    .child(
                                        div()
                                            .font_family(theme::MONO_FONT)
                                            .text_size(px(11.5))
                                            .text_color(theme::text_muted())
                                            .child(label),
                                    )
                                    .child(
                                        Icon::new(IconName::ChevronRight)
                                            .size(px(11.5))
                                            .flex_none()
                                            .text_color(theme::text_dim()),
                                    ),
                            ),
                    )
                }),
        )
}

pub(crate) fn render_thread_dropdown_overlay(
    wb: &VersyxDeskWorkbench,
    active_thread_id: Option<String>,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement + use<> {
    let show_all = wb.thread_dropdown_all_hosts;
    let threads: Vec<&ConversationThread> = if show_all {
        wb.threads_cache
            .iter()
            .filter(|t| !t.archived)
            .collect()
    } else {
        wb.threads_for_active_host()
    };
    let has_other_hosts = {
        let active_hid = wb.active_thread_host_id();
        wb.threads_cache
            .iter()
            .any(|t| !t.archived && active_hid.as_deref() != Some(t.host_id.as_str()))
    };
    let live_thread_ids: std::collections::HashSet<&str> = wb
        .active_runs
        .iter()
        .filter(|r| r.status.is_live())
        .filter_map(|r| r.thread_id.as_deref())
        .collect();

    div()
        .absolute()
        .inset_0()
        .child(
            div()
                .id("thr-dd-backdrop")
                .absolute()
                .inset_0()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.thread_dropdown_open = false;
                        cx.notify();
                    }),
                ),
        )
        .child(
            div()
                .absolute()
                .top(px(36.))
                .bottom(px(48.))
                .left(px(8.))
                .right(px(8.))
                .flex()
                .flex_col()
                .justify_start()
                .child(
                    div()
                        .id("thr-dd-panel")
                        .w_full()
                        .max_h_full()
                        .rounded(px(theme::RADIUS_MD))
                        .bg(theme::bg_elevated())
                        .border_1()
                        .border_color(theme::border_strong())
                        .shadow_md()
                        .flex()
                        .flex_col()
                        .overflow_hidden()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        // Header
                        .child(
                            div()
                                .w_full()
                                .flex_none()
                                .px(px(10.))
                                .py(px(7.))
                                .border_b_1()
                                .border_color(theme::border_subtle())
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(10.))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(theme::text_muted())
                                        .child(format!("THREADS ({})", threads.len())),
                                )
                                .when(has_other_hosts || show_all, |hdr| {
                                    hdr.child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(2.))
                                            .child(
                                                div()
                                                    .id("thr-dd-scope-host")
                                                    .px(px(6.))
                                                    .py(px(1.5))
                                                    .rounded(px(theme::RADIUS_XS))
                                                    .bg(if !show_all {
                                                        theme::bg_selected()
                                                    } else {
                                                        rgba(0x00000000).into()
                                                    })
                                                    .text_size(px(10.))
                                                    .text_color(if !show_all {
                                                        theme::text_white()
                                                    } else {
                                                        theme::text_dim()
                                                    })
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.thread_dropdown_all_hosts = false;
                                                        cx.notify();
                                                    }))
                                                    .child("This Host"),
                                            )
                                            .child(
                                                div()
                                                    .id("thr-dd-scope-all")
                                                    .px(px(6.))
                                                    .py(px(1.5))
                                                    .rounded(px(theme::RADIUS_XS))
                                                    .bg(if show_all {
                                                        theme::bg_selected()
                                                    } else {
                                                        rgba(0x00000000).into()
                                                    })
                                                    .text_size(px(10.))
                                                    .text_color(if show_all {
                                                        theme::text_white()
                                                    } else {
                                                        theme::text_dim()
                                                    })
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.thread_dropdown_all_hosts = true;
                                                        cx.notify();
                                                    }))
                                                    .child("All Hosts"),
                                            ),
                                    )
                                }),
                        )
                        // Scrollable thread rows (newest first; shrinks cleanly on short windows)
                        .child(
                            div()
                                .id("thr-dd-list")
                                .w_full()
                                .flex_1()
                                .min_h(px(0.))
                                .max_h(px(300.))
                                .overflow_y_scroll()
                                .p(px(4.))
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .when(threads.is_empty(), |list| {
                                    list.child(
                                        div()
                                            .w_full()
                                            .py(px(16.))
                                            .px(px(8.))
                                            .text_size(px(theme::TEXT_XS))
                                            .text_color(theme::text_dim())
                                            .child("No conversation threads yet."),
                                    )
                                })
                                .children(threads.into_iter().map(|thr| {
                                    let tid = thr.id.clone();
                                    let tid_sel = tid.clone();
                                    let tid_ren = tid.clone();
                                    let tid_del = tid.clone();
                                    let key = stable_hash_id(&tid);
                                    let is_active =
                                        active_thread_id.as_deref() == Some(tid.as_str());
                                    let is_live = live_thread_ids.contains(tid.as_str());
                                    let is_branch = thr.parent_thread_id.is_some();
                                    let confirm_delete = wb
                                        .pending_delete_thread
                                        .as_ref()
                                        .is_some_and(|(id, _)| id == &tid);
                                    let rel_age = format_relative_short(&thr.updated_at);
                                    let msg_count = thr.messages.len();
                                    let host_lbl =
                                        show_all.then(|| host_display_name(wb, &thr.host_id));
                                    let meta = match host_lbl {
                                        Some(h) => format!("{h} · {msg_count} msg · {rel_age}"),
                                        None => format!(
                                            "{msg_count} {} · {rel_age}",
                                            if msg_count == 1 { "msg" } else { "msgs" }
                                        ),
                                    };

                                    div()
                                        .id(("thr-dd-row", key))
                                        .w_full()
                                        .px(px(8.))
                                        .py(px(6.))
                                        .rounded(px(theme::RADIUS_SM))
                                        .bg(if is_active {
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
                                            if is_active {
                                                s
                                            } else {
                                                s.bg(theme::bg_hover())
                                            }
                                        })
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.select_thread(tid_sel.clone(), window, cx);
                                        }))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .flex()
                                                .flex_col()
                                                .gap(px(1.5))
                                                .child(
                                                    div()
                                                        .w_full()
                                                        .min_w_0()
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(5.))
                                                        .when(is_live, |r| {
                                                            r.child(
                                                                div()
                                                                    .flex_none()
                                                                    .size(px(6.))
                                                                    .rounded_full()
                                                                    .bg(theme::signal_live()),
                                                            )
                                                        })
                                                        .when(is_branch, |r| {
                                                            r.child(
                                                                Icon::new(VersyxIcon::GitBranch)
                                                                    .size(px(11.))
                                                                    .flex_none()
                                                                    .text_color(theme::text_dim()),
                                                            )
                                                        })
                                                        .child(
                                                            div()
                                                                .flex_1()
                                                                .min_w_0()
                                                                .truncate()
                                                                .text_size(px(theme::TEXT_XS))
                                                                .font_weight(if is_active {
                                                                    gpui::FontWeight::SEMIBOLD
                                                                } else {
                                                                    gpui::FontWeight::MEDIUM
                                                                })
                                                                .text_color(if is_active {
                                                                    theme::text_white()
                                                                } else {
                                                                    theme::text_primary()
                                                                })
                                                                .child(thr.title.clone()),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .w_full()
                                                        .truncate()
                                                        .font_family(theme::MONO_FONT)
                                                        .text_size(px(10.))
                                                        .text_color(theme::text_dim())
                                                        .child(meta),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex_none()
                                                .flex()
                                                .items_center()
                                                .gap(px(2.))
                                                .child(
                                                    div()
                                                        .id(("thr-dd-ren", key))
                                                        .size(px(20.))
                                                        .rounded(px(theme::RADIUS_XS))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .text_color(theme::text_dim())
                                                        .cursor_pointer()
                                                        .hover(|s| {
                                                            s.bg(theme::bg_pill_hover())
                                                                .text_color(theme::text_white())
                                                        })
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            |_, _, cx| cx.stop_propagation(),
                                                        )
                                                        .on_click(cx.listener(
                                                            move |this, _, window, cx| {
                                                                cx.stop_propagation();
                                                                this.start_rename_thread(
                                                                    tid_ren.clone(),
                                                                    window,
                                                                    cx,
                                                                );
                                                            },
                                                        ))
                                                        .child(
                                                            Icon::new(VersyxIcon::Pencil)
                                                                .size(px(10.5)),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .id(("thr-dd-del", key))
                                                        .h(px(20.))
                                                        .px(px(if confirm_delete {
                                                            5.
                                                        } else {
                                                            4.5
                                                        }))
                                                        .rounded(px(theme::RADIUS_XS))
                                                        .bg(if confirm_delete {
                                                            theme::rose_bg()
                                                        } else {
                                                            rgba(0x00000000).into()
                                                        })
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .text_size(px(10.))
                                                        .text_color(if confirm_delete {
                                                            theme::rose_200()
                                                        } else {
                                                            theme::text_dim()
                                                        })
                                                        .cursor_pointer()
                                                        .hover(|s| {
                                                            s.bg(theme::rose_bg())
                                                                .text_color(theme::rose_200())
                                                        })
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            |_, _, cx| cx.stop_propagation(),
                                                        )
                                                        .on_click(cx.listener(
                                                            move |this, _, window, cx| {
                                                                cx.stop_propagation();
                                                                this.request_or_confirm_delete_thread(
                                                                    tid_del.clone(),
                                                                    window,
                                                                    cx,
                                                                );
                                                            },
                                                        ))
                                                        .child(if confirm_delete {
                                                            "Delete?".into_any_element()
                                                        } else {
                                                            Icon::new(VersyxIcon::Trash)
                                                                .size(px(10.5))
                                                                .into_any_element()
                                                        }),
                                                ),
                                        )
                                })),
                        )
                        // Footer actions
                        .child(
                            div()
                                .w_full()
                                .flex_none()
                                .px(px(8.))
                                .py(px(6.))
                                .border_t_1()
                                .border_color(theme::border_subtle())
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .id("thr-dd-copy")
                                        .px(px(7.))
                                        .py(px(3.))
                                        .rounded(px(theme::RADIUS_SM))
                                        .flex()
                                        .items_center()
                                        .gap(px(4.))
                                        .text_size(px(11.))
                                        .text_color(theme::text_muted())
                                        .cursor_pointer()
                                        .hover(|s| {
                                            s.bg(theme::bg_hover()).text_color(theme::text_white())
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.thread_dropdown_open = false;
                                            this.copy_visible_agent_conversation(cx);
                                        }))
                                        .child(Icon::new(IconName::Copy).size(px(11.)))
                                        .child("Copy Thread"),
                                )
                                .child(
                                    div()
                                        .id("thr-dd-new")
                                        .px(px(8.))
                                        .py(px(3.))
                                        .rounded(px(theme::RADIUS_SM))
                                        .bg(theme::bg_pill())
                                        .border_1()
                                        .border_color(theme::border_subtle())
                                        .flex()
                                        .items_center()
                                        .gap(px(4.))
                                        .text_size(px(11.))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(theme::text_white())
                                        .cursor_pointer()
                                        .hover(|s| s.bg(theme::bg_pill_hover()))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.create_new_thread(window, cx);
                                        }))
                                        .child(Icon::new(IconName::Plus).size(px(11.)))
                                        .child("New thread"),
                                ),
                        ),
                ),
        )
}

pub(crate) fn render_composer_settings_popover(
    wb: &VersyxDeskWorkbench,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement + use<> {
    let mode = wb.agent_autonomy_mode;
    let grid_on = wb.agent_grid_overlay;
    let uia_on = wb.agent_ui_automation;
    let max_steps = wb.agent_max_steps;

    let mode_btn = |ix: usize,
                    label: &'static str,
                    target: AutonomyMode,
                    cx: &mut Context<VersyxDeskWorkbench>| {
        let active = mode == target;
        let (bg, col) = match target {
            AutonomyMode::Autonomous => (theme::signal_live_bg(), theme::signal_live_text()),
            AutonomyMode::Confirm => (theme::amber_bg(), theme::amber_200()),
            AutonomyMode::Ask => (theme::bg_selected(), theme::text_white()),
        };
        div()
            .id(("comp-set-mode", ix))
            .flex_1()
            .py(px(4.))
            .rounded(px(theme::RADIUS_SM))
            .bg(if active { bg } else { theme::bg_input() })
            .border_1()
            .border_color(if active {
                theme::border_strong()
            } else {
                theme::border_subtle()
            })
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(theme::TEXT_XS))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(if active { col } else { theme::text_muted() })
            .cursor_pointer()
            .hover(|s| {
                if active {
                    s
                } else {
                    s.bg(theme::bg_hover()).text_color(theme::text_white())
                }
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.agent_autonomy_mode = target;
                cx.notify();
            }))
            .child(label)
    };

    div()
        .absolute()
        .inset_0()
        .child(
            div()
                .id("comp-set-backdrop")
                .absolute()
                .inset_0()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.composer_mode_popover_open = false;
                        cx.notify();
                    }),
                ),
        )
        .child(
            div()
                .absolute()
                .top(px(36.))
                .bottom(px(90.))
                .left(px(12.))
                .w(px(252.))
                .flex()
                .flex_col()
                .justify_end()
                .child(
                    div()
                        .id("comp-set-popover")
                        .w_full()
                        .rounded(px(theme::RADIUS_MD))
                        .bg(theme::bg_elevated())
                        .border_1()
                        .border_color(theme::border_strong())
                        .shadow_md()
                        .p(px(10.))
                        .flex()
                        .flex_col()
                        .gap(px(9.))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(
                            div()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(9.5))
                                .text_color(theme::text_dim())
                                .child("AUTONOMY MODE"),
                        )
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .child(mode_btn(0, "Auto", AutonomyMode::Autonomous, cx))
                                .child(mode_btn(1, "Confirm", AutonomyMode::Confirm, cx))
                                .child(mode_btn(2, "Ask", AutonomyMode::Ask, cx)),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(6.))
                        .child(
                            div()
                                .id("comp-set-grid")
                                .flex_1()
                                .py(px(5.))
                                .px(px(8.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(if grid_on {
                                    theme::bg_selected()
                                } else {
                                    theme::bg_input()
                                })
                                .border_1()
                                .border_color(theme::border_subtle())
                                .flex()
                                .items_center()
                                .justify_between()
                                .text_size(px(theme::TEXT_XS))
                                .text_color(if grid_on {
                                    theme::text_white()
                                } else {
                                    theme::text_muted()
                                })
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::bg_pill_hover()))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.agent_grid_overlay = !this.agent_grid_overlay;
                                    cx.notify();
                                }))
                                .child("Grid")
                                .child(
                                    div()
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(10.))
                                        .text_color(if grid_on {
                                            theme::signal_live_text()
                                        } else {
                                            theme::text_dim()
                                        })
                                        .child(if grid_on { "ON" } else { "OFF" }),
                                ),
                        )
                        .child(
                            div()
                                .id("comp-set-uia")
                                .flex_1()
                                .py(px(5.))
                                .px(px(8.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(if uia_on {
                                    theme::bg_selected()
                                } else {
                                    theme::bg_input()
                                })
                                .border_1()
                                .border_color(theme::border_subtle())
                                .flex()
                                .items_center()
                                .justify_between()
                                .text_size(px(theme::TEXT_XS))
                                .text_color(if uia_on {
                                    theme::text_white()
                                } else {
                                    theme::text_muted()
                                })
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::bg_pill_hover()))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.toggle_agent_ui_automation(cx);
                                }))
                                .child("UI Tree")
                                .child(
                                    div()
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(10.))
                                        .text_color(if uia_on {
                                            theme::signal_live_text()
                                        } else {
                                            theme::text_dim()
                                        })
                                        .child(if uia_on { "ON" } else { "OFF" }),
                                ),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(6.))
                        .child(
                            div()
                                .text_size(px(theme::TEXT_XS))
                                .text_color(theme::text_secondary())
                                .child("Max Steps"),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(3.))
                                .children([10u32, 20, 40, 80].into_iter().map(|n| {
                                    let active = max_steps == n;
                                    div()
                                        .id(("comp-set-steps", n as usize))
                                        .px(px(6.))
                                        .py(px(2.5))
                                        .rounded(px(theme::RADIUS_XS))
                                        .bg(if active {
                                            theme::bg_selected()
                                        } else {
                                            theme::bg_input()
                                        })
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(10.5))
                                        .text_color(if active {
                                            theme::text_white()
                                        } else {
                                            theme::text_muted()
                                        })
                                        .cursor_pointer()
                                        .hover(|s| s.bg(theme::bg_pill_hover()))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.agent_max_steps = n;
                                            cx.notify();
                                        }))
                                        .child(n.to_string())
                                })),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .pt(px(6.))
                        .border_t_1()
                        .border_color(theme::border_subtle())
                        .child(
                            div()
                                .id("comp-set-save-pb")
                                .w_full()
                                .px(px(6.))
                                .py(px(5.))
                                .rounded(px(theme::RADIUS_SM))
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .text_size(px(theme::TEXT_XS))
                                .text_color(theme::text_secondary())
                                .cursor_pointer()
                                .hover(|s| {
                                    s.bg(theme::bg_hover()).text_color(theme::text_white())
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.composer_mode_popover_open = false;
                                    let draft =
                                        this.agent_goal_input.read(cx).value().to_string();
                                    this.open_new_playbook_editor(
                                        (!draft.trim().is_empty()).then_some(draft),
                                        None,
                                        window,
                                        cx,
                                    );
                                }))
                                .child(Icon::new(IconName::Plus).size(px(11.5)))
                                .child("Save draft as Playbook"),
                        ),
                ),
                ),
        )
}
