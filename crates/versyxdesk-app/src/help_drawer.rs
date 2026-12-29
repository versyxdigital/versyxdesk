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
use versyxdesk_core::i18n::{MsgKey, ResolvedLanguage, format_integer, t, t_fmt, t_plural};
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

    let lang = wb.resolved_language;
    let current_ver = versyxdesk_core::core_version();
    let active_tab = wb.help_drawer_tab;
    let tabs: [(HelpDrawerTab, String); 5] = [
        (HelpDrawerTab::About, t(lang, MsgKey::HelpTabAbout).into_owned()),
        (
            HelpDrawerTab::Shortcuts,
            t(lang, MsgKey::HelpTabShortcuts).into_owned(),
        ),
        (HelpDrawerTab::McpSetup, t(lang, MsgKey::HelpTabMcp).into_owned()),
        (
            HelpDrawerTab::Diagnostics,
            t(lang, MsgKey::HelpTabDiagnostics).into_owned(),
        ),
        (
            HelpDrawerTab::Licenses,
            t(lang, MsgKey::HelpTabLicenses).into_owned(),
        ),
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
                                                    .child(t(lang, MsgKey::HelpTitle).into_owned()),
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
                                                .child(div().w_full().truncate().text_center().child(label))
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
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(theme::TEXT_2XS))
                                    .text_color(theme::text_dim())
                                    .child(t(lang, MsgKey::HelpEscClose).into_owned()),
                            )
                            .child(
                                div()
                                    .id("help-drawer-done")
                                    .flex_none()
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
                                    .child(t(lang, MsgKey::CommonDone).into_owned()),
                            ),
                    ),
            )
            .into_any_element(),
    )
}

fn drawer_card(title: impl Into<gpui::SharedString>, body: impl IntoElement) -> impl IntoElement {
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
                .child(title.into()),
        )
        .child(body)
}

fn kv_row(label: impl Into<gpui::SharedString>, value: String) -> impl IntoElement {
    div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap_3()
        .py(px(3.))
        .child(
            div()
                .max_w(px(230.))
                .truncate()
                .flex_none()
                .text_size(px(theme::TEXT_XS))
                .text_color(theme::text_muted())
                .child(label.into()),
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
    let lang = wb.resolved_language;
    let api_token_set = is_api_token_configured();
    let connected_count = wb.sessions.iter().filter(|s| s.connected).count();
    let endpoint = format_local_http_base_url(&wb.server_bind_host, wb.server_port);
    let total_str = format_integer(lang.locale, wb.sessions.len() as u64);
    let connected_str = format_integer(lang.locale, connected_count as u64);
    let mcp_tool_count = versyxdesk_core::mcp::mcp_tool_definitions()
        .as_array()
        .map(Vec::len)
        .unwrap_or(25);
    let mcp_count_str = format_integer(lang.locale, mcp_tool_count as u64);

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
                                .child(t(lang, MsgKey::HelpAboutTagline).into_owned()),
                        )
                        .child(
                            div()
                                .w_full()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_2XS))
                                .text_color(theme::text_dim())
                                .child(t(lang, MsgKey::HelpAboutStackLine).into_owned()),
                        ),
                ),
        )
        // Live engine status
        .child(drawer_card(
            t(lang, MsgKey::HelpAboutEngineCard).into_owned(),
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(kv_row(
                    t(lang, MsgKey::HelpAboutEndpoint).into_owned(),
                    endpoint,
                ))
                .child(kv_row(
                    t(lang, MsgKey::HelpAboutAuth).into_owned(),
                    t(
                        lang,
                        if api_token_set {
                            MsgKey::HelpAboutAuthBearer
                        } else {
                            MsgKey::HelpAboutAuthLoopback
                        },
                    )
                    .into_owned(),
                ))
                .child(kv_row(
                    t(lang, MsgKey::HelpAboutActiveSessions).into_owned(),
                    t_fmt(
                        lang,
                        MsgKey::HelpAboutSessionsSummary,
                        &[
                            ("total", total_str.as_str()),
                            ("connected", connected_str.as_str()),
                        ],
                    ),
                ))
                .child(kv_row(
                    t(lang, MsgKey::HelpAboutSavedTargets).into_owned(),
                    format_integer(lang.locale, wb.hosts.len() as u64),
                ))
                .child(kv_row(
                    t(lang, MsgKey::HelpAboutSavedPlaybooks).into_owned(),
                    format_integer(lang.locale, wb.playbooks.len() as u64),
                ))
                .child(kv_row(
                    t(lang, MsgKey::HelpAboutMcpCaps).into_owned(),
                    t_fmt(
                        lang,
                        MsgKey::HelpAboutMcpCapsValue,
                        &[("count", mcp_count_str.as_str())],
                    ),
                )),
        ))
        // Quick Links & Updates
        .child(drawer_card(
            t(lang, MsgKey::HelpAboutResourcesCard).into_owned(),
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
                        .child(t(lang, MsgKey::HelpAboutCheckUpdates).into_owned()),
                )
                .child(external_link_btn(
                    "help-link-guides",
                    t(lang, MsgKey::HelpAboutHelpGuides).into_owned(),
                    HELP_GUIDES_URL,
                    cx,
                ))
                .child(external_link_btn(
                    "help-link-repo",
                    t(lang, MsgKey::HelpAboutGithubRepo).into_owned(),
                    GITHUB_REPO_URL,
                    cx,
                ))
                .child(external_link_btn(
                    "help-link-releases",
                    t(lang, MsgKey::HelpAboutReleases).into_owned(),
                    DEFAULT_RELEASES_PAGE_URL,
                    cx,
                ))
                .child(external_link_btn(
                    "help-link-docs",
                    t(lang, MsgKey::HelpAboutAgentDocs).into_owned(),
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
                        .child(t(lang, MsgKey::HelpAboutOpenSourceLicenses).into_owned()),
                ),
        ))
        .into_any_element()
}

