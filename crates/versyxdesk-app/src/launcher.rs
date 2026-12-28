use crate::assets::VersyxIcon;
use crate::state::VersyxDeskWorkbench;
use crate::theme::{self, SidebarTab};
use std::collections::BTreeMap;
use versyxdesk_core::desktop::session_manager::SESSION_MANAGER;
use versyxdesk_core::i18n::{self, MsgKey, ResolvedLanguage};
use versyxdesk_core::types::{
    HostProtocol, HostPublicConfig, HostReachabilityState, NativeTransportMode,
    RdpMonitorLayoutPreset,
};
use gpui::{
    AnyElement, Bounds, Context, Corners, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, canvas, div, linear_color_stop,
    linear_gradient, point, prelude::FluentBuilder as _, px, rgba, size,
};
use gpui_component::input::Input;
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::tooltip::Tooltip;
use gpui_component::{Icon, IconName};

pub fn render_launcher(
    wb: &VersyxDeskWorkbench,
    _window: &mut Window,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement {
    let lang = wb.resolved_language;
    let ollama_ok = wb
        .ollama_discovery
        .as_ref()
        .map(|o| o.reachable)
        .unwrap_or(false);
    let ollama_count = wb
        .ollama_discovery
        .as_ref()
        .map(|o| o.models.len())
        .unwrap_or(0);
    let ollama_vision = wb
        .ollama_discovery
        .as_ref()
        .map(|o| o.models.iter().filter(|m| m.capabilities.vision).count())
        .unwrap_or(0);

    let installed_harnesses: Vec<String> = wb
        .discovered_harnesses
        .iter()
        .filter(|h| h.found)
        .map(|h| h.name.to_string())
        .collect();

    let sandbox_host = if wb.is_sandbox_enabled() {
        wb.hosts
            .iter()
            .find(|h| h.protocol == HostProtocol::Sandbox)
            .cloned()
    } else {
        None
    };
    let real_hosts: Vec<HostPublicConfig> = wb
        .hosts
        .iter()
        .filter(|h| h.protocol != HostProtocol::Sandbox)
        .cloned()
        .collect();
    let real_hosts_count = real_hosts.len();

    // Collect distinct tags across all saved real hosts (case-insensitive dedup, sorted alphabetically)
    let mut tag_counts_map: BTreeMap<String, (String, usize)> = BTreeMap::new();
    for h in &real_hosts {
        if let Some(tags) = h.tags.as_deref() {
            let mut seen_this_host: Vec<String> = Vec::new();
            for t in tags {
                let low = t.to_lowercase();
                if seen_this_host.contains(&low) {
                    continue;
                }
                seen_this_host.push(low.clone());
                let entry = tag_counts_map
                    .entry(low)
                    .or_insert_with(|| (t.clone(), 0));
                entry.1 += 1;
            }
        }
    }
    let all_tags: Vec<(String, usize)> = tag_counts_map.into_values().collect();
    let search_query = wb.mc_search_input.read(cx).value().trim().to_string();
    let search_lower = search_query.to_lowercase();
    let selected_tag_lower = wb.mc_selected_tag.as_deref().map(str::to_lowercase);
    let has_active_filters = !search_lower.is_empty() || selected_tag_lower.is_some();

    let filtered_hosts: Vec<HostPublicConfig> = real_hosts
        .into_iter()
        .filter(|h| {
            if let Some(ref want_tag) = selected_tag_lower {
                let matches_tag = h
                    .tags
                    .as_deref()
                    .is_some_and(|tags| tags.iter().any(|t| t.to_lowercase() == *want_tag));
                if !matches_tag {
                    return false;
                }
            }
            if !search_lower.is_empty() {
                let name_hit = h.name.to_lowercase().contains(&search_lower);
                let host_hit = crate::state::format_host_port(&h.hostname, h.port)
                    .to_lowercase()
                    .contains(&search_lower);
                let desc_hit = h
                    .description
                    .as_deref()
                    .is_some_and(|d| d.to_lowercase().contains(&search_lower));
                let proto_localized = i18n::t(
                    lang,
                    match h.protocol {
                        HostProtocol::Native => MsgKey::CommonProtoNative,
                        HostProtocol::Rdp => MsgKey::CommonProtoRdp,
                        HostProtocol::Vnc => MsgKey::CommonProtoVnc,
                        HostProtocol::Sandbox => MsgKey::CommonProtoSandbox,
                    },
                )
                .to_lowercase();
                let proto_hit = format!("{:?}", h.protocol)
                    .to_lowercase()
                    .contains(&search_lower)
                    || proto_localized.contains(&search_lower);
                let tag_hit = h.tags.as_deref().is_some_and(|tags| {
                    tags.iter()
                        .any(|t| format!("#{t}").to_lowercase().contains(&search_lower))
                });
                if !(name_hit || host_hit || desc_hit || proto_hit || tag_hit) {
                    return false;
                }
            }
            true
        })
        .collect();
    let filtered_hosts_count = filtered_hosts.len();
    let group_by_tag = wb.mc_group_by_tag && selected_tag_lower.is_none() && !all_tags.is_empty();
    let targets_body: AnyElement = if filtered_hosts.is_empty() && has_active_filters {
        div()
            .w_full()
            .rounded(px(theme::RADIUS_MD))
            .bg(theme::bg_card())
            .border_1()
            .border_color(theme::border_subtle())
            .px(px(20.))
            .py(px(28.))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .text_size(px(theme::TEXT_SM))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(theme::text_primary())
                    .child(i18n::t(lang, MsgKey::LauncherTargetsEmptyFiltered).into_owned()),
            )
            .child(
                div()
                    .id("mc-clear-filters-btn")
                    .px(px(10.))
                    .py(px(5.))
                    .rounded(px(theme::RADIUS_SM))
                    .bg(theme::bg_pill())
                    .border_1()
                    .border_color(theme::border_hairline())
                    .text_size(px(theme::TEXT_XS))
                    .text_color(theme::text_primary())
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::bg_pill_hover()).text_color(theme::text_white()))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.clear_mc_filters(window, cx);
                    }))
                    .child(i18n::t(lang, MsgKey::LauncherTargetsClearFilters).into_owned()),
            )
            .into_any_element()
    } else if group_by_tag {
        let mut grouped: BTreeMap<String, (String, Vec<HostPublicConfig>)> = BTreeMap::new();
        let mut untagged: Vec<HostPublicConfig> = Vec::new();
        for h in filtered_hosts {
            if let Some(first_tag) = h.tags.as_deref().and_then(|t| t.first()) {
                let key = first_tag.to_lowercase();
                let entry = grouped
                    .entry(key)
                    .or_insert_with(|| (first_tag.clone(), Vec::new()));
                entry.1.push(h);
            } else {
                untagged.push(h);
            }
        }
        let mut sections: Vec<(String, Vec<HostPublicConfig>)> =
            grouped.into_values().collect();
        if !untagged.is_empty() {
            sections.push((i18n::t(lang, MsgKey::CommonUntagged).into_owned(), untagged));
        }
        let mut card_ix = 0usize;
        let group_els: Vec<AnyElement> = sections
            .into_iter()
            .map(|(group_label, members)| {
                let member_count = members.len();
                let cards: Vec<_> = members
                    .into_iter()
                    .map(|h| {
                        let ix = card_ix;
                        card_ix += 1;
                        render_host_card(wb, ix, h, cx)
                    })
                    .collect();
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(theme::TEXT_2XS))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(theme::text_secondary())
                                    .child(format!("{} ({member_count})", group_label.to_uppercase())),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .grid()
                            .grid_cols(2)
                            .gap(px(14.))
                            .children(cards),
                    )
                    .into_any_element()
            })
            .collect();
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(18.))
            .children(group_els)
            .when(!has_active_filters, |col| {
                col.child(render_add_target_card(lang, cx))
            })
            .into_any_element()
    } else {
        let host_cards: Vec<_> = filtered_hosts
            .into_iter()
            .enumerate()
            .map(|(ix, host)| render_host_card(wb, ix, host, cx))
            .collect();
        div()
            .w_full()
            .grid()
            .grid_cols(2)
            .gap(px(14.))
            .children(host_cards)
            .when(!has_active_filters, |grid| {
                grid.child(render_add_target_card(lang, cx))
            })
            .into_any_element()
    };

    div()
        .relative()
        .size_full()
        .flex()
        .flex_col()
        .min_h(px(0.))
        .overflow_hidden()
        .bg(theme::bg_app())
        // Subtle monochrome light sheen at top edge — "Light is the accent."
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(px(220.))
                .bg(linear_gradient(
                    180.,
                    linear_color_stop(rgba(0xffffff0b), 0.),
                    linear_color_stop(rgba(0x06060600), 1.),
                )),
        )
        .child(
            div()
                .id("launcher-scroll")
                .size_full()
                .overflow_y_scrollbar()
                .child(
                    div()
                        .w_full()
                        .flex()
                        .justify_center()
                        .px(px(32.))
                        .py(px(32.))
                        .child(
                            div()
                                .w_full()
                                .max_w(px(1040.))
                                .flex()
                                .flex_col()
                                .gap(px(28.))
                                // ---------------- 1. HERO HEADER ----------------
                                .child({
                                    let lang_trigger_label =
                                        crate::language_picker::language_trigger_label(
                                            wb.resolved_language,
                                        );
                                    let lang_tooltip = versyxdesk_core::i18n::t(
                                        wb.resolved_language,
                                        versyxdesk_core::i18n::MsgKey::LangPickerTriggerTooltip,
                                    )
                                    .into_owned();
                                    let lang_open = matches!(
                                        wb.active_chrome_popover,
                                        Some(crate::state::ActiveChromePopover::LanguagePicker)
                                    );
                                    let lang_trigger_bounds = wb.mc_language_trigger_bounds.clone();
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .items_end()
                                        .justify_between()
                                        .gap_4()
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w(px(280.))
                                                .flex()
                                                .flex_col()
                                                .gap(px(8.))
                                                .child(
                                                    div()
                                                        .text_size(px(theme::TEXT_DISPLAY))
                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                        .text_color(theme::text_white())
                                                        .child("VersyxDesk"),
                                                )
                                                .child(
                                                    div()
                                                        .max_w(px(640.))
                                                        .text_size(px(theme::TEXT_BASE))
                                                        .text_color(theme::text_secondary())
                                                        .child(
                                                            i18n::t(
                                                                lang,
                                                                MsgKey::LauncherHeroSubtitle,
                                                            )
                                                            .into_owned(),
                                                        ),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .min_w_0()
                                                .max_w_full()
                                                .flex()
                                                .flex_wrap()
                                                .items_center()
                                                .gap(px(8.))
                                                .child(
                                                    div()
                                                        .id("mc-language-picker-cta")
                                                        .relative()
                                                        .flex_none()
                                                        .h(px(32.))
                                                        .max_w(px(164.))
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(6.))
                                                        .px(px(10.))
                                                        .rounded(px(theme::RADIUS_SM))
                                                        .bg(if lang_open {
                                                            theme::bg_selected()
                                                        } else {
                                                            theme::bg_card()
                                                        })
                                                        .border_1()
                                                        .border_color(if lang_open {
                                                            theme::border_strong()
                                                        } else {
                                                            theme::border_hairline()
                                                        })
                                                        .font(theme::ui_font_for_locale(
                                                            wb.resolved_language.locale,
                                                        ))
                                                        .text_size(px(theme::TEXT_XS))
                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                        .text_color(if lang_open {
                                                            theme::text_white()
                                                        } else {
                                                            theme::text_secondary()
                                                        })
                                                        .cursor_pointer()
                                                        .hover(|s| {
                                                            s.bg(theme::bg_pill_hover())
                                                                .border_color(theme::border_strong())
                                                                .text_color(theme::text_white())
                                                        })
                                                        .tooltip(move |window, cx| {
                                                            Tooltip::new(lang_tooltip.clone())
                                                                .build(window, cx)
                                                        })
                                                        .on_click(cx.listener(
                                                            |this, evt: &gpui::ClickEvent, window, cx| {
                                                                let (anchor_x, anchor_y) = if let Some(b) =
                                                                    this.mc_language_trigger_bounds.get()
                                                                {
                                                                    let right: f32 =
                                                                        (b.origin.x + b.size.width).into();
                                                                    let bottom: f32 =
                                                                        (b.origin.y + b.size.height).into();
                                                                    (right, bottom + 4.0)
                                                                } else {
                                                                    let x: f32 = evt.position().x.into();
                                                                    let y: f32 = evt.position().y.into();
                                                                    (x + 120.0, y + 18.0)
                                                                };
                                                                this.toggle_chrome_popover_anchored(
                                                                    crate::state::ActiveChromePopover::LanguagePicker,
                                                                    Some(anchor_x),
                                                                    Some(anchor_y),
                                                                    None,
                                                                    window,
                                                                    cx,
                                                                );
                                                            },
                                                        ))
                                                        .child(
                                                            Icon::new(IconName::Globe)
                                                                .size(px(12.5))
                                                                .text_color(theme::text_muted()),
                                                        )
                                                        .child(
                                                            div()
                                                                .min_w_0()
                                                                .truncate()
                                                                .child(lang_trigger_label),
                                                        )
                                                        .child(
                                                            Icon::new(IconName::ChevronDown)
                                                                .size(px(11.))
                                                                .text_color(theme::text_dim()),
                                                        )
                                                        .child(
                                                            canvas(
                                                                |bounds, _, _| bounds,
                                                                move |bounds, _, _, _| {
                                                                    lang_trigger_bounds
                                                                        .set(Some(bounds));
                                                                },
                                                            )
                                                            .absolute()
                                                            .inset_0(),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .id("mc-command-palette-cta")
                                                        .flex_none()
                                                        .h(px(32.))
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(6.))
                                                        .px(px(10.))
                                                        .rounded(px(theme::RADIUS_SM))
                                                        .bg(theme::bg_card())
                                                        .border_1()
                                                        .border_color(theme::border_hairline())
                                                        .text_size(px(theme::TEXT_XS))
                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                        .text_color(theme::text_secondary())
                                                        .cursor_pointer()
                                                        .hover(|s| {
                                                            s.bg(theme::bg_pill_hover())
                                                                .border_color(theme::border_strong())
                                                                .text_color(theme::text_white())
                                                        })
                                                        .on_click(cx.listener(
                                                            |this, _, window, cx| {
                                                                this.toggle_command_palette(
                                                                    window, cx,
                                                                );
                                                            },
                                                        ))
                                                        .child(
                                                            Icon::new(IconName::Search)
                                                                .size(px(12.5))
                                                                .text_color(theme::text_muted()),
                                                        )
                                                        .child(
                                                            i18n::t(
                                                                lang,
                                                                MsgKey::LauncherCtaCommands,
                                                            )
                                                            .into_owned(),
                                                        )
                                                        .child(
                                                            div()
                                                                .px(px(4.))
                                                                .py(px(1.))
                                                                .rounded(px(theme::RADIUS_XS))
                                                                .bg(theme::bg_input())
                                                                .font_family(theme::MONO_FONT)
                                                                .text_size(px(9.5))
                                                                .text_color(theme::text_dim())
                                                                .child("Ctrl+K"),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .id("mc-fleet-playbook-cta")
                                                        .flex_none()
                                                        .h(px(32.))
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(6.))
                                                        .px(px(12.))
                                                        .rounded(px(theme::RADIUS_SM))
                                                        .bg(if wb.fleet_drawer.is_some() {
                                                            theme::bg_selected()
                                                        } else {
                                                            theme::bg_pill()
                                                        })
                                                        .border_1()
                                                        .border_color(if wb.fleet_drawer.is_some() {
                                                            theme::border_strong()
                                                        } else {
                                                            theme::border_subtle()
                                                        })
                                                        .text_size(px(theme::TEXT_SM))
                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                        .text_color(theme::text_primary())
                                                        .cursor_pointer()
                                                        .hover(|s| {
                                                            s.bg(theme::bg_pill_hover())
                                                                .text_color(theme::text_white())
                                                        })
                                                        .on_click(cx.listener(
                                                            |this, _, window, cx| {
                                                                if this.fleet_drawer.is_some() {
                                                                    this.close_fleet_dispatch(cx);
                                                                } else {
                                                                    this.open_fleet_dispatch(
                                                                        None, window, cx,
                                                                    );
                                                                }
                                                            },
                                                        ))
                                                        .child(
                                                            Icon::new(IconName::Bot)
                                                                .size(px(13.5))
                                                                .text_color(theme::text_secondary()),
                                                        )
                                                        .child(
                                                            i18n::t(lang, MsgKey::LauncherCtaFleet)
                                                                .into_owned(),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .id("mc-add-pc-cta")
                                                        .flex_none()
                                                        .h(px(32.))
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(6.))
                                                        .px(px(12.))
                                                        .rounded(px(theme::RADIUS_SM))
                                                        .bg(theme::btn_elevated_bg())
                                                        .text_size(px(theme::TEXT_SM))
                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                        .text_color(theme::text_white())
                                                        .cursor_pointer()
                                                        .hover(|s| {
                                                            s.bg(theme::btn_elevated_hover())
                                                        })
                                                        .on_click(cx.listener(
                                                            |this, _, window, cx| {
                                                                this.open_new_host_modal(
                                                                    window, cx,
                                                                );
                                                            },
                                                        ))
                                                        .child(
                                                            Icon::new(IconName::Plus)
                                                                .size(px(14.))
                                                                .text_color(theme::text_primary()),
                                                        )
                                                        .child(
                                                            i18n::t(lang, MsgKey::LauncherCtaAddPc)
                                                                .into_owned(),
                                                        ),
                                                ),
                                        )
                                })
                                // Optional cross-account DPAPI unseal warning banner
                                .when(!wb.vault_status.unseal_warnings.is_empty(), |col| {
                                    let count = wb.vault_status.unseal_warnings.len();
                                    col.child(
                                        div()
                                            .w_full()
                                            .px(px(14.))
                                            .py(px(10.))
                                            .rounded(px(theme::RADIUS_SM))
                                            .bg(theme::amber_bg_dark())
                                            .border_1()
                                            .border_color(theme::amber_border())
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(12.))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .text_size(px(theme::TEXT_XS))
                                                    .text_color(theme::amber_200())
                                                    .child(i18n::t_plural(
                                                        lang,
                                                        MsgKey::LauncherVaultUnsealWarning,
                                                        count as u64,
                                                        &[],
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .id("mc-open-vault-warn")
                                                    .flex_none()
                                                    .px(px(10.))
                                                    .py(px(5.))
                                                    .rounded(px(theme::RADIUS_SM))
                                                    .bg(theme::bg_app())
                                                    .border_1()
                                                    .border_color(theme::amber_border())
                                                    .cursor_pointer()
                                                    .hover(|s| s.bg(theme::bg_hover()))
                                                    .text_size(px(theme::TEXT_XS))
                                                    .font_weight(gpui::FontWeight::MEDIUM)
                                                    .text_color(theme::text_white())
                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                        this.open_vault_modal(
                                                            crate::state::VaultModalTab::VaultLock,
                                                            window,
                                                            cx,
                                                        );
                                                    }))
                                                    .child(
                                                        i18n::t(lang, MsgKey::LauncherVaultCta)
                                                            .into_owned(),
                                                    ),
                                            ),
                                    )
                                })
                                // Smart Alerts Banner (Region Watcher notifications across open sessions)
                                .when(!wb.watcher_alerts.is_empty(), |col| {
                                    let count = wb.watcher_alerts.len();
                                    let count_str = count.to_string();
                                    col.child(
                                        div()
                                            .w_full()
                                            .rounded(px(theme::RADIUS_MD))
                                            .bg(rgba(0x09160ef2))
                                            .border_1()
                                            .border_color(theme::signal_live_border())
                                            .p(px(10.))
                                            .flex()
                                            .flex_col()
                                            .gap(px(6.))
                                            .child(
                                                div()
                                                    .w_full()
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(6.))
                                                            .child(
                                                                div()
                                                                    .size(px(6.5))
                                                                    .rounded_full()
                                                                    .bg(theme::signal_live()),
                                                            )
                                                            .child(
                                                                div()
                                                                    .font_family(theme::MONO_FONT)
                                                                    .text_size(px(theme::TEXT_2XS))
                                                                    .font_weight(
                                                                        gpui::FontWeight::SEMIBOLD,
                                                                    )
                                                                    .text_color(
                                                                        theme::signal_live_text(),
                                                                    )
                                                                    .child(i18n::t_fmt(
                                                                        lang,
                                                                        MsgKey::LauncherAlertsHeader,
                                                                        &[(
                                                                            "count",
                                                                            count_str.as_str(),
                                                                        )],
                                                                    )),
                                                            ),
                                                    )
                                                    .child(
                                                        div()
                                                            .id("mc-alerts-clear")
                                                            .text_size(px(10.))
                                                            .text_color(theme::text_muted())
                                                            .cursor_pointer()
                                                            .hover(|s| {
                                                                s.text_color(theme::text_white())
                                                            })
                                                            .on_click(cx.listener(
                                                                |this, _, _, cx| {
                                                                    this.clear_all_watcher_alerts(
                                                                        cx,
                                                                    );
                                                                },
                                                            ))
                                                            .child(
                                                                i18n::t(lang, MsgKey::CommonClearAll)
                                                                    .into_owned(),
                                                            ),
                                                    ),
                                            )
                                            .children(wb.watcher_alerts.iter().take(3).enumerate().map(
                                                |(ix, alert)| {
                                                    let sid_jump = alert.session_id.clone();
                                                    let aid_dismiss = alert.alert_id.clone();
                                                    let host_name = alert.host_name.clone();
                                                    let summary = match alert
                                                        .ocr_snippet
                                                        .as_deref()
                                                        .filter(|s| !s.is_empty())
                                                    {
                                                        Some(snip) => format!(
                                                            "{}: {} ({snip})",
                                                            alert.watcher_name, alert.summary
                                                        ),
                                                        None => format!(
                                                            "{}: {}",
                                                            alert.watcher_name, alert.summary
                                                        ),
                                                    };
                                                    div()
                                                        .w_full()
                                                        .min_w_0()
                                                        .px(px(8.))
                                                        .py(px(5.))
                                                        .rounded(px(theme::RADIUS_SM))
                                                        .bg(theme::bg_card())
                                                        .border_1()
                                                        .border_color(theme::border_subtle())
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
                                                                        .max_w(px(140.))
                                                                        .truncate()
                                                                        .text_size(px(
                                                                            theme::TEXT_XS,
                                                                        ))
                                                                        .font_weight(
                                                                            gpui::FontWeight::MEDIUM,
                                                                        )
                                                                        .text_color(
                                                                            theme::text_white(),
                                                                        )
                                                                        .child(host_name),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .flex_1()
                                                                        .min_w_0()
                                                                        .truncate()
                                                                        .font_family(
                                                                            theme::MONO_FONT,
                                                                        )
                                                                        .text_size(px(
                                                                            theme::TEXT_XS,
                                                                        ))
                                                                        .text_color(
                                                                            theme::text_secondary(),
                                                                        )
                                                                        .child(summary),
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
                                                                        .id(("mc-alert-jump", ix))
                                                                        .px(px(7.))
                                                                        .py(px(2.))
                                                                        .rounded(px(
                                                                            theme::RADIUS_XS,
                                                                        ))
                                                                        .bg(theme::signal_live_bg())
                                                                        .text_size(px(10.))
                                                                        .font_weight(
                                                                            gpui::FontWeight::MEDIUM,
                                                                        )
                                                                        .text_color(
                                                                            theme::signal_live_text(
                                                                            ),
                                                                        )
                                                                        .cursor_pointer()
                                                                        .hover(|s| {
                                                                            s.bg(rgba(0x22c55e33))
                                                                        })
                                                                        .on_click(cx.listener(
                                                                            move |this,
                                                                                  _,
                                                                                  window,
                                                                                  cx| {
                                                                                this.jump_to_session(
                                                                                    &sid_jump,
                                                                                    false,
                                                                                    window,
                                                                                    cx,
                                                                                );
                                                                            },
                                                                        ))
                                                                        .child(
                                                                            i18n::t(
                                                                                lang,
                                                                                MsgKey::CommonJump,
                                                                            )
                                                                            .into_owned(),
                                                                        ),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .id(("mc-alert-del", ix))
                                                                        .size(px(18.))
                                                                        .rounded(px(
                                                                            theme::RADIUS_XS,
                                                                        ))
                                                                        .flex()
                                                                        .items_center()
                                                                        .justify_center()
                                                                        .text_color(
                                                                            theme::text_dim(),
                                                                        )
                                                                        .cursor_pointer()
                                                                        .hover(|s| {
                                                                            s.bg(
                                                                                theme::bg_pill_hover(
                                                                                ),
                                                                            )
                                                                            .text_color(
                                                                                theme::text_white(),
                                                                            )
                                                                        })
                                                                        .on_click(cx.listener(
                                                                            move |this, _, _, cx| {
                                                                                this.dismiss_watcher_alert(
                                                                                    &aid_dismiss,
                                                                                    cx,
                                                                                );
                                                                            },
                                                                        ))
                                                                        .child(
                                                                            Icon::new(
                                                                                IconName::Close,
                                                                            )
                                                                            .size(px(10.)),
                                                                        ),
                                                                ),
                                                        )
                                                },
                                            )),
                                    )
                                })
                                // Unified Cross-Session Pending Approvals Queue (visible even while on Mission Control)
                                .when(!wb.all_pending_approvals.is_empty(), |col| {
                                    col.child(
                                        crate::sidebar::agent_tab::render_unified_approvals_card(
                                            wb, "mc", cx,
                                        ),
                                    )
                                })
                                // Multi-Host Fleet Playbook Dispatch & Progress Panel (Mission Control inline)
                                .when(
                                    wb.fleet_drawer.is_some() || !wb.fleet_runs.is_empty(),
                                    |col| {
                                        col.child(
                                            crate::sidebar::agent_tab::render_fleet_dispatch_panel(
                                                wb, "mc", cx,
                                            ),
                                        )
                                    },
                                )
                                // ---------------- 2. LIVE TELEMETRY STRIP (3 EQUAL CARDS) ----------------
                                .child(
                                    div()
                                        .w_full()
                                        .grid()
                                        .grid_cols(3)
                                        .gap(px(12.))
                                        // Card 1: Direct Native Engine
                                        .child(
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .rounded(px(theme::RADIUS_MD))
                                                .bg(theme::bg_card())
                                                .border_1()
                                                .border_color(theme::border_hairline())
                                                .p(px(14.))
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .gap_2()
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .flex()
                                                        .items_center()
                                                        .gap_3()
                                                        .min_w_0()
                                                        .child(
                                                            div()
                                                                .size(px(34.))
                                                                .flex_none()
                                                                .rounded(px(theme::RADIUS_SM))
                                                                .bg(theme::bg_pill())
                                                                .flex()
                                                                .items_center()
                                                                .justify_center()
                                                                .child(
                                                                    Icon::new(IconName::Globe)
                                                                        .size(px(16.))
                                                                        .text_color(theme::text_primary()),
                                                                ),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex_1()
                                                                .flex()
                                                                .flex_col()
                                                                .gap(px(2.))
                                                                .min_w_0()
                                                                .child(
                                                                    div()
                                                                        .w_full()
                                                                        .truncate()
                                                                        .text_size(px(theme::TEXT_SM))
                                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                                        .text_color(theme::text_primary())
                                                                        .child(
                                                                            i18n::t(
                                                                                lang,
                                                                                MsgKey::LauncherTelemetryNativeTitle,
                                                                            )
                                                                            .into_owned(),
                                                                        ),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .w_full()
                                                                        .truncate()
                                                                        .font_family(theme::MONO_FONT)
                                                                        .text_size(px(theme::TEXT_XS))
                                                                        .text_color(theme::text_muted())
                                                                        .child("Versyx Native · RDP · VNC"),
                                                                ),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .id("mc-refresh-telemetry")
                                                        .flex_none()
                                                        .p(px(6.))
                                                        .rounded(px(theme::RADIUS_SM))
                                                        .cursor_pointer()
                                                        .hover(|s| s.bg(theme::bg_hover()))
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.trigger_discovery(cx);
                                                            this.show_toast(
                                                                i18n::t(
                                                                    this.resolved_language,
                                                                    MsgKey::LauncherTelemetryRefreshToast,
                                                                )
                                                                .into_owned(),
                                                                "info",
                                                                cx,
                                                            );
                                                        }))
                                                        .child(
                                                            Icon::new(IconName::Redo2)
                                                                .size(px(14.))
                                                                .text_color(theme::text_muted()),
                                                        ),
                                                ),
                                        )
                                        // Card 2: Local Ollama
                                        .child(
                                            div()
                                                .id("mc-card-ollama")
                                                .w_full()
                                                .min_w_0()
                                                .rounded(px(theme::RADIUS_MD))
                                                .bg(theme::bg_card())
                                                .border_1()
                                                .border_color(theme::border_hairline())
                                                .p(px(14.))
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .gap_2()
                                                .cursor_pointer()
                                                .hover(|s| {
                                                    s.bg(theme::bg_card_hover())
                                                        .border_color(theme::border_strong())
                                                })
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.show_sidebar = true;
                                                    this.sidebar_tab = SidebarTab::Providers;
                                                    this.providers_subtab =
                                                        crate::theme::ProvidersSubTab::Ollama;
                                                    cx.notify();
                                                }))
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .flex()
                                                        .items_center()
                                                        .gap_3()
                                                        .min_w_0()
                                                        .child(
                                                            div()
                                                                .size(px(34.))
                                                                .flex_none()
                                                                .rounded(px(theme::RADIUS_SM))
                                                                .bg(theme::bg_pill())
                                                                .flex()
                                                                .items_center()
                                                                .justify_center()
                                                                .child(
                                                                    Icon::new(IconName::Bot)
                                                                        .size(px(16.))
                                                                        .text_color(theme::text_primary()),
                                                                ),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex_1()
                                                                .flex()
                                                                .flex_col()
                                                                .gap(px(2.))
                                                                .min_w_0()
                                                                .child(
                                                                    div()
                                                                        .w_full()
                                                                        .truncate()
                                                                        .text_size(px(theme::TEXT_SM))
                                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                                        .text_color(theme::text_primary())
                                                                        .child(
                                                                            i18n::t(
                                                                                lang,
                                                                                MsgKey::LauncherTelemetryOllamaTitle,
                                                                            )
                                                                            .into_owned(),
                                                                        ),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .w_full()
                                                                        .truncate()
                                                                        .font_family(theme::MONO_FONT)
                                                                        .text_size(px(theme::TEXT_XS))
                                                                        .text_color(theme::text_muted())
                                                                        .child(if ollama_ok {
                                                                            let vis = ollama_vision.to_string();
                                                                            i18n::t_plural(
                                                                                lang,
                                                                                MsgKey::LauncherTelemetryOllamaSummary,
                                                                                ollama_count as u64,
                                                                                &[("vision", vis.as_str())],
                                                                            )
                                                                        } else {
                                                                            i18n::t(
                                                                                lang,
                                                                                MsgKey::LauncherTelemetryOllamaUnreachable,
                                                                            )
                                                                            .into_owned()
                                                                        }),
                                                                ),
                                                        ),
                                                )
                                                .child(div().flex_none().size(px(8.)).rounded_full().bg(
                                                    if ollama_ok {
                                                        theme::signal_live()
                                                    } else {
                                                        theme::text_dim()
                                                    },
                                                )),
                                        )
                                        // Card 3: Local CLI Harnesses
                                        .child(
                                            div()
                                                .id("mc-card-harnesses")
                                                .w_full()
                                                .min_w_0()
                                                .rounded(px(theme::RADIUS_MD))
                                                .bg(theme::bg_card())
                                                .border_1()
                                                .border_color(theme::border_hairline())
                                                .p(px(14.))
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .gap_2()
                                                .cursor_pointer()
                                                .hover(|s| {
                                                    s.bg(theme::bg_card_hover())
                                                        .border_color(theme::border_strong())
                                                })
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.show_sidebar = true;
                                                    this.sidebar_tab = SidebarTab::Providers;
                                                    this.providers_subtab =
                                                        crate::theme::ProvidersSubTab::LocalHarness;
                                                    cx.notify();
                                                }))
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .flex()
                                                        .items_center()
                                                        .gap_3()
                                                        .min_w_0()
                                                        .child(
                                                            div()
                                                                .size(px(34.))
                                                                .flex_none()
                                                                .rounded(px(theme::RADIUS_SM))
                                                                .bg(theme::bg_pill())
                                                                .flex()
                                                                .items_center()
                                                                .justify_center()
                                                                .child(
                                                                    Icon::new(IconName::SquareTerminal)
                                                                        .size(px(16.))
                                                                        .text_color(theme::text_primary()),
                                                                ),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex_1()
                                                                .flex()
                                                                .flex_col()
                                                                .gap(px(2.))
                                                                .min_w_0()
                                                                .child(
                                                                    div()
                                                                        .w_full()
                                                                        .truncate()
                                                                        .text_size(px(theme::TEXT_SM))
                                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                                        .text_color(theme::text_primary())
                                                                        .child(
                                                                            i18n::t(
                                                                                lang,
                                                                                MsgKey::LauncherTelemetryHarnessesTitle,
                                                                            )
                                                                            .into_owned(),
                                                                        ),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .w_full()
                                                                        .truncate()
                                                                        .font_family(theme::MONO_FONT)
                                                                        .text_size(px(theme::TEXT_XS))
                                                                        .text_color(theme::text_muted())
                                                                        .child(if installed_harnesses.is_empty() {
                                                                            i18n::t(
                                                                                lang,
                                                                                if wb.harnesses_scanned {
                                                                                    MsgKey::LauncherTelemetryHarnessesNone
                                                                                } else {
                                                                                    MsgKey::LauncherTelemetryHarnessesScanning
                                                                                },
                                                                            )
                                                                            .into_owned()
                                                                        } else {
                                                                            installed_harnesses.join(", ")
                                                                        }),
                                                                ),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .flex_none()
                                                        .px(px(7.))
                                                        .py(px(2.))
                                                        .rounded(px(theme::RADIUS_XS))
                                                        .bg(theme::bg_selected())
                                                        .font_family(theme::MONO_FONT)
                                                        .text_size(px(theme::TEXT_XS))
                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                        .text_color(theme::text_primary())
                                                        .child(installed_harnesses.len().to_string()),
                                                ),
                                        ),
                                )
                                // ---------------- 3. ACTIVE PERSISTENT SESSIONS ----------------
                                .when(!wb.sessions.is_empty(), |col| {
                                    col.child(
                                        div()
                                            .w_full()
                                            .rounded(px(theme::RADIUS_MD))
                                            .bg(theme::bg_topbar())
                                            .border_1()
                                            .border_color(theme::border_strong())
                                            .p(px(16.))
                                            .flex()
                                            .flex_col()
                                            .gap(px(12.))
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .gap_2()
                                                            .child(
                                                                div()
                                                                    .size(px(7.))
                                                                    .rounded_full()
                                                                    .bg(theme::signal_live()),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(px(theme::TEXT_BASE))
                                                                    .font_weight(gpui::FontWeight::MEDIUM)
                                                                    .text_color(theme::text_white())
                                                                    .child(
                                                                        i18n::t(
                                                                            lang,
                                                                            MsgKey::LauncherSessionsTitle,
                                                                        )
                                                                        .into_owned(),
                                                                    ),
                                                            )
                                                            .child(
                                                                div()
                                                                    .font_family(theme::MONO_FONT)
                                                                    .text_size(px(theme::TEXT_XS))
                                                                    .text_color(theme::text_muted())
                                                                    .child(
                                                                        i18n::t(
                                                                            lang,
                                                                            MsgKey::LauncherSessionsSubtitle,
                                                                        )
                                                                        .into_owned(),
                                                                    ),
                                                            ),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .grid()
                                                    .grid_cols(2)
                                                    .gap(px(12.))
                                                    .children(wb.sessions.iter().enumerate().map(
                                                        |(ix, sess)| {
                                                            let sid = sess.id.clone();
                                                            let sid_thumb = sess.id.clone();
                                                            let sid_end = sess.id.clone();
                                                            let is_headless =
                                                                wb.active_session_id.as_deref()
                                                                    != Some(sess.id.as_str());
                                                            let dvr_count_str = i18n::t_plural(
                                                                lang,
                                                                MsgKey::LauncherSessionsDvrCount,
                                                                sess.timeline_count as u64,
                                                                &[],
                                                            );
                                                            let thumb_img = wb
                                                                .session_thumbnails
                                                                .get(&sess.id)
                                                                .map(|(_, img)| img.clone());
                                                            let dot_col = if sess.connected {
                                                                theme::signal_live()
                                                            } else if sess.reconnect.is_some() {
                                                                theme::amber_400()
                                                            } else {
                                                                theme::rose_400()
                                                            };
                                                            let status_lbl = i18n::t(
                                                                lang,
                                                                if sess.connected {
                                                                    if is_headless {
                                                                        MsgKey::LauncherSessionsBadgeHeadless
                                                                    } else {
                                                                        MsgKey::LauncherSessionsBadgeLive
                                                                    }
                                                                } else if sess.reconnect.is_some() {
                                                                    MsgKey::LauncherSessionsBadgeReconnecting
                                                                } else {
                                                                    MsgKey::LauncherSessionsBadgeDisconnected
                                                                },
                                                            )
                                                            .into_owned();
                                                            let mon_count = wb.session_active_monitor_count(sess);
                                                            let res_label = format!(
                                                                "{}×{}",
                                                                sess.width, sess.height
                                                            );
                                                            div()
                                                                .w_full()
                                                                .min_w_0()
                                                                .rounded(px(theme::RADIUS_SM))
                                                                .bg(theme::bg_card())
                                                                .border_1()
                                                                .border_color(theme::border_hairline())
                                                                .p(px(10.))
                                                                .flex()
                                                                .flex_col()
                                                                .gap(px(8.))
                                                                // Live 320×180 session thumbnail preview (direct window.paint_image, never gpui::Img)
                                                                .child(
                                                                    div()
                                                                        .id(("attach-sess-thumb", ix))
                                                                        .relative()
                                                                        .w_full()
                                                                        .h(px(148.))
                                                                        .rounded(px(theme::RADIUS_XS))
                                                                        .bg(rgba(0x050505ff))
                                                                        .border_1()
                                                                        .border_color(theme::border_subtle())
                                                                        .overflow_hidden()
                                                                        .cursor_pointer()
                                                                        .hover(|s| s.border_color(theme::border_strong()))
                                                                        .on_click(cx.listener(
                                                                            move |this, _, window, cx| {
                                                                                if let Some(s) =
                                                                                    SESSION_MANAGER.get_session(&sid_thumb)
                                                                                {
                                                                                    this.attach_session(s, window, cx);
                                                                                }
                                                                            },
                                                                        ))
                                                                        .child(if let Some(img) = thumb_img {
                                                                            canvas(
                                                                                |bounds, _, _| bounds,
                                                                                move |bounds, _, window, _| {
                                                                                    let bw: f32 = bounds.size.width.into();
                                                                                    let bh: f32 = bounds.size.height.into();
                                                                                    let ox: f32 = bounds.origin.x.into();
                                                                                    let oy: f32 = bounds.origin.y.into();
                                                                                    if bw <= 1.0 || bh <= 1.0 {
                                                                                        return;
                                                                                    }
                                                                                    let sz = img.size(0);
                                                                                    let iw = sz.width.0.max(1) as f32;
                                                                                    let ih = sz.height.0.max(1) as f32;
                                                                                    let scale = (bw / iw).min(bh / ih);
                                                                                    let dw = (iw * scale).max(1.0);
                                                                                    let dh = (ih * scale).max(1.0);
                                                                                    let dx = ox + (bw - dw) * 0.5;
                                                                                    let dy = oy + (bh - dh) * 0.5;
                                                                                    let dst = Bounds::new(
                                                                                        point(px(dx), px(dy)),
                                                                                        size(px(dw), px(dh)),
                                                                                    );
                                                                                    let _ = window.paint_image(
                                                                                        dst,
                                                                                        dst,
                                                                                        Corners::default(),
                                                                                        img.clone(),
                                                                                        0,
                                                                                        false,
                                                                                    );
                                                                                },
                                                                            )
                                                                            .size_full()
                                                                            .into_any_element()
                                                                        } else {
                                                                            div()
                                                                                .size_full()
                                                                                .flex()
                                                                                .flex_col()
                                                                                .items_center()
                                                                                .justify_center()
                                                                                .gap(px(4.))
                                                                                .child(
                                                                                    Icon::new(IconName::Globe)
                                                                                        .size(px(18.))
                                                                                        .text_color(theme::text_dim()),
                                                                                )
                                                                                .child(
                                                                                    div()
                                                                                        .font_family(theme::MONO_FONT)
                                                                                        .text_size(px(theme::TEXT_2XS))
                                                                                        .text_color(theme::text_dim())
                                                                                        .child(
                                                                                            i18n::t(
                                                                                                lang,
                                                                                                if sess.connected {
                                                                                                    MsgKey::LauncherSessionsCapturingPreview
                                                                                                } else {
                                                                                                    MsgKey::LauncherSessionsAwaitingConn
                                                                                                },
                                                                                            )
                                                                                            .into_owned(),
                                                                                        ),
                                                                                )
                                                                                .into_any_element()
                                                                        })
                                                                        // Top-left status badge
                                                                        .child(
                                                                            div()
                                                                                .absolute()
                                                                                .top(px(6.))
                                                                                .left(px(6.))
                                                                                .px(px(6.))
                                                                                .py(px(2.))
                                                                                .rounded(px(theme::RADIUS_XS))
                                                                                .bg(rgba(0x0a0a0ad8))
                                                                                .border_1()
                                                                                .border_color(theme::border_subtle())
                                                                                .flex()
                                                                                .items_center()
                                                                                .gap(px(5.))
                                                                                .child(
                                                                                    div()
                                                                                        .flex_none()
                                                                                        .size(px(5.5))
                                                                                        .rounded_full()
                                                                                        .bg(dot_col),
                                                                                )
                                                                                .child(
                                                                                    div()
                                                                                        .font_family(theme::MONO_FONT)
                                                                                        .text_size(px(9.5))
                                                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                                                        .text_color(theme::text_primary())
                                                                                        .child(status_lbl),
                                                                                ),
                                                                        )
                                                                        // Top-right resolution & multi-monitor badge
                                                                        .child(
                                                                            div()
                                                                                .absolute()
                                                                                .top(px(6.))
                                                                                .right(px(6.))
                                                                                .flex()
                                                                                .items_center()
                                                                                .gap(px(4.))
                                                                                .when(mon_count > 1, |row| {
                                                                                    row.child(
                                                                                        div()
                                                                                            .px(px(5.))
                                                                                            .py(px(2.))
                                                                                            .rounded(px(theme::RADIUS_XS))
                                                                                            .bg(rgba(0x0a0a0ad8))
                                                                                            .border_1()
                                                                                            .border_color(theme::signal_live_border())
                                                                                            .font_family(theme::MONO_FONT)
                                                                                            .text_size(px(9.5))
                                                                                            .text_color(theme::signal_live_text())
                                                                                            .child(format!("{mon_count}M")),
                                                                                    )
                                                                                })
                                                                                .child(
                                                                                    div()
                                                                                        .px(px(5.))
                                                                                        .py(px(2.))
                                                                                        .rounded(px(theme::RADIUS_XS))
                                                                                        .bg(rgba(0x0a0a0ad8))
                                                                                        .border_1()
                                                                                        .border_color(theme::border_subtle())
                                                                                        .font_family(theme::MONO_FONT)
                                                                                        .text_size(px(9.5))
                                                                                        .text_color(theme::text_muted())
                                                                                        .child(res_label),
                                                                                ),
                                                                        ),
                                                                )
                                                                // Footer metadata & Attach / End actions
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
                                                                                .flex()
                                                                                .flex_col()
                                                                                .min_w_0()
                                                                                .gap(px(2.))
                                                                                .child(
                                                                                    div()
                                                                                        .w_full()
                                                                                        .truncate()
                                                                                        .text_size(px(theme::TEXT_SM))
                                                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                                                        .text_color(theme::text_primary())
                                                                                        .child(sess.host_name.clone()),
                                                                                )
                                                                                .child(
                                                                                    div()
                                                                                        .w_full()
                                                                                        .truncate()
                                                                                        .font_family(theme::MONO_FONT)
                                                                                        .text_size(px(theme::TEXT_XS))
                                                                                        .text_color(theme::text_dim())
                                                                                        .child(format!(
                                                                                            "{} · {dvr_count_str}",
                                                                                            sess.id,
                                                                                        )),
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
                                                                                        .id(("attach-sess", ix))
                                                                                        .px(px(11.))
                                                                                        .py(px(5.))
                                                                                        .rounded(px(theme::RADIUS_SM))
                                                                                        .bg(theme::btn_elevated_bg())
                                                                                        .text_size(px(theme::TEXT_XS))
                                                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                                                        .text_color(theme::text_white())
                                                                                        .cursor_pointer()
                                                                                        .hover(|s| s.bg(theme::btn_elevated_hover()))
                                                                                        .on_click(cx.listener(
                                                                                            move |this, _, window, cx| {
                                                                                                if let Some(s) =
                                                                                                    SESSION_MANAGER.get_session(&sid)
                                                                                                {
                                                                                                    this.attach_session(s, window, cx);
                                                                                                }
                                                                                            },
                                                                                        ))
                                                                                        .child(
                                                                                            i18n::t(
                                                                                                lang,
                                                                                                MsgKey::CommonAttach,
                                                                                            )
                                                                                            .into_owned(),
                                                                                        ),
                                                                                )
                                                                                .child(
                                                                                    div()
                                                                                        .id(("end-sess", ix))
                                                                                        .p(px(5.))
                                                                                        .rounded(px(theme::RADIUS_SM))
                                                                                        .cursor_pointer()
                                                                                        .hover(|s| s.bg(theme::rose_bg()))
                                                                                        .on_click(cx.listener(
                                                                                            move |this, _, window, cx| {
                                                                                                this.end_session(&sid_end, window, cx);
                                                                                            },
                                                                                        ))
                                                                                        .child(
                                                                                            Icon::new(IconName::Close)
                                                                                                .size(px(13.))
                                                                                                .text_color(theme::rose_300()),
                                                                                        ),
                                                                                ),
                                                                        ),
                                                                )
                                                        },
                                                    )),
                                            ),
                                    )
                                })
                                // ---------------- 4. FEATURED WINDOWS 11 SANDBOX HERO CARD ----------------
                                .when_some(sandbox_host, |col, sb| {
                                    let sb_id = sb.id.clone();
                                    let features = [
                                        MsgKey::LauncherSandboxFeatSimulator,
                                        MsgKey::LauncherSandboxFeatNotepad,
                                        MsgKey::LauncherSandboxFeatPowerShell,
                                        MsgKey::LauncherSandboxFeatCalculator,
                                        MsgKey::LauncherSandboxFeatExplorer,
                                        MsgKey::LauncherSandboxFeatWinR,
                                    ];
                                    col.child(
                                        div()
                                            .w_full()
                                            .rounded(px(theme::RADIUS_MD))
                                            .bg(theme::bg_sandbox_card())
                                            .border_1()
                                            .border_color(theme::border_hairline())
                                            .p(px(20.))
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(20.))
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_start()
                                                    .gap(px(14.))
                                                    .flex_1()
                                                    .min_w_0()
                                                    .child(
                                                        div()
                                                            .size(px(44.))
                                                            .flex_none()
                                                            .rounded(px(theme::RADIUS_SM))
                                                            .bg(theme::bg_app())
                                                            .border_1()
                                                            .border_color(theme::border_hairline())
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .child(theme::render_versyx_mark(28.)),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .flex_col()
                                                            .gap(px(6.))
                                                            .min_w_0()
                                                            .child(
                                                                div()
                                                                    .flex()
                                                                    .flex_wrap()
                                                                    .items_center()
                                                                    .gap_2()
                                                                    .child(
                                                                        div()
                                                                            .text_size(px(theme::TEXT_LG))
                                                                            .font_weight(gpui::FontWeight::MEDIUM)
                                                                            .text_color(theme::text_white())
                                                                            .child(sb.name.clone()),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .flex_none()
                                                                            .px(px(6.))
                                                                            .py(px(1.))
                                                                            .rounded(px(theme::RADIUS_XS))
                                                                            .bg(theme::bg_selected())
                                                                            .font_family(theme::MONO_FONT)
                                                                            .text_size(px(theme::TEXT_2XS))
                                                                            .font_weight(gpui::FontWeight::MEDIUM)
                                                                            .text_color(theme::text_secondary())
                                                                            .child(
                                                                                i18n::t(
                                                                                    lang,
                                                                                    MsgKey::LauncherSandboxBadgeZeroSetup,
                                                                                )
                                                                                .into_owned(),
                                                                            ),
                                                                    ),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(px(theme::TEXT_SM))
                                                                    .text_color(theme::text_secondary())
                                                                    .child(
                                                                        i18n::t(
                                                                            lang,
                                                                            MsgKey::LauncherSandboxDescription,
                                                                        )
                                                                        .into_owned(),
                                                                    ),
                                                            )
                                                            .child(
                                                                div()
                                                                    .pt(px(4.))
                                                                    .flex()
                                                                    .flex_wrap()
                                                                    .gap(px(6.))
                                                                    .children(features.into_iter().map(
                                                                        |feat_key| {
                                                                            div()
                                                                                .px(px(7.))
                                                                                .py(px(2.))
                                                                                .rounded(px(theme::RADIUS_XS))
                                                                                .bg(theme::bg_input())
                                                                                .font_family(theme::MONO_FONT)
                                                                                .text_size(px(theme::TEXT_XS))
                                                                                .text_color(theme::text_muted())
                                                                                .child(
                                                                                    i18n::t(
                                                                                        lang,
                                                                                        feat_key,
                                                                                    )
                                                                                    .into_owned(),
                                                                                )
                                                                        },
                                                                    )),
                                                            ),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .id("mc-launch-sandbox")
                                                    .flex_none()
                                                    .h(px(34.))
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
                                                    .on_click(cx.listener(move |this, _, window, cx| {
                                                        this.launch_host(&sb_id, window, cx);
                                                    }))
                                                    .child(format!(
                                                        "▶  {}",
                                                        i18n::t(lang, MsgKey::LauncherSandboxLaunchCta)
                                                    )),
                                            ),
                                    )
                                })
                                // ---------------- 5. SAVED WINDOWS PCs GRID ----------------
                                .child(
                                    div()
                                        .w_full()
                                        .flex()
                                        .flex_col()
                                        .gap(px(12.))
                                        .child(
                                            div()
                                                .w_full()
                                                .flex()
                                                .flex_wrap()
                                                .items_center()
                                                .justify_between()
                                                .gap(px(10.))
                                                .child(
                                                    div()
                                                        .font_family(theme::MONO_FONT)
                                                        .text_size(px(theme::TEXT_XS))
                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                        .text_color(theme::text_muted())
                                                        .child(if has_active_filters {
                                                            let f_s = filtered_hosts_count.to_string();
                                                            let t_s = real_hosts_count.to_string();
                                                            i18n::t_fmt(
                                                                lang,
                                                                MsgKey::LauncherTargetsHeaderFiltered,
                                                                &[
                                                                    ("filtered", f_s.as_str()),
                                                                    ("total", t_s.as_str()),
                                                                ],
                                                            )
                                                        } else {
                                                            let c_s = real_hosts_count.to_string();
                                                            i18n::t_fmt(
                                                                lang,
                                                                MsgKey::LauncherTargetsHeader,
                                                                &[("count", c_s.as_str())],
                                                            )
                                                        }),
                                                )
                                                .child(
                                                    div()
                                                        .flex()
                                                        .flex_wrap()
                                                        .items_center()
                                                        .gap(px(6.))
                                                        // Instant search bar
                                                        .child(
                                                            div()
                                                                .w(px(210.))
                                                                .h(px(28.))
                                                                .px(px(7.))
                                                                .rounded(px(theme::RADIUS_SM))
                                                                .bg(theme::bg_input())
                                                                .border_1()
                                                                .border_color(theme::border_subtle())
                                                                .flex()
                                                                .items_center()
                                                                .gap(px(5.))
                                                                .child(
                                                                    Icon::new(IconName::Search)
                                                                        .size(px(12.))
                                                                        .text_color(theme::text_dim()),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .flex_1()
                                                                        .min_w_0()
                                                                        .child(
                                                                            <Input as gpui::Styled>::h(
                                                                                Input::new(&wb.mc_search_input)
                                                                                    .appearance(false),
                                                                                px(24.),
                                                                            )
                                                                            .text_size(px(theme::TEXT_XS))
                                                                            .text_color(theme::text_primary()),
                                                                        ),
                                                                )
                                                                .when(!search_query.is_empty(), |box_el| {
                                                                    box_el.child(
                                                                        div()
                                                                            .id("mc-search-clear")
                                                                            .flex_none()
                                                                            .size(px(16.))
                                                                            .rounded(px(theme::RADIUS_XS))
                                                                            .flex()
                                                                            .items_center()
                                                                            .justify_center()
                                                                            .cursor_pointer()
                                                                            .text_color(theme::text_dim())
                                                                            .hover(|s| {
                                                                                s.bg(theme::bg_hover())
                                                                                    .text_color(theme::text_white())
                                                                            })
                                                                            .on_click(cx.listener(
                                                                                |this, _, window, cx| {
                                                                                    this.mc_search_input.update(
                                                                                        cx,
                                                                                        |inp, cx| {
                                                                                            inp.set_value(
                                                                                                "", window, cx,
                                                                                            )
                                                                                        },
                                                                                    );
                                                                                    cx.notify();
                                                                                },
                                                                            ))
                                                                            .child(
                                                                                Icon::new(IconName::Close)
                                                                                    .size(px(10.)),
                                                                            ),
                                                                    )
                                                                }),
                                                        )
                                                        // Group by tag toggle
                                                        .when(!all_tags.is_empty(), |row| {
                                                            let grouped_on = wb.mc_group_by_tag;
                                                            row.child(
                                                                div()
                                                                    .id("mc-group-by-tag")
                                                                    .h(px(28.))
                                                                    .px(px(8.))
                                                                    .rounded(px(theme::RADIUS_SM))
                                                                    .bg(if grouped_on {
                                                                        theme::bg_selected()
                                                                    } else {
                                                                        theme::bg_card()
                                                                    })
                                                                    .border_1()
                                                                    .border_color(if grouped_on {
                                                                        theme::border_strong()
                                                                    } else {
                                                                        theme::border_subtle()
                                                                    })
                                                                    .flex()
                                                                    .items_center()
                                                                    .text_size(px(theme::TEXT_XS))
                                                                    .text_color(if grouped_on {
                                                                        theme::text_white()
                                                                    } else {
                                                                        theme::text_secondary()
                                                                    })
                                                                    .cursor_pointer()
                                                                    .hover(|s| {
                                                                        s.bg(theme::bg_pill_hover())
                                                                            .text_color(theme::text_white())
                                                                    })
                                                                    .on_click(cx.listener(
                                                                        |this, _, _, cx| {
                                                                            this.toggle_mc_group_by_tag(cx);
                                                                        },
                                                                    ))
                                                                    .child(
                                                                        i18n::t(
                                                                            lang,
                                                                            MsgKey::LauncherTargetsGroupByTag,
                                                                        )
                                                                        .into_owned(),
                                                                    ),
                                                            )
                                                        })
                                                        // Optional TCP reachability toggle + manual refresh
                                                        .child({
                                                            let probe_on = wb.probe_host_reachability;
                                                            let reach_tip = i18n::t(
                                                                lang,
                                                                MsgKey::LauncherTargetsReachabilityTip,
                                                            )
                                                            .into_owned();
                                                            div()
                                                                .id("mc-reachability-toggle")
                                                                .h(px(28.))
                                                                .px(px(8.))
                                                                .rounded(px(theme::RADIUS_SM))
                                                                .bg(if probe_on {
                                                                    theme::bg_selected()
                                                                } else {
                                                                    theme::bg_card()
                                                                })
                                                                .border_1()
                                                                .border_color(if probe_on {
                                                                    theme::border_strong()
                                                                } else {
                                                                    theme::border_subtle()
                                                                })
                                                                .flex()
                                                                .items_center()
                                                                .gap(px(5.))
                                                                .text_size(px(theme::TEXT_XS))
                                                                .text_color(if probe_on {
                                                                    theme::text_white()
                                                                } else {
                                                                    theme::text_muted()
                                                                })
                                                                .cursor_pointer()
                                                                .hover(|s| {
                                                                    s.bg(theme::bg_pill_hover())
                                                                        .text_color(theme::text_white())
                                                                })
                                                                .tooltip(move |window, cx| {
                                                                    Tooltip::new(reach_tip.clone())
                                                                        .build(window, cx)
                                                                })
                                                                .on_click(cx.listener(
                                                                    |this, _, _, cx| {
                                                                        this.toggle_probe_host_reachability(cx);
                                                                    },
                                                                ))
                                                                .child(
                                                                    div()
                                                                        .size(px(5.5))
                                                                        .rounded_full()
                                                                        .bg(if probe_on {
                                                                            theme::signal_live()
                                                                        } else {
                                                                            theme::text_dim()
                                                                        }),
                                                                )
                                                                .child(
                                                                    i18n::t(
                                                                        lang,
                                                                        MsgKey::CommonStatus,
                                                                    )
                                                                    .into_owned(),
                                                                )
                                                        })
                                                        .when(wb.probe_host_reachability, |row| {
                                                            let busy = wb.reachability_probing;
                                                            let probe_tip = i18n::t(
                                                                lang,
                                                                if busy {
                                                                    MsgKey::LauncherTargetsProbingTip
                                                                } else {
                                                                    MsgKey::LauncherTargetsRefreshTip
                                                                },
                                                            )
                                                            .into_owned();
                                                            row.child(
                                                                div()
                                                                    .id("mc-reachability-refresh")
                                                                    .size(px(28.))
                                                                    .rounded(px(theme::RADIUS_SM))
                                                                    .bg(theme::bg_card())
                                                                    .border_1()
                                                                    .border_color(theme::border_subtle())
                                                                    .flex()
                                                                    .items_center()
                                                                    .justify_center()
                                                                    .text_color(if busy {
                                                                        theme::text_dim()
                                                                    } else {
                                                                        theme::text_secondary()
                                                                    })
                                                                    .when(!busy, |btn| {
                                                                        btn.cursor_pointer()
                                                                            .hover(|s| {
                                                                                s.bg(theme::bg_pill_hover())
                                                                                    .text_color(theme::text_white())
                                                                            })
                                                                            .on_click(cx.listener(
                                                                                |this, _, _, cx| {
                                                                                    this.refresh_host_reachability_async(
                                                                                        true, cx,
                                                                                    );
                                                                                },
                                                                            ))
                                                                    })
                                                                    .tooltip(move |window, cx| {
                                                                        Tooltip::new(
                                                                            probe_tip.clone(),
                                                                        )
                                                                        .build(window, cx)
                                                                    })
                                                                    .child(
                                                                        Icon::new(VersyxIcon::RefreshCw)
                                                                            .size(px(12.)),
                                                                    ),
                                                            )
                                                        }),
                                                ),
                                        )
                                        // Clickable Tag Filter Pills
                                        .when(!all_tags.is_empty(), |col| {
                                            col.child(
                                                div()
                                                    .w_full()
                                                    .flex()
                                                    .flex_wrap()
                                                    .items_center()
                                                    .gap(px(6.))
                                                    .child({
                                                        let all_active = selected_tag_lower.is_none();
                                                        div()
                                                            .id("mc-tag-all")
                                                            .px(px(8.))
                                                            .py(px(3.))
                                                            .rounded(px(theme::RADIUS_XS))
                                                            .bg(if all_active {
                                                                theme::bg_selected()
                                                            } else {
                                                                theme::bg_card()
                                                            })
                                                            .border_1()
                                                            .border_color(if all_active {
                                                                theme::border_strong()
                                                            } else {
                                                                theme::border_subtle()
                                                            })
                                                            .font_family(theme::MONO_FONT)
                                                            .text_size(px(theme::TEXT_2XS))
                                                            .text_color(if all_active {
                                                                theme::text_white()
                                                            } else {
                                                                theme::text_muted()
                                                            })
                                                            .cursor_pointer()
                                                            .hover(|s| {
                                                                s.bg(theme::bg_pill_hover())
                                                                    .text_color(theme::text_white())
                                                            })
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                this.set_mc_tag_filter(None, cx);
                                                            }))
                                                            .child({
                                                                let c_s = real_hosts_count.to_string();
                                                                i18n::t_fmt(
                                                                    lang,
                                                                    MsgKey::LauncherTargetsAllTag,
                                                                    &[("count", c_s.as_str())],
                                                                )
                                                            })
                                                    })
                                                    .children(all_tags.into_iter().enumerate().map(
                                                        |(tix, (tag_label, count))| {
                                                            let is_active = selected_tag_lower
                                                                .as_deref()
                                                                == Some(tag_label.to_lowercase().as_str());
                                                            let tag_click = tag_label.clone();
                                                            div()
                                                                .id(("mc-tag-pill", tix))
                                                                .px(px(8.))
                                                                .py(px(3.))
                                                                .rounded(px(theme::RADIUS_XS))
                                                                .bg(if is_active {
                                                                    theme::bg_selected()
                                                                } else {
                                                                    theme::bg_card()
                                                                })
                                                                .border_1()
                                                                .border_color(if is_active {
                                                                    theme::border_strong()
                                                                } else {
                                                                    theme::border_subtle()
                                                                })
                                                                .font_family(theme::MONO_FONT)
                                                                .text_size(px(theme::TEXT_2XS))
                                                                .text_color(if is_active {
                                                                    theme::text_white()
                                                                } else {
                                                                    theme::text_secondary()
                                                                })
                                                                .cursor_pointer()
                                                                .hover(|s| {
                                                                    s.bg(theme::bg_pill_hover())
                                                                        .text_color(theme::text_white())
                                                                })
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        if is_active {
                                                                            this.set_mc_tag_filter(
                                                                                None, cx,
                                                                            );
                                                                        } else {
                                                                            this.set_mc_tag_filter(
                                                                                Some(tag_click.clone()),
                                                                                cx,
                                                                            );
                                                                        }
                                                                    },
                                                                ))
                                                                .child(format!("{tag_label} ({count})"))
                                                        },
                                                    )),
                                            )
                                        })
                                        .child(targets_body),
                                )
                                // ---------------- 6. VERSYX FOOTER TRACE ----------------
                                .child(
                                    div()
                                        .pt(px(12.))
                                        .border_t_1()
                                        .border_color(theme::border_subtle())
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .child(
                                            div()
                                                .font_family(theme::MONO_FONT)
                                                .text_size(px(theme::TEXT_XS))
                                                .text_color(theme::text_dim())
                                                .child(format!(
                                                    "VersyxDesk · Versyx Digital · v{}",
                                                    env!("CARGO_PKG_VERSION")
                                                )),
                                        )
                                        .child(
                                            div()
                                                .font_family(theme::MONO_FONT)
                                                .text_size(px(theme::TEXT_XS))
                                                .text_color(theme::text_dim())
                                                .child(format!("MCP http://127.0.0.1:{}/mcp", wb.server_port)),
                                        ),
                                ),
                        ),
                ),
        )
}

