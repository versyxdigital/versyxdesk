use crate::state::VersyxDeskWorkbench;
use crate::theme;
use versyxdesk_core::desktop::guardrails::normalize_hotkey_signature;
use versyxdesk_core::desktop::keysyms::WINDOWS_SHORTCUTS;
use versyxdesk_core::store::config::CONFIG_STORE;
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
    window: &mut Window,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement {
    let saved_regions = &wb.active_host_regions;
    let guardrails = &wb.active_host_guardrails;
    let has_session = wb.active_session.is_some();
    let is_native_session = wb
        .active_session
        .as_ref()
        .map(|s| s.host.protocol == versyxdesk_core::types::HostProtocol::Native)
        .unwrap_or(false);
    let has_recorded = !wb.recorded_actions.is_empty();

    // Custom blocked hotkeys not covered by the 3 standard presets (now viewable & removable!)
    let preset_norms: Vec<String> = GUARDRAIL_HOTKEY_PRESETS
        .iter()
        .map(|(sig, _)| normalize_hotkey_signature(*sig))
        .collect();
    let custom_blocked_hotkeys: Vec<String> = guardrails
        .blocked_hotkeys
        .iter()
        .filter(|k| {
            let norm = normalize_hotkey_signature(k.as_str());
            !norm.is_empty() && !preset_norms.contains(&norm)
        })
        .cloned()
        .collect();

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
                                    .min_w_0()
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
                                        if this.active_session.is_none() {
                                            this.show_toast(
                                                "Connect to a Windows target first",
                                                "warning",
                                                cx,
                                            );
                                            return;
                                        }
                                        this.send_human_hotkey(keys, cx);
                                    }))
                                    .child(
                                        div()
                                            .w_full()
                                            .text_size(px(theme::TEXT_XS))
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(if has_session {
                                                theme::text_primary()
                                            } else {
                                                theme::text_muted()
                                            })
                                            .child(sc.label),
                                    )
                                    .child(
                                        div()
                                            .w_full()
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
                            .child(theme::styled_textarea(&wb.control_inputs.type_text, 74., window, cx))
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.))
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
                                                    .h(px(28.))
                                                    .px(px(10.))
                                                    .rounded_md()
                                                    .bg(theme::bg_pill())
                                                    .border_1()
                                                    .border_color(theme::border_hairline())
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .text_size(px(theme::TEXT_XS))
                                                    .font_weight(gpui::FontWeight::MEDIUM)
                                                    .text_color(if has_session {
                                                        theme::text_secondary()
                                                    } else {
                                                        theme::text_dim()
                                                    })
                                                    .cursor_pointer()
                                                    .hover(|s| {
                                                        s.bg(theme::bg_pill_hover())
                                                            .border_color(theme::border_strong())
                                                            .text_color(theme::text_primary())
                                                    })
                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                        this.inject_text(true, window, cx);
                                                    }))
                                                    .child("Paste"),
                                            )
                                            .child(
                                                div()
                                                    .id("ctrl-type-btn")
                                                    .h(px(28.))
                                                    .px(px(11.))
                                                    .rounded_md()
                                                    .bg(if has_session {
                                                        theme::btn_elevated_bg()
                                                    } else {
                                                        theme::bg_pill()
                                                    })
                                                    .border_1()
                                                    .border_color(if has_session {
                                                        theme::btn_elevated_border()
                                                    } else {
                                                        theme::border_subtle()
                                                    })
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .text_size(px(theme::TEXT_XS))
                                                    .font_weight(gpui::FontWeight::MEDIUM)
                                                    .text_color(if has_session {
                                                        theme::text_white()
                                                    } else {
                                                        theme::text_dim()
                                                    })
                                                    .cursor_pointer()
                                                    .hover(|s| {
                                                        s.bg(theme::btn_elevated_hover())
                                                            .border_color(theme::btn_elevated_border_hover())
                                                    })
                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                        this.inject_text(false, window, cx);
                                                    }))
                                                    .child("Type Keys"),
                                            ),
                                    ),
                            ),
                    ),
                )
                // ---------------- 3. FILE TRANSFER ----------------
                .child({
                    // Resolve the best known destination folder on the remote PC (confirmed from FileTransferAck when available)
                    let confirmed_remote_dir: Option<String> = wb
                        .transferred_files
                        .iter()
                        .find_map(|f| f.remote_path.as_deref())
                        .and_then(|rp| {
                            rp.rsplit_once('\\')
                                .or_else(|| rp.rsplit_once('/'))
                                .map(|(dir, _)| dir.to_string())
                        });
                    let remote_dest_display = confirmed_remote_dir
                        .unwrap_or_else(|| "Desktop\\VersyxDesk Transfers".to_string());
                    let copy_dest_path = remote_dest_display.clone();

                    div()
                        .w_full()
                        .min_w_0()
                        .on_drop(cx.listener(|this, paths: &gpui::ExternalPaths, _, cx| {
                            this.stage_dropped_files(paths.paths(), cx);
                        }))
                        .drag_over::<gpui::ExternalPaths>(|style, _, _, _| {
                            style.rounded(px(12.)).border_1().border_color(theme::signal_live())
                        })
                        .child(section_card(
                            if is_native_session {
                                "File Transfer (Direct to PC)"
                            } else {
                                "File Transfer (Local Staging)"
                            },
                            Some(
                                div()
                                    .id("ctrl-upload")
                                    .flex_none()
                                    .px(px(8.))
                                    .py(px(4.))
                                    .rounded_md()
                                    .text_size(px(theme::TEXT_XS))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(if has_session {
                                        theme::text_secondary()
                                    } else {
                                        theme::text_dim()
                                    })
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::bg_white_06()).text_color(theme::text_white()))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.pick_and_upload_file(cx);
                                    }))
                                    .child("+ Upload")
                                    .into_any_element(),
                            ),
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(6.))
                                .when(has_session, |col| {
                                    col.child(
                                        div()
                                            .px(px(8.))
                                            .py(px(6.))
                                            .rounded_md()
                                            .bg(theme::bg_elevated())
                                            .border_1()
                                            .border_color(theme::border_subtle())
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .flex()
                                                    .flex_col()
                                                    .gap(px(2.))
                                                    .child(
                                                        div()
                                                            .text_size(px(theme::TEXT_2XS))
                                                            .text_color(theme::text_dim())
                                                            .child(if is_native_session {
                                                                "Saves directly on remote PC:"
                                                            } else {
                                                                "Staged locally for AI / MCP tools:"
                                                            }),
                                                    )
                                                    .child(
                                                        div()
                                                            .truncate()
                                                            .font_family(theme::MONO_FONT)
                                                            .text_size(px(theme::TEXT_2XS))
                                                            .text_color(if is_native_session {
                                                                theme::signal_live_text()
                                                            } else {
                                                                theme::text_secondary()
                                                            })
                                                            .child(if is_native_session {
                                                                remote_dest_display.clone()
                                                            } else {
                                                                "%LOCALAPPDATA%\\VersyxDesk\\transfers".to_string()
                                                            }),
                                                    ),
                                            )
                                            .when(is_native_session, |row| {
                                                row.child(
                                                    div()
                                                        .id("ctrl-copy-remote-dir")
                                                        .flex_none()
                                                        .p(px(4.))
                                                        .rounded_sm()
                                                        .cursor_pointer()
                                                        .hover(|s| s.bg(theme::bg_white_06()))
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            cx.write_to_clipboard(
                                                                gpui::ClipboardItem::new_string(
                                                                    copy_dest_path.clone(),
                                                                ),
                                                            );
                                                            this.show_toast(
                                                                format!("Copied host path: {copy_dest_path}"),
                                                                "info",
                                                                cx,
                                                            );
                                                        }))
                                                        .child(
                                                            Icon::new(IconName::Copy)
                                                                .size(px(12.))
                                                                .text_color(theme::text_muted()),
                                                        ),
                                                )
                                            }),
                                    )
                                })
                                .when(wb.transferred_files.is_empty(), |col| {
                                    col.child(
                                        div()
                                            .text_size(px(theme::TEXT_XS))
                                            .text_color(theme::text_dim())
                                            .child(if has_session {
                                                "Drop files here or onto the desktop, or click + Upload (max 25 MB)."
                                            } else {
                                                "Connect to a session to transfer or stage files."
                                            }),
                                    )
                                })
                                .children(wb.transferred_files.iter().enumerate().map(|(ix, f)| {
                                    let fname = f.name.clone();
                                    let remote_path_opt = f.remote_path.clone();
                                    let copy_file_path = remote_path_opt.clone().unwrap_or_else(|| {
                                        format!("{}\\{}", remote_dest_display, f.name)
                                    });
                                    div()
                                        .px(px(8.))
                                        .py(px(6.))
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
                                                .flex_1()
                                                .flex()
                                                .items_center()
                                                .gap_2()
                                                .min_w_0()
                                                .child(
                                                    Icon::new(if is_native_session && remote_path_opt.is_some() {
                                                        IconName::CircleCheck
                                                    } else {
                                                        IconName::File
                                                    })
                                                    .size(px(12.))
                                                    .flex_none()
                                                    .text_color(if is_native_session && remote_path_opt.is_some() {
                                                        theme::signal_live_text()
                                                    } else {
                                                        theme::text_muted()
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
                                                                .truncate()
                                                                .font_family(theme::MONO_FONT)
                                                                .text_size(px(theme::TEXT_XS))
                                                                .text_color(theme::text_primary())
                                                                .child(f.name.clone()),
                                                        )
                                                        .when(is_native_session, |col| {
                                                            col.child(
                                                                div()
                                                                    .truncate()
                                                                    .text_size(px(theme::TEXT_2XS))
                                                                    .text_color(if remote_path_opt.is_some() {
                                                                        theme::signal_live_text()
                                                                    } else {
                                                                        theme::text_dim()
                                                                    })
                                                                    .child(match remote_path_opt.as_deref() {
                                                                        Some(rp) => format!("Delivered -> {rp}"),
                                                                        None => "In Desktop\\VersyxDesk Transfers".to_string(),
                                                                    }),
                                                            )
                                                        }),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex_none()
                                                .flex()
                                                .items_center()
                                                .gap(px(4.))
                                                .child(
                                                    div()
                                                        .font_family(theme::MONO_FONT)
                                                        .text_size(px(theme::TEXT_2XS))
                                                        .text_color(theme::text_dim())
                                                        .child(format!("{} KB", f.size.div_ceil(1024))),
                                                )
                                                .when(is_native_session, |row| {
                                                    row.child(
                                                        div()
                                                            .id(("file-copy", ix))
                                                            .p(px(3.))
                                                            .rounded_sm()
                                                            .cursor_pointer()
                                                            .hover(|s| s.bg(theme::bg_white_06()))
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                cx.write_to_clipboard(
                                                                    gpui::ClipboardItem::new_string(
                                                                        copy_file_path.clone(),
                                                                    ),
                                                                );
                                                                this.show_toast(
                                                                    "Copied remote file path",
                                                                    "info",
                                                                    cx,
                                                                );
                                                            }))
                                                            .child(
                                                                Icon::new(IconName::Copy)
                                                                    .size(px(11.))
                                                                    .text_color(theme::text_muted()),
                                                            ),
                                                    )
                                                })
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
                        ))
                })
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
                                    .items_end()
                                    .gap(px(5.))
                                    .child(coord_input("X", &wb.control_inputs.region_x))
                                    .child(coord_input("Y", &wb.control_inputs.region_y))
                                    .child(coord_input("W", &wb.control_inputs.region_w))
                                    .child(coord_input("H", &wb.control_inputs.region_h))
                                    .child(
                                        div()
                                            .id("ctrl-add-region")
                                            .flex_none()
                                            .h(px(32.))
                                            .px(px(11.))
                                            .rounded_md()
                                            .bg(theme::btn_elevated_bg())
                                            .border_1()
                                            .border_color(theme::btn_elevated_border())
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_size(px(theme::TEXT_XS))
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(if has_session {
                                                theme::text_white()
                                            } else {
                                                theme::text_dim()
                                            })
                                            .cursor_pointer()
                                            .hover(|s| {
                                                s.bg(theme::btn_elevated_hover())
                                                    .border_color(theme::btn_elevated_border_hover())
                                            })
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.add_saved_region(window, cx);
                                            }))
                                            .child("Save"),
                                    ),
                            )
                            .children(saved_regions.iter().enumerate().map(|(ix, reg)| {
                                let rname = reg.name.clone();
                                let rname_del = reg.name.clone();
                                let copy_tag = format!("reg:{ix}");
                                let is_copied = wb.is_copied(&copy_tag);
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
                                            .flex_1()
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
                                                    .truncate()
                                                    .font_family(theme::MONO_FONT)
                                                    .text_size(px(theme::TEXT_2XS))
                                                    .text_color(theme::text_dim())
                                                    .child(coords),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex_none()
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
                                                        this.copy_to_local(&copy_tag, &rname, cx);
                                                    }))
                                                    .child(
                                                        Icon::new(if is_copied {
                                                            IconName::Check
                                                        } else {
                                                            IconName::Copy
                                                        })
                                                        .size(px(11.))
                                                        .text_color(if is_copied {
                                                            theme::signal_live_text()
                                                        } else {
                                                            theme::text_muted()
                                                        }),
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
                                                theme::amber_300()
                                            } else {
                                                theme::text_muted()
                                            })
                                            .cursor_pointer()
                                            .hover(|s| {
                                                if active {
                                                    s.bg(gpui::rgba(0xf59e0b33))
                                                } else {
                                                    s.bg(theme::bg_card_hover())
                                                        .border_color(theme::border_strong())
                                                }
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.toggle_blocked_hotkey(sig, cx);
                                            }))
                                            .child(if active {
                                                format!("✓ {label}")
                                            } else {
                                                label.to_string()
                                            })
                                    },
                                ))
                                // Render custom user-added blocked hotkeys so they can be viewed & removed!
                                .children(custom_blocked_hotkeys.into_iter().enumerate().map(
                                    |(ix, hk)| {
                                        let hk_remove = hk.clone();
                                        div()
                                            .id(("gr-custom-hk", ix))
                                            .px(px(8.))
                                            .py(px(4.))
                                            .rounded_md()
                                            .bg(theme::amber_bg())
                                            .border_1()
                                            .border_color(theme::amber_border())
                                            .flex()
                                            .items_center()
                                            .gap(px(5.))
                                            .font_family(theme::MONO_FONT)
                                            .text_size(px(theme::TEXT_XS))
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(theme::amber_300())
                                            .cursor_pointer()
                                            .hover(|s| s.bg(gpui::rgba(0xf59e0b33)))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.toggle_blocked_hotkey(&hk_remove, cx);
                                            }))
                                            .child(hk)
                                            .child(
                                                Icon::new(IconName::Close)
                                                    .size(px(10.))
                                                    .text_color(theme::amber_300()),
                                            )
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
                                        .min_w_0()
                                        .child(theme::styled_input(&wb.control_inputs.blocked_hotkey)),
                                )
                                .child(
                                    div()
                                        .id("gr-add-hk")
                                        .flex_none()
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
                                        .text_color(theme::amber_300())
                                        .cursor_pointer()
                                        .hover(|s| s.bg(gpui::rgba(0xf59e0b36)))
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
                                        .items_end()
                                        .gap(px(5.))
                                        .child(coord_input("X", &wb.control_inputs.zone_x))
                                        .child(coord_input("Y", &wb.control_inputs.zone_y))
                                        .child(coord_input("W", &wb.control_inputs.zone_w))
                                        .child(coord_input("H", &wb.control_inputs.zone_h))
                                        .child(
                                            div()
                                                .id("gr-add-zone")
                                                .flex_none()
                                                .h(px(32.))
                                                .px(px(11.))
                                                .rounded_md()
                                                .bg(theme::amber_bg())
                                                .border_1()
                                                .border_color(theme::amber_border())
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .text_size(px(theme::TEXT_XS))
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(theme::amber_300())
                                                .cursor_pointer()
                                                .hover(|s| s.bg(gpui::rgba(0xf59e0b36)))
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
                                            .py(px(5.))
                                            .rounded_md()
                                            .bg(theme::bg_input())
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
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
                                                    .flex_none()
                                                    .p(px(3.))
                                                    .rounded_sm()
                                                    .cursor_pointer()
                                                    .hover(|s| s.bg(theme::rose_bg()))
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
                                .flex_none()
                                .flex()
                                .items_center()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .id("ctrl-replay")
                                        .px(px(8.))
                                        .py(px(4.))
                                        .rounded_md()
                                        .text_size(px(theme::TEXT_XS))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(if has_session && has_recorded && !wb.replaying_actions {
                                            theme::text_secondary()
                                        } else {
                                            theme::text_dim()
                                        })
                                        .when(has_session && has_recorded && !wb.replaying_actions, |b| {
                                            b.cursor_pointer().hover(|s| {
                                                s.bg(theme::bg_white_06()).text_color(theme::text_white())
                                            })
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.replay_recorded_actions(cx);
                                        }))
                                        .child(if wb.replaying_actions {
                                            "Replaying…"
                                        } else {
                                            "▶ Replay"
                                        }),
                                )
                                .child(
                                    div()
                                        .id("ctrl-rec-clear")
                                        .px(px(8.))
                                        .py(px(4.))
                                        .rounded_md()
                                        .text_size(px(theme::TEXT_XS))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(if has_recorded {
                                            theme::text_muted()
                                        } else {
                                            theme::text_dim()
                                        })
                                        .when(has_recorded, |b| {
                                            b.cursor_pointer().hover(|s| {
                                                s.bg(theme::bg_white_06()).text_color(theme::text_white())
                                            })
                                        })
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
                                    .min_w_0()
                                    .truncate()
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

fn coord_input(
    label: &'static str,
    state: &gpui::Entity<gpui_component::input::InputState>,
) -> impl IntoElement {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(3.))
        .child(
            div()
                .font_family(theme::MONO_FONT)
                .text_size(px(theme::TEXT_2XS))
                .text_color(theme::text_dim())
                .child(label),
        )
        .child(theme::styled_compact_input(state))
}

fn section_card(
    title: &'static str,
    header_right: Option<gpui::AnyElement>,
    body: impl IntoElement,
) -> impl IntoElement {
    div()
        .w_full()
        .min_w_0()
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
                        .min_w_0()
                        .truncate()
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
                .flex_1()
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
                .text_size(px(theme::TEXT_XS))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(if copied {
                    theme::signal_live_text()
                } else {
                    theme::text_muted()
                })
                .cursor_pointer()
                .hover(|s| s.bg(theme::bg_white_06()).text_color(theme::text_white()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.copy_to_local(tag, &val_copy, cx);
                }))
                .child(if copied { "Copied" } else { "Copy" }),
        )
}