fn external_link_btn(
    id: &'static str,
    label: impl Into<gpui::SharedString>,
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
        .child(label.into())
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

fn shortcut_row(
    keys: impl Into<gpui::SharedString>,
    desc: impl Into<gpui::SharedString>,
) -> impl IntoElement {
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
                .child(desc.into()),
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
                .child(keys.into()),
        )
}

fn render_shortcuts_tab(wb: &VersyxDeskWorkbench) -> AnyElement {
    let lang = wb.resolved_language;
    let escape_chord = wb.keyboard_grab_escape_chord.label();

    div()
        .flex()
        .flex_col()
        .gap(px(14.))
        .child(drawer_card(
            t(lang, MsgKey::HelpShortcutsSessionsCard).into_owned(),
            div()
                .flex()
                .flex_col()
                .child(shortcut_row(
                    "Ctrl+K",
                    t(lang, MsgKey::HelpShortcutPalette).into_owned(),
                ))
                .child(shortcut_row(
                    "Ctrl+Tab",
                    t(lang, MsgKey::HelpShortcutNextTab).into_owned(),
                ))
                .child(shortcut_row(
                    "Ctrl+Shift+Tab",
                    t(lang, MsgKey::HelpShortcutPrevTab).into_owned(),
                ))
                .child(shortcut_row(
                    "Ctrl+1 … Ctrl+9",
                    t(lang, MsgKey::HelpShortcutTabRange).into_owned(),
                ))
                .child(shortcut_row(
                    "F11",
                    t(lang, MsgKey::HelpShortcutFullscreen).into_owned(),
                )),
        ))
        .child(drawer_card(
            t(lang, MsgKey::HelpShortcutsInputCard).into_owned(),
            div()
                .flex()
                .flex_col()
                .child(shortcut_row(
                    escape_chord,
                    t(lang, MsgKey::HelpShortcutReleaseGrab).into_owned(),
                ))
                .child(shortcut_row(
                    "Tab / Shift+Tab",
                    t(lang, MsgKey::HelpShortcutForwardTab).into_owned(),
                ))
                .child(shortcut_row(
                    t(lang, MsgKey::HelpShortcutKeyDragDrop).into_owned(),
                    t(lang, MsgKey::HelpShortcutDragDrop).into_owned(),
                )),
        ))
        .child(drawer_card(
            t(lang, MsgKey::HelpShortcutsAiCard).into_owned(),
            div()
                .flex()
                .flex_col()
                .child(shortcut_row(
                    "Ctrl+Enter",
                    t(lang, MsgKey::HelpShortcutSendPrompt).into_owned(),
                ))
                .child(shortcut_row(
                    "Esc",
                    t(lang, MsgKey::HelpShortcutEsc).into_owned(),
                ))
                .child(shortcut_row(
                    t(lang, MsgKey::HelpShortcutKeyEnterDraw).into_owned(),
                    t(lang, MsgKey::HelpShortcutCommitRegion).into_owned(),
                )),
        ))
        .into_any_element()
}

