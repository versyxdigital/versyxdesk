use crate::assets::VersyxIcon;
use crate::state::{HelpDrawerTab, HelpLicenseSection, McpVerifyState, VersyxDeskWorkbench};
use crate::theme;
use crate::topbar::commands::HELP_GUIDES_URL;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px, rgba,
};
use gpui_component::checkbox::Checkbox;
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::tooltip::Tooltip;
use gpui_component::{Icon, IconName};
use versyxdesk_core::diagnostics::{
    DiagnosticsOptions, McpClientKind, build_diagnostics_bundle,
    detect_runtime_environment_with_ffmpeg, format_local_http_base_url, is_api_token_configured,
    render_mcp_setup_snippet,
};
use versyxdesk_core::updater::DEFAULT_RELEASES_PAGE_URL;

const GITHUB_REPO_URL: &str = "https://github.com/versyxdigital/versyxdesk";
const AGENT_API_DOCS_URL: &str =
    "https://github.com/versyxdigital/versyxdesk/blob/main/docs/AGENT-API.md";
const OPTION_EXT_SOURCE_URL: &str = "https://github.com/soc/option-ext";

pub fn render_help_drawer(
    wb: &VersyxDeskWorkbench,
    _window: &mut Window,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> Option<AnyElement> {
    if !wb.help_drawer_open {
        return None;
    }

    let current_ver = versyxdesk_core::core_version();
    let active_tab = wb.help_drawer_tab;
    let tabs: [(HelpDrawerTab, &str); 5] = [
        (HelpDrawerTab::About, "About"),
        (HelpDrawerTab::Shortcuts, "Shortcuts"),
        (HelpDrawerTab::McpSetup, "MCP Setup"),
        (HelpDrawerTab::Diagnostics, "Diagnostics"),
        (HelpDrawerTab::Licenses, "Licenses"),
    ];

    let tab_body = match active_tab {
        HelpDrawerTab::About => render_about_tab(wb, current_ver, cx),
        HelpDrawerTab::Shortcuts => render_shortcuts_tab(wb),
        HelpDrawerTab::McpSetup => render_mcp_setup_tab(wb, cx),
        HelpDrawerTab::Diagnostics => render_diagnostics_tab(wb, cx),
        HelpDrawerTab::Licenses => render_licenses_tab(wb, cx),
    };

    Some(
        div()
            .id("help-drawer-backdrop")
            .occlude()
            .cursor_default()
            .absolute()
            .inset_0()
            .bg(rgba(0x000000aa))
            .flex()
            .justify_end()
            .p(px(12.))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    this.close_help_drawer(window, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    this.close_help_drawer(window, cx);
                }),
            )
            .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .id("help-drawer-card")
                    .occlude()
                    .w(px(560.))
                    .max_w_full()
                    .h_full()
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
                    .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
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
                            .gap_3()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_3()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .size(px(30.))
                                            .flex_none()
                                            .rounded(px(theme::RADIUS_SM))
                                            .bg(theme::bg_app())
                                            .border_1()
                                            .border_color(theme::border_hairline())
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(theme::render_versyx_mark(18.)),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .min_w_0()
                                            .child(
                                                div()
                                                    .w_full()
                                                    .truncate()
                                                    .text_size(px(theme::TEXT_LG))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(theme::text_white())
                                                    .child("Help & Diagnostics"),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .truncate()
                                                    .font_family(theme::MONO_FONT)
                                                    .text_size(px(theme::TEXT_2XS))
                                                    .text_color(theme::text_muted())
                                                    .child(format!(
                                                        "VersyxDesk v{current_ver} · Versyx Digital"
                                                    )),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .id("help-drawer-close")
                                    .flex_none()
                                    .size(px(28.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::bg_hover()))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.close_help_drawer(window, cx);
                                    }))
                                    .child(
                                        Icon::new(IconName::Close)
                                            .size(px(14.))
                                            .text_color(theme::text_secondary()),
                                    ),
                            ),
                    )
                    // Segmented Tab Bar
                    .child(
                        div()
                            .flex_none()
                            .px(px(18.))
                            .py(px(10.))
                            .border_b_1()
                            .border_color(theme::border_subtle())
                            .bg(theme::bg_composer())
                            .child(
                                div()
                                    .w_full()
                                    .p(px(3.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(theme::bg_input())
                                    .border_1()
                                    .border_color(theme::border_subtle())
                                    .flex()
                                    .items_center()
                                    .gap(px(3.))
                                    .children(tabs.into_iter().enumerate().map(
                                        |(ix, (tab, label))| {
                                            let is_active = tab == active_tab;
                                            div()
                                                .id(("help-tab", ix))
                                                .flex_1()
                                                .min_w_0()
                                                .h(px(28.))
                                                .px(px(8.))
                                                .rounded(px(theme::RADIUS_XS))
                                                .bg(if is_active {
                                                    theme::bg_selected()
                                                } else {
                                                    rgba(0x00000000).into()
                                                })
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .overflow_hidden()
                                                .whitespace_nowrap()
                                                .text_size(px(theme::TEXT_XS))
                                                .font_weight(if is_active {
                                                    FontWeight::SEMIBOLD
                                                } else {
                                                    FontWeight::MEDIUM
                                                })
                                                .text_color(if is_active {
                                                    theme::text_white()
                                                } else {
                                                    theme::text_muted()
                                                })
                                                .cursor_pointer()
                                                .hover(move |s| {
                                                    if is_active {
                                                        s
                                                    } else {
                                                        s.bg(theme::bg_hover())
                                                            .text_color(theme::text_primary())
                                                    }
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.select_help_drawer_tab(tab, cx);
                                                }))
                                                .child(label)
                                        },
                                    )),
                            ),
                    )
                    // Scrollable Body: `.size_full().overflow_y_scrollbar()` inside Flex wrapper,
                    // with padding on inner `.w_full()` child so Taffy never clips bottom padding.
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
                                    .id(("help-drawer-scroll", active_tab as usize))
                                    .size_full()
                                    .overflow_y_scrollbar()
                                    .child(
                                        div()
                                            .w_full()
                                            .px(px(18.))
                                            .py(px(16.))
                                            .child(tab_body),
                                    ),
                            ),
                    )
                    // Footer
                    .child(
                        div()
                            .flex_none()
                            .px(px(18.))
                            .py(px(10.))
                            .border_t_1()
                            .border_color(theme::border_hairline())
                            .bg(theme::bg_composer())
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(theme::TEXT_2XS))
                                    .text_color(theme::text_dim())
                                    .child("Press Esc to close"),
                            )
                            .child(
                                div()
                                    .id("help-drawer-done")
                                    .h(px(28.))
                                    .px(px(12.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(theme::btn_elevated_bg())
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(theme::TEXT_XS))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::text_white())
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::btn_elevated_hover()))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.close_help_drawer(window, cx);
                                    }))
                                    .child("Done"),
                            ),
                    ),
            )
            .into_any_element(),
    )
}