fn render_add_target_card(
    lang: ResolvedLanguage,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement + use<> {
    div()
        .id("mc-add-host-card")
        .w_full()
        .min_h(px(156.))
        .rounded(px(theme::RADIUS_MD))
        .bg(theme::bg_topbar())
        .border_1()
        .border_dashed()
        .border_color(theme::border_hairline())
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_2()
        .cursor_pointer()
        .hover(|s| s.bg(theme::bg_card()).border_color(theme::border_strong()))
        .on_click(cx.listener(|this, _, window, cx| {
            this.open_new_host_modal(window, cx);
        }))
        .child(
            div()
                .size(px(38.))
                .rounded_full()
                .bg(theme::bg_pill())
                .border_1()
                .border_color(theme::border_hairline())
                .flex()
                .items_center()
                .justify_center()
                .child(
                    Icon::new(IconName::Plus)
                        .size(px(16.))
                        .text_color(theme::text_primary()),
                ),
        )
        .child(
            div()
                .text_size(px(theme::TEXT_BASE))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(theme::text_primary())
                .child(i18n::t(lang, MsgKey::LauncherTargetsAddTitle).into_owned()),
        )
        .child(
            div()
                .font_family(theme::MONO_FONT)
                .text_size(px(theme::TEXT_XS))
                .text_color(theme::text_dim())
                .child("Versyx Native (4685) · RDP (3389) · VNC (5900)"),
        )
}

fn render_host_card(
    wb: &VersyxDeskWorkbench,
    ix: usize,
    host: HostPublicConfig,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement + use<> {
    let lang = wb.resolved_language;
    let hid_connect = host.id.clone();
    let hid_wake = host.id.clone();
    let hid_edit = host.id.clone();
    let hid_del = host.id.clone();
    let reach_info = if wb.probe_host_reachability {
        wb.host_reachability.get(&host.id).cloned()
    } else {
        None
    };
    let reach_state = reach_info
        .as_ref()
        .map(|r| r.state)
        .unwrap_or(HostReachabilityState::Unknown);
    let is_sleeping = reach_state == HostReachabilityState::Sleeping;
    let host_tags: Vec<String> = host.tags.clone().unwrap_or_default();
    let probing_unknown =
        wb.probe_host_reachability && wb.reachability_probing && reach_info.is_none();
    let wol_mac = if host.protocol != HostProtocol::Sandbox {
        host.mac_address.clone()
    } else {
        None
    };
    let ssh_via = host
        .ssh_tunnel
        .as_ref()
        .filter(|s| s.enabled && !s.jump_host.trim().is_empty())
        .map(|s| {
            let hp = crate::state::format_host_port(&s.jump_host, s.jump_port);
            if s.username.trim().is_empty() {
                hp
            } else {
                format!("{}@{hp}", s.username.trim())
            }
        });
    let confirming_del = wb
        .pending_delete_host
        .as_ref()
        .map(|(id, exp)| id == &host.id && std::time::Instant::now() < *exp)
        .unwrap_or(false);
    let proto_label = i18n::t(
        lang,
        match host.protocol {
            HostProtocol::Native => MsgKey::CommonProtoNative,
            HostProtocol::Rdp => MsgKey::CommonProtoRdp,
            HostProtocol::Vnc => MsgKey::CommonProtoVnc,
            HostProtocol::Sandbox => MsgKey::CommonProtoSandbox,
        },
    )
    .to_uppercase();
    let connect_label = i18n::t(
        lang,
        match host.protocol {
            HostProtocol::Native => MsgKey::LauncherCardConnectNative,
            HostProtocol::Rdp => MsgKey::LauncherCardConnectRdp,
            HostProtocol::Vnc => MsgKey::LauncherCardConnectVnc,
            HostProtocol::Sandbox => MsgKey::LauncherCardConnectSandbox,
        },
    );
    let sec_label = format!(
        "{:?}",
        host.security
            .unwrap_or(versyxdesk_core::types::RdpSecurity::Any)
    )
    .to_uppercase();
    let res_label = format!(
        "{}×{}",
        host.width.unwrap_or(1280),
        host.height.unwrap_or(720)
    );
    let base_addr = crate::state::format_host_port(&host.hostname, host.port);
    let addr = match ssh_via.as_deref() {
        Some(via) => i18n::t_fmt(
            lang,
            MsgKey::LauncherCardViaSsh,
            &[("addr", base_addr.as_str()), ("via", via)],
        ),
        None => base_addr,
    };

    div()
        .w_full()
        .min_w_0()
        .rounded(px(theme::RADIUS_MD))
        .bg(theme::bg_card())
        .border_1()
        .border_color(theme::border_hairline())
        .p(px(16.))
        .flex()
        .flex_col()
        .justify_between()
        .gap(px(14.))
        .child(
            div()
                .flex()
                .items_start()
                .justify_between()
                .gap_3()
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .items_center()
                        .gap_3()
                        .min_w_0()
                        .child(
                            div()
                                .size(px(36.))
                                .flex_none()
                                .rounded(px(theme::RADIUS_SM))
                                .bg(theme::bg_pill())
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    Icon::new(IconName::LayoutDashboard)
                                        .size(px(17.))
                                        .text_color(theme::text_primary()),
                                ),
                        )
                        .child(
                            div()
                                .flex_1()
                                .flex()
                                .flex_col()
                                .min_w_0()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .w_full()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .text_size(px(theme::TEXT_BASE))
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(theme::text_white())
                                                .child(host.name.clone()),
                                        )
                                        .when(wb.probe_host_reachability, |row| {
                                            let (dot_col, txt_col, label) = match reach_state {
                                                HostReachabilityState::Online => {
                                                    let lbl = match reach_info
                                                        .as_ref()
                                                        .and_then(|r| r.latency_ms)
                                                    {
                                                        Some(ms) => {
                                                            let ms_s = ms.to_string();
                                                            i18n::t_fmt(
                                                                lang,
                                                                MsgKey::LauncherCardOnlineLatency,
                                                                &[("ms", ms_s.as_str())],
                                                            )
                                                        }
                                                        None => i18n::t(lang, MsgKey::CommonOnline)
                                                            .into_owned(),
                                                    };
                                                    (
                                                        theme::signal_live(),
                                                        theme::signal_live_text(),
                                                        lbl,
                                                    )
                                                }
                                                HostReachabilityState::Sleeping => (
                                                    theme::amber_400(),
                                                    theme::amber_200(),
                                                    i18n::t(lang, MsgKey::CommonSleeping)
                                                        .into_owned(),
                                                ),
                                                HostReachabilityState::Offline => (
                                                    theme::text_dim(),
                                                    theme::text_dim(),
                                                    i18n::t(lang, MsgKey::CommonOffline)
                                                        .into_owned(),
                                                ),
                                                HostReachabilityState::Unknown => (
                                                    theme::border_strong(),
                                                    theme::text_dim(),
                                                    if probing_unknown {
                                                        i18n::t(lang, MsgKey::CommonProbing)
                                                            .into_owned()
                                                    } else {
                                                        String::new()
                                                    },
                                                ),
                                            };
                                            if label.is_empty() {
                                                row
                                            } else {
                                                row.child(
                                                    div()
                                                        .flex_none()
                                                        .px(px(6.))
                                                        .py(px(1.5))
                                                        .rounded(px(theme::RADIUS_XS))
                                                        .bg(theme::bg_input())
                                                        .border_1()
                                                        .border_color(theme::border_subtle())
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(4.))
                                                        .child(
                                                            div()
                                                                .size(px(5.5))
                                                                .rounded_full()
                                                                .bg(dot_col),
                                                        )
                                                        .child(
                                                            div()
                                                                .font_family(theme::MONO_FONT)
                                                                .text_size(px(9.5))
                                                                .text_color(txt_col)
                                                                .child(label),
                                                        ),
                                                )
                                            }
                                        }),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .truncate()
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(theme::TEXT_XS))
                                        .text_color(theme::text_muted())
                                        .child(addr),
                                ),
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
                                .id(("host-edit", ix))
                                .p(px(5.))
                                .rounded(px(theme::RADIUS_SM))
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::bg_hover()))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.open_edit_host_modal(&hid_edit, window, cx);
                                }))
                                .child(
                                    Icon::new(IconName::Settings2)
                                        .size(px(14.))
                                        .text_color(theme::text_muted()),
                                ),
                        )
                        .child(
                            div()
                                .id(("host-del", ix))
                                .px(px(if confirming_del { 7. } else { 5. }))
                                .py(px(5.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(if confirming_del {
                                    theme::rose_bg()
                                } else {
                                    rgba(0x00000000).into()
                                })
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::rose_bg()))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.request_delete_host(&hid_del, window, cx);
                                }))
                                .child(if confirming_del {
                                    div()
                                        .text_size(px(theme::TEXT_XS))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(theme::rose_200())
                                        .child(
                                            i18n::t(lang, MsgKey::CommonConfirmQuestion)
                                                .into_owned(),
                                        )
                                        .into_any_element()
                                } else {
                                    Icon::new(IconName::Close)
                                        .size(px(14.))
                                        .text_color(theme::text_dim())
                                        .into_any_element()
                                }),
                        ),
                ),
        )
        .when_some(
            host.description
                .clone()
                .filter(|d| !d.trim().is_empty()),
            |card, desc| {
                card.child(
                    div()
                        .min_w_0()
                        .text_size(px(theme::TEXT_SM))
                        .line_height(px(19.))
                        .text_color(theme::text_muted())
                        .child(desc),
                )
            },
        )
        .when(!host_tags.is_empty(), |card| {
            card.child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(4.))
                    .children(host_tags.into_iter().enumerate().map(|(tix, tag)| {
                        let tag_click = tag.clone();
                        div()
                            .id(("host-card-tag", ix * 16 + tix))
                            .px(px(6.))
                            .py(px(1.5))
                            .rounded(px(theme::RADIUS_XS))
                            .bg(theme::bg_topbar())
                            .border_1()
                            .border_color(theme::border_subtle())
                            .font_family(theme::MONO_FONT)
                            .text_size(px(9.5))
                            .text_color(theme::text_secondary())
                            .cursor_pointer()
                            .hover(|s| {
                                s.bg(theme::bg_pill_hover())
                                    .border_color(theme::border_strong())
                                    .text_color(theme::text_white())
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.set_mc_tag_filter(Some(tag_click.clone()), cx);
                            }))
                            .child(format!("#{tag}"))
                    })),
            )
        })
        .child(
            div()
                .pt(px(12.))
                .border_t_1()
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
                        .flex_wrap()
                        .items_center()
                        .gap(px(5.))
                        .child(meta_pill(&proto_label))
                        .child(if ssh_via.is_some() {
                            ssh_tunnel_badge(lang).into_any_element()
                        } else {
                            direct_badge(lang).into_any_element()
                        })
                        .when(host.protocol == HostProtocol::Native, |r| {
                            let mode_lbl = match host.transport_mode {
                                Some(NativeTransportMode::Quic) => "QUIC",
                                Some(NativeTransportMode::Tcp) => "TCP",
                                _ => "TLS 1.3 · DXGI",
                            };
                            r.child(meta_pill(mode_lbl))
                        })
                        .when(host.protocol == HostProtocol::Rdp, |r| {
                            r.child(meta_pill(&sec_label))
                                .when(
                                    host.rdp_monitor_layout.is_some_and(|l| {
                                        l != RdpMonitorLayoutPreset::Single
                                    }),
                                    |r| {
                                        r.child(meta_pill(
                                            &i18n::t(lang, MsgKey::LauncherCardBadgeMultiMon),
                                        ))
                                    },
                                )
                                .when(host.rdp_drive_redirection == Some(true), |r| {
                                    r.child(meta_pill(&i18n::t(
                                        lang,
                                        if host.rdp_drive_read_only == Some(true) {
                                            MsgKey::LauncherCardBadgeDriveRo
                                        } else {
                                            MsgKey::LauncherCardBadgeDrive
                                        },
                                    )))
                                })
                        })
                        .when(host.protocol != HostProtocol::Native, |r| {
                            r.child(meta_pill(&res_label))
                        })
                        .when(wol_mac.is_some(), |r| r.child(meta_pill("WOL"))),
                )
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .when_some(wol_mac, |row, _mac| {
                            row.child(
                                div()
                                    .id(("host-wake", ix))
                                    .flex_none()
                                    .h(px(30.))
                                    .px(px(10.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(if is_sleeping {
                                        theme::amber_bg()
                                    } else {
                                        theme::bg_pill()
                                    })
                                    .border_1()
                                    .border_color(if is_sleeping {
                                        theme::amber_border()
                                    } else {
                                        theme::border_hairline()
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(theme::TEXT_XS))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(if is_sleeping {
                                        theme::amber_200()
                                    } else {
                                        theme::text_secondary()
                                    })
                                    .cursor_pointer()
                                    .hover(|s| {
                                        s.bg(theme::bg_pill_hover())
                                            .border_color(theme::border_strong())
                                            .text_color(theme::text_white())
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.wake_saved_host(&hid_wake, cx);
                                    }))
                                    .child(
                                        i18n::t(
                                            lang,
                                            if is_sleeping {
                                                MsgKey::LauncherCardWakePc
                                            } else {
                                                MsgKey::LauncherCardWake
                                            },
                                        )
                                        .into_owned(),
                                    ),
                            )
                        })
                        .child(
                            div()
                                .id(("host-connect", ix))
                                .flex_none()
                                .h(px(30.))
                                .px(px(12.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(theme::btn_primary_bg())
                                .border_1()
                                .border_color(theme::btn_primary_border())
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text_white())
                                .cursor_pointer()
                                .hover(|s| {
                                    s.bg(theme::btn_primary_hover())
                                        .border_color(theme::btn_primary_border_hover())
                                })
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.launch_host(&hid_connect, window, cx);
                                }))
                                .child(format!("▶  {connect_label}")),
                        ),
                ),
        )
}