fn localized_mcp_client_hint(kind: McpClientKind, lang: ResolvedLanguage) -> String {
    match kind {
        McpClientKind::ClaudeCode => t(lang, MsgKey::HelpMcpHintClaude).into_owned(),
        McpClientKind::OpenAiCodex => t_fmt(
            lang,
            MsgKey::HelpMcpHintCodex,
            &[
                ("path", "~/.codex/config.toml"),
                ("cmd", "`codex exec -c ...`"),
            ],
        ),
        McpClientKind::Cursor => t_fmt(
            lang,
            MsgKey::HelpMcpHintCursor,
            &[
                ("path", "~/.cursor/mcp.json"),
                ("project_path", ".cursor/mcp.json"),
            ],
        ),
        McpClientKind::Antigravity => t_fmt(
            lang,
            MsgKey::HelpMcpHintAntigravity,
            &[
                ("path", "~/.gemini/config/mcp_config.json"),
                ("cmd", "`agy mcp add --type http versyxdesk <url>`"),
            ],
        ),
    }
}

fn render_mcp_setup_tab(
    wb: &VersyxDeskWorkbench,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> AnyElement {
    let lang = wb.resolved_language;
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
    let mcp_tool_count = versyxdesk_core::mcp::mcp_tool_definitions()
        .as_array()
        .map(Vec::len)
        .unwrap_or(25);
    let mcp_count_str = format_integer(lang.locale, mcp_tool_count as u64);

    let (verify_badge, verify_bg, verify_fg, verify_detail) = match &wb.mcp_verify_state {
        McpVerifyState::Idle => (
            t(lang, MsgKey::CommonReady).into_owned(),
            theme::bg_pill(),
            theme::text_muted(),
            Some(t(lang, MsgKey::HelpMcpVerifyIdleHint).into_owned()),
        ),
        McpVerifyState::Checking => (
            t(lang, MsgKey::HelpMcpVerifyChecking).into_owned(),
            theme::bg_pill(),
            theme::text_secondary(),
            None,
        ),
        McpVerifyState::Healthy {
            version,
            tools,
            sse,
        } => {
            let tools_str = format_integer(lang.locale, *tools as u64);
            let sse_str = t(
                lang,
                if *sse {
                    MsgKey::HelpMcpSseEnabled
                } else {
                    MsgKey::HelpMcpSseAvailable
                },
            );
            (
                t(lang, MsgKey::HelpMcpVerifyHealthy).into_owned(),
                theme::signal_live_bg(),
                theme::signal_live_text(),
                Some(t_fmt(
                    lang,
                    MsgKey::HelpMcpVerifyHealthyDetail,
                    &[
                        ("version", version.as_str()),
                        ("tools", tools_str.as_str()),
                        ("sse", sse_str.as_ref()),
                    ],
                )),
            )
        }
        McpVerifyState::Error(err) => (
            t(lang, MsgKey::HelpMcpVerifyUnreachable).into_owned(),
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
            t(lang, MsgKey::HelpMcpEndpointCard).into_owned(),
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
                                    let toast = t(
                                        this.resolved_language,
                                        MsgKey::HelpMcpToastCopiedUrl,
                                    )
                                    .into_owned();
                                    this.show_toast(toast, "info", cx);
                                }))
                                .child(t(lang, MsgKey::HelpMcpCopyUrl).into_owned()),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_wrap()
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
                                .child(t(lang, MsgKey::HelpMcpVerifyEngine).into_owned()),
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
                            .child(t_fmt(
                                lang,
                                MsgKey::HelpMcpApiTokenBanner,
                                &[
                                    ("env_var", "VERSYXDESK_API_TOKEN"),
                                    ("placeholder", "<YOUR_VERSYXDESK_API_TOKEN>"),
                                ],
                            )),
                    )
                }),
        ))
        // Client Quick-Setup Snippets
        .child(drawer_card(
            t(lang, MsgKey::HelpMcpConfigCard).into_owned(),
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
                        .child(localized_mcp_client_hint(selected_client, lang)),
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
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(theme::TEXT_2XS))
                                .text_color(theme::text_dim())
                                .child(t_fmt(
                                    lang,
                                    MsgKey::HelpMcpCapabilitiesNote,
                                    &[("count", mcp_count_str.as_str())],
                                )),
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
                                    let toast = t_fmt(
                                        this.resolved_language,
                                        MsgKey::HelpMcpToastCopiedConfig,
                                        &[("client", selected_client.label())],
                                    );
                                    this.show_toast(toast, "info", cx);
                                }))
                                .child(
                                    Icon::new(IconName::Copy)
                                        .size(px(12.))
                                        .text_color(theme::text_white()),
                                )
                                .child(t(lang, MsgKey::HelpMcpCopyConfig).into_owned()),
                        ),
                ),
        ))
        // Subtle Mobile Companion Bridge note & quick link (keeps 127.0.0.1:4680 loopback-only)
        .child(
            div()
                .w_full()
                .p(px(12.))
                .rounded(px(theme::RADIUS_SM))
                .bg(theme::bg_card())
                .border_1()
                .border_color(theme::border_hairline())
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(10.))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(180.))
                        .text_size(px(theme::TEXT_XS))
                        .text_color(theme::text_muted())
                        .child(t(lang, MsgKey::ModalCompanionStatusDesc).into_owned()),
                )
                .child(
                    div()
                        .id("help-mcp-open-companion")
                        .flex_none()
                        .px(px(10.))
                        .py(px(5.))
                        .rounded(px(theme::RADIUS_SM))
                        .bg(theme::bg_app())
                        .border_1()
                        .border_color(theme::border_hairline())
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::bg_hover()))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_vault_modal(
                                crate::state::VaultModalTab::MobileCompanion,
                                window,
                                cx,
                            );
                        }))
                        .child(
                            Icon::new(VersyxIcon::QrCode)
                                .size(px(12.))
                                .text_color(theme::text_secondary()),
                        )
                        .child(
                            div()
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::text_primary())
                                .child(t(lang, MsgKey::HelpMcpCompanionLink).into_owned()),
                        ),
                ),
        )
        .into_any_element()
}