fn drawer_card(title: &str, body: impl IntoElement) -> impl IntoElement {
    div()
        .w_full()
        .rounded(px(theme::RADIUS_MD))
        .bg(theme::bg_card())
        .border_1()
        .border_color(theme::border_hairline())
        .p(px(14.))
        .flex()
        .flex_col()
        .gap(px(10.))
        .child(
            div()
                .w_full()
                .truncate()
                .text_size(px(theme::TEXT_XS))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme::text_secondary())
                .child(title.to_string()),
        )
        .child(body)
}

fn kv_row(label: &str, value: String) -> impl IntoElement {
    div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap_3()
        .py(px(3.))
        .child(
            div()
                .flex_none()
                .text_size(px(theme::TEXT_XS))
                .text_color(theme::text_muted())
                .child(label.to_string()),
        )
        .child(
            div()
                .min_w_0()
                .truncate()
                .font_family(theme::MONO_FONT)
                .text_size(px(theme::TEXT_XS))
                .text_color(theme::text_primary())
                .child(value),
        )
}

fn render_about_tab(
    wb: &VersyxDeskWorkbench,
    current_ver: &str,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> AnyElement {
    let api_token_set = is_api_token_configured();
    let connected_count = wb.sessions.iter().filter(|s| s.connected).count();
    let endpoint = format_local_http_base_url(&wb.server_bind_host, wb.server_port);

    div()
        .flex()
        .flex_col()
        .gap(px(14.))
        // Hero identity card
        .child(
            div()
                .w_full()
                .rounded(px(theme::RADIUS_MD))
                .bg(theme::bg_card())
                .border_1()
                .border_color(theme::border_hairline())
                .p(px(16.))
                .flex()
                .items_center()
                .gap(px(14.))
                .child(
                    div()
                        .size(px(48.))
                        .flex_none()
                        .rounded(px(theme::RADIUS_MD))
                        .bg(theme::bg_app())
                        .border_1()
                        .border_color(theme::border_strong())
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(theme::render_versyx_mark(28.)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(3.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .text_size(px(theme::TEXT_LG))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::text_white())
                                        .child("VersyxDesk"),
                                )
                                .child(
                                    div()
                                        .px(px(6.))
                                        .py(px(1.))
                                        .rounded(px(theme::RADIUS_XS))
                                        .bg(theme::bg_pill())
                                        .border_1()
                                        .border_color(theme::border_hairline())
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(theme::TEXT_2XS))
                                        .text_color(theme::text_secondary())
                                        .child(format!("v{current_ver}")),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .text_size(px(theme::TEXT_XS))
                                .text_color(theme::text_muted())
                                .child("Native Rust Windows Remote Desktop & AI Co-Pilot Workbench"),
                        )
                        .child(
                            div()
                                .w_full()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_2XS))
                                .text_color(theme::text_dim())
                                .child("Versyx Digital · Apache-2.0 License · Rust + GPUI + TLS 1.3"),
                        ),
                ),
        )
        // Live engine status
        .child(drawer_card(
            "Local Control Plane & Engine Status",
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(kv_row("HTTP / MCP Endpoint", endpoint))
                .child(kv_row(
                    "Control Plane Auth",
                    if api_token_set {
                        "Loopback Guard + Bearer Token".into()
                    } else {
                        "Loopback Guard (DNS-rebind & Origin checks)".into()
                    },
                ))
                .child(kv_row(
                    "Active Sessions",
                    format!("{} total ({connected_count} connected)", wb.sessions.len()),
                ))
                .child(kv_row("Saved Targets", wb.hosts.len().to_string()))
                .child(kv_row(
                    "Saved Playbooks",
                    wb.playbooks.len().to_string(),
                ))
                .child(kv_row(
                    "MCP Capabilities",
                    format!(
                        "{} tools · Prompts · SSE Resources",
                        versyxdesk_core::mcp::mcp_tool_definitions()
                            .as_array()
                            .map(Vec::len)
                            .unwrap_or(25)
                    ),
                )),
        ))
        // Quick Links & Updates
        .child(drawer_card(
            "Resources & Updates",
            div()
                .flex()
                .flex_wrap()
                .gap(px(8.))
                .child(
                    div()
                        .id("help-about-check-updates")
                        .h(px(30.))
                        .px(px(12.))
                        .rounded(px(theme::RADIUS_SM))
                        .bg(theme::btn_primary_bg())
                        .border_1()
                        .border_color(theme::btn_primary_border())
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_size(px(theme::TEXT_XS))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::text_white())
                        .cursor_pointer()
                        .hover(|s| {
                            s.bg(theme::btn_primary_hover())
                                .border_color(theme::btn_primary_border_hover())
                        })
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.help_drawer_open = false;
                            this.open_update_modal_from_menu(window, cx);
                        }))
                        .child(
                            Icon::new(VersyxIcon::RefreshCw)
                                .size(px(12.))
                                .text_color(theme::text_white()),
                        )
                        .child("Check for Updates…"),
                )
                .child(external_link_btn(
                    "help-link-guides",
                    "Help Guides",
                    HELP_GUIDES_URL,
                    cx,
                ))
                .child(external_link_btn("help-link-repo", "GitHub Repo", GITHUB_REPO_URL, cx))
                .child(external_link_btn(
                    "help-link-releases",
                    "Releases",
                    DEFAULT_RELEASES_PAGE_URL,
                    cx,
                ))
                .child(external_link_btn(
                    "help-link-docs",
                    "Agent & MCP Docs",
                    AGENT_API_DOCS_URL,
                    cx,
                ))
                .child(
                    div()
                        .id("help-about-open-licenses")
                        .h(px(30.))
                        .px(px(10.))
                        .rounded(px(theme::RADIUS_SM))
                        .bg(theme::bg_pill())
                        .border_1()
                        .border_color(theme::border_hairline())
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .text_size(px(theme::TEXT_XS))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::text_secondary())
                        .cursor_pointer()
                        .hover(|s| {
                            s.bg(theme::bg_pill_hover())
                                .border_color(theme::border_strong())
                                .text_color(theme::text_white())
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.select_help_drawer_tab(HelpDrawerTab::Licenses, cx);
                        }))
                        .child("Open Source Licenses"),
                ),
        ))
        .into_any_element()
}

