use crate::assets::VersyxIcon;
use crate::state::{VersyxDeskWorkbench, format_host_port};
use crate::theme;
use versyxdesk_core::desktop::discovery::{
    DiscoveredHost, DiscoverySource, format_short_fingerprint,
};
use versyxdesk_core::i18n::{MsgKey, ResolvedLanguage, t, t_fmt};
use versyxdesk_core::types::{
    HostProtocol, NativeTransportMode, RdpMonitorLayoutPreset, RdpSecurity, SshAuthMethod,
};
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
    rgba,
};
use gpui_component::checkbox::Checkbox;
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::{Icon, IconName};
use std::borrow::Cow;

pub fn render_host_modal(
    wb: &VersyxDeskWorkbench,
    _window: &mut Window,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> Option<AnyElement> {
    if !wb.host_modal_open {
        return None;
    }

    let lang = wb.resolved_language;
    let is_edit = wb.host_modal_edit_id.is_some();
    let is_rdp = wb.host_modal_protocol == HostProtocol::Rdp;
    let is_native = wb.host_modal_protocol == HostProtocol::Native;
    let is_sandbox = wb.host_modal_protocol == HostProtocol::Sandbox;
    let live_mac_hint = wb.live_host_mac_for_modal(cx);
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
                    this.close_host_modal(window, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, window, cx| {
                    this.close_host_modal(window, cx);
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
                                    .min_w_0()
                                    .flex_1()
                                    .child(
                                        div()
                                            .flex_none()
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
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_col()
                                            .child(
                                                div()
                                                    .w_full()
                                                    .truncate()
                                                    .text_size(px(theme::TEXT_LG))
                                                    .font_weight(gpui::FontWeight::MEDIUM)
                                                    .text_color(theme::text_white())
                                                    .child(
                                                        t(
                                                            lang,
                                                            if is_edit {
                                                                MsgKey::ModalHostTitleEdit
                                                            } else {
                                                                MsgKey::ModalHostTitleAdd
                                                            },
                                                        )
                                                        .into_owned(),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .truncate()
                                                    .text_size(px(theme::TEXT_XS))
                                                    .text_color(theme::text_muted())
                                                    .child(
                                                        t(lang, MsgKey::ModalHostSubtitle)
                                                            .into_owned(),
                                                    ),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .id("hm-close")
                                    .flex_none()
                                    .p(px(5.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::bg_hover()))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.close_host_modal(window, cx);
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
                                                t(lang, MsgKey::ModalHostFieldProtocol).into_owned(),
                                                div()
                                                    .flex()
                                                    .flex_wrap()
                                                    .gap_2()
                                                    .child(protocol_pill(
                                                        0,
                                                        t(lang, MsgKey::ModalHostProtoNative)
                                                            .into_owned(),
                                                        HostProtocol::Native,
                                                        wb.host_modal_protocol,
                                                        "4685",
                                                        cx,
                                                    ))
                                                    .child(protocol_pill(
                                                        1,
                                                        t(lang, MsgKey::ModalHostProtoRdp)
                                                            .into_owned(),
                                                        HostProtocol::Rdp,
                                                        wb.host_modal_protocol,
                                                        "3389",
                                                        cx,
                                                    ))
                                                    .child(protocol_pill(
                                                        2,
                                                        t(lang, MsgKey::ModalHostProtoVnc)
                                                            .into_owned(),
                                                        HostProtocol::Vnc,
                                                        wb.host_modal_protocol,
                                                        "5900",
                                                        cx,
                                                    )),
                                            ))
                                            .when(is_native, |col| {
                                                col.child(render_quick_pair_card(wb, cx))
                                                    .child(render_nearby_hosts_card(wb, cx))
                                            })
                                            .child(
                                                div()
                                                    .flex()
                                                    .gap_3()
                                                    .child(div().flex_1().min_w_0().child(field_group(
                                                        t(lang, MsgKey::ModalHostFieldDisplayName)
                                                            .into_owned(),
                                                        theme::styled_input(&wb.host_modal_inputs.name),
                                                    )))
                                                    .child(div().flex_1().min_w_0().child(field_group(
                                                        t(lang, MsgKey::ModalHostFieldDescription)
                                                            .into_owned(),
                                                        theme::styled_input(
                                                            &wb.host_modal_inputs.description,
                                                        ),
                                                    ))),
                                            )
                                            .when(!is_sandbox, |col| {
                                                col.child(field_group(
                                                    t(lang, MsgKey::ModalHostFieldTags)
                                                        .into_owned(),
                                                    theme::styled_input(&wb.host_modal_inputs.tags),
                                                ))
                                            })
                                            .child(
                                                div()
                                                    .flex()
                                                    .gap_3()
                                                    .child(div().flex_1().min_w_0().child(field_group(
                                                        t(lang, MsgKey::ModalHostFieldHostname)
                                                            .into_owned(),
                                                        theme::styled_input(
                                                            &wb.host_modal_inputs.hostname,
                                                        ),
                                                    )))
                                                    .child(div().w(px(110.)).flex_none().child(field_group(
                                                        t(lang, MsgKey::ModalHostFieldPort)
                                                            .into_owned(),
                                                        theme::styled_input(&wb.host_modal_inputs.port),
                                                    ))),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .gap_3()
                                                    .when(is_rdp, |r| {
                                                        r.child(div().flex_1().min_w_0().child(field_group(
                                                            t(
                                                                lang,
                                                                MsgKey::ModalHostFieldWindowsUsername,
                                                            )
                                                            .into_owned(),
                                                            theme::styled_input(
                                                                &wb.host_modal_inputs.username,
                                                            ),
                                                        )))
                                                    })
                                                    .child(div().flex_1().min_w_0().child(field_group(
                                                        t(
                                                            lang,
                                                            if is_native {
                                                                MsgKey::ModalHostFieldAccessToken
                                                            } else {
                                                                MsgKey::CommonPassword
                                                            },
                                                        )
                                                        .into_owned(),
                                                        theme::styled_secret_input(
                                                            &wb.host_modal_inputs.password,
                                                        ),
                                                    )))
                                                    .when(is_rdp, |r| {
                                                        r.child(div().w(px(136.)).flex_none().child(
                                                            field_group(
                                                                t(lang, MsgKey::ModalHostFieldDomain)
                                                                    .into_owned(),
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
                                                                .label(
                                                                    t(
                                                                        lang,
                                                                        MsgKey::ModalHostStreamAudio,
                                                                    )
                                                                    .into_owned(),
                                                                )
                                                                .on_click(cx.listener(
                                                                    |this, v: &bool, _, cx| {
                                                                        this.host_modal_audio = *v;
                                                                        cx.notify();
                                                                    },
                                                                )),
                                                        ),
                                                )
                                                .child(field_group(
                                                    t(lang, MsgKey::ModalHostFieldTransport)
                                                        .into_owned(),
                                                    div()
                                                        .w_full()
                                                        .flex()
                                                        .flex_col()
                                                        .gap(px(5.))
                                                        .child(
                                                            div()
                                                                .w_full()
                                                                .flex()
                                                                .flex_wrap()
                                                                .gap(px(6.))
                                                                .children([
                                                                    native_transport_pill(
                                                                        0,
                                                                        native_transport_label(
                                                                            NativeTransportMode::Auto,
                                                                            lang,
                                                                        )
                                                                        .into_owned(),
                                                                        NativeTransportMode::Auto,
                                                                        wb.host_modal_transport_mode,
                                                                        cx,
                                                                    ),
                                                                    native_transport_pill(
                                                                        1,
                                                                        native_transport_label(
                                                                            NativeTransportMode::Quic,
                                                                            lang,
                                                                        )
                                                                        .into_owned(),
                                                                        NativeTransportMode::Quic,
                                                                        wb.host_modal_transport_mode,
                                                                        cx,
                                                                    ),
                                                                    native_transport_pill(
                                                                        2,
                                                                        native_transport_label(
                                                                            NativeTransportMode::Tcp,
                                                                            lang,
                                                                        )
                                                                        .into_owned(),
                                                                        NativeTransportMode::Tcp,
                                                                        wb.host_modal_transport_mode,
                                                                        cx,
                                                                    ),
                                                                ]),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(px(theme::TEXT_2XS))
                                                                .text_color(
                                                                    if wb.host_modal_ssh_enabled {
                                                                        theme::amber_300()
                                                                    } else {
                                                                        theme::text_dim()
                                                                    },
                                                                )
                                                                .child(
                                                                    t(
                                                                        lang,
                                                                        if wb.host_modal_ssh_enabled {
                                                                            MsgKey::ModalHostTransportSshHint
                                                                        } else {
                                                                            MsgKey::ModalHostTransportAutoHint
                                                                        },
                                                                    )
                                                                    .into_owned(),
                                                                ),
                                                        ),
                                                ))
                                            })
                                            .when(is_rdp, |col| {
                                                col.child(field_group(
                                                    t(lang, MsgKey::ModalHostFieldRdpSecurity)
                                                        .into_owned(),
                                                    div().flex().flex_wrap().gap(px(6.)).children([
                                                        security_pill(
                                                            0,
                                                            t(lang, MsgKey::ModalHostRdpSecurityAny)
                                                                .into_owned()
                                                                .into(),
                                                            RdpSecurity::Any,
                                                            wb.host_modal_security,
                                                            cx,
                                                        ),
                                                        security_pill(
                                                            1,
                                                            "NLA".into(),
                                                            RdpSecurity::Nla,
                                                            wb.host_modal_security,
                                                            cx,
                                                        ),
                                                        security_pill(
                                                            2,
                                                            "TLS".into(),
                                                            RdpSecurity::Tls,
                                                            wb.host_modal_security,
                                                            cx,
                                                        ),
                                                        security_pill(
                                                            3,
                                                            "RDP".into(),
                                                            RdpSecurity::Rdp,
                                                            wb.host_modal_security,
                                                            cx,
                                                        ),
                                                    ]),
                                                ))
                                                .child(field_group(
                                                    t(lang, MsgKey::ModalHostFieldDisplayLayout)
                                                        .into_owned(),
                                                    div()
                                                        .w_full()
                                                        .flex()
                                                        .flex_col()
                                                        .gap(px(5.))
                                                        .child(
                                                            div()
                                                                .w_full()
                                                                .flex()
                                                                .flex_wrap()
                                                                .gap(px(6.))
                                                                .children([
                                                                    rdp_layout_pill(
                                                                        0,
                                                                        rdp_layout_preset_label(
                                                                            RdpMonitorLayoutPreset::Single,
                                                                            lang,
                                                                        )
                                                                        .into_owned(),
                                                                        RdpMonitorLayoutPreset::Single,
                                                                        wb.host_modal_rdp_monitor_layout,
                                                                        cx,
                                                                    ),
                                                                    rdp_layout_pill(
                                                                        1,
                                                                        rdp_layout_preset_label(
                                                                            RdpMonitorLayoutPreset::MatchLocal,
                                                                            lang,
                                                                        )
                                                                        .into_owned(),
                                                                        RdpMonitorLayoutPreset::MatchLocal,
                                                                        wb.host_modal_rdp_monitor_layout,
                                                                        cx,
                                                                    ),
                                                                    rdp_layout_pill(
                                                                        2,
                                                                        rdp_layout_preset_label(
                                                                            RdpMonitorLayoutPreset::Dual1080p,
                                                                            lang,
                                                                        )
                                                                        .into_owned(),
                                                                        RdpMonitorLayoutPreset::Dual1080p,
                                                                        wb.host_modal_rdp_monitor_layout,
                                                                        cx,
                                                                    ),
                                                                    rdp_layout_pill(
                                                                        3,
                                                                        rdp_layout_preset_label(
                                                                            RdpMonitorLayoutPreset::Dual1440p,
                                                                            lang,
                                                                        )
                                                                        .into_owned(),
                                                                        RdpMonitorLayoutPreset::Dual1440p,
                                                                        wb.host_modal_rdp_monitor_layout,
                                                                        cx,
                                                                    ),
                                                                ]),
                                                        )
                                                        .when(
                                                            wb.host_modal_rdp_monitor_layout
                                                                != RdpMonitorLayoutPreset::Single,
                                                            |c| {
                                                                c.child(
                                                                    div()
                                                                        .text_size(px(
                                                                            theme::TEXT_2XS,
                                                                        ))
                                                                        .text_color(theme::text_dim())
                                                                        .child(
                                                                            t(
                                                                                lang,
                                                                                MsgKey::ModalHostRdpLayoutMultiHint,
                                                                            )
                                                                            .into_owned(),
                                                                        ),
                                                                )
                                                            },
                                                        ),
                                                ))
                                            })
                                            .when(!is_native, |col| {
                                                col.child(field_group(
                                                    t(lang, MsgKey::ModalHostFieldResolution)
                                                        .into_owned(),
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
                                                                            t(
                                                                                lang,
                                                                                MsgKey::ModalHostFieldWidthPx,
                                                                            )
                                                                            .into_owned(),
                                                                            theme::styled_input(
                                                                                &wb.host_modal_inputs.width,
                                                                            ),
                                                                        ),
                                                                    ),
                                                                )
                                                                .child(
                                                                    div().flex_1().min_w_0().child(
                                                                        field_group(
                                                                            t(
                                                                                lang,
                                                                                MsgKey::ModalHostFieldHeightPx,
                                                                            )
                                                                            .into_owned(),
                                                                            theme::styled_input(
                                                                                &wb.host_modal_inputs.height,
                                                                            ),
                                                                        ),
                                                                    ),
                                                                )
                                                                .child(
                                                                    div().w(px(100.)).flex_none().child(
                                                                        field_group(
                                                                            t(
                                                                                lang,
                                                                                MsgKey::ModalHostFieldDpi,
                                                                            )
                                                                            .into_owned(),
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
                                                                .label(
                                                                    t(
                                                                        lang,
                                                                        MsgKey::ModalHostRdpIgnoreCert,
                                                                    )
                                                                    .into_owned(),
                                                                )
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
                                                                .label(
                                                                    t(
                                                                        lang,
                                                                        MsgKey::ModalHostRdpWallpaper,
                                                                    )
                                                                    .into_owned(),
                                                                )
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
                                                                .label(
                                                                    t(
                                                                        lang,
                                                                        MsgKey::ModalHostRdpClearType,
                                                                    )
                                                                    .into_owned(),
                                                                )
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
                                                                .label(
                                                                    t(
                                                                        lang,
                                                                        MsgKey::ModalHostRdpAudio,
                                                                    )
                                                                    .into_owned(),
                                                                )
                                                                .on_click(cx.listener(
                                                                    |this, v: &bool, _, cx| {
                                                                        this.host_modal_audio = *v;
                                                                        cx.notify();
                                                                    },
                                                                )),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .w_full()
                                                        .min_w_0()
                                                        .p(px(11.))
                                                        .rounded(px(theme::RADIUS_SM))
                                                        .bg(theme::bg_card())
                                                        .border_1()
                                                        .border_color(if wb.host_modal_rdp_drive_redirection {
                                                            theme::border_strong()
                                                        } else {
                                                            theme::border_subtle()
                                                        })
                                                        .flex()
                                                        .flex_col()
                                                        .gap(px(8.))
                                                        .child(
                                                            div()
                                                                .w_full()
                                                                .flex()
                                                                .flex_wrap()
                                                                .items_center()
                                                                .justify_between()
                                                                .gap_2()
                                                                .child(
                                                                    Checkbox::new("hm-rdp-drive")
                                                                        .checked(
                                                                            wb.host_modal_rdp_drive_redirection,
                                                                        )
                                                                        .label(t_fmt(
                                                                            lang,
                                                                            MsgKey::ModalHostRdpDriveRedirection,
                                                                            &[(
                                                                                "share",
                                                                                r"\\tsclient\VersyxDesk",
                                                                            )],
                                                                        ))
                                                                        .on_click(cx.listener(
                                                                            |this, v: &bool, _, cx| {
                                                                                this.host_modal_rdp_drive_redirection = *v;
                                                                                cx.notify();
                                                                            },
                                                                        )),
                                                                )
                                                                .when(
                                                                    wb.host_modal_rdp_drive_redirection,
                                                                    |row| {
                                                                        row.child(
                                                                            Checkbox::new(
                                                                                "hm-rdp-drive-ro",
                                                                            )
                                                                            .checked(
                                                                                wb.host_modal_rdp_drive_read_only,
                                                                            )
                                                                            .label(
                                                                                t(
                                                                                    lang,
                                                                                    MsgKey::ModalHostRdpDriveReadOnly,
                                                                                )
                                                                                .into_owned(),
                                                                            )
                                                                            .on_click(cx.listener(
                                                                                |this,
                                                                                 v: &bool,
                                                                                 _,
                                                                                 cx| {
                                                                                    this.host_modal_rdp_drive_read_only = *v;
                                                                                    cx.notify();
                                                                                },
                                                                            )),
                                                                        )
                                                                    },
                                                                ),
                                                        )
                                                        .when(
                                                            wb.host_modal_rdp_drive_redirection,
                                                            |box_col| {
                                                                box_col
                                                                    .child(field_group(
                                                                        t(
                                                                            lang,
                                                                            MsgKey::ModalHostRdpSharedFolder,
                                                                        )
                                                                        .into_owned(),
                                                                        div()
                                                                            .w_full()
                                                                            .min_w_0()
                                                                            .flex()
                                                                            .items_center()
                                                                            .gap(px(6.))
                                                                            .child(
                                                                                div()
                                                                                    .flex_1()
                                                                                    .min_w_0()
                                                                                    .child(
                                                                                        theme::styled_input(
                                                                                            &wb.host_modal_inputs
                                                                                                .rdp_shared_dir,
                                                                                        ),
                                                                                    ),
                                                                            )
                                                                            .child(
                                                                                div()
                                                                                    .id(
                                                                                        "hm-rdp-browse-share",
                                                                                    )
                                                                                    .flex_none()
                                                                                    .h(px(32.))
                                                                                    .px(px(10.))
                                                                                    .rounded(px(
                                                                                        theme::RADIUS_SM,
                                                                                    ))
                                                                                    .bg(theme::btn_elevated_bg())
                                                                                    .border_1()
                                                                                    .border_color(
                                                                                        theme::border_hairline(),
                                                                                    )
                                                                                    .flex()
                                                                                    .items_center()
                                                                                    .justify_center()
                                                                                    .text_size(px(
                                                                                        theme::TEXT_XS,
                                                                                    ))
                                                                                    .font_weight(
                                                                                        gpui::FontWeight::MEDIUM,
                                                                                    )
                                                                                    .text_color(
                                                                                        theme::text_primary(),
                                                                                    )
                                                                                    .cursor_pointer()
                                                                                    .hover(|s| {
                                                                                        s.bg(theme::btn_elevated_hover())
                                                                                            .text_color(
                                                                                                theme::text_white(),
                                                                                            )
                                                                                    })
                                                                                    .on_click(cx.listener(
                                                                                        |this,
                                                                                         _,
                                                                                         window,
                                                                                         cx| {
                                                                                            this.browse_rdp_shared_folder(
                                                                                                window,
                                                                                                cx,
                                                                                            );
                                                                                        },
                                                                                    ))
                                                                                    .child(
                                                                                        t(
                                                                                            lang,
                                                                                            MsgKey::CommonBrowseEllipsis,
                                                                                        )
                                                                                        .into_owned(),
                                                                                    ),
                                                                            ),
                                                                    ))
                                                                    .child(
                                                                        div()
                                                                            .text_size(px(
                                                                                theme::TEXT_2XS,
                                                                            ))
                                                                            .text_color(
                                                                                theme::text_dim(),
                                                                            )
                                                                            .child(
                                                                                t(
                                                                                    lang,
                                                                                    MsgKey::ModalHostRdpDriveHint,
                                                                                )
                                                                                .into_owned(),
                                                                            ),
                                                                    )
                                                            },
                                                        ),
                                                )
                                            })
                                            .when(!is_sandbox, |col| {
                                                col.child(render_ssh_tunnel_section(wb, cx))
                                                    .child(
                                                    div()
                                                        .pt(px(8.))
                                                        .border_t_1()
                                                        .border_color(theme::border_subtle())
                                                        .flex()
                                                        .flex_col()
                                                        .gap(px(8.))
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .flex_wrap()
                                                                .items_center()
                                                                .justify_between()
                                                                .gap_2()
                                                                .child(
                                                                    div()
                                                                        .text_size(px(theme::TEXT_XS))
                                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                                        .text_color(theme::text_secondary())
                                                                        .child(
                                                                            t(
                                                                                lang,
                                                                                MsgKey::ModalHostWolHeader,
                                                                            )
                                                                            .into_owned(),
                                                                        ),
                                                                )
                                                                .when_some(live_mac_hint.clone(), |row, mac| {
                                                                    row.child(
                                                                        div()
                                                                            .id("hm-fill-live-mac")
                                                                            .flex_none()
                                                                            .px(px(8.))
                                                                            .py(px(3.))
                                                                            .rounded(px(theme::RADIUS_SM))
                                                                            .bg(theme::bg_pill())
                                                                            .border_1()
                                                                            .border_color(theme::border_hairline())
                                                                            .font_family(theme::MONO_FONT)
                                                                            .text_size(px(theme::TEXT_2XS))
                                                                            .text_color(theme::text_secondary())
                                                                            .cursor_pointer()
                                                                            .hover(|s| {
                                                                                s.bg(theme::bg_pill_hover())
                                                                                    .text_color(theme::text_white())
                                                                            })
                                                                            .on_click(cx.listener(
                                                                                |this, _, window, cx| {
                                                                                    this.fill_host_modal_mac_from_live_session(
                                                                                        window, cx,
                                                                                    );
                                                                                },
                                                                            ))
                                                                            .child(t_fmt(
                                                                                lang,
                                                                                MsgKey::ModalHostWolFillLiveMac,
                                                                                &[("mac", mac.as_str())],
                                                                            )),
                                                                    )
                                                                }),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .gap_2()
                                                                .child(
                                                                    div().flex_1().min_w_0().child(
                                                                        field_group(
                                                                            t(
                                                                                lang,
                                                                                MsgKey::ModalHostWolMacAddress,
                                                                            )
                                                                            .into_owned(),
                                                                            theme::styled_input(
                                                                                &wb.host_modal_inputs.mac_address,
                                                                            ),
                                                                        ),
                                                                    ),
                                                                )
                                                                .child(
                                                                    div().flex_1().min_w_0().child(
                                                                        field_group(
                                                                            t(
                                                                                lang,
                                                                                MsgKey::ModalHostWolBroadcastIp,
                                                                            )
                                                                            .into_owned(),
                                                                            theme::styled_input(
                                                                                &wb.host_modal_inputs.wol_broadcast,
                                                                            ),
                                                                        ),
                                                                    ),
                                                                ),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(px(theme::TEXT_2XS))
                                                                .text_color(theme::text_dim())
                                                                .child(
                                                                    t(lang, MsgKey::ModalHostWolHint)
                                                                        .into_owned(),
                                                                ),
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
                            .flex_wrap()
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
                                        this.close_host_modal(window, cx);
                                    }))
                                    .child(t(lang, MsgKey::CommonCancel).into_owned()),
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
                                    .child(
                                        t(
                                            lang,
                                            if is_edit {
                                                MsgKey::ModalHostSaveChanges
                                            } else {
                                                MsgKey::ModalHostSaveTarget
                                            },
                                        )
                                        .into_owned(),
                                    ),
                            ),
                    ),
            )
            .into_any_element(),
    )
}

fn native_transport_label(
    mode: NativeTransportMode,
    lang: ResolvedLanguage,
) -> Cow<'static, str> {
    t(
        lang,
        match mode {
            NativeTransportMode::Auto => MsgKey::ModalHostTransportAuto,
            NativeTransportMode::Quic => MsgKey::ModalHostTransportQuic,
            NativeTransportMode::Tcp => MsgKey::ModalHostTransportTcp,
        },
    )
}

fn native_transport_pill(
    ix: usize,
    label: String,
    mode: NativeTransportMode,
    current: NativeTransportMode,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement + use<> {
    let active = mode == current;
    div()
        .id(("hm-transport", ix))
        .flex_auto()
        .min_w(px(120.))
        .max_w_full()
        .px(px(8.))
        .h(px(30.))
        .rounded(px(theme::RADIUS_SM))
        .bg(if active {
            theme::bg_selected()
        } else {
            theme::bg_input()
        })
        .flex()
        .items_center()
        .justify_center()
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
            this.host_modal_transport_mode = mode;
            cx.notify();
        }))
        .child(div().min_w_0().truncate().child(label))
}

