use crate::assets::VersyxIcon;
use crate::color_picker::{self, GridColorDrag};
use crate::state::{UpdateUiState, VersyxDeskWorkbench};
use crate::theme::{self, ScaleMode};
use versyxdesk_core::types::{ControlMode, HostProtocol, SessionInfo};
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, MouseButton, MouseMoveEvent,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window, WindowControlArea,
    div, prelude::FluentBuilder as _, px, rgba,
};
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::tooltip::Tooltip;
use gpui_component::{Icon, IconName};

pub const TOPBAR_HEIGHT: f32 = 40.0;
const CTRL_HEIGHT: f32 = 26.0;

fn toolbar_sep() -> impl IntoElement {
    div()
        .flex_none()
        .w(px(1.))
        .h(px(14.))
        .mx(px(4.))
        .bg(theme::toolbar_divider())
}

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
    let compact_bar = window.viewport_size().width < px(1360.);

    div()
        .h(px(TOPBAR_HEIGHT))
        .w_full()
        .flex_none()
        .bg(theme::bg_topbar())
        .border_b_1()
        .border_color(theme::border_hairline())
        .pl(px(8.))
        .flex()
        .items_center()
        .overflow_hidden()
        // ---------------- LEFT CLUSTER (Icon-Only Mark | Host Switcher | Flat Meta) ----------------
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(2.))
                .min_w_0()
                // Icon-only Versyx cube mark (returns to Mission Control)
                .child(
                    div()
                        .id("topbar-brand")
                        .flex_none()
                        .size(px(28.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(theme::RADIUS_SM))
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::bg_hover()))
                        .on_click(cx.listener(|this, _, window, cx| {
                            if this.active_session.is_some() {
                                this.detach_session(window, cx);
                            } else {
                                this.close_topbar_popovers();
                                cx.notify();
                            }
                        }))
                        .child(theme::render_versyx_mark(21.)),
                )
                .child(toolbar_sep())
                // Borderless Host / Session Picker
                .child(
                    div()
                        .id("topbar-host-switcher")
                        .h(px(CTRL_HEIGHT))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .min_w_0()
                        .px(px(7.))
                        .rounded(px(theme::RADIUS_SM))
                        .bg(if wb.host_switcher_open {
                            theme::bg_selected()
                        } else {
                            rgba(0x00000000).into()
                        })
                        .cursor_pointer()
                        .hover(|s| {
                            if wb.host_switcher_open {
                                s
                            } else {
                                s.bg(theme::bg_hover())
                            }
                        })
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
                                .min_w(px(68.))
                                .max_w(px(if compact_bar { 144. } else { 184. }))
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
                                .size(px(11.))
                                .text_color(theme::text_dim())
                                .flex_none(),
                        ),
                )
                // Flat metadata telemetry (no boxed pill!)
                .when(!compact_bar || active_info.is_none(), |left| {
                    left.child(toolbar_sep()).child(if let Some(info) = active_info {
                        let proto = match info.protocol {
                            HostProtocol::Native => "Native",
                            HostProtocol::Sandbox => "Sandbox",
                            HostProtocol::Rdp => "RDP",
                            HostProtocol::Vnc => "VNC",
                        };
                        div()
                            .flex_none()
                            .px(px(4.))
                            .font_family(theme::MONO_FONT)
                            .text_size(px(theme::TEXT_XS))
                            .text_color(theme::text_dim())
                            .child(format!("{}×{} · {proto}", info.width, info.height))
                            .into_any_element()
                    } else {
                        div()
                            .id("topbar-native-meta")
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .px(px(4.))
                            .child(div().size(px(5.5)).rounded_full().bg(theme::signal_live()))
                            .child(
                                div()
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(theme::TEXT_XS))
                                    .text_color(theme::text_dim())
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
                .min_w(px(8.))
                .window_control_area(WindowControlArea::Drag),
        )
        // ---------------- CENTER CLUSTER (Flat Borderless Control Mode Strip) ----------------
        .when(active_info.is_some(), |bar| {
            bar.child(
                div()
                    .flex_none()
                    .h(px(CTRL_HEIGHT))
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .children([
                        control_mode_item(
                            0,
                            "Human",
                            ControlMode::Human,
                            current_mode,
                            theme::bg_selected(),
                            theme::text_white(),
                            cx,
                        ),
                        control_mode_item(
                            1,
                            "Co-Pilot",
                            ControlMode::Copilot,
                            current_mode,
                            theme::amber_bg(),
                            theme::amber_300(),
                            cx,
                        ),
                        control_mode_item(
                            2,
                            "Auto",
                            ControlMode::Autonomous,
                            current_mode,
                            theme::signal_live_bg(),
                            theme::signal_live_text(),
                            cx,
                        ),
                        control_mode_item(
                            3,
                            "Watch",
                            ControlMode::Watch,
                            current_mode,
                            theme::bg_selected(),
                            theme::text_white(),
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
                    .min_w(px(8.))
                    .window_control_area(WindowControlArea::Drag),
            )
        })
        // ---------------- RIGHT COMMAND BAR (Flat Zed/JetBrains Toolbar Groups) ----------------
        .child(
            div()
                .flex_none()
                .pr(px(4.))
                .flex()
                .items_center()
                .gap(px(1.))
                .when(active_info.is_some(), |r| {
                    r
                        // Group 1: Win  Run  CAD
                        .child(hotkey_action(
                            "tb-win",
                            "Win",
                            theme::text_secondary(),
                            theme::text_white(),
                            theme::bg_hover(),
                            &["win"],
                            cx,
                        ))
                        .child(hotkey_action(
                            "tb-run",
                            "Run",
                            theme::text_secondary(),
                            theme::text_white(),
                            theme::bg_hover(),
                            &["win", "r"],
                            cx,
                        ))
                        .child(hotkey_action(
                            "tb-cad",
                            "CAD",
                            theme::amber_fg_muted(),
                            theme::amber_300(),
                            theme::amber_hover_bg(),
                            &["ctrl", "alt", "delete"],
                            cx,
                        ))
                        .child(toolbar_sep())
                        // Group 2: Clip  Grid ▾
                        .child(
                            div()
                                .id("tb-clipboard")
                                .h(px(CTRL_HEIGHT))
                                .flex()
                                .items_center()
                                .justify_center()
                                .gap(px(5.))
                                .px(px(7.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(if wb.clipboard_popover_open {
                                    theme::bg_selected()
                                } else {
                                    rgba(0x00000000).into()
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
                                    if wb.clipboard_popover_open {
                                        s
                                    } else {
                                        s.bg(theme::bg_hover()).text_color(theme::text_white())
                                    }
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
                                        .size(px(12.5))
                                        .text_color(if wb.clipboard_popover_open {
                                            theme::text_white()
                                        } else {
                                            theme::text_muted()
                                        }),
                                )
                                .child("Clip"),
                        )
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
                                .px(px(7.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(if active_btn {
                                    theme::bg_selected()
                                } else {
                                    rgba(0x00000000).into()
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
                                    if active_btn {
                                        s
                                    } else {
                                        s.bg(theme::bg_hover()).text_color(theme::text_white())
                                    }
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
                                        .size(px(8.5))
                                        .rounded(px(2.))
                                        .bg(color_picker::rgb_to_hsla(gr, gg, gb, 0xff))
                                        .border_1()
                                        .border_color(rgba(0xffffff55))
                                        .into_any_element()
                                } else {
                                    Icon::new(IconName::Frame)
                                        .size(px(12.5))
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
                                        .size(px(11.))
                                        .text_color(theme::text_dim()),
                                )
                        })
                        .child(toolbar_sep())
                        // Group 3: Fit  Fill  1:1 (sentence case, fill reserved for selected!)
                        .child(
                            div()
                                .h(px(CTRL_HEIGHT))
                                .flex()
                                .items_center()
                                .gap(px(2.))
                                .children([
                                    scale_mode_item(0, "Fit", ScaleMode::Fit, wb.scale_mode, cx),
                                    scale_mode_item(1, "Fill", ScaleMode::Fill, wb.scale_mode, cx),
                                    scale_mode_item(
                                        2,
                                        "1:1",
                                        ScaleMode::Native,
                                        wb.scale_mode,
                                        cx,
                                    ),
                                ]),
                        )
                        .child(toolbar_sep())
                        // Group 4: Display ▾  PNG  ↗
                        .child(
                            div()
                                .id("tb-display")
                                .h(px(CTRL_HEIGHT))
                                .flex()
                                .items_center()
                                .justify_center()
                                .gap(px(4.))
                                .px(px(7.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(if wb.display_popover_open {
                                    theme::bg_selected()
                                } else {
                                    rgba(0x00000000).into()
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
                                    if wb.display_popover_open {
                                        s
                                    } else {
                                        s.bg(theme::bg_hover()).text_color(theme::text_white())
                                    }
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
                                        .size(px(11.))
                                        .text_color(theme::text_dim()),
                                ),
                        )
                        .child(
                            div()
                                .id("tb-snap")
                                .h(px(CTRL_HEIGHT))
                                .px(px(7.))
                                .rounded(px(theme::RADIUS_SM))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text_secondary())
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_white()))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.save_png_snapshot(cx);
                                }))
                                .child("PNG"),
                        )
                        .child(
                            div()
                                .id("tb-fullscreen")
                                .size(px(CTRL_HEIGHT))
                                .rounded(px(theme::RADIUS_SM))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_color(theme::text_secondary())
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_white()))
                                .on_click(cx.listener(|_this, _, window, _cx| {
                                    window.toggle_fullscreen();
                                }))
                                .child(Icon::new(IconName::Maximize).size(px(12.5))),
                        )
                        .child(toolbar_sep())
                })
                // Group 5: AI Sidebar Toggle (icon-only, flat, transparent at rest)
                .child({
                    let show_sidebar = wb.show_sidebar;
                    div()
                        .id("tb-ai-sidebar")
                        .size(px(CTRL_HEIGHT))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(theme::RADIUS_SM))
                        .text_color(if show_sidebar {
                            theme::text_white()
                        } else {
                            theme::text_muted()
                        })
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_white()))
                        .tooltip(move |window, cx| {
                            Tooltip::new(if show_sidebar {
                                "Hide AI sidebar"
                            } else {
                                "Show AI sidebar"
                            })
                            .build(window, cx)
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.show_sidebar = !this.show_sidebar;
                            cx.notify();
                        }))
                        .child(Icon::new(IconName::Bot).size(px(13.5)))
                })
                // Group 6: Help (? ▾) menu — transparent at rest, active fill ONLY when open
                .child({
                    let show_update_dot = wb.has_visible_update_indicator();
                    div()
                        .id("tb-help")
                        .h(px(CTRL_HEIGHT))
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(3.))
                        .px(px(7.))
                        .rounded(px(theme::RADIUS_SM))
                        .bg(if wb.help_popover_open {
                            theme::bg_selected()
                        } else {
                            rgba(0x00000000).into()
                        })
                        .text_color(if wb.help_popover_open {
                            theme::text_white()
                        } else {
                            theme::text_muted()
                        })
                        .cursor_pointer()
                        .hover(|s| {
                            if wb.help_popover_open {
                                s
                            } else {
                                s.bg(theme::bg_hover()).text_color(theme::text_white())
                            }
                        })
                        .on_click(cx.listener(|this, _, window, cx| {
                            let next = !this.help_popover_open;
                            this.close_topbar_popovers();
                            this.help_popover_open = next;
                            if next {
                                this.release_held_modifiers(cx);
                            } else if this.active_session.is_some() && !this.has_active_overlay() {
                                window.focus(&this.viewport_focus);
                            }
                            cx.notify();
                        }))
                        .child(
                            div()
                                .relative()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(Icon::new(VersyxIcon::CircleHelp).size(px(13.5)))
                                .when(show_update_dot, |wrap| {
                                    wrap.child(
                                        div()
                                            .absolute()
                                            .top(px(-2.))
                                            .right(px(-2.5))
                                            .size(px(6.))
                                            .rounded_full()
                                            .bg(theme::signal_live())
                                            .border_1()
                                            .border_color(theme::bg_topbar()),
                                    )
                                }),
                        )
                        .child(
                            Icon::new(IconName::ChevronDown)
                                .size(px(10.5))
                                .text_color(if wb.help_popover_open {
                                    theme::text_secondary()
                                } else {
                                    theme::text_dim()
                                }),
                        )
                }),
        )
        // ---------------- NATIVE WINDOWS 11 CAPTION CONTROLS (Min / Max+Snap / Close) ----------------
        .when(!is_fullscreen, |bar| {
            bar.child(
                div()
                    .flex_none()
                    .h_full()
                    .flex()
                    .items_center()
                    .child(toolbar_sep())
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

fn control_mode_item(
    ix: usize,
    label: &'static str,
    mode: ControlMode,
    current: ControlMode,
    active_bg: gpui::Hsla,
    active_text: gpui::Hsla,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement + use<> {
    let active = mode == current;
    div()
        .id(("tb-mode", ix))
        .h_full()
        .px(px(8.))
        .rounded(px(theme::RADIUS_SM))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(theme::TEXT_XS))
        .font_weight(gpui::FontWeight::MEDIUM)
        .bg(if active {
            active_bg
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
                s.text_color(theme::text_white()).bg(theme::bg_hover())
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

fn scale_mode_item(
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
        .px(px(8.))
        .rounded(px(theme::RADIUS_SM))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(theme::TEXT_XS))
        .font_weight(gpui::FontWeight::MEDIUM)
        .bg(if active {
            theme::bg_selected()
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
                s.text_color(theme::text_white()).bg(theme::bg_hover())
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

fn hotkey_action(
    id: &'static str,
    label: &'static str,
    fg: gpui::Hsla,
    hover_fg: gpui::Hsla,
    hover_bg: gpui::Hsla,
    keys: &'static [&'static str],
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement + use<> {
    div()
        .id(id)
        .h(px(CTRL_HEIGHT))
        .px(px(7.))
        .rounded(px(theme::RADIUS_SM))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(theme::TEXT_XS))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(fg)
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg).text_color(hover_fg))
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
        && !wb.help_popover_open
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
        let show_sandbox = wb.is_sandbox_enabled();
        let visible_hosts: Vec<_> = wb
            .hosts
            .iter()
            .filter(|host| {
                host.protocol != HostProtocol::Sandbox
                    || show_sandbox
                    || active_host_id.as_deref() == Some(host.id.as_str())
                    || wb.sessions.iter().any(|s| s.host_id == host.id)
            })
            .collect();
        let no_visible_hosts = visible_hosts.is_empty();

        layer = layer.child(
            div()
                .id("popover-host-switcher")
                .absolute()
                .top(px(6.))
                .left(px(44.))
                .w(px(332.))
                .max_w_full()
                .rounded(px(theme::RADIUS_MD))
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
                                .px(px(7.))
                                .py(px(3.))
                                .rounded(px(theme::RADIUS_SM))
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text_secondary())
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_white()))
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
                                        .when(no_visible_hosts, |list| {
                                            list.child(
                                                div()
                                                    .px_2()
                                                    .py(px(10.))
                                                    .text_size(px(theme::TEXT_XS))
                                                    .text_color(theme::text_dim())
                                                    .child(
                                                        "No saved targets yet. Click + Add PC to add one.",
                                                    ),
                                            )
                                        })
                                        .children(visible_hosts.into_iter().enumerate().map(|(ix, host)| {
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
                                                .py(px(6.))
                                                .rounded(px(theme::RADIUS_SM))
                                                .bg(if is_active {
                                                    theme::bg_selected()
                                                } else {
                                                    rgba(0x00000000).into()
                                                })
                                                .cursor_pointer()
                                                .hover(|s| {
                                                    if is_active {
                                                        s
                                                    } else {
                                                        s.bg(theme::bg_hover())
                                                    }
                                                })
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
                                                            .px(px(5.))
                                                            .py(px(1.))
                                                            .rounded(px(theme::RADIUS_XS))
                                                            .bg(theme::signal_live_bg())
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
                                    .py(px(6.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(theme::bg_pill())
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
                                    .px(px(12.))
                                    .py(px(6.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(theme::rose_bg())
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
                .rounded(px(theme::RADIUS_MD))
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
                                .rounded(px(theme::RADIUS_SM))
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::bg_hover()))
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
                        .gap(px(4.))
                        .child(
                            div()
                                .id("clip-local-to-pc")
                                .px(px(9.))
                                .py(px(5.))
                                .rounded(px(theme::RADIUS_SM))
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text_secondary())
                                .cursor_pointer()
                                .hover(|s| {
                                    s.bg(theme::bg_hover()).text_color(theme::text_white())
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.paste_from_local_clipboard(window, cx);
                                }))
                                .child("Sync Local → PC"),
                        )
                        .child(
                            div()
                                .id("clip-copy-local")
                                .px(px(9.))
                                .py(px(5.))
                                .rounded(px(theme::RADIUS_SM))
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text_secondary())
                                .cursor_pointer()
                                .hover(|s| {
                                    s.bg(theme::bg_hover()).text_color(theme::text_white())
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.pull_remote_clipboard_to_local(window, cx);
                                }))
                                .child("Copy Local"),
                        )
                        .child(
                            div()
                                .id("clip-push-pc")
                                .px(px(11.))
                                .py(px(5.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(theme::btn_elevated_bg())
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text_white())
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::btn_elevated_hover()))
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
                .rounded(px(theme::RADIUS_MD))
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
                                .rounded(px(theme::RADIUS_SM))
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::bg_hover()))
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
                            .py(px(8.))
                            .rounded(px(theme::RADIUS_SM))
                            .bg(theme::bg_input())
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
                                    .gap(px(4.))
                                    .children(remote_monitors.into_iter().map(|mon| {
                                        let idx = mon.index;
                                        let is_cur = idx == active_mon_idx;
                                        div()
                                            .id(("disp-mon", idx as usize))
                                            .px(px(9.))
                                            .py(px(6.))
                                            .rounded(px(theme::RADIUS_SM))
                                            .bg(if is_cur {
                                                theme::signal_live_bg()
                                            } else {
                                                theme::bg_input()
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
                                                    s.bg(theme::bg_hover())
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
                                            .px(px(9.))
                                            .py(px(5.))
                                            .rounded(px(theme::RADIUS_SM))
                                            .bg(theme::bg_pill())
                                            .font_family(theme::MONO_FONT)
                                            .text_size(px(theme::TEXT_XS))
                                            .text_color(theme::text_secondary())
                                            .cursor_pointer()
                                            .hover(|s| {
                                                s.bg(theme::bg_pill_hover())
                                                    .text_color(theme::text_white())
                                            })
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
                                            .px(px(9.))
                                            .py(px(5.))
                                            .rounded(px(theme::RADIUS_SM))
                                            .bg(theme::bg_selected())
                                            .text_size(px(theme::TEXT_XS))
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(theme::text_white())
                                            .cursor_pointer()
                                            .hover(|s| s.bg(theme::btn_elevated_hover()))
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
                                    .h(px(32.))
                                    .px(px(13.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(theme::btn_elevated_bg())
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(theme::TEXT_XS))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::text_white())
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::btn_elevated_hover()))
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
                                        .rounded(px(theme::RADIUS_SM))
                                        .bg(theme::bg_pill())
                                        .text_center()
                                        .text_size(px(theme::TEXT_XS))
                                        .text_color(theme::text_secondary())
                                        .cursor_pointer()
                                        .hover(|s| {
                                            s.bg(theme::bg_pill_hover())
                                                .text_color(theme::text_white())
                                        })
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
                                        .rounded(px(theme::RADIUS_SM))
                                        .bg(theme::bg_pill())
                                        .text_center()
                                        .text_size(px(theme::TEXT_XS))
                                        .text_color(theme::text_secondary())
                                        .cursor_pointer()
                                        .hover(|s| {
                                            s.bg(theme::bg_pill_hover())
                                                .text_color(theme::text_white())
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.send_human_hotkey(&["win", "shift", "right"], cx);
                                        }))
                                        .child("Move App Right →"),
                                ),
                        ),
                ),
        );
    }

    // 4. Help & Updates Dropdown
    if wb.help_popover_open {
        let right_offset = if window.is_fullscreen() { 10. } else { 136. };
        let current_ver = versyxdesk_core::core_version();

        let (update_icon, update_label, update_label_color, badge_pill, is_emerald_pill): (
            AnyElement,
            &'static str,
            gpui::Hsla,
            Option<String>,
            bool,
        ) = match &wb.update_state {
            UpdateUiState::Checking => (
                Icon::new(IconName::LoaderCircle)
                    .size(px(13.5))
                    .text_color(theme::text_muted())
                    .flex_none()
                    .into_any_element(),
                "Checking for updates…",
                theme::text_secondary(),
                None,
                false,
            ),
            UpdateUiState::Available { release } if !wb.is_version_skipped(&release.version) => (
                Icon::new(VersyxIcon::Download)
                    .size(px(13.5))
                    .text_color(theme::signal_live())
                    .flex_none()
                    .into_any_element(),
                "Update available",
                theme::text_white(),
                Some(format!("v{}", release.version)),
                true,
            ),
            UpdateUiState::Downloading { release, .. } => (
                Icon::new(IconName::LoaderCircle)
                    .size(px(13.5))
                    .text_color(theme::text_secondary())
                    .flex_none()
                    .into_any_element(),
                "Downloading update…",
                theme::text_primary(),
                Some(format!("v{}", release.version)),
                false,
            ),
            UpdateUiState::ReadyToInstall { release, .. } => (
                Icon::new(IconName::CircleCheck)
                    .size(px(13.5))
                    .text_color(theme::signal_live())
                    .flex_none()
                    .into_any_element(),
                "Restart to update",
                theme::text_white(),
                Some(format!("v{}", release.version)),
                true,
            ),
            UpdateUiState::Installing { release } => (
                Icon::new(IconName::LoaderCircle)
                    .size(px(13.5))
                    .text_color(theme::text_secondary())
                    .flex_none()
                    .into_any_element(),
                "Installing update…",
                theme::text_primary(),
                Some(format!("v{}", release.version)),
                false,
            ),
            _ => (
                Icon::new(VersyxIcon::RefreshCw)
                    .size(px(13.5))
                    .text_color(theme::text_secondary())
                    .flex_none()
                    .into_any_element(),
                "Check for updates",
                theme::text_primary(),
                None,
                false,
            ),
        };

        let (footer_status, footer_status_color): (String, gpui::Hsla) = match &wb.update_state {
            UpdateUiState::Idle => ("Ready".to_string(), theme::text_dim()),
            UpdateUiState::Checking => ("Checking…".to_string(), theme::text_muted()),
            UpdateUiState::UpToDate { .. } => ("Up to date".to_string(), theme::text_dim()),
            UpdateUiState::Available { release } => {
                if wb.is_version_skipped(&release.version) {
                    (format!("v{} skipped", release.version), theme::text_dim())
                } else {
                    (
                        format!("v{} available", release.version),
                        theme::signal_live_text(),
                    )
                }
            }
            UpdateUiState::Downloading { progress, .. } => {
                let pct_str = match progress.total_bytes {
                    Some(total) if total > 0 => {
                        let pct = ((progress.downloaded_bytes as f64 / total as f64) * 100.0)
                            .clamp(0.0, 100.0);
                        format!("Downloading {pct:.0}%")
                    }
                    _ => "Downloading…".to_string(),
                };
                (pct_str, theme::text_secondary())
            }
            UpdateUiState::ReadyToInstall { release, .. } => (
                format!("v{} ready", release.version),
                theme::signal_live_text(),
            ),
            UpdateUiState::Installing { .. } => ("Restarting…".to_string(), theme::text_secondary()),
            UpdateUiState::Error {
                release: Some(_), ..
            } => ("Update failed".to_string(), theme::rose_300()),
            UpdateUiState::Error { release: None, .. } => {
                ("Check failed".to_string(), theme::rose_300())
            }
        };

        layer = layer.child(
            div()
                .id("popover-help")
                .absolute()
                .top(px(6.))
                .right(px(right_offset))
                .w(px(236.))
                .max_w_full()
                .rounded(px(theme::RADIUS_MD))
                .bg(theme::bg_topbar())
                .border_1()
                .border_color(theme::border_hairline())
                .shadow_lg()
                .p(px(6.))
                .flex()
                .flex_col()
                .gap(px(2.))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                // Row 1: Disabled placeholder reserved for upcoming Help sidebar
                .child(
                    div()
                        .id("help-about-placeholder")
                        .w_full()
                        .px(px(8.))
                        .py(px(6.))
                        .rounded(px(theme::RADIUS_SM))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .cursor_default()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .min_w_0()
                                .child(
                                    Icon::new(IconName::Info)
                                        .size(px(13.5))
                                        .text_color(theme::text_dim())
                                        .flex_none(),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(theme::TEXT_XS))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(theme::text_dim())
                                        .child("About VersyxDesk"),
                                ),
                        )
                        .child(
                            div()
                                .flex_none()
                                .px(px(5.))
                                .py(px(1.))
                                .rounded(px(theme::RADIUS_XS))
                                .bg(theme::bg_white_03())
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_2XS))
                                .text_color(theme::text_dim())
                                .child("Soon"),
                        ),
                )
                // Row 2: Clickable update action
                .child(
                    div()
                        .id("help-check-updates")
                        .w_full()
                        .px(px(8.))
                        .py(px(6.))
                        .rounded(px(theme::RADIUS_SM))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::bg_hover()))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_update_modal_from_menu(window, cx);
                        }))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .min_w_0()
                                .child(update_icon)
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(theme::TEXT_XS))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(update_label_color)
                                        .child(update_label),
                                ),
                        )
                        .when_some(badge_pill, |row, ver_pill| {
                            row.child(
                                div()
                                    .flex_none()
                                    .px(px(5.))
                                    .py(px(1.))
                                    .rounded(px(theme::RADIUS_XS))
                                    .bg(if is_emerald_pill {
                                        theme::signal_live_bg()
                                    } else {
                                        theme::bg_pill()
                                    })
                                    .border_1()
                                    .border_color(if is_emerald_pill {
                                        theme::signal_live_border()
                                    } else {
                                        theme::border_hairline()
                                    })
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(theme::TEXT_2XS))
                                    .text_color(if is_emerald_pill {
                                        theme::signal_live_text()
                                    } else {
                                        theme::text_secondary()
                                    })
                                    .child(ver_pill),
                            )
                        }),
                )
                // Subtle 1px divider separating Help/Updates from workspace toggles
                .child(
                    div()
                        .w_full()
                        .h(px(1.))
                        .my(px(4.))
                        .bg(theme::border_subtle()),
                )
                // Row 3: Windows Sandbox visibility toggle
                .child({
                    let sandbox_enabled = wb.is_sandbox_enabled();
                    let sandbox_icon = if sandbox_enabled {
                        IconName::EyeOff
                    } else {
                        IconName::Eye
                    };
                    let sandbox_label = if sandbox_enabled {
                        "Hide Windows Sandbox"
                    } else {
                        "Show Windows Sandbox"
                    };
                    div()
                        .id("help-toggle-sandbox")
                        .w_full()
                        .px(px(8.))
                        .py(px(6.))
                        .rounded(px(theme::RADIUS_SM))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::bg_hover()))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.toggle_sandbox_visibility(window, cx);
                        }))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .min_w_0()
                                .child(
                                    Icon::new(sandbox_icon)
                                        .size(px(13.5))
                                        .text_color(theme::text_secondary())
                                        .flex_none(),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(theme::TEXT_XS))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(theme::text_primary())
                                        .child(sandbox_label),
                                ),
                        )
                })
                // Subtle 1px divider
                .child(
                    div()
                        .w_full()
                        .h(px(1.))
                        .my(px(4.))
                        .bg(theme::border_subtle()),
                )
                // Compact mono version & status footer
                .child(
                    div()
                        .w_full()
                        .px(px(8.))
                        .py(px(3.))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .font_family(theme::MONO_FONT)
                        .text_size(px(theme::TEXT_2XS))
                        .child(
                            div()
                                .flex_none()
                                .text_color(theme::text_dim())
                                .child(format!("v{current_ver}")),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_color(footer_status_color)
                                .child(footer_status),
                        ),
                ),
        );
    }

    Some(layer.into_any_element())
}
