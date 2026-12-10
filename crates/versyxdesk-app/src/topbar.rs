use crate::color_picker::{self, GridColorDrag};
use crate::state::VersyxDeskWorkbench;
use crate::theme::{self, ScaleMode};
use versyxdesk_core::types::{ControlMode, HostProtocol, SessionInfo};
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, MouseButton, MouseMoveEvent,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window, WindowControlArea,
    div, prelude::FluentBuilder as _, px, rgba,
};
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::{Icon, IconName};

pub const TOPBAR_HEIGHT: f32 = 44.0;
const CTRL_HEIGHT: f32 = 30.0;

pub fn render_topbar(
    wb: &VersyxDeskWorkbench,
    active_info: Option<&SessionInfo>,
    is_connecting: bool,
    window: &mut Window,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement {
    let is_connected = active_info.map(|i| i.connected).unwrap_or(false);
    let current_mode = active_info
        .map(|i| i.control_mode)
        .unwrap_or(ControlMode::Copilot);
    let is_maximized = window.is_maximized();
    let is_fullscreen = window.is_fullscreen();
    let compact_bar = window.viewport_size().width < px(1380.);

    div()
        .h(px(TOPBAR_HEIGHT))
        .w_full()
        .flex_none()
        .bg(theme::bg_topbar())
        .border_b_1()
        .border_color(theme::border_hairline())
        .pl(px(10.))
        .flex()
        .items_center()
        .overflow_hidden()
        // ---------------- LEFT CLUSTER (Icon-Only Mark + Host Switcher + Meta) ----------------
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .min_w_0()
                // Icon-only Versyx cube mark (returns to Mission Control)
                .child(
                    div()
                        .id("topbar-brand")
                        .flex_none()
                        .size(px(CTRL_HEIGHT))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_md()
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::bg_white_06()))
                        .on_click(cx.listener(|this, _, window, cx| {
                            if this.active_session.is_some() {
                                this.detach_session(window, cx);
                            } else {
                                this.close_topbar_popovers();
                                cx.notify();
                            }
                        }))
                        .child(theme::render_versyx_mark(23.)),
                )
                // Hairline divider
                .child(
                    div()
                        .flex_none()
                        .w(px(1.))
                        .h(px(16.))
                        .bg(theme::border_hairline()),
                )
                // Host / Session Picker
                .child(
                    div()
                        .id("topbar-host-switcher")
                        .h(px(CTRL_HEIGHT))
                        .flex()
                        .items_center()
                        .gap(px(7.))
                        .min_w_0()
                        .px(px(9.))
                        .rounded_lg()
                        .bg(if wb.host_switcher_open {
                            theme::bg_pill_hover()
                        } else {
                            theme::bg_pill()
                        })
                        .border_1()
                        .border_color(if wb.host_switcher_open {
                            theme::border_strong()
                        } else {
                            theme::border_hairline()
                        })
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::bg_pill_hover()).border_color(theme::border_strong()))
                        .on_click(cx.listener(|this, _, window, cx| {
                            let next = !this.host_switcher_open;
                            this.close_topbar_popovers();
                            this.host_switcher_open = next;
                            if next {
                                this.release_held_modifiers(cx);
                            } else if this.active_session.is_some() {
                                window.focus(&this.viewport_focus);
                            }
                            cx.notify();
                        }))
                        .child(div().flex_none().size(px(7.)).rounded_full().bg(
                            if is_connected {
                                theme::signal_live()
                            } else if is_connecting {
                                theme::amber_400()
                            } else {
                                theme::text_dim()
                            },
                        ))
                        .child(
                            div()
                                .min_w(px(72.))
                                .max_w(px(if compact_bar { 148. } else { 184. }))
                                .truncate()
                                .text_size(px(theme::TEXT_SM))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(if active_info.is_some() {
                                    theme::text_primary()
                                } else {
                                    theme::text_muted()
                                })
                                .child(
                                    active_info
                                        .map(|i| i.host_name.clone())
                                        .unwrap_or_else(|| "Select Windows PC…".to_string()),
                                ),
                        )
                        .child(
                            Icon::new(IconName::ChevronDown)
                                .size(px(12.))
                                .text_color(theme::text_muted())
                                .flex_none(),
                        ),
                )
                // Resolution/protocol pill when connected (hidden in compact <1380px mode so host name stays readable!)
                // OR Direct Engine pill on Mission Control
                .when(!compact_bar || active_info.is_none(), |left| {
                    left.child(if let Some(info) = active_info {
                        let proto = match info.protocol {
                            HostProtocol::Native => "NATIVE",
                            HostProtocol::Sandbox => "SBX",
                            HostProtocol::Rdp => "RDP",
                            HostProtocol::Vnc => "VNC",
                        };
                        div()
                            .flex_none()
                            .h(px(CTRL_HEIGHT))
                            .px(px(8.))
                            .rounded_lg()
                            .bg(theme::bg_input())
                            .border_1()
                            .border_color(theme::border_subtle())
                            .flex()
                            .items_center()
                            .font_family(theme::MONO_FONT)
                            .text_size(px(theme::TEXT_XS))
                            .text_color(theme::text_muted())
                            .child(format!("{}×{} · {proto}", info.width, info.height))
                            .into_any_element()
                    } else {
                        div()
                            .id("topbar-native-pill")
                            .flex_none()
                            .h(px(CTRL_HEIGHT))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .px(px(9.))
                            .rounded_lg()
                            .bg(theme::bg_input())
                            .border_1()
                            .border_color(theme::border_subtle())
                            .child(div().size(px(6.)).rounded_full().bg(theme::signal_live()))
                            .child(
                                div()
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(theme::TEXT_XS))
                                    .text_color(theme::text_muted())
                                    .child("Native · RDP · VNC"),
                            )
                            .into_any_element()
                    })
                }),
        )
        // ---------------- DRAG SPACER #1 (Native Windows Title Bar Drag & Snap) ----------------
        .child(
            div()
                .flex_1()
                .h_full()
                .min_w(px(6.))
                .window_control_area(WindowControlArea::Drag),
        )
        // ---------------- CENTER CLUSTER (Control Mode Switcher) ----------------
        .when(active_info.is_some(), |bar| {
            bar.child(
                div()
                    .flex_none()
                    .h(px(CTRL_HEIGHT))
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .p(px(2.))
                    .rounded_lg()
                    .bg(theme::bg_input())
                    .border_1()
                    .border_color(theme::border_hairline())
                    .children([
                        control_mode_pill(
                            0,
                            "Human",
                            ControlMode::Human,
                            current_mode,
                            theme::bg_tab_active(),
                            theme::border_strong(),
                            theme::text_white(),
                            cx,
                        ),
                        control_mode_pill(
                            1,
                            "Co-Pilot",
                            ControlMode::Copilot,
                            current_mode,
                            theme::amber_bg(),
                            theme::amber_border(),
                            theme::amber_300(),
                            cx,
                        ),
                        control_mode_pill(
                            2,
                            "Auto",
                            ControlMode::Autonomous,
                            current_mode,
                            theme::signal_live_bg(),
                            theme::signal_live_border(),
                            theme::signal_live_text(),
                            cx,
                        ),
                        control_mode_pill(
                            3,
                            "Watch",
                            ControlMode::Watch,
                            current_mode,
                            theme::bg_white_06(),
                            theme::border_strong(),
                            theme::text_primary(),
                            cx,
                        ),
                    ]),
            )
        })
        // ---------------- DRAG SPACER #2 (Native Windows Title Bar Drag & Snap) ----------------
        .when(active_info.is_some(), |bar| {
            bar.child(
                div()
                    .flex_1()
                    .h_full()
                    .min_w(px(6.))
                    .window_control_area(WindowControlArea::Drag),
            )
        })
        // ---------------- RIGHT TOOLBAR CLUSTER (All Uniform 30px Controls) ----------------
        .child(
            div()
                .flex_none()
                .pr(px(8.))
                .flex()
                .items_center()
                .gap(px(5.))
                .when(active_info.is_some(), |r| {
                    r.child(hotkey_chip(
                        "tb-win",
                        "Win",
                        theme::bg_pill(),
                        theme::border_hairline(),
                        theme::text_primary(),
                        &["win"],
                        cx,
                    ))
                    .child(hotkey_chip(
                        "tb-run",
                        "Run",
                        theme::bg_pill(),
                        theme::border_hairline(),
                        theme::text_primary(),
                        &["win", "r"],
                        cx,
                    ))
                    .child(hotkey_chip(
                        "tb-cad",
                        "CAD",
                        theme::amber_bg(),
                        theme::amber_border(),
                        theme::amber_300(),
                        &["ctrl", "alt", "delete"],
                        cx,
                    ))
                    .child(div().w(px(1.)).h(px(16.)).bg(theme::border_hairline()))
                    // Clipboard Sync popover trigger
                    .child(
                        div()
                            .id("tb-clipboard")
                            .h(px(CTRL_HEIGHT))
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(px(5.))
                            .px(px(8.))
                            .rounded_lg()
                            .bg(if wb.clipboard_popover_open {
                                theme::bg_tab_active()
                            } else {
                                theme::bg_pill()
                            })
                            .border_1()
                            .border_color(if wb.clipboard_popover_open {
                                theme::border_strong()
                            } else {
                                theme::border_hairline()
                            })
                            .text_size(px(theme::TEXT_XS))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(if wb.clipboard_popover_open {
                                theme::text_white()
                            } else {
                                theme::text_secondary()
                            })
                            .cursor_pointer()
                            .hover(|s| {
                                s.bg(theme::bg_pill_hover())
                                    .border_color(theme::border_strong())
                                    .text_color(theme::text_primary())
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                let next = !this.clipboard_popover_open;
                                this.close_topbar_popovers();
                                this.clipboard_popover_open = next;
                                if next {
                                    this.release_held_modifiers(cx);
                                    if let Some(ref s) = this.active_session {
                                        let clip = s.clipboard_text();
                                        this.clipboard_input.update(cx, |st, cx| {
                                            st.set_value(clip, window, cx);
                                            st.focus(window, cx);
                                        });
                                    }
                                } else if this.active_session.is_some() {
                                    window.focus(&this.viewport_focus);
                                }
                                cx.notify();
                            }))
                            .child(
                                Icon::new(IconName::Copy)
                                    .size(px(13.))
                                    .text_color(if wb.clipboard_popover_open {
                                        theme::text_white()
                                    } else {
                                        theme::text_muted()
                                    }),
                            )
                            .child("Clip"),
                    )
                    // Coordinate Grid dropdown toggle (On|Off switch + live HSV/RGB colour picker)
                    .child({
                        let (gr, gg, gb) = wb.grid_rgb();
                        let active_btn = wb.show_grid || wb.grid_popover_open;
                        div()
                            .id("tb-grid")
                            .h(px(CTRL_HEIGHT))
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(px(5.))
                            .px(px(8.))
                            .rounded_lg()
                            .bg(if active_btn {
                                theme::bg_tab_active()
                            } else {
                                theme::bg_pill()
                            })
                            .border_1()
                            .border_color(if active_btn {
                                theme::border_strong()
                            } else {
                                theme::border_hairline()
                            })
                            .text_size(px(theme::TEXT_XS))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(if active_btn {
                                theme::text_white()
                            } else {
                                theme::text_secondary()
                            })
                            .cursor_pointer()
                            .hover(|s| {
                                s.bg(theme::bg_pill_hover())
                                    .border_color(theme::border_strong())
                                    .text_color(theme::text_primary())
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                let next = !this.grid_popover_open;
                                this.close_topbar_popovers();
                                this.grid_popover_open = next;
                                if next {
                                    this.release_held_modifiers(cx);
                                    this.sync_grid_color_inputs(true, true, window, cx);
                                } else if this.active_session.is_some() {
                                    window.focus(&this.viewport_focus);
                                }
                                cx.notify();
                            }))
                            .child(if wb.show_grid {
                                div()
                                    .flex_none()
                                    .size(px(9.))
                                    .rounded(px(2.5))
                                    .bg(color_picker::rgb_to_hsla(gr, gg, gb, 0xff))
                                    .border_1()
                                    .border_color(rgba(0xffffff55))
                                    .into_any_element()
                            } else {
                                Icon::new(IconName::Frame)
                                    .size(px(13.))
                                    .text_color(if wb.grid_popover_open {
                                        theme::text_white()
                                    } else {
                                        theme::text_muted()
                                    })
                                    .into_any_element()
                            })
                            .child("Grid")
                            .child(
                                Icon::new(IconName::ChevronDown)
                                    .size(px(12.))
                                    .text_color(theme::text_muted()),
                            )
                    })
                    // Segmented Scale Switch Toggle: FIT | FILL | 1:1
                    .child(
                        div()
                            .h(px(CTRL_HEIGHT))
                            .flex()
                            .items_center()
                            .gap(px(2.))
                            .p(px(2.))
                            .rounded_lg()
                            .bg(theme::bg_input())
                            .border_1()
                            .border_color(theme::border_hairline())
                            .children([
                                scale_mode_pill(0, "FIT", ScaleMode::Fit, wb.scale_mode, cx),
                                scale_mode_pill(1, "FILL", ScaleMode::Fill, wb.scale_mode, cx),
                                scale_mode_pill(2, "1:1", ScaleMode::Native, wb.scale_mode, cx),
                            ]),
                    )
                    // Display & Multi-Monitor popover trigger (syncs dimensions on open!)
                    .child(
                        div()
                            .id("tb-display")
                            .h(px(CTRL_HEIGHT))
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(px(4.))
                            .px(px(8.))
                            .rounded_lg()
                            .bg(if wb.display_popover_open {
                                theme::bg_tab_active()
                            } else {
                                theme::bg_pill()
                            })
                            .border_1()
                            .border_color(if wb.display_popover_open {
                                theme::border_strong()
                            } else {
                                theme::border_hairline()
                            })
                            .text_size(px(theme::TEXT_XS))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(if wb.display_popover_open {
                                theme::text_white()
                            } else {
                                theme::text_secondary()
                            })
                            .cursor_pointer()
                            .hover(|s| {
                                s.bg(theme::bg_pill_hover())
                                    .border_color(theme::border_strong())
                                    .text_color(theme::text_primary())
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                let next = !this.display_popover_open;
                                this.close_topbar_popovers();
                                this.display_popover_open = next;
                                if next {
                                    this.release_held_modifiers(cx);
                                    if let Some(ref s) = this.active_session {
                                        let (w, h) = s.dimensions();
                                        this.resize_w_input.update(cx, |st, cx| {
                                            st.set_value(w.to_string(), window, cx)
                                        });
                                        this.resize_h_input.update(cx, |st, cx| {
                                            st.set_value(h.to_string(), window, cx)
                                        });
                                    }
                                } else if this.active_session.is_some() {
                                    window.focus(&this.viewport_focus);
                                }
                                cx.notify();
                            }))
                            .child("Display")
                            .child(
                                Icon::new(IconName::ChevronDown)
                                    .size(px(12.))
                                    .text_color(theme::text_muted()),
                            ),
                    )
                    // PNG Snapshot
                    .child(
                        div()
                            .id("tb-snap")
                            .h(px(CTRL_HEIGHT))
                            .px(px(8.))
                            .rounded_lg()
                            .bg(theme::bg_pill())
                            .border_1()
                            .border_color(theme::border_hairline())
                            .flex()
                            .items_center()
                            .justify_center()
                            .font_family(theme::MONO_FONT)
                            .text_size(px(theme::TEXT_XS))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(theme::text_secondary())
                            .cursor_pointer()
                            .hover(|s| {
                                s.bg(theme::bg_pill_hover())
                                    .border_color(theme::border_strong())
                                    .text_color(theme::text_primary())
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.save_png_snapshot(cx);
                            }))
                            .child("PNG"),
                    )
                    // Fullscreen toggle
                    .child(
                        div()
                            .id("tb-fullscreen")
                            .size(px(CTRL_HEIGHT))
                            .rounded_lg()
                            .bg(theme::bg_pill())
                            .border_1()
                            .border_color(theme::border_hairline())
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|s| {
                                s.bg(theme::bg_pill_hover())
                                    .border_color(theme::border_strong())
                            })
                            .on_click(cx.listener(|_this, _, window, _cx| {
                                window.toggle_fullscreen();
                            }))
                            .child(
                                Icon::new(IconName::Maximize)
                                    .size(px(13.))
                                    .text_color(theme::text_secondary()),
                            ),
                    )
                    .child(div().w(px(1.)).h(px(16.)).bg(theme::border_hairline()))
                })
                // AI Sidebar Toggle Button
                .child(
                    div()
                        .id("tb-ai-sidebar")
                        .h(px(CTRL_HEIGHT))
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(5.))
                        .px(px(9.))
                        .rounded_lg()
                        .bg(if wb.show_sidebar {
                            theme::bg_tab_active()
                        } else {
                            theme::bg_pill()
                        })
                        .border_1()
                        .border_color(if wb.show_sidebar {
                            theme::border_strong()
                        } else {
                            theme::border_hairline()
                        })
                        .text_size(px(theme::TEXT_XS))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(if wb.show_sidebar {
                            theme::text_white()
                        } else {
                            theme::text_secondary()
                        })
                        .cursor_pointer()
                        .hover(|s| {
                            s.bg(theme::bg_pill_hover())
                                .border_color(theme::border_strong())
                                .text_color(theme::text_white())
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.show_sidebar = !this.show_sidebar;
                            cx.notify();
                        }))
                        .child(Icon::new(IconName::Bot).size(px(13.)).text_color(
                            if wb.show_sidebar {
                                theme::text_white()
                            } else {
                                theme::text_muted()
                            },
                        ))
                        .child("AI"),
                ),
        )
        // ---------------- NATIVE WINDOWS 11 CAPTION CONTROLS (Min / Max+Snap / Close) ----------------
        .when(!is_fullscreen, |bar| {
            bar.child(
                div()
                    .flex_none()
                    .h_full()
                    .flex()
                    .items_center()
                    .child(div().w(px(1.)).h(px(18.)).bg(theme::border_subtle()))
                    .child(window_caption_btn(
                        "win-minimize",
                        IconName::WindowMinimize,
                        WindowControlArea::Min,
                        false,
                    ))
                    .child(window_caption_btn(
                        "win-maximize",
                        if is_maximized {
                            IconName::WindowRestore
                        } else {
                            IconName::WindowMaximize
                        },
                        WindowControlArea::Max,
                        false,
                    ))
                    .child(window_caption_btn(
                        "win-close",
                        IconName::WindowClose,
                        WindowControlArea::Close,
                        true,
                    )),
            )
        })
}