fn rdp_layout_preset_label(
    preset: RdpMonitorLayoutPreset,
    lang: ResolvedLanguage,
) -> Cow<'static, str> {
    t(
        lang,
        match preset {
            RdpMonitorLayoutPreset::Single => MsgKey::ModalHostRdpLayoutSingle,
            RdpMonitorLayoutPreset::MatchLocal => MsgKey::ModalHostRdpLayoutMatchLocal,
            RdpMonitorLayoutPreset::Dual1080p => MsgKey::ModalHostRdpLayoutDual1080p,
            RdpMonitorLayoutPreset::Dual1440p => MsgKey::ModalHostRdpLayoutDual1440p,
        },
    )
}

fn rdp_layout_pill(
    ix: usize,
    label: String,
    preset: RdpMonitorLayoutPreset,
    current: RdpMonitorLayoutPreset,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement + use<> {
    let active = preset == current;
    div()
        .id(("hm-rdp-layout", ix))
        .flex_auto()
        .min_w(px(88.))
        .max_w_full()
        .h(px(30.))
        .px(px(8.))
        .rounded(px(theme::RADIUS_SM))
        .bg(if active {
            theme::bg_selected()
        } else {
            theme::bg_input()
        })
        .flex()
        .items_center()
        .justify_center()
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
            this.host_modal_rdp_monitor_layout = preset;
            cx.notify();
        }))
        .child(div().min_w_0().truncate().child(label))
}