fn external_link_btn(
    id: &'static str,
    label: &'static str,
    url: &'static str,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement {
    div()
        .id(id)
        .h(px(30.))
        .px(px(10.))
        .rounded(px(theme::RADIUS_SM))
        .bg(theme::bg_pill())
        .border_1()
        .border_color(theme::border_hairline())
        .flex()
        .items_center()
        .gap(px(5.))
        .text_size(px(theme::TEXT_XS))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme::text_secondary())
        .cursor_pointer()
        .hover(|s| {
            s.bg(theme::bg_pill_hover())
                .border_color(theme::border_strong())
                .text_color(theme::text_white())
        })
        .tooltip(move |window, cx| Tooltip::new(url).build(window, cx))
        .on_click(cx.listener(move |this, _, _, cx| {
            this.open_system_url(url, cx);
        }))
        .child(label)
        .child(
            div()
                .flex_none()
                .flex()
                .items_center()
                .child(
                    Icon::new(IconName::ExternalLink)
                        .size(px(11.))
                        .text_color(theme::text_dim()),
                ),
        )
}

fn shortcut_row(keys: &str, desc: &str) -> impl IntoElement {
    div()
        .w_full()
        .py(px(6.))
        .border_b_1()
        .border_color(theme::border_subtle())
        .flex()
        .items_center()
        .justify_between()
        .gap_3()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(theme::TEXT_XS))
                .text_color(theme::text_primary())
                .child(desc.to_string()),
        )
        .child(
            div()
                .flex_none()
                .px(px(7.))
                .py(px(2.))
                .rounded(px(theme::RADIUS_XS))
                .bg(theme::bg_input())
                .border_1()
                .border_color(theme::border_hairline())
                .font_family(theme::MONO_FONT)
                .text_size(px(theme::TEXT_2XS))
                .text_color(theme::text_secondary())
                .child(keys.to_string()),
        )
}

