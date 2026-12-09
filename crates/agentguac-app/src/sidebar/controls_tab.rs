use crate::state::VersyxDeskWorkbench;
use crate::theme;
use agentguac_core::guac::guardrails::normalize_hotkey_signature;
use agentguac_core::guac::keysyms::WINDOWS_SHORTCUTS;
use agentguac_core::store::config::CONFIG_STORE;
use gpui::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::checkbox::Checkbox;
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::{Icon, IconName};

const GUARDRAIL_HOTKEY_PRESETS: [(&str, &str); 3] = [
    ("win+l", "Win+L (Lock)"),
    ("ctrl+alt+delete", "Ctrl+Alt+Del"),
    ("alt+f4", "Alt+F4 (Close)"),
];

pub fn render_controls_tab(
    wb: &VersyxDeskWorkbench,
    _window: &mut Window,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement {
    let saved_regions = &wb.active_host_regions;
    let guardrails = &wb.active_host_guardrails;
    let has_session = wb.active_session.is_some();

    let mcp_url = format!("http://127.0.0.1:{}/mcp", wb.server_port);
    let rest_cmd = format!(
        "curl -s http://127.0.0.1:{}/api/sessions",
        wb.server_port
    );

    div()
        .id("controls-scroll")
        .size_full()
        .overflow_y_scrollbar()
        .child(
            div()
                .w_full()
                .p(px(12.))
                .flex()
                .flex_col()
                .gap(px(14.))
                // ---------------- 1. WINDOWS KEY DECK ----------------
                .child(
                    section_card(
                        "Windows Key Deck",
                        None,
                        div()
                            .w_full()
                            .grid()
                            .grid_cols(2)
                            .gap(px(6.))
                            .children(WINDOWS_SHORTCUTS.iter().enumerate().map(|(ix, sc)| {
                                let keys = sc.keys;
                                div()
                                    .id(("ctrl-sc", ix))
                                    .w_full()
                                    .px(px(9.))
                                    .py(px(7.))
                                    .rounded_lg()
                                    .bg(theme::bg_input())
                                    .border_1()
                                    .border_color(theme::border_subtle())
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .cursor_pointer()
                                    .hover(|s| {
                                        s.bg(theme::bg_card_hover())
                                            .border_color(theme::border_strong())
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.send_human_hotkey(keys, cx);
                                    }))
                                    .child(
                                        div()
                                            .text_size(px(theme::TEXT_XS))
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(theme::text_primary())
                                            .child(sc.label),
                                    )
                                    .child(
                                        div()
                                            .font_family(theme::MONO_FONT)
                                            .text_size(px(theme::TEXT_2XS))
                                            .text_color(theme::text_muted())
                                            .child(sc.combo),
                                    )
                            })),
                    ),
                )
                // ---------------- 2. TEXT & INSTANT PASTE INJECTOR ----------------
                .child(
                    section_card(
                        "Text & Instant Paste Injector",
                        None,
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(10.))
                            .child(theme::styled_textarea(&wb.control_inputs.type_text, 66.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_3()
                                            .child(
                                                Checkbox::new("ctrl-enter")
                                                    .checked(wb.control_submit_enter)
                                                    .label("Enter")
                                                    .on_click(cx.listener(|this, v: &bool, _, cx| {
                                                        this.control_submit_enter = *v;
                                                        cx.notify();
                                                    })),
                                            )
                                            .child(
                                                Checkbox::new("ctrl-restore-cb")
                                                    .checked(wb.control_restore_clipboard)
                                                    .label("Restore CB")
                                                    .on_click(cx.listener(|this, v: &bool, _, cx| {
                                                        this.control_restore_clipboard = *v;
                                                        cx.notify();
                                                    })),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.))
                                            .child(
                                                div()
                                                    .id("ctrl-paste-btn")
                                                    .px(px(10.))
                                                    .py(px(5.))
                                                    .rounded_full()
                                                    .bg(theme::bg_pill())
                                                    .border_1()
                                                    .border_color(theme::border_hairline())
                                                    .text_size(px(theme::TEXT_XS))
                                                    .font_weight(gpui::FontWeight::MEDIUM)
                                                    .text_color(theme::text_primary())
                                                    .cursor_pointer()
                                                    .hover(|s| s.bg(theme::bg_pill_hover()))
                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                        this.inject_text(true, window, cx);
                                                    }))
                                                    .child("Paste"),
                                            )
                                            .child(
                                                div()
                                                    .id("ctrl-type-btn")
                                                    .px(px(12.))
                                                    .py(px(5.))
                                                    .rounded_full()
                                                    .bg(theme::accent_solid())
                                                    .text_size(px(theme::TEXT_XS))
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_color(theme::accent_fg())
                                                    .cursor_pointer()
                                                    .hover(|s| s.bg(theme::accent_solid_hover()))
                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                        this.inject_text(false, window, cx);
                                                    }))
                                                    .child("Type Keys"),
                                            ),
                                    ),
                            ),
                    ),
                )
                // ---------------- 3. FILE TRANSFER (VERSYXDESK DRIVE) ----------------
                .child(
                    section_card(
                        "File Transfer (VersyxDesk Drive)",
                        Some(
                            div()
                                .id("ctrl-upload")
                                .px(px(10.))
                                .py(px(4.))
                                .rounded_full()
                                .bg(theme::accent_solid())
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(theme::accent_fg())
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::accent_solid_hover()))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.pick_and_upload_file(cx);
                                }))
                                .child("+ Upload")
                                .into_any_element(),
                        ),
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(5.))
                            .when(wb.transferred_files.is_empty(), |col| {
                                col.child(
                                    div()
                                        .text_size(px(theme::TEXT_XS))
                                        .text_color(theme::text_dim())
                                        .child(if has_session {
                                            "Drop files onto the viewport or click + Upload (max 25 MB)."
                                        } else {
                                            "Connect to a session to stage files."
                                        }),
                                )
                            })
                            .children(wb.transferred_files.iter().enumerate().map(|(ix, f)| {
                                let fname = f.name.clone();
                                div()
                                    .px(px(8.))
                                    .py(px(5.))
                                    .rounded_md()
                                    .bg(theme::bg_input())
                                    .border_1()
                                    .border_color(theme::border_subtle())
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .min_w_0()
                                            .child(
                                                Icon::new(IconName::File)
                                                    .size(px(12.))
                                                    .text_color(theme::text_muted()),
                                            )
                                            .child(
                                                div()
                                                    .truncate()
                                                    .font_family(theme::MONO_FONT)
                                                    .text_size(px(theme::TEXT_XS))
                                                    .text_color(theme::text_primary())
                                                    .child(f.name.clone()),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .font_family(theme::MONO_FONT)
                                                    .text_size(px(theme::TEXT_2XS))
                                                    .text_color(theme::text_dim())
                                                    .child(format!("{} KB", f.size.div_ceil(1024))),
                                            )
                                            .child(
                                                div()
                                                    .id(("file-del", ix))
                                                    .p(px(3.))
                                                    .rounded_sm()
                                                    .cursor_pointer()
                                                    .hover(|s| s.bg(theme::rose_bg()))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.delete_transferred_file(
                                                            fname.clone(),
                                                            cx,
                                                        );
                                                    }))
                                                    .child(
                                                        Icon::new(IconName::Close)
                                                            .size(px(11.))
                                                            .text_color(theme::rose_300()),
                                                    ),
                                            ),
                                    )
                            })),
                    ),
                )
                // ---------------- 4. NAMED REGIONS ----------------
                .child(
                    section_card(
                        "Named Regions",
                        None,
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .child(theme::styled_input(&wb.control_inputs.region_name))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(div().flex_1().child(theme::styled_compact_input(&wb.control_inputs.region_x)))
                                    .child(div().flex_1().child(theme::styled_compact_input(&wb.control_inputs.region_y)))
                                    .child(div().flex_1().child(theme::styled_compact_input(&wb.control_inputs.region_w)))
                                    .child(div().flex_1().child(theme::styled_compact_input(&wb.control_inputs.region_h)))
                                    .child(
                                        div()
                                            .id("ctrl-add-region")
                                            .h(px(34.))
                                            .px(px(12.))
                                            .rounded_lg()
                                            .bg(theme::accent_solid())
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_size(px(theme::TEXT_XS))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(theme::accent_fg())
                                            .cursor_pointer()
                                            .hover(|s| s.bg(theme::accent_solid_hover()))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.add_saved_region(window, cx);
                                            }))
                                            .child("Save"),
                                    ),
                            )
                            .children(saved_regions.iter().enumerate().map(|(ix, reg)| {
                                let rname = reg.name.clone();
                                let rname_del = reg.name.clone();
                                let coords = format!("{}×{} @ ({}, {})", reg.width, reg.height, reg.x, reg.y);
                                div()
                                    .px(px(8.))
                                    .py(px(5.))
                                    .rounded_md()
                                    .bg(theme::bg_input())
                                    .border_1()
                                    .border_color(theme::border_subtle())
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .min_w_0()
                                            .child(
                                                div()
                                                    .truncate()
                                                    .font_family(theme::MONO_FONT)
                                                    .text_size(px(theme::TEXT_XS))
                                                    .text_color(theme::text_primary())
                                                    .child(reg.name.clone()),
                                            )
                                            .child(
                                                div()
                                                    .font_family(theme::MONO_FONT)
                                                    .text_size(px(theme::TEXT_2XS))
                                                    .text_color(theme::text_dim())
                                                    .child(coords),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(4.))
                                            .child(
                                                div()
                                                    .id(("reg-copy", ix))
                                                    .p(px(4.))
                                                    .rounded_sm()
                                                    .cursor_pointer()
                                                    .hover(|s| s.bg(theme::bg_white_06()))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.copy_to_local("region", &rname, cx);
                                                    }))
                                                    .child(
                                                        Icon::new(IconName::Copy)
                                                            .size(px(11.))
                                                            .text_color(theme::text_muted()),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .id(("reg-del", ix))
                                                    .p(px(4.))
                                                    .rounded_sm()
                                                    .cursor_pointer()
                                                    .hover(|s| s.bg(theme::rose_bg()))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        if let Some(ref s) = this.active_session {
                                                            let _ = CONFIG_STORE.delete_host_region(
                                                                &s.host.id,
                                                                &rname_del,
                                                            );
                                                            this.refresh_all_snapshots(cx);
                                                        }
                                                    }))
                                                    .child(
                                                        Icon::new(IconName::Close)
                                                            .size(px(11.))
                                                            .text_color(theme::rose_300()),
                                                    ),
                                            ),
                                    )
                            })),
                    ),
                )
                // ---------------- 5. AGENT GUARDRAILS ----------------
                .child(
                    div()
                        .rounded(px(12.))
                        .bg(theme::bg_guardrail_card())
                        .border_1()
                        .border_color(theme::amber_border())
                        .p(px(12.))
                        .flex()
                        .flex_col()
                        .gap(px(10.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    Icon::new(IconName::TriangleAlert)
                                        .size(px(13.))
                                        .text_color(theme::amber_400()),
                                )
                                .child(
                                    div()
                                        .text_size(px(theme::TEXT_SM))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(theme::amber_200())
                                        .child("Agent Guardrails (Blocked for AI / MCP)"),
                                ),
                        )
                        // Quick Toggle Blocked Hotkey Presets (normalized comparison!)
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap(px(6.))
                                .children(GUARDRAIL_HOTKEY_PRESETS.into_iter().enumerate().map(
                                    |(ix, (sig, label))| {
                                        let norm_sig = normalize_hotkey_signature(sig);
                                        let active = guardrails
                                            .blocked_hotkeys
                                            .iter()
                                            .any(|k| {
                                                normalize_hotkey_signature(k.as_str()) == norm_sig
                                            });
                                        div()
                                            .id(("gr-preset", ix))
                                            .px(px(8.))
                                            .py(px(4.))
                                            .rounded_md()
                                            .bg(if active {
                                                theme::amber_bg()
                                            } else {
                                                theme::bg_input()
                                            })
                                            .border_1()
                                            .border_color(if active {
                                                theme::amber_border()
                                            } else {
                                                theme::border_subtle()
                                            })
                                            .text_size(px(theme::TEXT_XS))
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(if active {
                                                theme::amber_200()
                                            } else {
                                                theme::text_muted()
                                            })
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.toggle_blocked_hotkey(sig, cx);
                                            }))
                                            .child(if active {
                                                format!("✓ {label}")
                                            } else {
                                                label.to_string()
                                            })
                                    },
                                )),
                        )
                        // Custom blocked hotkey input
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .flex_1()
                                        .child(theme::styled_input(&wb.control_inputs.blocked_hotkey)),
                                )
                                .child(
                                    div()
                                        .id("gr-add-hk")
                                        .h(px(36.))
                                        .px(px(12.))
                                        .rounded_lg()
                                        .bg(theme::amber_bg())
                                        .border_1()
                                        .border_color(theme::amber_border())
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_size(px(theme::TEXT_XS))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(theme::amber_200())
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.add_blocked_hotkey(window, cx);
                                        }))
                                        .child("Block"),
                                ),
                        )
                        // Protected No-Click Zones (deleted by exact index!)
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
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(theme::TEXT_2XS))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(theme::amber_300())
                                        .child("PROTECTED NO-CLICK ZONES"),
                                )
                                .child(theme::styled_input(&wb.control_inputs.zone_name))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .child(div().flex_1().child(theme::styled_compact_input(&wb.control_inputs.zone_x)))
                                        .child(div().flex_1().child(theme::styled_compact_input(&wb.control_inputs.zone_y)))
                                        .child(div().flex_1().child(theme::styled_compact_input(&wb.control_inputs.zone_w)))
                                        .child(div().flex_1().child(theme::styled_compact_input(&wb.control_inputs.zone_h)))
                                        .child(
                                            div()
                                                .id("gr-add-zone")
                                                .h(px(34.))
                                                .px(px(12.))
                                                .rounded_lg()
                                                .bg(theme::amber_bg())
                                                .border_1()
                                                .border_color(theme::amber_border())
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .text_size(px(theme::TEXT_XS))
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(theme::amber_200())
                                                .cursor_pointer()
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.add_protected_zone(window, cx);
                                                }))
                                                .child("Add"),
                                        ),
                                )
                                .children(guardrails.protected_zones.iter().enumerate().map(
                                    |(ix, z)| {
                                        div()
                                            .px(px(8.))
                                            .py(px(4.))
                                            .rounded_md()
                                            .bg(theme::bg_input())
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .child(
                                                div()
                                                    .font_family(theme::MONO_FONT)
                                                    .text_size(px(theme::TEXT_XS))
                                                    .text_color(theme::amber_200())
                                                    .child(format!(
                                                        "{} ({},{} {}×{})",
                                                        z.name, z.x, z.y, z.width, z.height
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .id(("zone-del", ix))
                                                    .p(px(2.))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.remove_protected_zone(ix, cx);
                                                    }))
                                                    .child(
                                                        Icon::new(IconName::Close)
                                                            .size(px(11.))
                                                            .text_color(theme::rose_300()),
                                                    ),
                                            )
                                    },
                                )),
                        ),
                )
                // ---------------- 6. MCP & REST SNIPPETS ----------------
                .child(
                    section_card(
                        "MCP & REST Endpoints",
                        None,
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(copy_snippet_row(
                                wb,
                                0,
                                "mcp-url",
                                "Streamable HTTP MCP",
                                mcp_url,
                                cx,
                            ))
                            .child(copy_snippet_row(
                                wb,
                                1,
                                "rest-url",
                                "REST Sessions API",
                                rest_cmd,
                                cx,
                            )),
                    ),
                )
                // ---------------- 7. RECORDED ACTIONS ----------------
                .child(
                    section_card(
                        "Recorded Actions",
                        Some(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .id("ctrl-replay")
                                        .px(px(10.))
                                        .py(px(4.))
                                        .rounded_full()
                                        .bg(theme::accent_solid())
                                        .text_size(px(theme::TEXT_XS))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(theme::accent_fg())
                                        .cursor_pointer()
                                        .hover(|s| s.bg(theme::accent_solid_hover()))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.replay_recorded_actions(cx);
                                        }))
                                        .child("▶ Replay"),
                                )
                                .child(
                                    div()
                                        .id("ctrl-rec-clear")
                                        .px(px(9.))
                                        .py(px(4.))
                                        .rounded_full()
                                        .bg(theme::bg_pill())
                                        .border_1()
                                        .border_color(theme::border_subtle())
                                        .text_size(px(theme::TEXT_XS))
                                        .text_color(theme::text_muted())
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if let Some(ref s) = this.active_session {
                                                s.clear_recorded_actions();
                                                this.refresh_all_snapshots(cx);
                                            }
                                        }))
                                        .child("Clear"),
                                )
                                .into_any_element(),
                        ),
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .when(wb.recorded_actions.is_empty(), |col| {
                                col.child(
                                    div()
                                        .text_size(px(theme::TEXT_XS))
                                        .text_color(theme::text_dim())
                                        .child("Actions executed on this session appear here for 1-click replay."),
                                )
                            })
                            .children(wb.recorded_actions.iter().rev().take(12).map(|rec| {
                                div()
                                    .px(px(8.))
                                    .py(px(5.))
                                    .rounded_md()
                                    .bg(theme::bg_input())
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(theme::TEXT_XS))
                                    .text_color(theme::text_secondary())
                                    .child(rec.label.clone())
                            })),
                    ),
                ),
        )
}