fn window_caption_btn(
    id: &'static str,
    icon: IconName,
    area: WindowControlArea,
    is_close: bool,
) -> impl IntoElement {
    div()
        .id(id)
        .w(px(if is_close { 46. } else { 42. }))
        .h_full()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .text_color(theme::text_secondary())
        .window_control_area(area)
        .hover(move |s| {
            if is_close {
                s.bg(theme::window_close_hover())
                    .text_color(rgba(0xffffffff))
            } else {
                s.bg(theme::bg_white_06()).text_color(theme::text_white())
            }
        })
        .active(move |s| {
            if is_close {
                s.bg(rgba(0xa82417ff)).text_color(rgba(0xffffffff))
            } else {
                s.bg(theme::bg_pill_hover()).text_color(theme::text_white())
            }
        })
        .child(Icon::new(icon).size(px(14.)))
}

#[allow(clippy::too_many_arguments)]
fn control_mode_pill(
    ix: usize,
    label: &'static str,
    mode: ControlMode,
    current: ControlMode,
    active_bg: gpui::Hsla,
    active_border: gpui::Hsla,
    active_text: gpui::Hsla,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement + use<> {
    let active = mode == current;
    div()
        .id(("tb-mode", ix))
        .h_full()
        .px(px(9.))
        .rounded_md()
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(theme::TEXT_XS))
        .font_weight(if active {
            gpui::FontWeight::SEMIBOLD
        } else {
            gpui::FontWeight::MEDIUM
        })
        .bg(if active {
            active_bg
        } else {
            rgba(0x00000000).into()
        })
        .border_1()
        .border_color(if active {
            active_border
        } else {
            rgba(0x00000000).into()
        })
        .text_color(if active {
            active_text
        } else {
            theme::text_muted()
        })
        .cursor_pointer()
        .hover(|s| {
            if !active {
                s.text_color(theme::text_primary()).bg(theme::bg_white_03())
            } else {
                s
            }
        })
        .on_click(cx.listener(move |this, _, _, cx| {
            if let Some(ref s) = this.active_session {
                s.set_control_mode(mode);
                this.refresh_all_snapshots(cx);
            }
        }))
        .child(label)
}