fn render_shortcuts_tab(wb: &VersyxDeskWorkbench) -> AnyElement {
    let escape_chord = wb.keyboard_grab_escape_chord.label();

    div()
        .flex()
        .flex_col()
        .gap(px(14.))
        .child(drawer_card(
            "Sessions & Workspace",
            div()
                .flex()
                .flex_col()
                .child(shortcut_row(
                    "Ctrl+K",
                    "Open Global Command Palette (sessions, targets, controls, Key Deck & Playbooks)",
                ))
                .child(shortcut_row("Ctrl+Tab", "Switch to next open session tab"))
                .child(shortcut_row(
                    "Ctrl+Shift+Tab",
                    "Switch to previous open session tab",
                ))
                .child(shortcut_row(
                    "Ctrl+1 … Ctrl+9",
                    "Jump directly to session tab 1–9",
                ))
                .child(shortcut_row("F11", "Toggle fullscreen remote viewport")),
        ))
        .child(drawer_card(
            "Remote Input & Keyboard Grab",
            div()
                .flex()
                .flex_col()
                .child(shortcut_row(
                    escape_chord,
                    "Release Grab-All-Keys local hook (configured escape chord)",
                ))
                .child(shortcut_row(
                    "Tab / Shift+Tab",
                    "Forwarded directly to remote Windows when viewport is focused",
                ))
                .child(shortcut_row(
                    "Drag & Drop",
                    "Drop files onto the viewport or Controls tab to upload (up to 2 GiB)",
                )),
        ))
        .child(drawer_card(
            "AI Co-Pilot, Draw Mode & Overlays",
            div()
                .flex()
                .flex_col()
                .child(shortcut_row(
                    "Ctrl+Enter",
                    "Send AI Co-Pilot prompt from the Agent tab",
                ))
                .child(shortcut_row(
                    "Esc",
                    "Close palette/drawer/modal/popover/Support Chat, exit Laser/Annotation mode, or stop active AI Co-Pilot run",
                ))
                .child(shortcut_row(
                    "Enter (Draw Mode)",
                    "Commit a drawn Saved Region or Protected Zone on the live viewport",
                )),
        ))
        .into_any_element()
}