fn ssh_auth_pill(
    ix: usize,
    label: String,
    method: SshAuthMethod,
    current: SshAuthMethod,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement + use<> {
    let active = method == current;
    div()
        .id(("hm-ssh-auth", ix))
        .flex_1()
        .min_w_0()
        .px(px(6.))
        .h(px(30.))
        .rounded(px(theme::RADIUS_SM))
        .bg(if active {
            theme::bg_selected()
        } else {
            theme::bg_input()
        })
        .flex()
        .items_center()
        .justify_center()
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
            this.host_modal_ssh_auth_method = method;
            cx.notify();
        }))
        .child(div().truncate().child(label))
}

fn render_ssh_tunnel_section(
    wb: &VersyxDeskWorkbench,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement {
    let lang = wb.resolved_language;
    let expanded = wb.host_modal_ssh_expanded;
    let enabled = wb.host_modal_ssh_enabled;
    let is_key_auth = wb.host_modal_ssh_auth_method == SshAuthMethod::PrivateKey;
    let probing = wb.host_modal_ssh_probing;

    div()
        .w_full()
        .min_w_0()
        .pt(px(8.))
        .border_t_1()
        .border_color(theme::border_subtle())
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(
            div()
                .id("hm-ssh-toggle-header")
                .w_full()
                .px(px(10.))
                .py(px(8.))
                .rounded(px(theme::RADIUS_SM))
                .bg(theme::bg_card())
                .border_1()
                .border_color(if enabled {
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
                .on_click(cx.listener(|this, _, _, cx| {
                    this.host_modal_ssh_expanded = !this.host_modal_ssh_expanded;
                    cx.notify();
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(7.))
                        .flex_1()
                        .min_w_0()
                        .child(
                            Icon::new(VersyxIcon::ShieldCheck)
                                .size(px(13.))
                                .flex_none()
                                .text_color(if enabled {
                                    theme::signal_live_text()
                                } else {
                                    theme::text_muted()
                                }),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text_primary())
                                .child(t(lang, MsgKey::ModalHostSshHeader).into_owned()),
                        ),
                )
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .px(px(6.))
                                .py(px(1.))
                                .rounded(px(theme::RADIUS_XS))
                                .bg(if enabled {
                                    theme::signal_live_bg()
                                } else {
                                    theme::bg_input()
                                })
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_2XS))
                                .text_color(if enabled {
                                    theme::signal_live_text()
                                } else {
                                    theme::text_dim()
                                })
                                .child(
                                    t(
                                        lang,
                                        if enabled {
                                            MsgKey::ModalHostSshBadgeEnabled
                                        } else {
                                            MsgKey::ModalHostSshBadgeDirect
                                        },
                                    )
                                    .into_owned(),
                                ),
                        )
                        .child(
                            Icon::new(if expanded {
                                IconName::ChevronUp
                            } else {
                                IconName::ChevronDown
                            })
                            .size(px(12.))
                            .text_color(theme::text_muted()),
                        ),
                ),
        )
        .when(expanded, |col| {
            col.child(
                div()
                    .w_full()
                    .min_w_0()
                    .p(px(12.))
                    .rounded(px(theme::RADIUS_SM))
                    .bg(theme::bg_card())
                    .border_1()
                    .border_color(theme::border_subtle())
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(
                        Checkbox::new("hm-ssh-enabled")
                            .checked(enabled)
                            .label(t(lang, MsgKey::ModalHostSshEnableCheck).into_owned())
                            .on_click(cx.listener(|this, v: &bool, _, cx| {
                                this.host_modal_ssh_enabled = *v;
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(div().flex_1().min_w_0().child(field_group(
                                t(lang, MsgKey::ModalHostSshJumpHost).into_owned(),
                                theme::styled_input(&wb.host_modal_inputs.ssh_jump_host),
                            )))
                            .child(div().w(px(96.)).flex_none().child(field_group(
                                t(lang, MsgKey::ModalHostSshPort).into_owned(),
                                theme::styled_input(&wb.host_modal_inputs.ssh_jump_port),
                            ))),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(div().flex_1().min_w_0().child(field_group(
                                t(lang, MsgKey::ModalHostSshUsername).into_owned(),
                                theme::styled_input(&wb.host_modal_inputs.ssh_username),
                            )))
                            .child(div().w(px(236.)).flex_none().child(field_group(
                                t(lang, MsgKey::ModalHostSshAuth).into_owned(),
                                div()
                                    .flex()
                                    .gap(px(5.))
                                    .child(ssh_auth_pill(
                                        0,
                                        t(lang, MsgKey::ModalHostSshAuthPrivateKey).into_owned(),
                                        SshAuthMethod::PrivateKey,
                                        wb.host_modal_ssh_auth_method,
                                        cx,
                                    ))
                                    .child(ssh_auth_pill(
                                        1,
                                        t(lang, MsgKey::CommonPassword).into_owned(),
                                        SshAuthMethod::Password,
                                        wb.host_modal_ssh_auth_method,
                                        cx,
                                    )),
                            ))),
                    )
                    .when(is_key_auth, |body| {
                        body.child(field_group(
                            t(lang, MsgKey::ModalHostSshPrivateKeyFile).into_owned(),
                            div()
                                .w_full()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .child(theme::styled_input(
                                            &wb.host_modal_inputs.ssh_key_path,
                                        )),
                                )
                                .child(
                                    div()
                                        .id("hm-ssh-browse-key")
                                        .flex_none()
                                        .h(px(32.))
                                        .px(px(10.))
                                        .rounded(px(theme::RADIUS_SM))
                                        .bg(theme::btn_elevated_bg())
                                        .border_1()
                                        .border_color(theme::border_hairline())
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_size(px(theme::TEXT_XS))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(theme::text_primary())
                                        .cursor_pointer()
                                        .hover(|s| {
                                            s.bg(theme::btn_elevated_hover())
                                                .text_color(theme::text_white())
                                        })
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.browse_ssh_private_key_file(window, cx);
                                        }))
                                        .child(t(lang, MsgKey::CommonBrowseEllipsis).into_owned()),
                                ),
                        ))
                        .child(field_group(
                            t(lang, MsgKey::ModalHostSshKeyPassphrase).into_owned(),
                            theme::styled_secret_input(&wb.host_modal_inputs.ssh_key_passphrase),
                        ))
                    })
                    .when(!is_key_auth, |body| {
                        body.child(field_group(
                            t(lang, MsgKey::ModalHostSshPassword).into_owned(),
                            theme::styled_secret_input(&wb.host_modal_inputs.ssh_password),
                        ))
                    })
                    .child(field_group(
                        t(lang, MsgKey::ModalHostSshPinnedKey).into_owned(),
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(div().flex_1().min_w_0().child(theme::styled_input(
                                &wb.host_modal_inputs.ssh_pinned_host_key,
                            )))
                            .child(
                                div()
                                    .id("hm-ssh-probe-pin")
                                    .flex_none()
                                    .h(px(32.))
                                    .px(px(10.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(theme::btn_elevated_bg())
                                    .border_1()
                                    .border_color(theme::border_hairline())
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(theme::TEXT_XS))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(if probing {
                                        theme::text_dim()
                                    } else {
                                        theme::text_primary()
                                    })
                                    .when(!probing, |b| {
                                        b.cursor_pointer()
                                            .hover(|s| {
                                                s.bg(theme::btn_elevated_hover())
                                                    .text_color(theme::text_white())
                                            })
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.probe_and_pin_ssh_host_key(window, cx);
                                            }))
                                    })
                                    .child(
                                        t(
                                            lang,
                                            if probing {
                                                MsgKey::CommonProbing
                                            } else {
                                                MsgKey::ModalHostSshProbePin
                                            },
                                        )
                                        .into_owned(),
                                    ),
                            ),
                    ))
                    .when_some(wb.host_modal_ssh_probe_status.as_ref(), |body, (ok, msg)| {
                        body.child(
                            div()
                                .w_full()
                                .px(px(9.))
                                .py(px(6.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(if *ok {
                                    theme::signal_live_bg()
                                } else {
                                    theme::rose_bg()
                                })
                                .border_1()
                                .border_color(if *ok {
                                    theme::border_hairline()
                                } else {
                                    theme::rose_border()
                                })
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_2XS))
                                .text_color(if *ok {
                                    theme::signal_live_text()
                                } else {
                                    theme::rose_200()
                                })
                                .child(msg.clone()),
                        )
                    })
                    .child(
                        Checkbox::new("hm-ssh-known-hosts")
                            .checked(wb.host_modal_ssh_use_known_hosts)
                            .label(t_fmt(
                                lang,
                                MsgKey::ModalHostSshKnownHosts,
                                &[("path", "~/.ssh/known_hosts")],
                            ))
                            .on_click(cx.listener(|this, v: &bool, _, cx| {
                                this.host_modal_ssh_use_known_hosts = *v;
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .text_size(px(theme::TEXT_2XS))
                            .text_color(theme::text_dim())
                            .child(t(lang, MsgKey::ModalHostSshHint).into_owned()),
                    ),
            )
        })
}