fn scale_mode_pill(
    ix: usize,
    label: &'static str,
    mode: ScaleMode,
    current: ScaleMode,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement + use<> {
    let active = mode == current;
    div()
        .id(("tb-scale-opt", ix))
        .h_full()
        .px(px(7.))
        .rounded_md()
        .flex()
        .items_center()
        .justify_center()
        .font_family(theme::MONO_FONT)
        .text_size(px(theme::TEXT_XS))
        .font_weight(if active {
            gpui::FontWeight::SEMIBOLD
        } else {
            gpui::FontWeight::MEDIUM
        })
        .bg(if active {
            theme::bg_tab_active()
        } else {
            rgba(0x00000000).into()
        })
        .border_1()
        .border_color(if active {
            theme::border_strong()
        } else {
            rgba(0x00000000).into()
        })
        .text_color(if active {
            theme::text_white()
        } else {
            theme::text_muted()
        })
        .cursor_pointer()
        .hover(|s| {
            if !active {
                s.text_color(theme::text_primary()).bg(theme::bg_white_03())
            } else {
                s
            }
        })
        .on_click(cx.listener(move |this, _, _, cx| {
            this.scale_mode = mode;
            cx.notify();
        }))
        .child(label)
}

fn hotkey_chip(
    id: &'static str,
    label: &'static str,
    bg: gpui::Hsla,
    border: gpui::Hsla,
    text: gpui::Hsla,
    keys: &'static [&'static str],
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement + use<> {
    div()
        .id(id)
        .h(px(CTRL_HEIGHT))
        .px(px(8.))
        .rounded_lg()
        .bg(bg)
        .border_1()
        .border_color(border)
        .flex()
        .items_center()
        .justify_center()
        .font_family(theme::MONO_FONT)
        .text_size(px(theme::TEXT_XS))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(text)
        .cursor_pointer()
        .hover(|s| s.opacity(0.85))
        .on_click(cx.listener(move |this, _, _, cx| {
            this.send_human_hotkey(keys, cx);
        }))
        .child(label)
}

/// Floating popovers anchored directly under the TopBar with click-away backdrop (Left & Right click).
pub fn render_topbar_popovers(
    wb: &VersyxDeskWorkbench,
    active_info: Option<&SessionInfo>,
    window: &mut Window,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> Option<AnyElement> {
    if !wb.host_switcher_open
        && !wb.clipboard_popover_open
        && !wb.display_popover_open
        && !wb.grid_popover_open
    {
        return None;
    }

    let mut layer = div()
        .id("topbar-popover-backdrop")
        .absolute()
        .top(px(TOPBAR_HEIGHT))
        .left_0()
        .right_0()
        .bottom_0()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, window, cx| {
                this.close_topbar_popovers();
                if this.active_session.is_some() {
                    window.focus(&this.viewport_focus);
                }
                cx.notify();
            }),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(|this, _, window, cx| {
                this.close_topbar_popovers();
                if this.active_session.is_some() {
                    window.focus(&this.viewport_focus);
                }
                cx.notify();
            }),
        )
        .on_mouse_move(cx.listener(|this, evt: &MouseMoveEvent, window, cx| {
            match this.grid_dragging {
                GridColorDrag::Spectrum => {
                    this.update_grid_from_spectrum_point(evt.position, window, cx);
                }
                GridColorDrag::ValueSlider => {
                    this.update_grid_from_slider_point(evt.position, window, cx);
                }
                GridColorDrag::None => {}
            }
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|this, _, _, _cx| {
                this.grid_dragging = GridColorDrag::None;
            }),
        )
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(|this, _, _, _cx| {
                this.grid_dragging = GridColorDrag::None;
            }),
        );

    // 1. Host / Session Switcher Dropdown
    if wb.host_switcher_open {
        let active_host_id = wb.active_session.as_ref().map(|s| s.host.id.clone());
        let active_sess_id = wb.active_session_id.clone();

        layer = layer.child(
            div()
                .id("popover-host-switcher")
                .absolute()
                .top(px(6.))
                .left(px(48.))
                .w(px(332.))
                .max_w_full()
                .rounded(px(12.))
                .bg(theme::bg_topbar())
                .border_1()
                .border_color(theme::border_hairline())
                .shadow_lg()
                .p_3()
                .flex()
                .flex_col()
                .gap_2()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .pb_2()
                        .border_b_1()
                        .border_color(theme::border_subtle())
                        .child(
                            div()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_2XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text_muted())
                                .child("REMOTE TARGETS"),
                        )
                        .child(
                            div()
                                .id("sw-add-pc")
                                .px(px(8.))
                                .py(px(4.))
                                .rounded_md()
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text_secondary())
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::bg_white_06()).text_color(theme::text_white()))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_new_host_modal(window, cx);
                                }))
                                .child("+ Add PC"),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .max_h(px(340.))
                        .min_h(px(0.))
                        .flex()
                        .flex_col()
                        .overflow_hidden()
                        .child(
                            div()
                                .id("sw-hosts-scroll")
                                .size_full()
                                .overflow_y_scrollbar()
                                .child(
                                    div()
                                        .w_full()
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .children(wb.hosts.iter().enumerate().map(|(ix, host)| {
                                            let hid = host.id.clone();
                                            let is_active =
                                                active_host_id.as_deref() == Some(host.id.as_str());
                                            let has_session =
                                                wb.sessions.iter().any(|s| s.host_id == host.id);
                                            let proto = match host.protocol {
                                                HostProtocol::Native => "NATIVE",
                                                HostProtocol::Sandbox => "SANDBOX",
                                                HostProtocol::Rdp => "RDP",
                                                HostProtocol::Vnc => "VNC",
                                            };
                                            let subtitle = if host.protocol == HostProtocol::Sandbox
                                            {
                                                "Built-in Windows 11 Simulator".to_string()
                                            } else {
                                                format!("{}:{} · {proto}", host.hostname, host.port)
                                            };
                                            div()
                                                .id(("sw-host", ix))
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .px_2()
                                                .py(px(7.))
                                                .rounded_lg()
                                                .bg(if is_active {
                                                    theme::bg_tab_active()
                                                } else {
                                                    rgba(0x00000000).into()
                                                })
                                                .border_1()
                                                .border_color(if is_active {
                                                    theme::border_strong()
                                                } else {
                                                    rgba(0x00000000).into()
                                                })
                                                .cursor_pointer()
                                                .hover(|s| s.bg(theme::bg_white_06()))
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.launch_host(&hid, window, cx);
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
                                                                .size(px(7.))
                                                                .rounded_full()
                                                                .bg(if is_active || has_session {
                                                                    theme::signal_live()
                                                                } else {
                                                                    theme::text_dim()
                                                                }),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex_1()
                                                                .flex()
                                                                .flex_col()
                                                                .min_w_0()
                                                                .child(
                                                                    div()
                                                                        .w_full()
                                                                        .truncate()
                                                                        .text_size(px(theme::TEXT_SM))
                                                                        .font_weight(
                                                                            gpui::FontWeight::MEDIUM,
                                                                        )
                                                                        .text_color(
                                                                            theme::text_primary(),
                                                                        )
                                                                        .child(host.name.clone()),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .w_full()
                                                                        .truncate()
                                                                        .text_size(px(theme::TEXT_XS))
                                                                        .font_family(
                                                                            theme::MONO_FONT,
                                                                        )
                                                                        .text_color(
                                                                            theme::text_dim(),
                                                                        )
                                                                        .child(subtitle),
                                                                ),
                                                        ),
                                                )
                                                .when(has_session && !is_active, |row| {
                                                    row.child(
                                                        div()
                                                            .flex_none()
                                                            .px(px(6.))
                                                            .py(px(2.))
                                                            .rounded_md()
                                                            .bg(theme::signal_live_bg())
                                                            .border_1()
                                                            .border_color(theme::signal_live_border())
                                                            .font_family(theme::MONO_FONT)
                                                            .text_size(px(theme::TEXT_2XS))
                                                            .text_color(theme::signal_live_text())
                                                            .child("LIVE"),
                                                    )
                                                })
                                        })),
                                ),
                        ),
                )
                .when_some(active_sess_id, |card, sid| {
                    card.child(
                        div()
                            .pt_2()
                            .border_t_1()
                            .border_color(theme::border_subtle())
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .id("sw-detach")
                                    .flex_1()
                                    .py(px(7.))
                                    .rounded_lg()
                                    .bg(theme::bg_pill())
                                    .border_1()
                                    .border_color(theme::border_hairline())
                                    .text_center()
                                    .text_size(px(theme::TEXT_XS))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::text_primary())
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::bg_pill_hover()))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.detach_session(window, cx);
                                    }))
                                    .child("Detach (Keep Alive)"),
                            )
                            .child(
                                div()
                                    .id("sw-end")
                                    .px(px(14.))
                                    .py(px(7.))
                                    .rounded_lg()
                                    .bg(theme::rose_bg())
                                    .border_1()
                                    .border_color(theme::rose_border())
                                    .text_size(px(theme::TEXT_XS))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::rose_300())
                                    .cursor_pointer()
                                    .hover(|s| {
                                        s.bg(rgba(0xef444438)).text_color(theme::rose_200())
                                    })
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.end_session(&sid, window, cx);
                                    }))
                                    .child("End"),
                            ),
                    )
                }),
        );
    }

    // 2. Grid Overlay & Colour Picker Popover
    if wb.grid_popover_open {
        layer = layer.child(color_picker::render_grid_popover(wb, window, cx));
    }

    // 3. Clipboard Sync Popover
    if wb.clipboard_popover_open {
        layer = layer.child(
            div()
                .id("popover-clipboard")
                .absolute()
                .top(px(6.))
                .right(px(14.))
                .w(px(380.))
                .max_w_full()
                .rounded(px(12.))
                .bg(theme::bg_topbar())
                .border_1()
                .border_color(theme::border_hairline())
                .shadow_lg()
                .p_3()
                .flex()
                .flex_col()
                .gap(px(10.))
                .overflow_hidden()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(theme::TEXT_SM))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text_primary())
                                .child("Clipboard Sync"),
                        )
                        .child(
                            div()
                                .id("clip-close")
                                .p(px(4.))
                                .rounded_md()
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::bg_white_06()))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.clipboard_popover_open = false;
                                    if this.active_session.is_some() {
                                        window.focus(&this.viewport_focus);
                                    }
                                    cx.notify();
                                }))
                                .child(
                                    Icon::new(IconName::Close)
                                        .size(px(14.))
                                        .text_color(theme::text_muted()),
                                ),
                        ),
                )
                .child(theme::styled_textarea(&wb.clipboard_input, 114., window, cx))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(6.))
                        .child(
                            div()
                                .id("clip-local-to-pc")
                                .px(px(10.))
                                .py(px(6.))
                                .rounded_lg()
                                .bg(theme::bg_pill())
                                .border_1()
                                .border_color(theme::border_hairline())
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text_secondary())
                                .cursor_pointer()
                                .hover(|s| {
                                    s.bg(theme::bg_pill_hover())
                                        .border_color(theme::border_strong())
                                        .text_color(theme::text_primary())
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.paste_from_local_clipboard(window, cx);
                                }))
                                .child("Sync Local → PC"),
                        )
                        .child(
                            div()
                                .id("clip-copy-local")
                                .px(px(10.))
                                .py(px(6.))
                                .rounded_lg()
                                .bg(theme::bg_pill())
                                .border_1()
                                .border_color(theme::border_hairline())
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text_secondary())
                                .cursor_pointer()
                                .hover(|s| {
                                    s.bg(theme::bg_pill_hover())
                                        .border_color(theme::border_strong())
                                        .text_color(theme::text_primary())
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.pull_remote_clipboard_to_local(window, cx);
                                }))
                                .child("Copy Local"),
                        )
                        .child(
                            div()
                                .id("clip-push-pc")
                                .px(px(12.))
                                .py(px(6.))
                                .rounded_lg()
                                .bg(theme::btn_elevated_bg())
                                .border_1()
                                .border_color(theme::btn_elevated_border())
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text_white())
                                .cursor_pointer()
                                .hover(|s| {
                                    s.bg(theme::btn_elevated_hover())
                                        .border_color(theme::btn_elevated_border_hover())
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.sync_clipboard_to_remote(window, cx);
                                }))
                                .child("Push to PC"),
                        ),
                ),
        );
    }

    // 3. Display Resolution & Multi-Monitor Popover
    if wb.display_popover_open {
        let presets: [(&str, u32, u32); 3] = [
            ("1280×720", 1280, 720),
            ("1600×900", 1600, 900),
            ("1920×1080", 1920, 1080),
        ];
        let is_native_sess = active_info
            .map(|i| i.protocol == HostProtocol::Native)
            .unwrap_or(false);
        let remote_monitors = active_info
            .map(|i| i.remote_monitors.clone())
            .unwrap_or_default();
        let active_mon_idx = active_info
            .map(|i| i.active_monitor_index)
            .unwrap_or(0);
        layer = layer.child(
            div()
                .id("popover-display")
                .absolute()
                .top(px(6.))
                .right(px(16.))
                .w(px(356.))
                .max_w_full()
                .rounded(px(14.))
                .bg(theme::bg_topbar())
                .border_1()
                .border_color(theme::border_hairline())
                .shadow_lg()
                .p_3()
                .flex()
                .flex_col()
                .gap_3()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(theme::TEXT_SM))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text_primary())
                                .child("Display & Multi-Monitor"),
                        )
                        .child(
                            div()
                                .id("disp-close")
                                .p(px(3.))
                                .rounded_md()
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::bg_white_06()))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.display_popover_open = false;
                                    if this.active_session.is_some() {
                                        window.focus(&this.viewport_focus);
                                    }
                                    cx.notify();
                                }))
                                .child(
                                    Icon::new(IconName::Close)
                                        .size(px(14.))
                                        .text_color(theme::text_muted()),
                                ),
                        ),
                )
                .when(is_native_sess && remote_monitors.is_empty(), |col| {
                    col.child(
                        div()
                            .px(px(10.))
                            .py(px(9.))
                            .rounded_lg()
                            .bg(theme::bg_input())
                            .border_1()
                            .border_color(theme::border_subtle())
                            .text_size(px(theme::TEXT_XS))
                            .text_color(theme::text_muted())
                            .child("Awaiting monitor list from VersyxDesk-Host…"),
                    )
                })
                .when(!remote_monitors.is_empty(), |col| {
                    let count = remote_monitors.len();
                    col.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(
                                div()
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(theme::TEXT_2XS))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::text_muted())
                                    .child(format!("CONNECTED MONITORS ({count})")),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(5.))
                                    .children(remote_monitors.into_iter().map(|mon| {
                                        let idx = mon.index;
                                        let is_cur = idx == active_mon_idx;
                                        div()
                                            .id(("disp-mon", idx as usize))
                                            .px(px(10.))
                                            .py(px(7.))
                                            .rounded_lg()
                                            .bg(if is_cur {
                                                theme::signal_live_bg()
                                            } else {
                                                theme::bg_pill()
                                            })
                                            .border_1()
                                            .border_color(if is_cur {
                                                theme::signal_live_border()
                                            } else {
                                                theme::border_hairline()
                                            })
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap_2()
                                            .cursor_pointer()
                                            .hover(|s| {
                                                if is_cur {
                                                    s
                                                } else {
                                                    s.bg(theme::bg_pill_hover())
                                                }
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if let Some(ref s) = this.active_session {
                                                    s.select_monitor(idx);
                                                    this.display_popover_open = false;
                                                    this.refresh_all_snapshots(cx);
                                                }
                                            }))
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap_2()
                                                    .min_w_0()
                                                    .child(
                                                        div()
                                                            .flex_none()
                                                            .size(px(7.))
                                                            .rounded_full()
                                                            .bg(if is_cur {
                                                                theme::signal_live()
                                                            } else {
                                                                theme::text_dim()
                                                            }),
                                                    )
                                                    .child(
                                                        div()
                                                            .truncate()
                                                            .text_size(px(theme::TEXT_XS))
                                                            .font_weight(if is_cur {
                                                                gpui::FontWeight::SEMIBOLD
                                                            } else {
                                                                gpui::FontWeight::MEDIUM
                                                            })
                                                            .text_color(if is_cur {
                                                                theme::signal_live_text()
                                                            } else {
                                                                theme::text_primary()
                                                            })
                                                            .child(mon.name.clone()),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .flex_none()
                                                    .font_family(theme::MONO_FONT)
                                                    .text_size(px(theme::TEXT_2XS))
                                                    .text_color(theme::text_muted())
                                                    .child(format!("{}×{}", mon.width, mon.height)),
                                            )
                                    })),
                            ),
                    )
                })
                .when(!is_native_sess, |col| {
                    col.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(
                                div()
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(theme::TEXT_2XS))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::text_muted())
                                    .child("RESOLUTION PRESETS"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap(px(6.))
                                    .children(presets.into_iter().enumerate().map(|(ix, (lbl, w, h))| {
                                        div()
                                            .id(("disp-preset", ix))
                                            .px(px(10.))
                                            .py(px(6.))
                                            .rounded_md()
                                            .bg(theme::bg_pill())
                                            .border_1()
                                            .border_color(theme::border_hairline())
                                            .font_family(theme::MONO_FONT)
                                            .text_size(px(theme::TEXT_XS))
                                            .text_color(theme::text_secondary())
                                            .cursor_pointer()
                                            .hover(|s| s.bg(theme::bg_pill_hover()))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                if let Some(ref s) = this.active_session {
                                                    let (nw, nh) = s.request_resize(w, h);
                                                    this.resize_w_input.update(cx, |st, cx| {
                                                        st.set_value(nw.to_string(), window, cx)
                                                    });
                                                    this.resize_h_input.update(cx, |st, cx| {
                                                        st.set_value(nh.to_string(), window, cx)
                                                    });
                                                    this.display_popover_open = false;
                                                    this.show_toast(
                                                        format!("Requested {nw}×{nh} display resize"),
                                                        "info",
                                                        cx,
                                                    );
                                                    this.refresh_all_snapshots(cx);
                                                }
                                            }))
                                            .child(lbl)
                                    }))
                                    .child(
                                        div()
                                            .id("disp-match-window")
                                            .px(px(10.))
                                            .py(px(6.))
                                            .rounded_md()
                                            .bg(theme::bg_tab_active())
                                            .border_1()
                                            .border_color(theme::border_strong())
                                            .text_size(px(theme::TEXT_XS))
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(theme::text_primary())
                                            .cursor_pointer()
                                            .hover(|s| s.bg(theme::bg_pill_hover()))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.match_viewport_size(window, cx);
                                            }))
                                            .child("Match Window"),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(div().flex_1().min_w_0().child(theme::styled_input(&wb.resize_w_input)))
                            .child(
                                div()
                                    .text_size(px(theme::TEXT_SM))
                                    .text_color(theme::text_dim())
                                    .child("×"),
                            )
                            .child(div().flex_1().min_w_0().child(theme::styled_input(&wb.resize_h_input)))
                            .child(
                                div()
                                    .id("disp-apply")
                                    .h(px(34.))
                                    .px(px(14.))
                                    .rounded_lg()
                                    .bg(theme::btn_elevated_bg())
                                    .border_1()
                                    .border_color(theme::btn_elevated_border())
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(theme::TEXT_XS))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::text_white())
                                    .cursor_pointer()
                                    .hover(|s| {
                                        s.bg(theme::btn_elevated_hover())
                                            .border_color(theme::btn_elevated_border_hover())
                                    })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        let w = this
                                            .resize_w_input
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .parse::<u32>()
                                            .unwrap_or(1280)
                                            .clamp(320, 3840);
                                        let h = this
                                            .resize_h_input
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .parse::<u32>()
                                            .unwrap_or(720)
                                            .clamp(240, 2160);
                                        if let Some(ref s) = this.active_session {
                                            let (nw, nh) = s.request_resize(w, h);
                                            this.resize_w_input.update(cx, |st, cx| {
                                                st.set_value(nw.to_string(), window, cx)
                                            });
                                            this.resize_h_input.update(cx, |st, cx| {
                                                st.set_value(nh.to_string(), window, cx)
                                            });
                                            this.display_popover_open = false;
                                            this.show_toast(
                                                format!("Requested {nw}×{nh} display resize"),
                                                "info",
                                                cx,
                                            );
                                            this.refresh_all_snapshots(cx);
                                        }
                                    }))
                                    .child("Apply"),
                            ),
                    )
                })
                .child(
                    div()
                        .pt_2()
                        .border_t_1()
                        .border_color(theme::border_subtle())
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(
                            div()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_2XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text_muted())
                                .child("MULTI-MONITOR SHORTCUTS"),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .id("disp-move-left")
                                        .flex_1()
                                        .py(px(6.))
                                        .rounded_md()
                                        .bg(theme::bg_pill())
                                        .border_1()
                                        .border_color(theme::border_hairline())
                                        .text_center()
                                        .text_size(px(theme::TEXT_XS))
                                        .text_color(theme::text_secondary())
                                        .cursor_pointer()
                                        .hover(|s| s.bg(theme::bg_pill_hover()))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.send_human_hotkey(&["win", "shift", "left"], cx);
                                        }))
                                        .child("← Move App Left"),
                                )
                                .child(
                                    div()
                                        .id("disp-move-right")
                                        .flex_1()
                                        .py(px(6.))
                                        .rounded_md()
                                        .bg(theme::bg_pill())
                                        .border_1()
                                        .border_color(theme::border_hairline())
                                        .text_center()
                                        .text_size(px(theme::TEXT_XS))
                                        .text_color(theme::text_secondary())
                                        .cursor_pointer()
                                        .hover(|s| s.bg(theme::bg_pill_hover()))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.send_human_hotkey(&["win", "shift", "right"], cx);
                                        }))
                                        .child("Move App Right →"),
                                ),
                        ),
                ),
        );
    }

    Some(layer.into_any_element())
}
