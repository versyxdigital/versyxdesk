pub mod agent_tab;
pub mod controls_tab;
pub mod dvr_tab;
pub mod providers_tab;

use crate::state::AgentGuacWorkbench;
use crate::theme::{SidebarTab, bg_surface, border_subtle};
use gpui::{Context, IntoElement, ParentElement as _, Styled as _, Window, div, px};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::Sizable as _;

pub fn render_sidebar(
    wb: &AgentGuacWorkbench,
    window: &mut Window,
    cx: &mut Context<AgentGuacWorkbench>,
) -> impl IntoElement {
    let tabs = [
        ("sb-tab-agent", "Agent", SidebarTab::Agent),
        ("sb-tab-dvr", "DVR", SidebarTab::Dvr),
        ("sb-tab-ctrl", "Controls", SidebarTab::Controls),
        ("sb-tab-prov", "Providers", SidebarTab::Providers),
    ];

    div()
        .size_full()
        .flex()
        .flex_col()
        .bg(bg_surface())
        .border_l_1()
        .border_color(border_subtle())
        // Top 4-Tab Selector
        .child(
            div()
                .w_full()
                .p_2()
                .border_b_1()
                .border_color(border_subtle())
                .grid()
                .grid_cols(4)
                .gap_1()
                .children(tabs.into_iter().map(|(id, label, tab)| {
                    let b = Button::new(id).label(label).xsmall();
                    (if wb.sidebar_tab == tab {
                        b.primary()
                    } else {
                        b.ghost()
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.sidebar_tab = tab;
                        cx.notify();
                    }))
                })),
        )
        // Active Tab Body
        .child(
            div()
                .flex_1()
                .min_h(px(0.))
                .w_full()
                .child(match wb.sidebar_tab {
                    SidebarTab::Agent => agent_tab::render_agent_tab(wb, window, cx).into_any_element(),
                    SidebarTab::Dvr => dvr_tab::render_dvr_tab(wb, window, cx).into_any_element(),
                    SidebarTab::Controls => controls_tab::render_controls_tab(wb, window, cx).into_any_element(),
                    SidebarTab::Providers => providers_tab::render_providers_tab(wb, window, cx).into_any_element(),
                }),
        )
}
