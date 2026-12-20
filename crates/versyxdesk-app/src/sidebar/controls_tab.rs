use crate::assets::VersyxIcon;
use crate::state::VersyxDeskWorkbench;
use crate::theme;
use versyxdesk_core::desktop::guardrails::normalize_hotkey_signature;
use versyxdesk_core::desktop::keysyms::WINDOWS_SHORTCUTS;
use versyxdesk_core::store::config::CONFIG_STORE;
use versyxdesk_core::types::{HostProtocol, SessionInfo};
use versyxdesk_core::updater::SemVer;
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

const REMOTE_HOST_UPDATE_GUIDANCE: &str =
    "Open VersyxDesk Host on the remote PC to update, or run VersyxDesk-Host.exe --update-service";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteHostUpdateNotice {
    pub title: String,
    pub host_badge: String,
    pub target_version: String,
    pub summary: String,
    pub legacy_host: bool,
}

/// Evaluates whether the active remote Native host is behind the current client or latest known
/// stable GitHub release. Returns `None` for non-Native sessions, disconnected sessions, up-to-date
/// or newer hosts, or unparseable non-empty host version strings.
pub fn remote_host_update_notice(
    protocol: HostProtocol,
    connected: bool,
    host_version: Option<&str>,
    client_version: &str,
    known_latest_version: Option<&str>,
) -> Option<RemoteHostUpdateNotice> {
    if protocol != HostProtocol::Native || !connected {
        return None;
    }

    let mut target_ver = SemVer::parse(client_version)?;
    if let Some(latest_ver) = known_latest_version
        .and_then(SemVer::parse)
        .filter(|v| !v.is_prerelease())
        && latest_ver > target_ver
    {
        target_ver = latest_ver;
    }

    let host_version_intro = SemVer {
        major: 0,
        minor: 1,
        patch: 5,
        pre: Vec::new(),
    };
    let target_label = format!("v{target_ver}");
    match host_version.map(str::trim).filter(|s| !s.is_empty()) {
        None => {
            // `hostVersion` was introduced in v0.1.5. If target is still < 0.1.5, a missing
            // `hostVersion` is indistinguishable from a current host, so avoid a false-positive
            // self-referential "Legacy host -> v0.1.4" notice.
            if target_ver < host_version_intro {
                return None;
            }
            Some(RemoteHostUpdateNotice {
                title: "Remote host update available".to_string(),
                host_badge: "< v0.1.5".to_string(),
                target_version: target_label.clone(),
                summary: format!("Host < v0.1.5 -> {target_label}"),
                legacy_host: true,
            })
        }
        Some(raw_host_ver) => {
            let host_ver = SemVer::parse(raw_host_ver)?;
            if host_ver < target_ver {
                let host_label = format!("v{host_ver}");
                Some(RemoteHostUpdateNotice {
                    title: "Remote host update available".to_string(),
                    host_badge: host_label.clone(),
                    target_version: target_label.clone(),
                    summary: format!("Host {host_label} -> {target_label}"),
                    legacy_host: false,
                })
            } else {
                None
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiAutomationUiTone {
    Live,
    Amber,
    Neutral,
    Muted,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiAutomationStatus {
    pub tone: UiAutomationUiTone,
    pub badge: &'static str,
    pub detail: &'static str,
}

/// Summarizes live Windows UI Automation + local offline Windows OCR capability for the active
/// session so operators can immediately see whether native UIA, host-blocked OCR fallback, or
/// protocol-level OCR fallback is active.
pub fn ui_automation_status(session: Option<&SessionInfo>) -> UiAutomationStatus {
    let Some(info) = session else {
        return UiAutomationStatus {
            tone: UiAutomationUiTone::Muted,
            badge: "Idle",
            detail: "Connect to a Windows host or Sandbox to inspect UI controls.",
        };
    };
    match info.protocol {
        HostProtocol::Sandbox => UiAutomationStatus {
            tone: UiAutomationUiTone::Live,
            badge: "Sandbox UIA",
            detail: "Windows 11 Sandbox widget tree + local Windows OCR active.",
        },
        HostProtocol::Native => {
            if !info.connected {
                UiAutomationStatus {
                    tone: UiAutomationUiTone::Muted,
                    badge: "Disconnected",
                    detail: "Reconnect to inspect live Windows UI Automation controls.",
                }
            } else if info.ui_automation_supported && info.ui_automation_allowed {
                UiAutomationStatus {
                    tone: UiAutomationUiTone::Live,
                    badge: "Native UIA",
                    detail: "Win32 UI Automation active (+ automatic local Windows OCR fallback).",
                }
            } else if info.ui_automation_supported {
                UiAutomationStatus {
                    tone: UiAutomationUiTone::Amber,
                    badge: "Blocked on Host",
                    detail: "Enable \"UI inspection\" in VersyxDesk Host; local Windows OCR fallback stays active.",
                }
            } else {
                UiAutomationStatus {
                    tone: UiAutomationUiTone::Amber,
                    badge: "OCR Fallback",
                    detail: "Upgrade VersyxDesk Host to v0.1.9+ for native Win32 UIA (local OCR active).",
                }
            }
        }
        HostProtocol::Rdp | HostProtocol::Vnc => {
            if !info.connected {
                UiAutomationStatus {
                    tone: UiAutomationUiTone::Muted,
                    badge: "Disconnected",
                    detail: "Reconnect to run local offline Windows OCR on this desktop.",
                }
            } else {
                UiAutomationStatus {
                    tone: UiAutomationUiTone::Neutral,
                    badge: "Local OCR",
                    detail: "Native UIA requires Versyx Native Host; local offline Windows OCR active.",
                }
            }
        }
    }
}

pub fn render_controls_tab(
    wb: &VersyxDeskWorkbench,
    active_info: Option<&SessionInfo>,
    window: &mut Window,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement {
    let saved_regions = &wb.active_host_regions;
    let guardrails = &wb.active_host_guardrails;
    let has_session = wb.active_session.is_some();
    let is_native_session = wb
        .active_session
        .as_ref()
        .map(|s| s.host.protocol == HostProtocol::Native)
        .unwrap_or(false);
    let uia_status = ui_automation_status(active_info);
    let host_update_notice = active_info.and_then(|info| {
        remote_host_update_notice(
            info.protocol,
            info.connected,
            info.host_version.as_deref(),
            versyxdesk_core::core_version(),
            wb.update_state.known_latest_version(),
        )
    });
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
                // ---------------- 0. STALE REMOTE HOST NOTICE ----------------
                .when_some(host_update_notice, |col, notice| {
                    col.child(render_remote_host_update_card(notice))
                })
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
                                    .py(px(6.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(theme::bg_input())
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::bg_card_hover()))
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
                                                    .h(px(26.))
                                                    .px(px(9.))
                                                    .rounded(px(theme::RADIUS_SM))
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
                                                        s.bg(theme::bg_hover())
                                                            .text_color(theme::text_white())
                                                    })
                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                        this.inject_text(true, window, cx);
                                                    }))
                                                    .child("Paste"),
                                            )
                                            .child(
                                                div()
                                                    .id("ctrl-type-btn")
                                                    .h(px(26.))
                                                    .px(px(10.))
                                                    .rounded(px(theme::RADIUS_SM))
                                                    .bg(if has_session {
                                                        theme::btn_elevated_bg()
                                                    } else {
                                                        theme::bg_pill()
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
                                                    .hover(|s| s.bg(theme::btn_elevated_hover()))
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
                            style.rounded(px(theme::RADIUS_MD)).border_1().border_color(theme::signal_live())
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
                                    .px(px(7.))
                                    .py(px(3.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .text_size(px(theme::TEXT_XS))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(if has_session {
                                        theme::text_secondary()
                                    } else {
                                        theme::text_dim()
                                    })
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_white()))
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
                                            .rounded(px(theme::RADIUS_SM))
                                            .bg(theme::bg_input())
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
                                                "Drop files here or on the desktop, or click + Upload (25 MB max)."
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
                                        .rounded(px(theme::RADIUS_SM))
                                        .bg(theme::bg_input())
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
                                            .h(px(30.))
                                            .px(px(10.))
                                            .rounded(px(theme::RADIUS_SM))
                                            .bg(theme::btn_elevated_bg())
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
                                            .hover(|s| s.bg(theme::btn_elevated_hover()))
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
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(theme::bg_input())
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
                        .rounded(px(theme::RADIUS_MD))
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
                                            .rounded(px(theme::RADIUS_SM))
                                            .bg(if active {
                                                theme::amber_bg()
                                            } else {
                                                theme::bg_input()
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
                                                        .text_color(theme::text_primary())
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
                                            .rounded(px(theme::RADIUS_SM))
                                            .bg(theme::amber_bg())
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
                                        .h(px(32.))
                                        .px(px(11.))
                                        .rounded(px(theme::RADIUS_SM))
                                        .bg(theme::amber_bg())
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
                                                .h(px(30.))
                                                .px(px(10.))
                                                .rounded(px(theme::RADIUS_SM))
                                                .bg(theme::amber_bg())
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
                                            .rounded(px(theme::RADIUS_SM))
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
                            .w_full()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(render_ui_automation_status_row(&uia_status))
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
                                        .px(px(7.))
                                        .py(px(3.))
                                        .rounded(px(theme::RADIUS_SM))
                                        .text_size(px(theme::TEXT_XS))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(if has_session && has_recorded && !wb.replaying_actions {
                                            theme::text_secondary()
                                        } else {
                                            theme::text_dim()
                                        })
                                        .when(has_session && has_recorded && !wb.replaying_actions, |b| {
                                            b.cursor_pointer().hover(|s| {
                                                s.bg(theme::bg_hover()).text_color(theme::text_white())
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
                                        .px(px(7.))
                                        .py(px(3.))
                                        .rounded(px(theme::RADIUS_SM))
                                        .text_size(px(theme::TEXT_XS))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(if has_recorded {
                                            theme::text_muted()
                                        } else {
                                            theme::text_dim()
                                        })
                                        .when(has_recorded, |b| {
                                            b.cursor_pointer().hover(|s| {
                                                s.bg(theme::bg_hover()).text_color(theme::text_white())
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
                                    .rounded(px(theme::RADIUS_SM))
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
        .rounded(px(theme::RADIUS_MD))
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
        .rounded(px(theme::RADIUS_SM))
        .bg(theme::bg_input())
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
                .px(px(7.))
                .py(px(3.))
                .rounded(px(theme::RADIUS_SM))
                .text_size(px(theme::TEXT_XS))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(if copied {
                    theme::signal_live_text()
                } else {
                    theme::text_muted()
                })
                .cursor_pointer()
                .hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_white()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.copy_to_local(tag, &val_copy, cx);
                }))
                .child(if copied { "Copied" } else { "Copy" }),
        )
}

fn render_ui_automation_status_row(status: &UiAutomationStatus) -> impl IntoElement {
    let (badge_bg, badge_border, badge_text, icon_col) = match status.tone {
        UiAutomationUiTone::Live => (
            theme::signal_live_bg(),
            theme::signal_live_border(),
            theme::signal_live_text(),
            theme::signal_live_text(),
        ),
        UiAutomationUiTone::Amber => (
            theme::amber_bg(),
            theme::amber_border(),
            theme::amber_200(),
            theme::amber_400(),
        ),
        UiAutomationUiTone::Neutral => (
            theme::bg_elevated(),
            theme::border_hairline(),
            theme::text_primary(),
            theme::text_secondary(),
        ),
        UiAutomationUiTone::Muted => (
            theme::bg_elevated(),
            theme::border_subtle(),
            theme::text_muted(),
            theme::text_dim(),
        ),
    };
    div()
        .w_full()
        .min_w_0()
        .px(px(9.))
        .py(px(7.))
        .rounded(px(theme::RADIUS_SM))
        .bg(theme::bg_input())
        .border_1()
        .border_color(theme::border_subtle())
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .child(
                            Icon::new(VersyxIcon::ScanSearch)
                                .size(px(12.))
                                .flex_none()
                                .text_color(icon_col),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text_primary())
                                .child("UI Inspection (UIA + OCR)"),
                        ),
                )
                .child(
                    div()
                        .flex_none()
                        .whitespace_nowrap()
                        .px(px(6.))
                        .py(px(1.5))
                        .rounded(px(theme::RADIUS_XS))
                        .bg(badge_bg)
                        .border_1()
                        .border_color(badge_border)
                        .font_family(theme::MONO_FONT)
                        .text_size(px(theme::TEXT_2XS))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(badge_text)
                        .child(status.badge),
                ),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .text_size(px(theme::TEXT_2XS))
                .text_color(if status.tone == UiAutomationUiTone::Amber {
                    theme::text_secondary()
                } else {
                    theme::text_dim()
                })
                .child(status.detail),
        )
}

fn render_remote_host_update_card(notice: RemoteHostUpdateNotice) -> impl IntoElement {
    div()
        .w_full()
        .min_w_0()
        .rounded(px(theme::RADIUS_MD))
        .bg(theme::amber_bg())
        .border_1()
        .border_color(theme::amber_border())
        .p(px(10.))
        .flex()
        .flex_col()
        .gap(px(5.))
        .child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            Icon::new(IconName::TriangleAlert)
                                .size(px(13.))
                                .flex_none()
                                .text_color(theme::amber_400()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(theme::TEXT_SM))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::amber_200())
                                .child(notice.title),
                        ),
                )
                .child(
                    div()
                        .flex_none()
                        .px(px(6.))
                        .py(px(1.5))
                        .rounded(px(theme::RADIUS_XS))
                        .bg(theme::bg_input())
                        .border_1()
                        .border_color(theme::amber_border())
                        .font_family(theme::MONO_FONT)
                        .text_size(px(theme::TEXT_2XS))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(theme::amber_200())
                        .child(notice.host_badge),
                ),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .truncate()
                .font_family(theme::MONO_FONT)
                .text_size(px(theme::TEXT_XS))
                .text_color(theme::amber_400())
                .child(notice.summary),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .text_size(px(theme::TEXT_XS))
                .text_color(theme::text_secondary())
                .child(REMOTE_HOST_UPDATE_GUIDANCE),
        )
}

#[cfg(test)]
mod tests {
    use super::{
        RemoteHostUpdateNotice, UiAutomationUiTone, remote_host_update_notice, ui_automation_status,
    };
    use crate::state::UpdateUiState;
    use std::path::PathBuf;
    use versyxdesk_core::types::{
        ControlMode, HostProtocol, McpApprovalMode, MonitorPreset, SessionInfo,
    };
    use versyxdesk_core::updater::{
        DownloadProgress, DownloadStage, StagedUpdate, UpdateReleaseInfo,
    };

    fn sample_release(version: &str) -> UpdateReleaseInfo {
        UpdateReleaseInfo {
            version: version.to_string(),
            tag_name: format!("v{version}"),
            name: format!("VersyxDesk v{version}"),
            body: String::new(),
            html_url: "https://github.com/versyxdigital/versyxdesk/releases".to_string(),
            published_at: None,
            asset_name: "VersyxDesk.exe".to_string(),
            asset_size: 1024,
            asset_download_url: "https://example.invalid/VersyxDesk.exe".to_string(),
            checksums_download_url: "https://example.invalid/SHA256SUMS.txt".to_string(),
        }
    }

    #[test]
    fn ui_automation_status_covers_all_protocol_and_host_permission_states() {
        let make_info = |protocol: HostProtocol,
                         connected: bool,
                         supported: bool,
                         allowed: bool| SessionInfo {
            id: "sess-1".into(),
            host_id: "host-1".into(),
            host_name: "DemoPC".into(),
            host_version: Some("0.1.9".into()),
            protocol,
            width: 1920,
            height: 1080,
            connected,
            browser_attached: false,
            headless_ready: true,
            control_mode: ControlMode::Human,
            mcp_approval_mode: McpApprovalMode::Auto,
            monitor_preset: MonitorPreset::Primary,
            created_at: String::new(),
            last_activity_at: String::new(),
            clipboard_text: String::new(),
            recorded_action_count: 0,
            timeline_count: 0,
            remote_monitors: Vec::new(),
            active_monitor_index: 0,
            audio_supported: false,
            audio_allowed: false,
            audio_active: false,
            audio_streaming: false,
            audio_status_message: None,
            clipboard_image_supported: false,
            clipboard_image: None,
            telemetry_supported: false,
            telemetry: None,
            ui_automation_supported: supported,
            ui_automation_allowed: allowed,
            reconnect: None,
        };

        let idle = ui_automation_status(None);
        assert_eq!(idle.tone, UiAutomationUiTone::Muted);
        assert_eq!(idle.badge, "Idle");

        let sb = ui_automation_status(Some(&make_info(HostProtocol::Sandbox, true, true, true)));
        assert_eq!(sb.tone, UiAutomationUiTone::Live);
        assert_eq!(sb.badge, "Sandbox UIA");

        let disc = ui_automation_status(Some(&make_info(HostProtocol::Native, false, false, false)));
        assert_eq!(disc.tone, UiAutomationUiTone::Muted);
        assert_eq!(disc.badge, "Disconnected");

        let native_live =
            ui_automation_status(Some(&make_info(HostProtocol::Native, true, true, true)));
        assert_eq!(native_live.tone, UiAutomationUiTone::Live);
        assert_eq!(native_live.badge, "Native UIA");

        let blocked =
            ui_automation_status(Some(&make_info(HostProtocol::Native, true, true, false)));
        assert_eq!(blocked.tone, UiAutomationUiTone::Amber);
        assert_eq!(blocked.badge, "Blocked on Host");

        let legacy =
            ui_automation_status(Some(&make_info(HostProtocol::Native, true, false, false)));
        assert_eq!(legacy.tone, UiAutomationUiTone::Amber);
        assert_eq!(legacy.badge, "OCR Fallback");

        for proto in [HostProtocol::Rdp, HostProtocol::Vnc] {
            let ocr = ui_automation_status(Some(&make_info(proto, true, false, false)));
            assert_eq!(ocr.tone, UiAutomationUiTone::Neutral);
            assert_eq!(ocr.badge, "Local OCR");

            let disc_proto = ui_automation_status(Some(&make_info(proto, false, false, false)));
            assert_eq!(disc_proto.tone, UiAutomationUiTone::Muted);
            assert_eq!(disc_proto.badge, "Disconnected");
        }
    }

    #[test]
    fn non_native_protocols_return_none() {
        for proto in [HostProtocol::Rdp, HostProtocol::Vnc, HostProtocol::Sandbox] {
            assert_eq!(
                remote_host_update_notice(proto, true, None, "0.1.5", Some("0.1.6")),
                None
            );
            assert_eq!(
                remote_host_update_notice(proto, true, Some("0.1.4"), "0.1.5", None),
                None
            );
        }
    }

    #[test]
    fn disconnected_native_returns_none() {
        assert_eq!(
            remote_host_update_notice(HostProtocol::Native, false, None, "0.1.5", Some("0.1.6")),
            None
        );
        assert_eq!(
            remote_host_update_notice(HostProtocol::Native, false, Some("0.1.4"), "0.1.5", None),
            None
        );
    }

    #[test]
    fn legacy_missing_host_version_returns_notice() {
        let notice = remote_host_update_notice(HostProtocol::Native, true, None, "0.1.5", None)
            .expect("legacy pre-0.1.5 host should trigger notice");
        assert_eq!(
            notice,
            RemoteHostUpdateNotice {
                title: "Remote host update available".to_string(),
                host_badge: "< v0.1.5".to_string(),
                target_version: "v0.1.5".to_string(),
                summary: "Host < v0.1.5 -> v0.1.5".to_string(),
                legacy_host: true,
            }
        );

        let with_release = remote_host_update_notice(
            HostProtocol::Native,
            true,
            Some("   "),
            "0.1.5",
            Some("0.1.6"),
        )
        .expect("blank host version should behave like legacy host");
        assert_eq!(with_release.target_version, "v0.1.6");
        assert_eq!(with_release.summary, "Host < v0.1.5 -> v0.1.6");
        assert!(with_release.legacy_host);

        // Pre-0.1.5 target (e.g. develop v0.1.4 with no newer known release) suppresses the notice
        // instead of emitting a misleading self-referential "Legacy host -> v0.1.4" alert.
        assert_eq!(
            remote_host_update_notice(HostProtocol::Native, true, None, "0.1.4", None),
            None
        );

        // If a >=0.1.5 stable release is known on a 0.1.4 client, "< v0.1.5" is accurate again
        let pre_intro_with_release =
            remote_host_update_notice(HostProtocol::Native, true, None, "0.1.4", Some("0.1.5"))
                .expect("legacy host with 0.1.5 target should show < v0.1.5 badge");
        assert_eq!(pre_intro_with_release.host_badge, "< v0.1.5");
        assert_eq!(pre_intro_with_release.summary, "Host < v0.1.5 -> v0.1.5");
    }

    #[test]
    fn older_host_vs_client_returns_notice() {
        let notice =
            remote_host_update_notice(HostProtocol::Native, true, Some("0.1.4"), "0.1.5", None)
                .expect("older host should trigger notice");
        assert_eq!(
            notice,
            RemoteHostUpdateNotice {
                title: "Remote host update available".to_string(),
                host_badge: "v0.1.4".to_string(),
                target_version: "v0.1.5".to_string(),
                summary: "Host v0.1.4 -> v0.1.5".to_string(),
                legacy_host: false,
            }
        );

        let v_prefixed =
            remote_host_update_notice(HostProtocol::Native, true, Some("v0.1.4"), "0.1.5", None)
                .expect("leading v prefix should normalize cleanly");
        assert_eq!(v_prefixed.host_badge, "v0.1.4");
        assert_eq!(v_prefixed.summary, "Host v0.1.4 -> v0.1.5");
    }

    #[test]
    fn host_matching_client_but_behind_github_release_returns_notice() {
        let notice = remote_host_update_notice(
            HostProtocol::Native,
            true,
            Some("0.1.5"),
            "0.1.5",
            Some("0.1.6"),
        )
        .expect("host behind latest stable GitHub release should trigger notice");
        assert_eq!(notice.host_badge, "v0.1.5");
        assert_eq!(notice.target_version, "v0.1.6");
        assert_eq!(notice.summary, "Host v0.1.5 -> v0.1.6");
        assert!(!notice.legacy_host);
    }

    #[test]
    fn up_to_date_and_newer_hosts_return_none() {
        assert_eq!(
            remote_host_update_notice(HostProtocol::Native, true, Some("0.1.5"), "0.1.5", None),
            None
        );
        assert_eq!(
            remote_host_update_notice(
                HostProtocol::Native,
                true,
                Some("0.1.5"),
                "0.1.5",
                Some("0.1.5")
            ),
            None
        );
        assert_eq!(
            remote_host_update_notice(HostProtocol::Native, true, Some("0.2.0"), "0.1.5", None),
            None
        );
        assert_eq!(
            remote_host_update_notice(
                HostProtocol::Native,
                true,
                Some("0.2.0"),
                "0.1.5",
                Some("0.1.6")
            ),
            None
        );
    }

    #[test]
    fn prerelease_latest_and_unparseable_host_versions_are_ignored() {
        assert_eq!(
            remote_host_update_notice(
                HostProtocol::Native,
                true,
                Some("0.1.5"),
                "0.1.5",
                Some("0.2.0-rc.1")
            ),
            None
        );

        let notice = remote_host_update_notice(
            HostProtocol::Native,
            true,
            Some("0.1.4"),
            "0.1.5",
            Some("0.2.0-beta.1"),
        )
        .expect("host behind client still targets client version, ignoring prerelease");
        assert_eq!(notice.target_version, "v0.1.5");
        assert_eq!(notice.summary, "Host v0.1.4 -> v0.1.5");

        assert_eq!(
            remote_host_update_notice(
                HostProtocol::Native,
                true,
                Some("dev-custom-build"),
                "0.1.5",
                Some("0.1.6")
            ),
            None
        );
    }

    #[test]
    fn update_ui_state_known_latest_version_tracks_active_release_states() {
        let rel = sample_release("0.1.6");
        assert_eq!(UpdateUiState::Idle.known_latest_version(), None);
        assert_eq!(UpdateUiState::Checking.known_latest_version(), None);
        assert_eq!(
            UpdateUiState::UpToDate {
                latest_version: Some("0.1.5".to_string())
            }
            .known_latest_version(),
            None
        );
        assert_eq!(
            UpdateUiState::Error {
                message: "network".to_string(),
                release: Some(rel.clone()),
            }
            .known_latest_version(),
            None
        );

        assert_eq!(
            UpdateUiState::Available {
                release: rel.clone()
            }
            .known_latest_version(),
            Some("0.1.6")
        );
        assert_eq!(
            UpdateUiState::Downloading {
                release: rel.clone(),
                progress: DownloadProgress {
                    downloaded_bytes: 0,
                    total_bytes: Some(1024),
                    stage: DownloadStage::DownloadingBinary,
                },
                save_only: false,
            }
            .known_latest_version(),
            Some("0.1.6")
        );
        assert_eq!(
            UpdateUiState::ReadyToInstall {
                release: rel.clone(),
                staged: StagedUpdate {
                    version: "0.1.6".to_string(),
                    staged_path: PathBuf::from("VersyxDesk.exe"),
                    sha256_hex: "0".repeat(64),
                    size_bytes: 1024,
                },
            }
            .known_latest_version(),
            Some("0.1.6")
        );
        assert_eq!(
            UpdateUiState::Installing { release: rel }.known_latest_version(),
            Some("0.1.6")
        );
    }
}