fn render_diagnostics_tab(
    wb: &VersyxDeskWorkbench,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> AnyElement {
    let lang = wb.resolved_language;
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
    let total_sess_str = format_integer(lang.locale, bundle.summary.active_sessions as u64);
    let live_sess_str = format_integer(lang.locale, bundle.summary.connected_sessions as u64);

    div()
        .flex()
        .flex_col()
        .gap(px(14.))
        .child(drawer_card(
            t(lang, MsgKey::HelpDiagCard).into_owned(),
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
                        .child(t(lang, MsgKey::HelpDiagZeroSecretBanner).into_owned()),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            Checkbox::new("help-diag-mask-hosts")
                                .checked(wb.diagnostics_mask_hosts)
                                .label(t(lang, MsgKey::HelpDiagMaskHosts).into_owned())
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
                                .child(t(lang, MsgKey::CommonRefresh).into_owned()),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .grid()
                        .grid_cols(2)
                        .gap(px(8.))
                        .child(diag_stat_tile(
                            t(lang, MsgKey::HelpAboutSavedTargets).into_owned(),
                            format_integer(lang.locale, bundle.summary.saved_hosts as u64),
                        ))
                        .child(diag_stat_tile(
                            t(lang, MsgKey::HelpAboutActiveSessions).into_owned(),
                            t_fmt(
                                lang,
                                MsgKey::HelpDiagSessionsLive,
                                &[
                                    ("total", total_sess_str.as_str()),
                                    ("live", live_sess_str.as_str()),
                                ],
                            ),
                        ))
                        .child(diag_stat_tile(
                            t(lang, MsgKey::HelpDiagActiveProvider).into_owned(),
                            bundle.summary.active_provider.clone(),
                        ))
                        .child(diag_stat_tile(
                            t(lang, MsgKey::HelpDiagLocalFfmpeg).into_owned(),
                            t(
                                lang,
                                if bundle.summary.ffmpeg_available {
                                    MsgKey::HelpDiagFfmpegAvailable
                                } else {
                                    MsgKey::HelpDiagFfmpegMissing
                                },
                            )
                            .into_owned(),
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
                                .child(t(lang, MsgKey::HelpDiagCopyReport).into_owned()),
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
                                .child(t(lang, MsgKey::HelpDiagExportBundle).into_owned()),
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
                                    .child(t(lang, MsgKey::HelpDiagRevealExplorer).into_owned()),
                            )
                        }),
                ),
        ))
        .child(drawer_card(
            t_plural(lang, MsgKey::HelpDiagPreviewTitle, total_lines as u64, &[]),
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
                            let more = t_plural(
                                lang,
                                MsgKey::HelpDiagPreviewMore,
                                (total_lines - 28) as u64,
                                &[],
                            );
                            format!("{preview_lines}\n{more}")
                        } else {
                            preview_lines
                        }),
                )),
        ))
        .into_any_element()
}

