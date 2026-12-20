use crate::state::VersyxDeskWorkbench;
use crate::theme;
use versyxdesk_core::types::{HostProtocol, RdpSecurity};
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
    rgba,
};
use gpui_component::checkbox::Checkbox;
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::{Icon, IconName};

pub fn render_host_modal(
    wb: &VersyxDeskWorkbench,
    _window: &mut Window,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> Option<AnyElement> {
    if !wb.host_modal_open {
        return None;
    }

    let is_edit = wb.host_modal_edit_id.is_some();
    let is_rdp = wb.host_modal_protocol == HostProtocol::Rdp;
    let is_native = wb.host_modal_protocol == HostProtocol::Native;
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
            .bg(rgba(0x000000cc))
            .flex()
            .items_center()
            .justify_center()
            .p_6()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.host_modal_open = false;
                    this.host_modal_error = None;
                    if this.active_session.is_some() {
                        window.focus(&this.viewport_focus);
                    }
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, window, cx| {
                    this.host_modal_open = false;
                    this.host_modal_error = None;
                    if this.active_session.is_some() {
                        window.focus(&this.viewport_focus);
                    }
                    cx.notify();
                }),
            )
            .child(
                div()
                    .id("host-modal-card")
                    .w(px(580.))
                    .max_w_full()
                    .max_h_full()
                    .rounded(px(theme::RADIUS_MD))
                    .bg(theme::bg_modal())
                    .border_1()
                    .border_color(theme::border_hairline())
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    // Header
                    .child(
                        div()
                            .flex_none()
                            .px(px(18.))
                            .py(px(14.))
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
                                            .size(px(32.))
                                            .rounded(px(theme::RADIUS_SM))
                                            .bg(theme::bg_app())
                                            .border_1()
                                            .border_color(theme::border_hairline())
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(theme::render_versyx_mark(20.)),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .child(
                                                div()
                                                    .text_size(px(theme::TEXT_LG))
                                                    .font_weight(gpui::FontWeight::MEDIUM)
                                                    .text_color(theme::text_white())
                                                    .child(if is_edit {
                                                        "Edit Windows Target"
                                                    } else {
                                                        "Add Windows Target"
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(theme::TEXT_XS))
                                                    .text_color(theme::text_muted())
                                                    .child("Versyx Native (DXGI), Direct RDP, or Direct VNC"),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .id("hm-close")
                                    .p(px(5.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::bg_hover()))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.host_modal_open = false;
                                        this.host_modal_error = None;
                                        if this.active_session.is_some() {
                                            window.focus(&this.viewport_focus);
                                        }
                                        cx.notify();
                                    }))
                                    .child(
                                        Icon::new(IconName::Close)
                                            .size(px(15.))
                                            .text_color(theme::text_muted()),
                                    ),
                            ),
                    )
                    // Scrollable Body (`.flex().flex_col().overflow_hidden()` avoids Taffy Block cache bug!)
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
                                            .when_some(wb.host_modal_error.as_ref(), |col, err| {
                                                col.child(
                                                    div()
                                                        .px(px(10.))
                                                        .py(px(8.))
                                                        .rounded(px(theme::RADIUS_SM))
                                                        .bg(theme::rose_bg())
                                                        .border_1()
                                                        .border_color(theme::rose_border())
                                                        .flex()
                                                        .items_center()
                                                        .gap_2()
                                                        .child(
                                                            Icon::new(IconName::TriangleAlert)
                                                                .size(px(14.))
                                                                .text_color(theme::rose_400())
                                                                .flex_none(),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex_1()
                                                                .min_w_0()
                                                                .text_size(px(theme::TEXT_XS))
                                                                .text_color(theme::rose_200())
                                                                .child(err.clone()),
                                                        ),
                                                )
                                            })
                                            .child(field_group(
                                                "Protocol",
                                                div()
                                                    .flex()
                                                    .gap_2()
                                                    .child(protocol_pill(
                                                        0,
                                                        "Versyx Native",
                                                        HostProtocol::Native,
                                                        wb.host_modal_protocol,
                                                        "4685",
                                                        cx,
                                                    ))
                                                    .child(protocol_pill(
                                                        1,
                                                        "Direct RDP",
                                                        HostProtocol::Rdp,
                                                        wb.host_modal_protocol,
                                                        "3389",
                                                        cx,
                                                    ))
                                                    .child(protocol_pill(
                                                        2,
                                                        "Direct VNC",
                                                        HostProtocol::Vnc,
                                                        wb.host_modal_protocol,
                                                        "5900",
                                                        cx,
                                                    )),
                                            ))
                                            .when(is_native, |col| {
                                                col.child(
                                                    div()
                                                        .px(px(10.))
                                                        .py(px(8.))
                                                        .rounded(px(theme::RADIUS_SM))
                                                        .bg(theme::signal_live_bg())
                                                        .border_1()
                                                        .border_color(theme::signal_live_border())
                                                        .flex()
                                                        .items_center()
                                                        .gap_2()
                                                        .child(
                                                            div()
                                                                .flex_none()
                                                                .size(px(7.))
                                                                .rounded_full()
                                                                .bg(theme::signal_live()),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex_1()
                                                                .min_w_0()
                                                                .text_size(px(theme::TEXT_XS))
                                                                .text_color(theme::signal_live_text())
                                                                .child(
                                                                    "Run VersyxDesk-Host.exe on the target Windows PC and paste its Access Token below. Streams at 60 FPS over TLS 1.3 with zero VNC/RDP setup.",
                                                                ),
                                                        ),
                                                )
                                            })
                                            .child(
                                                div()
                                                    .flex()
                                                    .gap_3()
                                                    .child(div().flex_1().min_w_0().child(field_group(
                                                        "Display Name *",
                                                        theme::styled_input(&wb.host_modal_inputs.name),
                                                    )))
                                                    .child(div().flex_1().min_w_0().child(field_group(
                                                        "Description",
                                                        theme::styled_input(
                                                            &wb.host_modal_inputs.description,
                                                        ),
                                                    ))),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .gap_3()
                                                    .child(div().flex_1().min_w_0().child(field_group(
                                                        "Hostname / IP *",
                                                        theme::styled_input(
                                                            &wb.host_modal_inputs.hostname,
                                                        ),
                                                    )))
                                                    .child(div().w(px(110.)).flex_none().child(field_group(
                                                        "Port",
                                                        theme::styled_input(&wb.host_modal_inputs.port),
                                                    ))),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .gap_3()
                                                    .when(is_rdp, |r| {
                                                        r.child(div().flex_1().min_w_0().child(field_group(
                                                            "Windows Username",
                                                            theme::styled_input(
                                                                &wb.host_modal_inputs.username,
                                                            ),
                                                        )))
                                                    })
                                                    .child(div().flex_1().min_w_0().child(field_group(
                                                        if is_native {
                                                            "Host Access Token / Password"
                                                        } else {
                                                            "Password"
                                                        },
                                                        theme::styled_secret_input(
                                                            &wb.host_modal_inputs.password,
                                                        ),
                                                    )))
                                                    .when(is_rdp, |r| {
                                                        r.child(div().w(px(136.)).flex_none().child(
                                                            field_group(
                                                                "Domain",
                                                                theme::styled_input(
                                                                    &wb.host_modal_inputs.domain,
                                                                ),
                                                            ),
                                                        ))
                                                    }),
                                            )
                                            .when(is_native, |col| {
                                                col.child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .gap_4()
                                                        .pt(px(2.))
                                                        .child(
                                                            Checkbox::new("hm-native-audio")
                                                                .checked(wb.host_modal_audio)
                                                                .label("Stream system audio")
                                                                .on_click(cx.listener(
                                                                    |this, v: &bool, _, cx| {
                                                                        this.host_modal_audio = *v;
                                                                        cx.notify();
                                                                    },
                                                                )),
                                                        ),
                                                )
                                            })
                                            .when(is_rdp, |col| {
                                                col.child(field_group(
                                                    "RDP Security Mode",
                                                    div().flex().flex_wrap().gap(px(6.)).children([
                                                        security_pill(
                                                            0,
                                                            "Any",
                                                            RdpSecurity::Any,
                                                            wb.host_modal_security,
                                                            cx,
                                                        ),
                                                        security_pill(
                                                            1,
                                                            "NLA",
                                                            RdpSecurity::Nla,
                                                            wb.host_modal_security,
                                                            cx,
                                                        ),
                                                        security_pill(
                                                            2,
                                                            "TLS",
                                                            RdpSecurity::Tls,
                                                            wb.host_modal_security,
                                                            cx,
                                                        ),
                                                        security_pill(
                                                            3,
                                                            "RDP",
                                                            RdpSecurity::Rdp,
                                                            wb.host_modal_security,
                                                            cx,
                                                        ),
                                                    ]),
                                                ))
                                            })
                                            .when(!is_native, |col| {
                                                col.child(field_group(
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
                                                                .children(
                                                                    res_presets.into_iter().enumerate().map(
                                                                        |(ix, (lbl, w, h))| {
                                                                            div()
                                                                                .id(("hm-res", ix))
                                                                                .px(px(8.))
                                                                                .py(px(4.))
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
                                                                    ),
                                                                ),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .gap_2()
                                                                .child(
                                                                    div().flex_1().min_w_0().child(
                                                                        field_group(
                                                                            "Width (px)",
                                                                            theme::styled_input(
                                                                                &wb.host_modal_inputs.width,
                                                                            ),
                                                                        ),
                                                                    ),
                                                                )
                                                                .child(
                                                                    div().flex_1().min_w_0().child(
                                                                        field_group(
                                                                            "Height (px)",
                                                                            theme::styled_input(
                                                                                &wb.host_modal_inputs.height,
                                                                            ),
                                                                        ),
                                                                    ),
                                                                )
                                                                .child(
                                                                    div().w(px(100.)).flex_none().child(
                                                                        field_group(
                                                                            "DPI",
                                                                            theme::styled_input(
                                                                                &wb.host_modal_inputs.dpi,
                                                                            ),
                                                                        ),
                                                                    ),
                                                                ),
                                                        ),
                                                ))
                                            })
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
                                                                .on_click(cx.listener(
                                                                    |this, v: &bool, _, cx| {
                                                                        this.host_modal_ignore_cert =
                                                                            *v;
                                                                        cx.notify();
                                                                    },
                                                                )),
                                                        )
                                                        .child(
                                                            Checkbox::new("hm-wallpaper")
                                                                .checked(wb.host_modal_wallpaper)
                                                                .label("Wallpaper")
                                                                .on_click(cx.listener(
                                                                    |this, v: &bool, _, cx| {
                                                                        this.host_modal_wallpaper =
                                                                            *v;
                                                                        cx.notify();
                                                                    },
                                                                )),
                                                        )
                                                        .child(
                                                            Checkbox::new("hm-fonts")
                                                                .checked(
                                                                    wb.host_modal_font_smoothing,
                                                                )
                                                                .label("ClearType")
                                                                .on_click(cx.listener(
                                                                    |this, v: &bool, _, cx| {
                                                                        this.host_modal_font_smoothing = *v;
                                                                        cx.notify();
                                                                    },
                                                                )),
                                                        )
                                                        .child(
                                                            Checkbox::new("hm-audio")
                                                                .checked(wb.host_modal_audio)
                                                                .label("Audio")
                                                                .on_click(cx.listener(
                                                                    |this, v: &bool, _, cx| {
                                                                        this.host_modal_audio = *v;
                                                                        cx.notify();
                                                                    },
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
                            .flex_none()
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
                                    .h(px(32.))
                                    .px(px(12.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(theme::TEXT_SM))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::text_secondary())
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_white()))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.host_modal_open = false;
                                        this.host_modal_error = None;
                                        if this.active_session.is_some() {
                                            window.focus(&this.viewport_focus);
                                        }
                                        cx.notify();
                                    }))
                                    .child("Cancel"),
                            )
                            .child(
                                div()
                                    .id("hm-save")
                                    .h(px(32.))
                                    .px(px(14.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(theme::btn_primary_bg())
                                    .border_1()
                                    .border_color(theme::btn_primary_border())
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(theme::TEXT_SM))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::text_white())
                                    .cursor_pointer()
                                    .hover(|s| {
                                        s.bg(theme::btn_primary_hover())
                                            .border_color(theme::btn_primary_border_hover())
                                    })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.save_host_modal(window, cx);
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
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(5.))
        .child(
            div()
                .text_size(px(theme::TEXT_XS))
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
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement + use<> {
    let active = proto == current;
    div()
        .id(("hm-proto", ix))
        .flex_1()
        .h(px(32.))
        .rounded(px(theme::RADIUS_SM))
        .bg(if active {
            theme::bg_selected()
        } else {
            theme::bg_input()
        })
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(theme::TEXT_SM))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(if active {
            theme::text_white()
        } else {
            theme::text_muted()
        })
        .cursor_pointer()
        .hover(|s| {
            if !active {
                s.bg(theme::bg_hover()).text_color(theme::text_white())
            } else {
                s
            }
        })
        .on_click(cx.listener(move |this, _, window, cx| {
            let cur_port = this
                .host_modal_inputs
                .port
                .read(cx)
                .value()
                .trim()
                .to_string();
            let proto_changed = this.host_modal_protocol != proto;
            this.host_modal_protocol = proto;
            if this.host_modal_edit_id.is_none() && proto_changed {
                this.host_modal_audio = proto == HostProtocol::Native;
            }
            // Only auto-switch port if blank or still on a standard default
            if cur_port.is_empty() || cur_port == "4685" || cur_port == "3389" || cur_port == "5900"
            {
                this.host_modal_inputs
                    .port
                    .update(cx, |s, cx| s.set_value(default_port.to_string(), window, cx));
            }
            let placeholder = if this.host_modal_edit_id.is_some() {
                if proto == HostProtocol::Native {
                    "Leave blank to keep saved access token"
                } else {
                    "Leave blank to keep saved password"
                }
            } else if proto == HostProtocol::Native {
                "VXD-XXXX-XXXX-XXXX-XXXX (from VersyxDesk-Host.exe)"
            } else {
                "Password"
            };
            this.host_modal_inputs
                .password
                .update(cx, |s, cx| s.set_placeholder(placeholder, window, cx));
            cx.notify();
        }))
        .child(label)
}

fn security_pill(
    ix: usize,
    label: &'static str,
    sec: RdpSecurity,
    current: RdpSecurity,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement + use<> {
    let active = sec == current;
    div()
        .id(("hm-sec", ix))
        .px(px(10.))
        .py(px(4.))
        .rounded(px(theme::RADIUS_SM))
        .bg(if active {
            theme::bg_selected()
        } else {
            theme::bg_input()
        })
        .font_family(theme::MONO_FONT)
        .text_size(px(theme::TEXT_XS))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(if active {
            theme::text_white()
        } else {
            theme::text_muted()
        })
        .cursor_pointer()
        .hover(|s| {
            if !active {
                s.bg(theme::bg_hover()).text_color(theme::text_white())
            } else {
                s
            }
        })
        .on_click(cx.listener(move |this, _, _, cx| {
            this.host_modal_security = sec;
            cx.notify();
        }))
        .child(label)
}
