use crate::state::AgentGuacWorkbench;
use crate::theme;
use agentguac_core::types::{HostProtocol, HostTransport, RdpSecurity};
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
    rgba,
};
use gpui_component::checkbox::Checkbox;
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::{Icon, IconName};

pub fn render_host_modal(
    wb: &AgentGuacWorkbench,
    _window: &mut Window,
    cx: &mut Context<AgentGuacWorkbench>,
) -> Option<AnyElement> {
    if !wb.host_modal_open {
        return None;
    }

    let is_edit = wb.host_modal_edit_id.is_some();
    let is_rdp = wb.host_modal_protocol == HostProtocol::Rdp;
    let is_guacd = wb.host_modal_transport == HostTransport::Guacd;
    let res_presets: [(&str, &str, &str); 4] = [
        ("1280×720", "1280", "720"),
        ("1440×900", "1440", "900"),
        ("1600×900", "1600", "900"),
        ("1920×1080", "1920", "1080"),
    ];

    Some(
        div()
            .id("host-modal-backdrop")
            .absolute()
            .inset_0()
            .bg(rgba(0x000000b8))
            .flex()
            .items_center()
            .justify_center()
            .p_6()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.host_modal_open = false;
                    cx.notify();
                }),
            )
            .child(
                div()
                    .id("host-modal-card")
                    .w(px(580.))
                    .max_h(px(760.))
                    .rounded_2xl()
                    .bg(theme::bg_modal())
                    .border_1()
                    .border_color(theme::border_strong())
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    // Header
                    .child(
                        div()
                            .px(px(20.))
                            .py(px(16.))
                            .border_b_1()
                            .border_color(theme::border_hairline())
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_3()
                                    .child(
                                        div()
                                            .size(px(34.))
                                            .rounded_lg()
                                            .bg(theme::emerald_bg_soft())
                                            .border_1()
                                            .border_color(theme::emerald_border())
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(
                                                Icon::new(IconName::LayoutDashboard)
                                                    .size(px(16.))
                                                    .text_color(theme::emerald_400()),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .child(
                                                div()
                                                    .text_size(px(15.))
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_color(theme::text_white())
                                                    .child(if is_edit {
                                                        "Edit Windows PC Target"
                                                    } else {
                                                        "Add Windows PC Target"
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.))
                                                    .text_color(theme::text_muted())
                                                    .child("Pure-Rust Direct RDP/VNC (fastest) or optional Apache guacd fallback"),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .id("hm-close")
                                    .p(px(5.))
                                    .rounded_lg()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::bg_white_06()))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.host_modal_open = false;
                                        cx.notify();
                                    }))
                                    .child(
                                        Icon::new(IconName::Close)
                                            .size(px(15.))
                                            .text_color(theme::text_muted()),
                                    ),
                            ),
                    )
                    // Scrollable Body (wrapped child div so overflow_y_scrollbar preserves layout!)
                    .child(
                        div()
                            .flex_1()
                            .min_h(px(0.))
                            .w_full()
                            .child(
                                div()
                                    .id("hm-scroll")
                                    .size_full()
                                    .overflow_y_scrollbar()
                                    .child(
                                        div()
                                            .w_full()
                                            .p(px(20.))
                                            .flex()
                                            .flex_col()
                                            .gap(px(14.))
                                            // Protocol toggle
                                            .child(
                                                field_group(
                                                    "Protocol",
                                                    div()
                                                        .flex()
                                                        .gap_2()
                                                        .child(protocol_pill(
                                                            0,
                                                            "RDP (Windows Native)",
                                                            HostProtocol::Rdp,
                                                            wb.host_modal_protocol,
                                                            "3389",
                                                            cx,
                                                        ))
                                                        .child(protocol_pill(
                                                            1,
                                                            "VNC",
                                                            HostProtocol::Vnc,
                                                            wb.host_modal_protocol,
                                                            "5900",
                                                            cx,
                                                        )),
                                                ),
                                            )
                                            // Transport toggle (Direct Native vs Apache guacd fallback)
                                            .child(
                                                field_group(
                                                    "Connection Transport",
                                                    div()
                                                        .flex()
                                                        .gap_2()
                                                        .child(transport_pill(
                                                            0,
                                                            "Direct Native (Fastest · No Docker)",
                                                            HostTransport::Direct,
                                                            wb.host_modal_transport,
                                                            cx,
                                                        ))
                                                        .child(transport_pill(
                                                            1,
                                                            "Apache guacd Proxy",
                                                            HostTransport::Guacd,
                                                            wb.host_modal_transport,
                                                            cx,
                                                        )),
                                                ),
                                            )
                                            // Display Name + Description
                                            .child(
                                                div()
                                                    .flex()
                                                    .gap_3()
                                                    .child(
                                                        div().flex_1().child(field_group(
                                                            "Display Name *",
                                                            theme::styled_input(&wb.host_modal_inputs.name),
                                                        )),
                                                    )
                                                    .child(
                                                        div().flex_1().child(field_group(
                                                            "Description",
                                                            theme::styled_input(&wb.host_modal_inputs.description),
                                                        )),
                                                    ),
                                            )
                                            // Hostname + Port
                                            .child(
                                                div()
                                                    .flex()
                                                    .gap_3()
                                                    .child(
                                                        div().flex_1().child(field_group(
                                                            "Hostname / IP *",
                                                            theme::styled_input(&wb.host_modal_inputs.hostname),
                                                        )),
                                                    )
                                                    .child(
                                                        div().w(px(120.)).child(field_group(
                                                            "Port",
                                                            theme::styled_input(&wb.host_modal_inputs.port),
                                                        )),
                                                    ),
                                            )
                                            // Credentials
                                            .child(
                                                div()
                                                    .flex()
                                                    .gap_3()
                                                    .when(is_rdp, |r| {
                                                        r.child(div().flex_1().child(field_group(
                                                            "Windows Username",
                                                            theme::styled_input(&wb.host_modal_inputs.username),
                                                        )))
                                                    })
                                                    .child(
                                                        div().flex_1().child(field_group(
                                                            "Password",
                                                            theme::styled_secret_input(&wb.host_modal_inputs.password),
                                                        )),
                                                    )
                                                    .when(is_rdp, |r| {
                                                        r.child(div().w(px(140.)).child(field_group(
                                                            "Domain",
                                                            theme::styled_input(&wb.host_modal_inputs.domain),
                                                        )))
                                                    }),
                                            )
                                            // RDP Security Mode
                                            .when(is_rdp, |col| {
                                                col.child(field_group(
                                                    "RDP Security Mode",
                                                    div().flex().flex_wrap().gap(px(6.)).children([
                                                        security_pill(0, "Any", RdpSecurity::Any, wb.host_modal_security, cx),
                                                        security_pill(1, "NLA", RdpSecurity::Nla, wb.host_modal_security, cx),
                                                        security_pill(2, "TLS", RdpSecurity::Tls, wb.host_modal_security, cx),
                                                        security_pill(3, "RDP", RdpSecurity::Rdp, wb.host_modal_security, cx),
                                                    ]),
                                                ))
                                            })
                                            // Resolution presets + W / H / DPI
                                            .child(
                                                field_group(
                                                    "Display Resolution",
                                                    div()
                                                        .flex()
                                                        .flex_col()
                                                        .gap_2()
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .flex_wrap()
                                                                .gap(px(6.))
                                                                .children(res_presets.into_iter().enumerate().map(
                                                                    |(ix, (lbl, w, h))| {
                                                                        div()
                                                                            .id(("hm-res", ix))
                                                                            .px(px(9.))
                                                                            .py(px(4.))
                                                                            .rounded_md()
                                                                            .bg(theme::bg_pill())
                                                                            .border_1()
                                                                            .border_color(theme::border_hairline())
                                                                            .font_family("Consolas")
                                                                            .text_size(px(11.))
                                                                            .text_color(theme::text_secondary())
                                                                            .cursor_pointer()
                                                                            .hover(|s| s.bg(theme::bg_pill_hover()))
                                                                            .on_click(cx.listener(
                                                                                move |this, _, window, cx| {
                                                                                    this.host_modal_inputs
                                                                                        .width
                                                                                        .update(cx, |s, cx| {
                                                                                            s.set_value(
                                                                                                w.to_string(),
                                                                                                window,
                                                                                                cx,
                                                                                            )
                                                                                        });
                                                                                    this.host_modal_inputs
                                                                                        .height
                                                                                        .update(cx, |s, cx| {
                                                                                            s.set_value(
                                                                                                h.to_string(),
                                                                                                window,
                                                                                                cx,
                                                                                            )
                                                                                        });
                                                                                },
                                                                            ))
                                                                            .child(lbl)
                                                                    },
                                                                )),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .gap_2()
                                                                .child(div().flex_1().child(theme::styled_input(&wb.host_modal_inputs.width)))
                                                                .child(div().flex_1().child(theme::styled_input(&wb.host_modal_inputs.height)))
                                                                .child(div().w(px(100.)).child(theme::styled_input(&wb.host_modal_inputs.dpi))),
                                                        ),
                                                ),
                                            )
                                            // RDP Feature Checkboxes
                                            .when(is_rdp, |col| {
                                                col.child(
                                                    div()
                                                        .flex()
                                                        .flex_wrap()
                                                        .gap_4()
                                                        .child(
                                                            Checkbox::new("hm-ignore-cert")
                                                                .checked(wb.host_modal_ignore_cert)
                                                                .label("Ignore Self-Signed Cert")
                                                                .on_click(cx.listener(|this, v: &bool, _, cx| {
                                                                    this.host_modal_ignore_cert = *v;
                                                                    cx.notify();
                                                                })),
                                                        )
                                                        .child(
                                                            Checkbox::new("hm-wallpaper")
                                                                .checked(wb.host_modal_wallpaper)
                                                                .label("Wallpaper")
                                                                .on_click(cx.listener(|this, v: &bool, _, cx| {
                                                                    this.host_modal_wallpaper = *v;
                                                                    cx.notify();
                                                                })),
                                                        )
                                                        .child(
                                                            Checkbox::new("hm-fonts")
                                                                .checked(wb.host_modal_font_smoothing)
                                                                .label("ClearType")
                                                                .on_click(cx.listener(|this, v: &bool, _, cx| {
                                                                    this.host_modal_font_smoothing = *v;
                                                                    cx.notify();
                                                                })),
                                                        )
                                                        .child(
                                                            Checkbox::new("hm-audio")
                                                                .checked(wb.host_modal_audio)
                                                                .label("Audio")
                                                                .on_click(cx.listener(|this, v: &bool, _, cx| {
                                                                    this.host_modal_audio = *v;
                                                                    cx.notify();
                                                                })),
                                                        ),
                                                )
                                            })
                                            // Optional per-host guacd override (only when Apache guacd transport is selected)
                                            .when(is_guacd, |col| {
                                                col.child(
                                                    div()
                                                        .flex()
                                                        .gap_3()
                                                        .child(
                                                            div().flex_1().child(field_group(
                                                                "guacd Host Override (optional)",
                                                                theme::styled_input(&wb.host_modal_inputs.guacd_host),
                                                            )),
                                                        )
                                                        .child(
                                                            div().w(px(120.)).child(field_group(
                                                                "guacd Port",
                                                                theme::styled_input(&wb.host_modal_inputs.guacd_port),
                                                            )),
                                                        ),
                                                )
                                            }),
                                    ),
                            ),
                    )
                    // Footer
                    .child(
                        div()
                            .px(px(20.))
                            .py(px(14.))
                            .border_t_1()
                            .border_color(theme::border_hairline())
                            .bg(theme::bg_composer())
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap_2()
                            .child(
                                div()
                                    .id("hm-cancel")
                                    .px(px(14.))
                                    .py(px(7.))
                                    .rounded_lg()
                                    .bg(theme::bg_pill())
                                    .border_1()
                                    .border_color(theme::border_hairline())
                                    .text_size(px(12.))
                                    .text_color(theme::text_secondary())
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::bg_pill_hover()))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.host_modal_open = false;
                                        cx.notify();
                                    }))
                                    .child("Cancel"),
                            )
                            .child(
                                div()
                                    .id("hm-save")
                                    .px(px(16.))
                                    .py(px(7.))
                                    .rounded_lg()
                                    .bg(theme::emerald_500())
                                    .text_size(px(12.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(theme::text_dark())
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::emerald_400()))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.save_host_modal(cx);
                                    }))
                                    .child(if is_edit {
                                        "Save Changes"
                                    } else {
                                        "Save Windows Target"
                                    }),
                            ),
                    ),
            )
            .into_any_element(),
    )
}

