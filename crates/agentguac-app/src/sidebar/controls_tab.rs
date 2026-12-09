use crate::state::AgentGuacWorkbench;
use crate::theme::{
    accent_cyan, bg_card, bg_elevated, border_subtle, status_red, text_muted, text_primary,
};
use agentguac_core::store::config::CONFIG_STORE;
use gpui::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _,
};
use gpui_component::Disableable as _;
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::checkbox::Checkbox;
use gpui_component::input::Input;
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::Sizable as _;

pub fn render_controls_tab(
    wb: &AgentGuacWorkbench,
    _window: &mut Window,
    cx: &mut Context<AgentGuacWorkbench>,
) -> impl IntoElement {
    let sess = wb.active_session.clone();
    let host_id = sess.as_ref().map(|s| s.host.id.clone());
    let host_pub = host_id
        .as_deref()
        .and_then(|id| CONFIG_STORE.get_host(id))
        .map(|h| agentguac_core::store::config::ConfigStore::to_public_host(&h));
    let mcp_url = sess
        .as_ref()
        .map(|s| format!("http://127.0.0.1:{}/mcp?sessionId={}", wb.server_port, s.id))
        .unwrap_or_else(|| format!("http://127.0.0.1:{}/mcp", wb.server_port));

    let quick_keys: &[(&str, &[&str])] = &[
        ("Win", &["win"]),
        ("Win+R", &["win", "r"]),
        ("Alt+Tab", &["alt", "tab"]),
        ("Alt+F4", &["alt", "f4"]),
        ("Ctrl+C", &["ctrl", "c"]),
        ("Ctrl+V", &["ctrl", "v"]),
        ("Ctrl+S", &["ctrl", "s"]),
        ("TaskMgr", &["ctrl", "shift", "esc"]),
        ("Ctrl+Alt+Del", &["ctrl", "alt", "del"]),
    ];

    let recent_actions: Vec<_> = wb.recorded_actions.iter().rev().take(12).cloned().collect();

    div()
        .id("controls-tab-scroll")
        .size_full()
        .p_3()
        .overflow_y_scrollbar()
        .flex()
        .flex_col()
        .gap_3()
        // Windows Key Deck
        .child(
            div()
                .p_2p5()
                .rounded_md()
                .bg(bg_card())
                .border_1()
                .border_color(border_subtle())
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .text_xs()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(text_primary())
                        .child("Windows Shortcut Deck"),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_1p5()
                        .children(quick_keys.iter().enumerate().map(|(i, (lbl, keys))| {
                            let keys: Vec<&'static str> = keys.to_vec();
                            Button::new(("deck-hk", i))
                                .label(*lbl)
                                .xsmall()
                                .ghost()
                                .disabled(sess.is_none())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.send_human_hotkey(&keys, cx);
                                }))
                        })),
                ),
        )
        // Text & Instant Paste Injector
        .child(
            div()
                .p_2p5()
                .rounded_md()
                .bg(bg_card())
                .border_1()
                .border_color(border_subtle())
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .text_xs()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(text_primary())
                        .child("Text & Instant Paste Injector"),
                )
                .child(Input::new(&wb.control_inputs.type_text))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(
                            Checkbox::new("ctrl-submit")
                                .label("Submit Enter")
                                .checked(wb.control_submit_enter)
                                .on_click(cx.listener(|this, checked, _, cx| {
                                    this.control_submit_enter = *checked;
                                    cx.notify();
                                })),
                        )
                        .child(
                            Checkbox::new("ctrl-restore-clip")
                                .label("Restore Clipboard")
                                .checked(wb.control_restore_clipboard)
                                .on_click(cx.listener(|this, checked, _, cx| {
                                    this.control_restore_clipboard = *checked;
                                    cx.notify();
                                })),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(
                            Button::new("ctrl-type-keys")
                                .label("Type (Keys)")
                                .xsmall()
                                .ghost()
                                .disabled(sess.is_none())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.inject_text(false, cx);
                                })),
                        )
                        .child(
                            Button::new("ctrl-paste")
                                .label("Instant Paste")
                                .xsmall()
                                .primary()
                                .disabled(sess.is_none())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.inject_text(true, cx);
                                })),
                        ),
                ),
        )
        // RDP Shared File Transfers
        .child(
            div()
                .p_2p5()
                .rounded_md()
                .bg(bg_card())
                .border_1()
                .border_color(border_subtle())
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(text_primary())
                                .child(format!("Shared Transfers ({})", wb.transferred_files.len())),
                        )
                        .child(
                            Button::new("ctrl-upload-file")
                                .label("Upload File...")
                                .xsmall()
                                .primary()
                                .disabled(sess.is_none())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.pick_and_upload_file(cx);
                                })),
                        ),
                )
                .when(wb.transferred_files.is_empty(), |el| {
                    el.child(
                        div()
                            .text_xs()
                            .text_color(text_muted())
                            .child("Drop files onto desktop or click Upload File (max 25 MB)."),
                    )
                })
                .children(wb.transferred_files.iter().enumerate().map(|(ix, f)| {
                    let fpath = f.path.clone();
                    div()
                        .p_1p5()
                        .rounded_sm()
                        .bg(bg_elevated())
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_xs()
                                .text_color(text_primary())
                                .child(format!("{} ({} B)", f.name, f.size)),
                        )
                        .child(
                            Button::new(("del-file", ix))
                                .label("Delete")
                                .xsmall()
                                .danger()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let _ = std::fs::remove_file(&fpath);
                                    this.refresh_all_snapshots(cx);
                                })),
                        )
                })),
        )
        // Named Regions & Guardrails when host active
        .when_some(host_pub, |col, hp| {
            let hid_reg_del = hp.id.clone();
            let hid_hk_del = hp.id.clone();
            let hid_zone_del = hp.id.clone();
            col.child(
                div()
                    .p_2p5()
                    .rounded_md()
                    .bg(bg_card())
                    .border_1()
                    .border_color(border_subtle())
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(text_primary())
                            .child(format!("Named Regions ({})", hp.saved_regions.len())),
                    )
                    .child(
                        div()
                            .grid()
                            .grid_cols(5)
                            .gap_1()
                            .child(Input::new(&wb.control_inputs.region_name).xsmall())
                            .child(Input::new(&wb.control_inputs.region_x).xsmall())
                            .child(Input::new(&wb.control_inputs.region_y).xsmall())
                            .child(Input::new(&wb.control_inputs.region_w).xsmall())
                            .child(Input::new(&wb.control_inputs.region_h).xsmall()),
                    )
                    .child(
                        Button::new("ctrl-save-reg")
                            .label("Save Region")
                            .xsmall()
                            .primary()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.add_saved_region(cx);
                            })),
                    )
                    .children(hp.saved_regions.into_iter().enumerate().map(|(ix, r)| {
                        let hid = hid_reg_del.clone();
                        let rname = r.name.clone();
                        div()
                            .p_1p5()
                            .rounded_sm()
                            .bg(bg_elevated())
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(text_primary())
                                    .child(format!("{} ({},{} {}×{})", r.name, r.x, r.y, r.width, r.height)),
                            )
                            .child(
                                Button::new(("del-reg", ix))
                                    .label("×")
                                    .xsmall()
                                    .ghost()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let _ = CONFIG_STORE.delete_host_region(&hid, &rname);
                                        this.refresh_all_snapshots(cx);
                                    })),
                            )
                    })),
            )
            .child(
                div()
                    .p_2p5()
                    .rounded_md()
                    .bg(bg_card())
                    .border_1()
                    .border_color(border_subtle())
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(text_primary())
                            .child("Agent Guardrails"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(div().flex_1().child(Input::new(&wb.control_inputs.blocked_hotkey).xsmall()))
                            .child(
                                Button::new("ctrl-add-hk")
                                    .label("Block Hotkey")
                                    .xsmall()
                                    .primary()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.add_blocked_hotkey(cx);
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_1()
                            .children(hp.guardrails.blocked_hotkeys.iter().enumerate().map(|(ix, hk)| {
                                let hid = hid_hk_del.clone();
                                let hk_val = hk.clone();
                                Button::new(("blk-hk", ix))
                                    .label(format!("{hk} ×"))
                                    .xsmall()
                                    .danger()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(h) = CONFIG_STORE.get_host(&hid) {
                                            let next: Vec<_> = h
                                                .guardrails
                                                .unwrap_or_default()
                                                .blocked_hotkeys
                                                .into_iter()
                                                .filter(|x| x != &hk_val)
                                                .collect();
                                            let _ = CONFIG_STORE.update_host_guardrails(&hid, Some(next), None);
                                            this.refresh_all_snapshots(cx);
                                        }
                                    }))
                            })),
                    )
                    .child(
                        div()
                            .grid()
                            .grid_cols(5)
                            .gap_1()
                            .child(Input::new(&wb.control_inputs.zone_name).xsmall())
                            .child(Input::new(&wb.control_inputs.zone_x).xsmall())
                            .child(Input::new(&wb.control_inputs.zone_y).xsmall())
                            .child(Input::new(&wb.control_inputs.zone_w).xsmall())
                            .child(Input::new(&wb.control_inputs.zone_h).xsmall()),
                    )
                    .child(
                        Button::new("ctrl-add-zone")
                            .label("Protect Zone")
                            .xsmall()
                            .ghost()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.add_protected_zone(cx);
                            })),
                    )
                    .children(hp.guardrails.protected_zones.into_iter().enumerate().map(|(ix, z)| {
                        let hid = hid_zone_del.clone();
                        div()
                            .p_1p5()
                            .rounded_sm()
                            .bg(bg_elevated())
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(status_red())
                                    .child(format!("Zone {} ({},{} {}×{})", z.name, z.x, z.y, z.width, z.height)),
                            )
                            .child(
                                Button::new(("del-zone", ix))
                                    .label("×")
                                    .xsmall()
                                    .ghost()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(h) = CONFIG_STORE.get_host(&hid) {
                                            let next: Vec<_> = h
                                                .guardrails
                                                .unwrap_or_default()
                                                .protected_zones
                                                .into_iter()
                                                .enumerate()
                                                .filter(|(i, _)| *i != ix)
                                                .map(|(_, v)| v)
                                                .collect();
                                            let _ = CONFIG_STORE.update_host_guardrails(&hid, None, Some(next));
                                            this.refresh_all_snapshots(cx);
                                        }
                                    })),
                            )
                    })),
            )
        })
        // MCP Endpoint + Recorded Actions
        .child(
            div()
                .p_2p5()
                .rounded_md()
                .bg(bg_card())
                .border_1()
                .border_color(border_subtle())
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(div().text_xs().font_weight(gpui::FontWeight::SEMIBOLD).text_color(text_primary()).child("MCP Streamable HTTP"))
                        .child(
                            Button::new("ctrl-copy-mcp")
                                .label("Copy URL")
                                .xsmall()
                                .ghost()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Ok(mut cb) = arboard::Clipboard::new() {
                                        let _ = cb.set_text(mcp_url.clone());
                                    }
                                    this.show_toast("Copied MCP URL to clipboard", "info", cx);
                                })),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(accent_cyan())
                        .child(if let Some(ref s) = wb.active_session {
                            format!("http://127.0.0.1:{}/mcp?sessionId={}", wb.server_port, s.id)
                        } else {
                            format!("http://127.0.0.1:{}/mcp", wb.server_port)
                        }),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .pt_1()
                        .child(
                            div()
                                .text_xs()
                                .text_color(text_muted())
                                .child(format!("Recorded Actions ({})", wb.recorded_actions.len())),
                        )
                        .child(
                            Button::new("ctrl-clear-act")
                                .label("Clear")
                                .xsmall()
                                .ghost()
                                .disabled(wb.recorded_actions.is_empty())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(ref s) = this.active_session {
                                        s.clear_recorded_actions();
                                    }
                                    this.refresh_all_snapshots(cx);
                                })),
                        ),
                )
                .children(recent_actions.into_iter().map(|a| {
                    div()
                        .text_xs()
                        .text_color(text_muted())
                        .child(format!("• {}", a.label))
                })),
        )
}
