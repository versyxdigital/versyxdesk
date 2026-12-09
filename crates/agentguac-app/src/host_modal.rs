use crate::state::AgentGuacWorkbench;
use crate::theme::{bg_card, border_subtle, text_muted, text_primary};
use agentguac_core::types::{HostProtocol, RdpSecurity, ResizeMethod};
use gpui::{
    Context, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Styled as _,
    Window, div, prelude::FluentBuilder as _, px, rgba,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::checkbox::Checkbox;
use gpui_component::input::Input;
use gpui_component::{IconName, Sizable as _};

fn field_col(label: &'static str, input: impl IntoElement) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(div().text_xs().text_color(text_muted()).child(label))
        .child(input)
}

pub fn render_host_modal(
    wb: &AgentGuacWorkbench,
    _window: &mut Window,
    cx: &mut Context<AgentGuacWorkbench>,
) -> Option<impl IntoElement> {
    if !wb.host_modal_open {
        return None;
    }

    let is_edit = wb.host_modal_edit_id.is_some();
    let protos = [
        ("proto-rdp", "RDP (Windows 11)", HostProtocol::Rdp),
        ("proto-vnc", "VNC", HostProtocol::Vnc),
        ("proto-sb", "Sandbox", HostProtocol::Sandbox),
    ];
    let securities = [
        ("sec-any", "Any", RdpSecurity::Any),
        ("sec-nla", "NLA", RdpSecurity::Nla),
        ("sec-tls", "TLS", RdpSecurity::Tls),
        ("sec-rdp", "RDP", RdpSecurity::Rdp),
    ];

    Some(
        div()
            .id("host-modal-backdrop")
            .absolute()
            .inset_0()
            .bg(rgba(0x00000099))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .child(
                div()
                    .w(px(560.))
                    .max_h(px(680.))
                    .p_5()
                    .rounded_xl()
                    .bg(bg_card())
                    .border_1()
                    .border_color(border_subtle())
                    .shadow_xl()
                    .flex()
                    .flex_col()
                    .gap_3p5()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(text_primary())
                                    .child(if is_edit {
                                        "Edit Windows PC"
                                    } else {
                                        "Add Windows PC"
                                    }),
                            )
                            .child(
                                Button::new("hm-close")
                                    .icon(IconName::Close)
                                    .xsmall()
                                    .ghost()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.host_modal_open = false;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .children(protos.into_iter().map(|(id, lbl, proto)| {
                                let active = wb.host_modal_protocol == proto;
                                let b = Button::new(id).label(lbl).xsmall();
                                (if active { b.primary() } else { b.ghost() }).on_click(cx.listener(
                                    move |this, _, window, cx| {
                                        this.host_modal_protocol = proto;
                                        if proto == HostProtocol::Vnc {
                                            this.host_modal_inputs
                                                .port
                                                .update(cx, |s, cx| s.set_value("5900", window, cx));
                                        } else if proto == HostProtocol::Rdp {
                                            this.host_modal_inputs
                                                .port
                                                .update(cx, |s, cx| s.set_value("3389", window, cx));
                                        }
                                        cx.notify();
                                    },
                                ))
                            })),
                    )
                    .child(
                        div()
                            .grid()
                            .grid_cols(2)
                            .gap_2p5()
                            .child(field_col("Display Name", Input::new(&wb.host_modal_inputs.name).small()))
                            .child(field_col("Hostname / IP", Input::new(&wb.host_modal_inputs.hostname).small())),
                    )
                    .child(
                        div()
                            .grid()
                            .grid_cols(3)
                            .gap_2p5()
                            .child(field_col("Port", Input::new(&wb.host_modal_inputs.port).small()))
                            .child(field_col("Username", Input::new(&wb.host_modal_inputs.username).small()))
                            .child(field_col("Domain", Input::new(&wb.host_modal_inputs.domain).small())),
                    )
                    .child(field_col(
                        "Password (masked, optional)",
                        Input::new(&wb.host_modal_inputs.password).small(),
                    ))
                    .child(
                        div()
                            .grid()
                            .grid_cols(3)
                            .gap_2p5()
                            .child(field_col("Width", Input::new(&wb.host_modal_inputs.width).small()))
                            .child(field_col("Height", Input::new(&wb.host_modal_inputs.height).small()))
                            .child(field_col("DPI", Input::new(&wb.host_modal_inputs.dpi).small())),
                    )
                    .when(wb.host_modal_protocol == HostProtocol::Rdp, |col| {
                        col.child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .child(div().text_xs().text_color(text_muted()).child("Security:"))
                                        .children(securities.into_iter().map(|(id, lbl, sec)| {
                                            let active = wb.host_modal_security == sec;
                                            let b = Button::new(id).label(lbl).xsmall();
                                            (if active { b.primary() } else { b.ghost() }).on_click(
                                                cx.listener(move |this, _, _, cx| {
                                                    this.host_modal_security = sec;
                                                    cx.notify();
                                                }),
                                            )
                                        })),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .child(
                                            Button::new("hm-resize-du")
                                                .label("Display Update")
                                                .xsmall()
                                                .with_variant(
                                                    if wb.host_modal_resize_method
                                                        == ResizeMethod::DisplayUpdate
                                                    {
                                                        gpui_component::button::ButtonVariant::Primary
                                                    } else {
                                                        gpui_component::button::ButtonVariant::Ghost
                                                    },
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.host_modal_resize_method =
                                                        ResizeMethod::DisplayUpdate;
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            Button::new("hm-resize-rc")
                                                .label("Reconnect")
                                                .xsmall()
                                                .with_variant(
                                                    if wb.host_modal_resize_method
                                                        == ResizeMethod::Reconnect
                                                    {
                                                        gpui_component::button::ButtonVariant::Primary
                                                    } else {
                                                        gpui_component::button::ButtonVariant::Ghost
                                                    },
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.host_modal_resize_method =
                                                        ResizeMethod::Reconnect;
                                                    cx.notify();
                                                })),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap_3()
                                .child(
                                    Checkbox::new("hm-ignore-cert")
                                        .label("Ignore TLS Cert")
                                        .checked(wb.host_modal_ignore_cert)
                                        .on_click(cx.listener(|this, checked, _, cx| {
                                            this.host_modal_ignore_cert = *checked;
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Checkbox::new("hm-wallpaper")
                                        .label("Wallpaper")
                                        .checked(wb.host_modal_wallpaper)
                                        .on_click(cx.listener(|this, checked, _, cx| {
                                            this.host_modal_wallpaper = *checked;
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Checkbox::new("hm-fontsmooth")
                                        .label("Font Smoothing")
                                        .checked(wb.host_modal_font_smoothing)
                                        .on_click(cx.listener(|this, checked, _, cx| {
                                            this.host_modal_font_smoothing = *checked;
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Checkbox::new("hm-audio")
                                        .label("Audio")
                                        .checked(wb.host_modal_audio)
                                        .on_click(cx.listener(|this, checked, _, cx| {
                                            this.host_modal_audio = *checked;
                                            cx.notify();
                                        })),
                                ),
                        )
                    })
                    .child(
                        div()
                            .grid()
                            .grid_cols(2)
                            .gap_2p5()
                            .child(field_col(
                                "guacd Host Override",
                                Input::new(&wb.host_modal_inputs.guacd_host).small(),
                            ))
                            .child(field_col(
                                "guacd Port Override",
                                Input::new(&wb.host_modal_inputs.guacd_port).small(),
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap_2()
                            .pt_2()
                            .child(
                                Button::new("hm-cancel")
                                    .label("Cancel")
                                    .small()
                                    .ghost()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.host_modal_open = false;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("hm-save")
                                    .label("Save Host")
                                    .small()
                                    .primary()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.save_host_modal(cx);
                                    })),
                            ),
                    ),
            ),
    )
}