fn field_group(label: &'static str, content: impl IntoElement) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(
            div()
                .text_size(px(11.))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(theme::text_secondary())
                .child(label),
        )
        .child(content)
}

fn protocol_pill(
    ix: usize,
    label: &'static str,
    proto: HostProtocol,
    current: HostProtocol,
    default_port: &'static str,
    cx: &mut Context<AgentGuacWorkbench>,
) -> impl IntoElement + use<> {
    let active = proto == current;
    div()
        .id(("hm-proto", ix))
        .flex_1()
        .py(px(7.))
        .rounded_lg()
        .bg(if active {
            theme::emerald_bg()
        } else {
            theme::bg_pill()
        })
        .border_1()
        .border_color(if active {
            theme::emerald_border()
        } else {
            theme::border_hairline()
        })
        .text_center()
        .text_size(px(12.))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(if active {
            theme::emerald_300()
        } else {
            theme::text_muted()
        })
        .cursor_pointer()
        .on_click(cx.listener(move |this, _, window, cx| {
            this.host_modal_protocol = proto;
            this.host_modal_inputs
                .port
                .update(cx, |s, cx| s.set_value(default_port.to_string(), window, cx));
            cx.notify();
        }))
        .child(label)
}

fn transport_pill(
    ix: usize,
    label: &'static str,
    transport: HostTransport,
    current: HostTransport,
    cx: &mut Context<AgentGuacWorkbench>,
) -> impl IntoElement + use<> {
    let active = transport == current;
    let is_direct = transport == HostTransport::Direct;
    div()
        .id(("hm-transport", ix))
        .flex_1()
        .py(px(7.))
        .rounded_lg()
        .bg(if active {
            if is_direct {
                theme::emerald_bg()
            } else {
                theme::sky_bg()
            }
        } else {
            theme::bg_pill()
        })
        .border_1()
        .border_color(if active {
            if is_direct {
                theme::emerald_border()
            } else {
                theme::sky_border()
            }
        } else {
            theme::border_hairline()
        })
        .text_center()
        .text_size(px(11.))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(if active {
            if is_direct {
                theme::emerald_300()
            } else {
                theme::sky_300()
            }
        } else {
            theme::text_muted()
        })
        .cursor_pointer()
        .on_click(cx.listener(move |this, _, _, cx| {
            this.host_modal_transport = transport;
            cx.notify();
        }))
        .child(label)
}

fn security_pill(
    ix: usize,
    label: &'static str,
    sec: RdpSecurity,
    current: RdpSecurity,
    cx: &mut Context<AgentGuacWorkbench>,
) -> impl IntoElement + use<> {
    let active = sec == current;
    div()
        .id(("hm-sec", ix))
        .px(px(12.))
        .py(px(5.))
        .rounded_md()
        .bg(if active {
            theme::sky_bg()
        } else {
            theme::bg_pill()
        })
        .border_1()
        .border_color(if active {
            theme::sky_border()
        } else {
            theme::border_hairline()
        })
        .font_family("Consolas")
        .text_size(px(11.))
        .text_color(if active {
            theme::sky_300()
        } else {
            theme::text_muted()
        })
        .cursor_pointer()
        .on_click(cx.listener(move |this, _, _, cx| {
            this.host_modal_security = sec;
            cx.notify();
        }))
        .child(label)
}