fn field_group(
    label: impl Into<gpui::SharedString>,
    content: impl IntoElement,
) -> impl IntoElement {
    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(5.))
        .child(
            div()
                .w_full()
                .truncate()
                .text_size(px(theme::TEXT_XS))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(theme::text_secondary())
                .child(label.into()),
        )
        .child(content)
}

fn protocol_pill(
    ix: usize,
    label: String,
    proto: HostProtocol,
    current: HostProtocol,
    default_port: &'static str,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement + use<> {
    let active = proto == current;
    div()
        .id(("hm-proto", ix))
        .flex_auto()
        .min_w(px(110.))
        .max_w_full()
        .px(px(8.))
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
            if proto != HostProtocol::Native {
                this.host_modal_pairing_error = None;
                this.cancel_host_discovery();
                // Scrub any unapplied plaintext pairing token when leaving Native protocol.
                this.host_modal_inputs
                    .pairing_uri
                    .update(cx, |s, cx| s.set_value(String::new(), window, cx));
            }
            if this.host_modal_edit_id.is_none() && proto_changed {
                this.host_modal_audio = matches!(proto, HostProtocol::Native | HostProtocol::Rdp);
            }
            // Only auto-switch port if blank or still on a standard default
            if cur_port.is_empty() || cur_port == "4685" || cur_port == "3389" || cur_port == "5900"
            {
                this.host_modal_inputs
                    .port
                    .update(cx, |s, cx| s.set_value(default_port.to_string(), window, cx));
            }
            let lang = this.resolved_language;
            let placeholder =
                if this.host_modal_edit_id.is_some() && !this.host_modal_require_new_password {
                    t(
                        lang,
                        if proto == HostProtocol::Native {
                            MsgKey::ModalHostPlaceholderKeepToken
                        } else {
                            MsgKey::ModalHostPlaceholderKeepPassword
                        },
                    )
                    .into_owned()
                } else if proto == HostProtocol::Native {
                    t_fmt(
                        lang,
                        MsgKey::ModalHostPlaceholderNativeToken,
                        &[("host_exe", "VersyxDesk-Host.exe")],
                    )
                } else {
                    t(lang, MsgKey::CommonPassword).into_owned()
                };
            this.host_modal_inputs
                .password
                .update(cx, |s, cx| s.set_placeholder(placeholder, window, cx));
            cx.notify();
        }))
        .child(div().truncate().child(label))
}