fn section_card(
    title: &'static str,
    header_right: Option<gpui::AnyElement>,
    body: impl IntoElement,
) -> impl IntoElement {
    div()
        .rounded(px(12.))
        .bg(theme::bg_card())
        .border_1()
        .border_color(theme::border_hairline())
        .p(px(12.))
        .flex()
        .flex_col()
        .gap(px(10.))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .text_size(px(theme::TEXT_SM))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(theme::text_primary())
                        .child(title),
                )
                .when_some(header_right, |h, r| h.child(r)),
        )
        .child(body)
}

fn copy_snippet_row(
    wb: &VersyxDeskWorkbench,
    ix: usize,
    tag: &'static str,
    label: &'static str,
    value: String,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement + use<> {
    let copied = wb.is_copied(tag);
    let val_copy = value.clone();
    div()
        .px(px(9.))
        .py(px(6.))
        .rounded_lg()
        .bg(theme::bg_input())
        .border_1()
        .border_color(theme::border_subtle())
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .child(
                    div()
                        .text_size(px(theme::TEXT_2XS))
                        .text_color(theme::text_dim())
                        .child(label),
                )
                .child(
                    div()
                        .truncate()
                        .font_family(theme::MONO_FONT)
                        .text_size(px(theme::TEXT_XS))
                        .text_color(theme::text_primary())
                        .child(value),
                ),
        )
        .child(
            div()
                .id(("copy-snip", ix))
                .flex_none()
                .px(px(8.))
                .py(px(4.))
                .rounded_md()
                .bg(theme::bg_pill())
                .border_1()
                .border_color(theme::border_hairline())
                .text_size(px(theme::TEXT_XS))
                .text_color(if copied {
                    theme::signal_live_text()
                } else {
                    theme::text_secondary()
                })
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.copy_to_local(tag, &val_copy, cx);
                }))
                .child(if copied { "Copied" } else { "Copy" }),
        )
}