fn direct_badge(lang: ResolvedLanguage) -> impl IntoElement {
    div()
        .px(px(6.))
        .py(px(1.))
        .rounded(px(theme::RADIUS_XS))
        .bg(theme::signal_live_bg())
        .font_family(theme::MONO_FONT)
        .text_size(px(theme::TEXT_2XS))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(theme::signal_live_text())
        .child(i18n::t(lang, MsgKey::LauncherCardBadgeDirect).into_owned())
}

fn ssh_tunnel_badge(lang: ResolvedLanguage) -> impl IntoElement {
    div()
        .px(px(6.))
        .py(px(1.))
        .rounded(px(theme::RADIUS_XS))
        .bg(theme::signal_live_bg())
        .font_family(theme::MONO_FONT)
        .text_size(px(theme::TEXT_2XS))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(theme::signal_live_text())
        .child(i18n::t(lang, MsgKey::LauncherCardBadgeSshTunnel).into_owned())
}

fn meta_pill(text: &str) -> impl IntoElement + use<> {
    div()
        .px(px(6.))
        .py(px(1.))
        .rounded(px(theme::RADIUS_XS))
        .bg(theme::bg_input())
        .font_family(theme::MONO_FONT)
        .text_size(px(theme::TEXT_2XS))
        .text_color(theme::text_muted())
        .child(text.to_string())
}