fn security_pill(
    ix: usize,
    label: gpui::SharedString,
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

fn discovery_source_label(source: DiscoverySource, lang: ResolvedLanguage) -> Cow<'static, str> {
    match source {
        DiscoverySource::Lan => t(lang, MsgKey::ModalHostSourceLan),
        DiscoverySource::Tailscale => Cow::Borrowed("Tailscale"),
    }
}

fn discovered_host_subtitle(host: &DiscoveredHost) -> String {
    let mut parts = vec![format_host_port(&host.ip, host.port)];
    let trimmed = host.hostname.trim().trim_end_matches('.');
    if !trimmed.is_empty()
        && !trimmed.eq_ignore_ascii_case(&host.name)
        && !trimmed.eq_ignore_ascii_case(&host.ip)
    {
        parts.push(trimmed.to_string());
    }
    if let Some(ref ver) = host.host_version {
        let clean = ver.trim().trim_start_matches(['v', 'V']);
        if !clean.is_empty() {
            parts.push(format!("v{clean}"));
        }
    }
    parts.join(" · ")
}

fn render_quick_pair_card(
    wb: &VersyxDeskWorkbench,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement {
    let lang = wb.resolved_language;
    let pinned_short = wb
        .host_modal_pinned_cert
        .as_deref()
        .and_then(format_short_fingerprint);

    div()
        .w_full()
        .min_w_0()
        .p(px(10.))
        .rounded(px(theme::RADIUS_SM))
        .bg(theme::bg_card())
        .border_1()
        .border_color(theme::border_subtle())
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .min_w_0()
                        .child(
                            Icon::new(VersyxIcon::Link2)
                                .size(px(13.))
                                .flex_none()
                                .text_color(theme::signal_live_text()),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text_primary())
                                .child(t_fmt(
                                    lang,
                                    MsgKey::ModalHostQuickPairTitle,
                                    &[("scheme", "versyxdesk://")],
                                )),
                        ),
                )
                .child(
                    div()
                        .flex_none()
                        .text_size(px(theme::TEXT_2XS))
                        .text_color(theme::text_dim())
                        .child(t(lang, MsgKey::ModalHostQuickPairHint).into_owned()),
                ),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(theme::styled_input(&wb.host_modal_inputs.pairing_uri)),
                )
                .child(
                    div()
                        .id("hm-paste-pairing")
                        .flex_none()
                        .h(px(32.))
                        .px(px(9.))
                        .rounded(px(theme::RADIUS_SM))
                        .bg(theme::btn_elevated_bg())
                        .border_1()
                        .border_color(theme::border_hairline())
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(5.))
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::btn_elevated_hover()))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.paste_pairing_link_from_clipboard(window, cx);
                        }))
                        .child(
                            Icon::new(IconName::Copy)
                                .size(px(12.))
                                .text_color(theme::text_secondary()),
                        )
                        .child(
                            div()
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text_primary())
                                .child(t(lang, MsgKey::ModalHostQuickPairPaste).into_owned()),
                        ),
                )
                .child(
                    div()
                        .id("hm-apply-pairing")
                        .flex_none()
                        .h(px(32.))
                        .px(px(10.))
                        .rounded(px(theme::RADIUS_SM))
                        .bg(theme::btn_primary_bg())
                        .border_1()
                        .border_color(theme::btn_primary_border())
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(|s| {
                            s.bg(theme::btn_primary_hover())
                                .border_color(theme::btn_primary_border_hover())
                        })
                        .on_click(cx.listener(|this, _, window, cx| {
                            let raw = this
                                .host_modal_inputs
                                .pairing_uri
                                .read(cx)
                                .value()
                                .to_string();
                            this.apply_pairing_uri_str(&raw, window, cx);
                        }))
                        .child(
                            div()
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text_white())
                                .child(t(lang, MsgKey::CommonApply).into_owned()),
                        ),
                ),
        )
        .when_some(wb.host_modal_pairing_error.as_ref(), |card, err| {
            card.child(
                div()
                    .w_full()
                    .min_w_0()
                    .px(px(8.))
                    .py(px(5.))
                    .rounded(px(theme::RADIUS_XS))
                    .bg(theme::rose_bg())
                    .border_1()
                    .border_color(theme::rose_border())
                    .text_size(px(theme::TEXT_2XS))
                    .text_color(theme::rose_200())
                    .child(err.clone()),
            )
        })
        .when_some(pinned_short, |card, fp_short| {
            card.child(
                div()
                    .w_full()
                    .min_w_0()
                    .px(px(8.))
                    .py(px(5.))
                    .rounded(px(theme::RADIUS_XS))
                    .bg(theme::signal_live_bg())
                    .border_1()
                    .border_color(theme::signal_live_border())
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                Icon::new(IconName::CircleCheck)
                                    .size(px(12.))
                                    .flex_none()
                                    .text_color(theme::signal_live_text()),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .text_size(px(theme::TEXT_2XS))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::signal_live_text())
                                    .child(
                                        t(lang, MsgKey::ModalHostQuickPairTlsPinned).into_owned(),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(theme::TEXT_2XS))
                                    .text_color(theme::text_secondary())
                                    .child(fp_short),
                            ),
                    )
                    .child(
                        div()
                            .id("hm-clear-tls-pin")
                            .flex_none()
                            .p(px(2.))
                            .rounded(px(theme::RADIUS_XS))
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::bg_hover()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.clear_host_modal_pinned_cert(cx);
                            }))
                            .child(
                                Icon::new(IconName::Close)
                                    .size(px(11.))
                                    .text_color(theme::text_muted()),
                            ),
                    ),
            )
        })
}