fn render_mcp_setup_tab(
    wb: &VersyxDeskWorkbench,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> AnyElement {
    let api_token_set = is_api_token_configured();
    let endpoint = format!(
        "{}/mcp",
        format_local_http_base_url(&wb.server_bind_host, wb.server_port)
    );
    let endpoint_copy = endpoint.clone();
    let selected_client = wb.help_mcp_client;
    let snippet = render_mcp_setup_snippet(
        selected_client,
        &wb.server_bind_host,
        wb.server_port,
        api_token_set,
    );
    let snippet_copy = snippet.clone();

    let (verify_badge, verify_bg, verify_fg, verify_detail) = match &wb.mcp_verify_state {
        McpVerifyState::Idle => (
            "Ready".to_string(),
            theme::bg_pill(),
            theme::text_muted(),
            Some("Click Verify Engine to probe local /api/health and /mcp.".to_string()),
        ),
        McpVerifyState::Checking => (
            "Checking…".to_string(),
            theme::bg_pill(),
            theme::text_secondary(),
            None,
        ),
        McpVerifyState::Healthy {
            version,
            tools,
            sse,
        } => (
            "Healthy".to_string(),
            theme::signal_live_bg(),
            theme::signal_live_text(),
            Some(format!(
                "v{version} · {tools} MCP tools · SSE {}",
                if *sse { "enabled" } else { "available" }
            )),
        ),
        McpVerifyState::Error(err) => (
            "Unreachable".to_string(),
            theme::rose_bg(),
            theme::rose_300(),
            Some(err.clone()),
        ),
    };

    div()
        .flex()
        .flex_col()
        .gap(px(14.))
        // Live Endpoint & Verify card
        .child(drawer_card(
            "Streamable HTTP MCP Endpoint",
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .w_full()
                        .px(px(10.))
                        .py(px(8.))
                        .rounded(px(theme::RADIUS_SM))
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
                                .min_w_0()
                                .truncate()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_XS))
                                .text_color(theme::text_white())
                                .child(endpoint),
                        )
                        .child(
                            div()
                                .id("help-mcp-copy-url")
                                .flex_none()
                                .h(px(24.))
                                .px(px(8.))
                                .rounded(px(theme::RADIUS_XS))
                                .bg(theme::bg_pill())
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .text_size(px(theme::TEXT_2XS))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::text_secondary())
                                .cursor_pointer()
                                .hover(|s| {
                                    s.bg(theme::bg_pill_hover())
                                        .text_color(theme::text_white())
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                        endpoint_copy.clone(),
                                    ));
                                    this.show_toast("Copied MCP endpoint URL", "info", cx);
                                }))
                                .child("Copy URL"),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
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
                                        .px(px(6.))
                                        .py(px(2.))
                                        .rounded(px(theme::RADIUS_XS))
                                        .bg(verify_bg)
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(theme::TEXT_2XS))
                                        .text_color(verify_fg)
                                        .child(verify_badge),
                                )
                                .when_some(verify_detail, |row, detail| {
                                    row.child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(theme::TEXT_2XS))
                                            .text_color(theme::text_muted())
                                            .child(detail),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .id("help-mcp-verify")
                                .flex_none()
                                .h(px(26.))
                                .px(px(10.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(theme::btn_elevated_bg())
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(theme::TEXT_2XS))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::text_white())
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::btn_elevated_hover()))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.verify_mcp_engine(cx);
                                }))
                                .child("Verify Engine"),
                        ),
                )
                .when(api_token_set, |col| {
                    col.child(
                        div()
                            .w_full()
                            .px(px(9.))
                            .py(px(7.))
                            .rounded(px(theme::RADIUS_SM))
                            .bg(theme::amber_bg())
                            .border_1()
                            .border_color(theme::amber_border())
                            .text_size(px(theme::TEXT_2XS))
                            .text_color(theme::amber_300())
                            .child("VERSYXDESK_API_TOKEN is active — replace <YOUR_VERSYXDESK_API_TOKEN> in the snippet below with your bearer token."),
                    )
                }),
        ))
        // Client Quick-Setup Snippets
        .child(drawer_card(
            "One-Click Client Configuration",
            div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(6.))
                        .children(McpClientKind::ALL.into_iter().enumerate().map(
                            |(ix, kind)| {
                                let is_sel = kind == selected_client;
                                div()
                                    .id(("help-mcp-client", ix))
                                    .h(px(26.))
                                    .px(px(9.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(if is_sel {
                                        theme::bg_selected()
                                    } else {
                                        theme::bg_pill()
                                    })
                                    .border_1()
                                    .border_color(if is_sel {
                                        theme::border_strong()
                                    } else {
                                        theme::border_hairline()
                                    })
                                    .flex()
                                    .items_center()
                                    .gap(px(5.))
                                    .text_size(px(theme::TEXT_XS))
                                    .font_weight(if is_sel {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::MEDIUM
                                    })
                                    .text_color(if is_sel {
                                        theme::text_white()
                                    } else {
                                        theme::text_secondary()
                                    })
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::bg_pill_hover()))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.help_mcp_client = kind;
                                        cx.notify();
                                    }))
                                    .child(kind.label())
                                    .child(
                                        div()
                                            .font_family(theme::MONO_FONT)
                                            .text_size(px(9.5))
                                            .text_color(theme::text_dim())
                                            .child(kind.format_badge()),
                                    )
                            },
                        )),
                )
                .child(
                    div()
                        .w_full()
                        .text_size(px(theme::TEXT_XS))
                        .text_color(theme::text_muted())
                        .child(selected_client.hint()),
                )
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .rounded(px(theme::RADIUS_SM))
                        .bg(theme::bg_app())
                        .border_1()
                        .border_color(theme::border_subtle())
                        .overflow_hidden()
                        .child(crate::markdown::scrollable_x_container(
                            wb,
                            usize::MAX - 1,
                            true,
                            div()
                                .p(px(12.))
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_XS))
                                .line_height(px(18.))
                                .text_color(theme::text_primary())
                                .whitespace_nowrap()
                                .child(snippet),
                        )),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(theme::TEXT_2XS))
                                .text_color(theme::text_dim())
                                .child("Exposes 20 desktop tools, Playbook Prompts & SSE Resources (power/wake excluded)."),
                        )
                        .child(
                            div()
                                .id("help-mcp-copy-snippet")
                                .flex_none()
                                .h(px(28.))
                                .px(px(12.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(theme::btn_primary_bg())
                                .border_1()
                                .border_color(theme::btn_primary_border())
                                .flex()
                                .items_center()
                                .gap(px(5.))
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::text_white())
                                .cursor_pointer()
                                .hover(|s| {
                                    s.bg(theme::btn_primary_hover())
                                        .border_color(theme::btn_primary_border_hover())
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                        snippet_copy.clone(),
                                    ));
                                    this.show_toast(
                                        format!("Copied {} MCP config", selected_client.label()),
                                        "info",
                                        cx,
                                    );
                                }))
                                .child(
                                    Icon::new(IconName::Copy)
                                        .size(px(12.))
                                        .text_color(theme::text_white()),
                                )
                                .child("Copy Config"),
                        ),
                ),
        ))
        .into_any_element()
}