fn diag_stat_tile(label: impl Into<gpui::SharedString>, value: String) -> impl IntoElement {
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
                .child(label.into()),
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
    let lang = wb.resolved_language;
    let selected = wb.help_license_section;
    let exported_path = wb.last_licenses_export.clone();
    let sections: [(HelpLicenseSection, String); 5] = [
        (HelpLicenseSection::Notice, "NOTICE".to_string()),
        (HelpLicenseSection::Apache2, "Apache-2.0".to_string()),
        (
            HelpLicenseSection::FontsIcons,
            t(lang, MsgKey::HelpLicTabFontsIcons).into_owned(),
        ),
        (HelpLicenseSection::Mpl2, "MPL-2.0".to_string()),
        (
            HelpLicenseSection::ThirdParty,
            t(lang, MsgKey::HelpLicTabAllCrates).into_owned(),
        ),
    ];

    let crate_count = versyxdesk_core::licenses::compiled_crate_count();
    let option_ext_ver = versyxdesk_core::licenses::option_ext_version();

    let (section_title, section_body, truncated_note): (String, String, Option<String>) =
        match selected {
            HelpLicenseSection::Notice => (
                t(lang, MsgKey::HelpLicSecNoticeTitle).into_owned(),
                versyxdesk_core::licenses::VERSYXDESK_NOTICE.to_string(),
                None,
            ),
            HelpLicenseSection::Apache2 => (
                t(lang, MsgKey::HelpLicSecApacheTitle).into_owned(),
                versyxdesk_core::licenses::VERSYXDESK_LICENSE.to_string(),
                None,
            ),
            HelpLicenseSection::FontsIcons => (
                t(lang, MsgKey::HelpLicSecFontsIconsTitle).into_owned(),
                versyxdesk_core::licenses::fonts_and_icons_licenses_excerpt().to_string(),
                None,
            ),
            HelpLicenseSection::Mpl2 => (
                t_fmt(
                    lang,
                    MsgKey::HelpLicSecMplTitle,
                    &[("version", option_ext_ver)],
                ),
                versyxdesk_core::licenses::mpl2_license_excerpt().to_string(),
                None,
            ),
            HelpLicenseSection::ThirdParty => {
                let full = versyxdesk_core::licenses::crates_licenses_excerpt();
                let total_lines = full.lines().count();
                let preview: String = full.lines().take(120).collect::<Vec<_>>().join("\n");
                let note = if total_lines > 120 {
                    let shown_str = format_integer(lang.locale, 120);
                    let total_str = format_integer(lang.locale, total_lines as u64);
                    let crates_str = format_integer(lang.locale, crate_count as u64);
                    Some(t_fmt(
                        lang,
                        MsgKey::HelpLicTruncatedNote,
                        &[
                            ("shown", shown_str.as_str()),
                            ("total", total_str.as_str()),
                            ("crates", crates_str.as_str()),
                        ],
                    ))
                } else {
                    None
                };
                (
                    t(lang, MsgKey::HelpLicSecThirdPartyTitle).into_owned(),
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
            t(lang, MsgKey::HelpLicComplianceCard).into_owned(),
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(kv_row(
                    t(lang, MsgKey::HelpLicVersyxLicense).into_owned(),
                    t(lang, MsgKey::HelpLicVersyxLicenseVal).into_owned(),
                ))
                .child(kv_row(
                    t(lang, MsgKey::HelpLicBundledFonts).into_owned(),
                    "Geist & Geist Mono · SIL OFL-1.1".into(),
                ))
                .child(kv_row(
                    t(lang, MsgKey::HelpLicBundledIcons).into_owned(),
                    "Lucide (ISC) · Feather (MIT)".into(),
                ))
                .child(kv_row(
                    t(lang, MsgKey::HelpLicWeakCopyleft).into_owned(),
                    t_fmt(
                        lang,
                        MsgKey::HelpLicWeakCopyleftVal,
                        &[("version", option_ext_ver)],
                    ),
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
                                .child(t(lang, MsgKey::HelpLicCopyFull).into_owned()),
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
                                .child(t(lang, MsgKey::HelpLicExportTxt).into_owned()),
                        )
                        .child(external_link_btn(
                            "help-lic-option-ext-src",
                            t(lang, MsgKey::HelpLicOptionExtSource).into_owned(),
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
                                    .child(t(lang, MsgKey::HelpDiagRevealExplorer).into_owned()),
                            )
                        }),
                ),
        ))
        .child(drawer_card(
            section_title,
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