fn render_nearby_hosts_card(
    wb: &VersyxDeskWorkbench,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement {
    let lang = wb.resolved_language;
    let scanning = wb.host_discovery_scanning;
    let hosts = &wb.discovered_hosts;

    div()
        .w_full()
        .min_w_0()
        .p(px(10.))
        .rounded(px(theme::RADIUS_SM))
        .bg(theme::bg_card())
        .border_1()
        .border_color(theme::border_subtle())
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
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
                                .bg(if !hosts.is_empty() {
                                    theme::signal_live()
                                } else {
                                    theme::text_dim()
                                }),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text_primary())
                                .child(t(lang, MsgKey::ModalHostNearbyTitle).into_owned()),
                        ),
                )
                .child(
                    div()
                        .id("hm-scan-nearby")
                        .flex_none()
                        .h(px(24.))
                        .px(px(8.))
                        .rounded(px(theme::RADIUS_SM))
                        .bg(theme::bg_pill())
                        .border_1()
                        .border_color(theme::border_subtle())
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .when(!scanning, |btn| {
                            btn.cursor_pointer()
                                .hover(|s| s.bg(theme::bg_pill_hover()))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.trigger_host_discovery(cx);
                                }))
                        })
                        .child(
                            Icon::new(VersyxIcon::RefreshCw)
                                .size(px(11.))
                                .text_color(if scanning {
                                    theme::signal_live_text()
                                } else {
                                    theme::text_muted()
                                }),
                        )
                        .child(
                            div()
                                .text_size(px(theme::TEXT_2XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(if scanning {
                                    theme::signal_live_text()
                                } else {
                                    theme::text_secondary()
                                })
                                .child(
                                    t(
                                        lang,
                                        if scanning {
                                            MsgKey::ModalHostNearbyScanning
                                        } else {
                                            MsgKey::ModalHostNearbyScan
                                        },
                                    )
                                    .into_owned(),
                                ),
                        ),
                ),
        )
        .when(scanning && hosts.is_empty(), |card| {
            card.child(
                div()
                    .w_full()
                    .px(px(8.))
                    .py(px(6.))
                    .rounded(px(theme::RADIUS_XS))
                    .bg(theme::bg_input())
                    .text_size(px(theme::TEXT_2XS))
                    .text_color(theme::text_muted())
                    .child(t(lang, MsgKey::ModalHostNearbyScanningHint).into_owned()),
            )
        })
        .when(!scanning && hosts.is_empty(), |card| {
            card.child(
                div()
                    .w_full()
                    .text_size(px(theme::TEXT_2XS))
                    .text_color(theme::text_dim())
                    .child(
                        t(
                            lang,
                            if wb.host_discovery_completed {
                                MsgKey::ModalHostNearbyEmptyDone
                            } else {
                                MsgKey::ModalHostNearbyEmptyIdle
                            },
                        )
                        .into_owned(),
                    ),
            )
        })
        .when(!hosts.is_empty(), |card| {
            let needs_scroll = hosts.len() > 3;
            let list_inner = div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(4.))
                .children(hosts.iter().enumerate().map(|(ix, host)| {
                    let host_click = host.clone();
                    let subtitle = discovered_host_subtitle(host);
                    let source_lbl = discovery_source_label(host.source, lang).into_owned();
                    let ready_lbl = t(lang, MsgKey::CommonReady).into_owned();
                    let offline_lbl = t(lang, MsgKey::CommonOffline).into_owned();
                    let is_ready = host.host_ready;
                    let is_online = host.online;
                    div()
                        .id(("hm-disc-host", ix))
                        .w_full()
                        .min_w_0()
                        .px(px(9.))
                        .py(px(6.))
                        .rounded(px(theme::RADIUS_SM))
                        .bg(theme::bg_input())
                        .border_1()
                        .border_color(theme::border_subtle())
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .cursor_pointer()
                        .hover(|s| {
                            s.bg(theme::bg_card_hover())
                                .border_color(theme::border_hairline())
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.apply_discovered_host(host_click.clone(), window, cx);
                        }))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .flex_none()
                                        .size(px(7.))
                                        .rounded_full()
                                        .bg(if is_ready {
                                            theme::signal_live()
                                        } else if is_online {
                                            theme::text_secondary()
                                        } else {
                                            theme::text_dim()
                                        }),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .gap(px(1.))
                                        .child(
                                            div()
                                                .w_full()
                                                .truncate()
                                                .text_size(px(theme::TEXT_XS))
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(if is_online {
                                                    theme::text_primary()
                                                } else {
                                                    theme::text_muted()
                                                })
                                                .child(host.name.clone()),
                                        )
                                        .child(
                                            div()
                                                .w_full()
                                                .truncate()
                                                .font_family(theme::MONO_FONT)
                                                .text_size(px(theme::TEXT_2XS))
                                                .text_color(theme::text_dim())
                                                .child(subtitle),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .flex_none()
                                .flex()
                                .items_center()
                                .gap(px(5.))
                                .child(
                                    div()
                                        .whitespace_nowrap()
                                        .px(px(5.))
                                        .py(px(1.5))
                                        .rounded(px(theme::RADIUS_XS))
                                        .bg(theme::bg_pill())
                                        .border_1()
                                        .border_color(theme::border_subtle())
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(theme::TEXT_2XS))
                                        .text_color(theme::text_secondary())
                                        .child(source_lbl),
                                )
                                .when(host.quic_enabled, |r| {
                                    r.child(
                                        div()
                                            .whitespace_nowrap()
                                            .px(px(5.))
                                            .py(px(1.5))
                                            .rounded(px(theme::RADIUS_XS))
                                            .bg(theme::signal_live_bg())
                                            .border_1()
                                            .border_color(theme::signal_live_border())
                                            .font_family(theme::MONO_FONT)
                                            .text_size(px(theme::TEXT_2XS))
                                            .text_color(theme::signal_live_text())
                                            .child("QUIC"),
                                    )
                                })
                                .when(is_ready, |r| {
                                    r.child(
                                        div()
                                            .whitespace_nowrap()
                                            .px(px(5.))
                                            .py(px(1.5))
                                            .rounded(px(theme::RADIUS_XS))
                                            .bg(theme::signal_live_bg())
                                            .border_1()
                                            .border_color(theme::signal_live_border())
                                            .text_size(px(theme::TEXT_2XS))
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(theme::signal_live_text())
                                            .child(ready_lbl),
                                    )
                                })
                                .when(!is_ready && !is_online, |r| {
                                    r.child(
                                        div()
                                            .whitespace_nowrap()
                                            .px(px(5.))
                                            .py(px(1.5))
                                            .rounded(px(theme::RADIUS_XS))
                                            .bg(theme::bg_pill())
                                            .border_1()
                                            .border_color(theme::border_subtle())
                                            .text_size(px(theme::TEXT_2XS))
                                            .text_color(theme::text_dim())
                                            .child(offline_lbl),
                                    )
                                }),
                        )
                }));

            // Cap list height to ~168px inside a Flex wrapper when > 3 peers are discovered so the
            // core form fields stay visible on 1080p screens without being pushed below the fold.
            if needs_scroll {
                card.child(
                    div()
                        .w_full()
                        .h(px(168.))
                        .flex()
                        .flex_col()
                        .overflow_hidden()
                        .child(
                            div()
                                .id("hm-disc-scroll")
                                .size_full()
                                .overflow_y_scrollbar()
                                .child(list_inner),
                        ),
                )
            } else {
                card.child(list_inner)
            }
        })
}