fn render_diagnostics_tab(
    wb: &VersyxDeskWorkbench,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> AnyElement {
    let fallback_bundle;
    let bundle = match wb.diagnostics_preview_bundle.as_ref() {
        Some(cached) => cached,
        None => {
            let env = detect_runtime_environment_with_ffmpeg(
                &wb.server_bind_host,
                wb.server_port,
                wb.dvr_ffmpeg_available,
            );
            fallback_bundle = build_diagnostics_bundle(
                &env,
                &wb.sanitized_config,
                &wb.hosts,
                &wb.sessions,
                &wb.playbooks,
                DiagnosticsOptions {
                    mask_hosts: wb.diagnostics_mask_hosts,
                },
            );
            &fallback_bundle
        }
    };
    let preview_lines: String = bundle
        .markdown
        .lines()
        .take(28)
        .collect::<Vec<_>>()
        .join("\n");
    let total_lines = bundle.markdown.lines().count();
    let exported_path = wb.last_diagnostics_export.clone();

    div()
        .flex()
        .flex_col()
        .gap(px(14.))
        .child(drawer_card(
            "Sanitized Diagnostics Bundle",
            div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(
                    div()
                        .w_full()
                        .px(px(10.))
                        .py(px(8.))
                        .rounded(px(theme::RADIUS_SM))
                        .bg(theme::signal_live_bg())
                        .border_1()
                        .border_color(theme::signal_live_border())
                        .text_size(px(theme::TEXT_XS))
                        .text_color(theme::signal_live_text())
                        .child("Strict zero-secret export: passwords, access tokens, API keys, OAuth tokens/emails, bearer tokens, clipboard content, screenshots, and playbook templates are never included."),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            Checkbox::new("help-diag-mask-hosts")
                                .checked(wb.diagnostics_mask_hosts)
                                .label("Mask hostnames & IPs (recommended for public issues)")
                                .on_click(cx.listener(|this, v: &bool, _, cx| {
                                    this.diagnostics_mask_hosts = *v;
                                    this.refresh_diagnostics_preview();
                                    cx.notify();
                                })),
                        )
                        .child(
                            div()
                                .id("help-diag-refresh")
                                .flex_none()
                                .h(px(24.))
                                .px(px(8.))
                                .rounded(px(theme::RADIUS_XS))
                                .bg(theme::bg_pill())
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .text_size(px(theme::TEXT_2XS))
                                .text_color(theme::text_secondary())
                                .cursor_pointer()
                                .hover(|s| {
                                    s.bg(theme::bg_pill_hover())
                                        .text_color(theme::text_white())
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.refresh_diagnostics_preview();
                                    cx.notify();
                                }))
                                .child("Refresh"),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .grid()
                        .grid_cols(2)
                        .gap(px(8.))
                        .child(diag_stat_tile(
                            "Saved Targets",
                            bundle.summary.saved_hosts.to_string(),
                        ))
                        .child(diag_stat_tile(
                            "Active Sessions",
                            format!(
                                "{} ({} live)",
                                bundle.summary.active_sessions, bundle.summary.connected_sessions
                            ),
                        ))
                        .child(diag_stat_tile(
                            "Active Provider",
                            bundle.summary.active_provider.clone(),
                        ))
                        .child(diag_stat_tile(
                            "Local FFmpeg",
                            if bundle.summary.ffmpeg_available {
                                "Available".into()
                            } else {
                                "Not detected".into()
                            },
                        )),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .id("help-diag-copy")
                                .h(px(30.))
                                .px(px(12.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(theme::btn_elevated_bg())
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::text_white())
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::btn_elevated_hover()))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.copy_diagnostics_bundle(cx);
                                }))
                                .child(
                                    Icon::new(IconName::Copy)
                                        .size(px(12.))
                                        .text_color(theme::text_white()),
                                )
                                .child("Copy Sanitized Report"),
                        )
                        .child(
                            div()
                                .id("help-diag-export")
                                .h(px(30.))
                                .px(px(12.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(theme::btn_primary_bg())
                                .border_1()
                                .border_color(theme::btn_primary_border())
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::text_white())
                                .cursor_pointer()
                                .hover(|s| {
                                    s.bg(theme::btn_primary_hover())
                                        .border_color(theme::btn_primary_border_hover())
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.export_diagnostics_bundle(cx);
                                }))
                                .child(
                                    Icon::new(VersyxIcon::Download)
                                        .size(px(12.))
                                        .text_color(theme::text_white()),
                                )
                                .child("Export .md Bundle"),
                        )
                        .when_some(exported_path, |row, path| {
                            row.child(
                                div()
                                    .id("help-diag-reveal")
                                    .h(px(30.))
                                    .px(px(10.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(theme::bg_pill())
                                    .border_1()
                                    .border_color(theme::border_hairline())
                                    .flex()
                                    .items_center()
                                    .gap(px(5.))
                                    .text_size(px(theme::TEXT_XS))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::text_secondary())
                                    .cursor_pointer()
                                    .hover(|s| {
                                        s.bg(theme::bg_pill_hover())
                                            .text_color(theme::text_white())
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.open_local_path_in_explorer(path.clone(), true, cx);
                                    }))
                                    .child("Reveal in Explorer"),
                            )
                        }),
                ),
        ))
        .child(drawer_card(
            &format!("Preview ({total_lines} lines)"),
            div()
                .w_full()
                .min_w_0()
                .rounded(px(theme::RADIUS_SM))
                .bg(theme::bg_app())
                .border_1()
                .border_color(theme::border_subtle())
                .overflow_hidden()
                .child(crate::markdown::scrollable_x_container(
                    wb,
                    usize::MAX - 2,
                    true,
                    div()
                        .p(px(10.))
                        .font_family(theme::MONO_FONT)
                        .text_size(px(10.5))
                        .line_height(px(16.))
                        .text_color(theme::text_secondary())
                        .whitespace_nowrap()
                        .child(if total_lines > 28 {
                            format!(
                                "{preview_lines}\n… ({} more lines in full report)",
                                total_lines - 28
                            )
                        } else {
                            preview_lines
                        }),
                )),
        ))
        .into_any_element()
}

