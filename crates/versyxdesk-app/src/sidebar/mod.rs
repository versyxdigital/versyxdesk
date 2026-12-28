pub mod agent;
pub use agent as agent_tab;
pub mod controls_tab;
pub mod dvr_tab;
pub mod providers_tab;

use crate::state::VersyxDeskWorkbench;
use crate::theme::{self, SidebarTab};
use versyxdesk_core::i18n::{MsgKey, t};
use versyxdesk_core::types::SessionInfo;
use gpui::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{Icon, IconName};

pub fn render_sidebar(
    wb: &VersyxDeskWorkbench,
    active_info: Option<&SessionInfo>,
    window: &mut Window,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement {
    let lang = wb.resolved_language;
    let dvr_count = wb.timeline_frames.len();

    let body = match wb.sidebar_tab {
        SidebarTab::Agent => {
            agent_tab::render_agent_tab(wb, active_info, window, cx).into_any_element()
        }
        SidebarTab::Dvr => {
            dvr_tab::render_dvr_tab(wb, active_info, window, cx).into_any_element()
        }
        SidebarTab::Controls => {
            controls_tab::render_controls_tab(wb, active_info, window, cx).into_any_element()
        }
        SidebarTab::Providers => {
            providers_tab::render_providers_tab(wb, window, cx).into_any_element()
        }
    };

    div()
        .size_full()
        .bg(theme::bg_topbar())
        .border_l_1()
        .border_color(theme::border_hairline())
        .flex()
        .flex_col()
        .overflow_hidden()
        // Top 4-tab flush underline bar (Zed / JetBrains secondary navigation)
        .child(
            div()
                .w_full()
                .h(px(36.))
                .flex_none()
                .bg(theme::bg_tabbar())
                .border_b_1()
                .border_color(theme::border_hairline())
                .px(px(4.))
                .flex()
                .items_center()
                .child(sidebar_tab_btn(
                    0,
                    t(lang, MsgKey::SidebarTabAgent).into_owned(),
                    IconName::Bot,
                    SidebarTab::Agent,
                    wb.sidebar_tab,
                    None,
                    cx,
                ))
                .child(sidebar_tab_btn(
                    1,
                    t(lang, MsgKey::SidebarTabDvr).into_owned(),
                    IconName::GalleryVerticalEnd,
                    SidebarTab::Dvr,
                    wb.sidebar_tab,
                    (dvr_count > 0).then_some(dvr_count),
                    cx,
                ))
                .child(sidebar_tab_btn(
                    2,
                    t(lang, MsgKey::SidebarTabControls).into_owned(),
                    IconName::SquareTerminal,
                    SidebarTab::Controls,
                    wb.sidebar_tab,
                    None,
                    cx,
                ))
                .child(sidebar_tab_btn(
                    3,
                    t(lang, MsgKey::SidebarTabProviders).into_owned(),
                    IconName::Settings,
                    SidebarTab::Providers,
                    wb.sidebar_tab,
                    None,
                    cx,
                )),
        )
        // Tab body — explicit Flex wrapper prevents Display::Block Taffy cache-hit layout bugs!
        .child(
            div()
                .flex_1()
                .min_h(px(0.))
                .w_full()
                .flex()
                .flex_col()
                .overflow_hidden()
                .child(body),
        )
}

fn sidebar_tab_btn(
    ix: usize,
    label: String,
    icon: IconName,
    tab: SidebarTab,
    current: SidebarTab,
    badge: Option<usize>,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement + use<> {
    let active = tab == current;
    div()
        .id(("sb-tab", ix))
        .relative()
        .flex_1()
        .h_full()
        .min_w_0()
        .px(px(4.))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(5.))
        .cursor_pointer()
        .hover(|s| {
            if !active {
                s.bg(theme::bg_white_03())
            } else {
                s
            }
        })
        .on_click(cx.listener(move |this, _, _, cx| {
            let prev_tab = this.sidebar_tab;
            if prev_tab == SidebarTab::Agent && tab != SidebarTab::Agent {
                if this.agent_sub_view == crate::theme::AgentSubView::Chat {
                    this.save_current_thread_scroll_offset();
                }
                this.close_agent_popovers();
            }
            this.sidebar_tab = tab;
            if prev_tab != SidebarTab::Agent
                && tab == SidebarTab::Agent
                && this.agent_sub_view == crate::theme::AgentSubView::Chat
            {
                this.pending_chat_scroll_item = None;
                if let Some(tid) = this.active_thread().map(|t| t.id.clone())
                    && let Some(&saved) = this.thread_scroll_offsets.get(&tid)
                {
                    this.pending_chat_restore_offset = Some(saved);
                    this.pending_chat_scroll_bottom = false;
                } else {
                    this.pending_chat_restore_offset = None;
                    this.pending_chat_scroll_bottom = true;
                }
            }
            this.close_provider_dropdowns();
            if tab != SidebarTab::Controls {
                this.hovered_overlay = None;
            }
            cx.notify();
        }))
        .child(
            Icon::new(icon)
                .size(px(12.5))
                .flex_none()
                .text_color(if active {
                    theme::text_white()
                } else {
                    theme::text_dim()
                }),
        )
        .child(
            div()
                .min_w_0()
                .whitespace_nowrap()
                .truncate()
                .text_size(px(theme::TEXT_XS))
                .font_weight(if active {
                    gpui::FontWeight::SEMIBOLD
                } else {
                    gpui::FontWeight::MEDIUM
                })
                .text_color(if active {
                    theme::text_white()
                } else {
                    theme::text_muted()
                })
                .child(label),
        )
        .when_some(badge, |el, count| {
            el.child(
                div()
                    .flex_none()
                    .px(px(5.))
                    .py(px(1.))
                    .rounded(px(theme::RADIUS_XS))
                    .bg(theme::bg_selected())
                    .font_family(theme::MONO_FONT)
                    .text_size(px(10.5))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(if active {
                        theme::text_white()
                    } else {
                        theme::text_secondary()
                    })
                    .child(count.to_string()),
            )
        })
        .when(active, |el| {
            el.child(
                div()
                    .absolute()
                    .bottom_0()
                    .left(px(6.))
                    .right(px(6.))
                    .h(px(2.))
                    .bg(theme::text_white()),
            )
        })
}