#[cfg(test)]
mod tests {
    use super::{
        discovered_host_subtitle, discovery_source_label, native_transport_label,
        rdp_layout_preset_label,
    };
    use versyxdesk_core::desktop::discovery::{DiscoveredHost, DiscoverySource};
    use versyxdesk_core::i18n::ResolvedLanguage;
    use versyxdesk_core::types::{NativeTransportMode, RdpMonitorLayoutPreset};

    #[test]
    fn m16_transport_and_rdp_layout_labels_format_cleanly() {
        let en = ResolvedLanguage::ENGLISH;
        assert_eq!(
            native_transport_label(NativeTransportMode::Auto, en),
            "Auto (QUIC + TCP)"
        );
        assert_eq!(
            native_transport_label(NativeTransportMode::Quic, en),
            "QUIC Only"
        );
        assert_eq!(
            native_transport_label(NativeTransportMode::Tcp, en),
            "TCP Only"
        );

        assert_eq!(
            rdp_layout_preset_label(RdpMonitorLayoutPreset::Single, en),
            "Single"
        );
        assert_eq!(
            rdp_layout_preset_label(RdpMonitorLayoutPreset::MatchLocal, en),
            "Match Local"
        );
        assert_eq!(
            rdp_layout_preset_label(RdpMonitorLayoutPreset::Dual1080p, en),
            "Dual 1080p"
        );
        assert_eq!(
            rdp_layout_preset_label(RdpMonitorLayoutPreset::Dual1440p, en),
            "Dual 1440p"
        );
    }