fn diag_stat_tile(label: &str, value: String) -> impl IntoElement {
    div()
        .w_full()
        .min_w_0()
        .px(px(10.))
        .py(px(8.))
        .rounded(px(theme::RADIUS_SM))
        .bg(theme::bg_input())
        .border_1()
        .border_color(theme::border_subtle())
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(
            div()
                .w_full()
                .truncate()
                .text_size(px(theme::TEXT_2XS))
                .text_color(theme::text_dim())
                .child(label.to_string()),
        )
        .child(
            div()
                .w_full()
                .truncate()
                .font_family(theme::MONO_FONT)
                .text_size(px(theme::TEXT_XS))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme::text_primary())
                .child(value),
        )
}

fn render_licenses_tab(
    wb: &VersyxDeskWorkbench,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> AnyElement {
    let selected = wb.help_license_section;
    let exported_path = wb.last_licenses_export.clone();
    let sections: [(HelpLicenseSection, &str); 5] = [
        (HelpLicenseSection::Notice, "NOTICE"),
        (HelpLicenseSection::Apache2, "Apache-2.0"),
        (HelpLicenseSection::FontsIcons, "Fonts & Icons"),
        (HelpLicenseSection::Mpl2, "MPL-2.0"),
        (HelpLicenseSection::ThirdParty, "All Crates"),
    ];

    let crate_count = versyxdesk_core::licenses::compiled_crate_count();
    let option_ext_ver = versyxdesk_core::licenses::option_ext_version();

    let (section_title, section_body, truncated_note): (String, String, Option<String>) =
        match selected {
            HelpLicenseSection::Notice => (
                "NOTICE — Attribution & Third-Party Summary".to_string(),
                versyxdesk_core::licenses::VERSYXDESK_NOTICE.to_string(),
                None,
            ),
            HelpLicenseSection::Apache2 => (
                "LICENSE — Apache License, Version 2.0".to_string(),
                versyxdesk_core::licenses::VERSYXDESK_LICENSE.to_string(),
                None,
            ),
            HelpLicenseSection::FontsIcons => (
                "Bundled Fonts (SIL OFL 1.1) & Icons (Lucide ISC / Feather MIT)".to_string(),
                versyxdesk_core::licenses::fonts_and_icons_licenses_excerpt().to_string(),
                None,
            ),
            HelpLicenseSection::Mpl2 => (
                format!(
                    "option-ext {option_ext_ver} — Mozilla Public License 2.0 (Section 3.2 Notice)"
                ),
                versyxdesk_core::licenses::mpl2_license_excerpt().to_string(),
                None,
            ),
            HelpLicenseSection::ThirdParty => {
                let full = versyxdesk_core::licenses::crates_licenses_excerpt();
                let total_lines = full.lines().count();
                let preview: String = full.lines().take(120).collect::<Vec<_>>().join("\n");
                let note = if total_lines > 120 {
                    Some(format!(
                        "Showing first 120 of {total_lines} lines. Use Copy Full Notices or Export .txt Notices above for the complete {crate_count}-crate inventory and verbatim upstream notices."
                    ))
                } else {
                    None
                };
                (
                    "Upstream Notices, Crate Copyrights & Compiled Inventory".to_string(),
                    preview,
                    note,
                )
            }
        };

    div()
        .flex()
        .flex_col()
        .gap(px(14.))
        .child(drawer_card(
            "Open Source License Compliance",
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(kv_row("VersyxDesk License", "Apache-2.0 (Versyx Digital)".into()))
                .child(kv_row("Bundled Fonts", "Geist & Geist Mono · SIL OFL-1.1".into()))
                .child(kv_row("Bundled Icons", "Lucide (ISC) · Feather (MIT)".into()))
                .child(kv_row(
                    "Weak Copyleft (§3.3)",
                    format!("option-ext {option_ext_ver} · MPL-2.0 (unmodified)"),
                ))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.))
                        .pt(px(4.))
                        .child(
                            div()
                                .id("help-lic-copy")
                                .h(px(30.))
                                .px(px(12.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(theme::btn_elevated_bg())
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::text_white())
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::btn_elevated_hover()))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.copy_license_notices(cx);
                                }))
                                .child(
                                    Icon::new(IconName::Copy)
                                        .size(px(12.))
                                        .text_color(theme::text_white()),
                                )
                                .child("Copy Full Notices"),
                        )
                        .child(
                            div()
                                .id("help-lic-export")
                                .h(px(30.))
                                .px(px(12.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(theme::btn_primary_bg())
                                .border_1()
                                .border_color(theme::btn_primary_border())
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::text_white())
                                .cursor_pointer()
                                .hover(|s| {
                                    s.bg(theme::btn_primary_hover())
                                        .border_color(theme::btn_primary_border_hover())
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.export_license_notices(cx);
                                }))
                                .child(
                                    Icon::new(VersyxIcon::Download)
                                        .size(px(12.))
                                        .text_color(theme::text_white()),
                                )
                                .child("Export .txt Notices"),
                        )
                        .child(external_link_btn(
                            "help-lic-option-ext-src",
                            "option-ext Source",
                            OPTION_EXT_SOURCE_URL,
                            cx,
                        ))
                        .when_some(exported_path, |row, path| {
                            row.child(
                                div()
                                    .id("help-lic-reveal")
                                    .h(px(30.))
                                    .px(px(10.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(theme::bg_pill())
                                    .border_1()
                                    .border_color(theme::border_hairline())
                                    .flex()
                                    .items_center()
                                    .gap(px(5.))
                                    .text_size(px(theme::TEXT_XS))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::text_secondary())
                                    .cursor_pointer()
                                    .hover(|s| {
                                        s.bg(theme::bg_pill_hover())
                                            .text_color(theme::text_white())
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.open_local_path_in_explorer(path.clone(), true, cx);
                                    }))
                                    .child("Reveal in Explorer"),
                            )
                        }),
                ),
        ))
        .child(drawer_card(
            &section_title,
            div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(6.))
                        .children(sections.into_iter().enumerate().map(|(ix, (sec, label))| {
                            let is_sel = sec == selected;
                            div()
                                .id(("help-lic-sec", ix))
                                .h(px(26.))
                                .px(px(9.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(if is_sel {
                                    theme::bg_selected()
                                } else {
                                    theme::bg_pill()
                                })
                                .border_1()
                                .border_color(if is_sel {
                                    theme::border_strong()
                                } else {
                                    theme::border_hairline()
                                })
                                .flex()
                                .items_center()
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(if is_sel {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .text_color(if is_sel {
                                    theme::text_white()
                                } else {
                                    theme::text_secondary()
                                })
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::bg_pill_hover()))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.help_license_section = sec;
                                    cx.notify();
                                }))
                                .child(label)
                        })),
                )
                .when_some(truncated_note, |col, note| {
                    col.child(
                        div()
                            .w_full()
                            .text_size(px(theme::TEXT_2XS))
                            .text_color(theme::text_muted())
                            .child(note),
                    )
                })
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .rounded(px(theme::RADIUS_SM))
                        .bg(theme::bg_app())
                        .border_1()
                        .border_color(theme::border_subtle())
                        .overflow_hidden()
                        .child(crate::markdown::scrollable_x_container(
                            wb,
                            usize::MAX - 3 - (selected as usize),
                            true,
                            div()
                                .p(px(10.))
                                .font_family(theme::MONO_FONT)
                                .text_size(px(10.5))
                                .line_height(px(16.))
                                .text_color(theme::text_secondary())
                                .whitespace_nowrap()
                                .child(section_body),
                        )),
                ),
        ))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn help_drawer_external_links_pass_url_sanitizer() {
        for url in [
            HELP_GUIDES_URL,
            GITHUB_REPO_URL,
            DEFAULT_RELEASES_PAGE_URL,
            AGENT_API_DOCS_URL,
            OPTION_EXT_SOURCE_URL,
        ] {
            assert_eq!(
                versyxdesk_core::updater::sanitize_external_url(url).as_deref(),
                Some(url),
                "Help Drawer external URL must pass sanitize_external_url: {url}"
            );
        }
    }
}