    #[test]
    fn discovered_host_labels_and_subtitles_format_cleanly() {
        let en = ResolvedLanguage::ENGLISH;
        assert_eq!(discovery_source_label(DiscoverySource::Lan, en), "LAN");
        assert_eq!(
            discovery_source_label(DiscoverySource::Tailscale, en),
            "Tailscale"
        );

        let lan = DiscoveredHost {
            name: "STUDIO-PC".into(),
            ip: "192.0.2.25".into(),
            port: 4685,
            source: DiscoverySource::Lan,
            hostname: "STUDIO-PC".into(),
            host_version: Some("V0.1.10".into()),
            cert_fp_prefix: Some("aabbccddeeff0011".into()),
            quic_enabled: true,
            online: true,
            host_ready: true,
        };
        assert_eq!(discovered_host_subtitle(&lan), "192.0.2.25:4685 · v0.1.10");

        let ts = DiscoveredHost {
            name: "lab-win11".into(),
            ip: "100.64.0.12".into(),
            port: 4685,
            source: DiscoverySource::Tailscale,
            hostname: "lab-win11.tailnet.ts.net.".into(),
            host_version: Some("v".into()),
            cert_fp_prefix: None,
            quic_enabled: false,
            online: true,
            host_ready: false,
        };
        assert_eq!(
            discovered_host_subtitle(&ts),
            "100.64.0.12:4685 · lab-win11.tailnet.ts.net"
        );

        let ts_v6 = DiscoveredHost {
            name: "v6-peer".into(),
            ip: "fd7a:115c:a1e0::12".into(),
            port: 4685,
            source: DiscoverySource::Tailscale,
            hostname: "v6-peer".into(),
            host_version: None,
            cert_fp_prefix: None,
            quic_enabled: false,
            online: false,
            host_ready: false,
        };
        assert_eq!(
            discovered_host_subtitle(&ts_v6),
            "[fd7a:115c:a1e0::12]:4685"
        );
    }
}
