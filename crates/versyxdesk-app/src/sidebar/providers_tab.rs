use crate::state::{BannerKind, VersyxDeskWorkbench};
use crate::theme::{self, ProvidersSubTab};
use versyxdesk_core::agent::providers::anthropic::DiscoveredModel;
use versyxdesk_core::agent::providers::harness::HARNESS_TIMEOUT_PRESETS;
use versyxdesk_core::agent::providers::ollama;
use versyxdesk_core::agent::providers::openai_compat::OPENAI_COMPAT_PRESETS;
use versyxdesk_core::agent::providers::openai_sub;
use versyxdesk_core::desktop::coop::{
    MAX_AGENTS_PER_SESSION_HARD_CAP, agent_color_for_slot,
};
use versyxdesk_core::store::config::CONFIG_STORE;
use versyxdesk_core::types::{
    HarnessMode, HarnessPreset, OpenAICompatAuthStyle, OpenAISubMode, ProviderId,
};
use gpui::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
    rgba,
};
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::tooltip::Tooltip;
use gpui_component::{Icon, IconName};

fn format_timeout_summary(ms: u64) -> String {
    if ms == 0 {
        return "Unlimited".to_string();
    }
    let mins = (ms / 60_000).max(1);
    if mins >= 60 && mins.is_multiple_of(60) {
        let hrs = mins / 60;
        if hrs == 1 {
            "1 hour".to_string()
        } else {
            format!("{hrs} hours")
        }
    } else if mins >= 60 {
        format!("{}h {}m", mins / 60, mins % 60)
    } else {
        format!("{mins} min")
    }
}

fn format_bytes_gb(bytes: u64) -> String {
    if bytes == 0 {
        return String::new();
    }
    let gb = bytes as f64 / (1024.0 * 1024.0 * 1024.0);
    if gb >= 0.95 {
        format!("{gb:.1} GB")
    } else {
        let mb = bytes as f64 / (1024.0 * 1024.0);
        format!("{mb:.0} MB")
    }
}

fn harness_supports_mcp(id: HarnessPreset) -> bool {
    matches!(
        id,
        HarnessPreset::Claude
            | HarnessPreset::Codex
            | HarnessPreset::Antigravity
            | HarnessPreset::Opencode
            | HarnessPreset::Gemini
            | HarnessPreset::Goose
    )
}

pub fn render_providers_tab(
    wb: &VersyxDeskWorkbench,
    _window: &mut Window,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement {
    let cfg = &wb.sanitized_config;
    let active_prov = cfg.agent.active_provider;
    let anth = &cfg.providers.anthropic;
    let oai = &cfg.providers.openai_sub;
    let gem = &cfg.providers.gemini;
    let oc = &cfg.providers.openai_compat;

    let cards: [(&str, &str, ProvidersSubTab, ProviderId); 6] = [
        (
            "Anthropic API",
            "Claude key + vision tools",
            ProvidersSubTab::Anthropic,
            ProviderId::Anthropic,
        ),
        (
            "OpenAI Sub",
            "ChatGPT OAuth / Codex / Key",
            ProvidersSubTab::OpenAISub,
            ProviderId::OpenAISub,
        ),
        (
            "Google Gemini",
            "Gemini 2.5 API + tools",
            ProvidersSubTab::Gemini,
            ProviderId::Gemini,
        ),
        (
            "OpenAI-Compat",
            "OpenRouter, LM Studio, Azure",
            ProvidersSubTab::OpenAICompat,
            ProviderId::OpenAICompat,
        ),
        (
            "Local Harness",
            "Claude, Codex, agy CLI",
            ProvidersSubTab::LocalHarness,
            ProviderId::LocalHarness,
        ),
        (
            "Local Ollama",
            "Local vision models",
            ProvidersSubTab::Ollama,
            ProviderId::Ollama,
        ),
    ];

    div()
        .id("providers-scroll")
        .size_full()
        .overflow_y_scrollbar()
        .child(
            div()
                .w_full()
                .p(px(12.))
                .flex()
                .flex_col()
                .gap(px(12.))
                // ---------------- 2x3 PROVIDER SELECTOR CARDS ----------------
                .child(
                    div()
                        .w_full()
                        .grid()
                        .grid_cols(2)
                        .gap(px(6.))
                        .children(cards.into_iter().enumerate().map(
                            |(ix, (title, sub, st, pid))| {
                                let selected = wb.providers_subtab == st;
                                let is_active_engine = active_prov == pid;
                                div()
                                    .id(("prov-card", ix))
                                    .w_full()
                                    .min_w_0()
                                    .px(px(10.))
                                    .py(px(8.))
                                    .rounded(px(theme::RADIUS_MD))
                                    .bg(if selected {
                                        theme::bg_selected()
                                    } else {
                                        theme::bg_card()
                                    })
                                    .border_1()
                                    .border_color(if selected {
                                        theme::border_strong()
                                    } else {
                                        theme::border_subtle()
                                    })
                                    .flex()
                                    .flex_col()
                                    .gap(px(3.))
                                    .cursor_pointer()
                                    .hover(|s| {
                                        s.bg(theme::bg_card_hover())
                                            .border_color(theme::border_strong())
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.select_provider_card(st, pid, cx);
                                    }))
                                    .child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(4.))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(px(theme::TEXT_SM))
                                                    .font_weight(gpui::FontWeight::MEDIUM)
                                                    .text_color(if selected || is_active_engine {
                                                        theme::text_white()
                                                    } else {
                                                        theme::text_primary()
                                                    })
                                                    .child(title),
                                            )
                                            .when(is_active_engine, |r| {
                                                r.child(
                                                    div()
                                                        .flex_none()
                                                        .size(px(7.))
                                                        .rounded_full()
                                                        .bg(theme::signal_live()),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .truncate()
                                            .text_size(px(theme::TEXT_XS))
                                            .text_color(theme::text_muted())
                                            .child(sub),
                                    )
                            },
                        )),
                )
                // ---------------- STATUS FEEDBACK BANNER (Dismissible + 3 Semantic States) ----------------
                .when_some(wb.provider_banner.as_ref(), |col, (kind, msg)| {
                    let (bg, border, icon, icon_col, text_col) = match kind {
                        BannerKind::Success => (
                            theme::signal_live_bg(),
                            theme::signal_live_border(),
                            IconName::CircleCheck,
                            theme::signal_live(),
                            theme::signal_live_text(),
                        ),
                        BannerKind::Info => (
                            theme::bg_card(),
                            theme::border_strong(),
                            IconName::LoaderCircle,
                            theme::text_secondary(),
                            theme::text_primary(),
                        ),
                        BannerKind::Error => (
                            theme::rose_bg(),
                            theme::rose_border(),
                            IconName::CircleX,
                            theme::rose_400(),
                            theme::rose_200(),
                        ),
                    };
                    col.child(
                        div()
                            .px(px(10.))
                            .py(px(8.))
                            .rounded(px(theme::RADIUS_SM))
                            .bg(bg)
                            .border_1()
                            .border_color(border)
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .child(
                                Icon::new(icon)
                                    .size(px(13.))
                                    .flex_none()
                                    .text_color(icon_col),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(theme::TEXT_XS))
                                    .text_color(text_col)
                                    .child(msg.clone()),
                            )
                            .child(
                                div()
                                    .id("prov-banner-dismiss")
                                    .flex_none()
                                    .p(px(2.))
                                    .rounded_sm()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::bg_white_06()))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.provider_banner = None;
                                        cx.notify();
                                    }))
                                    .child(
                                        Icon::new(IconName::Close)
                                            .size(px(11.))
                                            .text_color(theme::text_muted()),
                                    ),
                            ),
                    )
                })
                // ---------------- DEDICATED ACTIVE PROVIDER CARD ----------------
                .child(match wb.providers_subtab {
                    ProvidersSubTab::Anthropic => {
                        render_anthropic_card(wb, anth, cx).into_any_element()
                    }
                    ProvidersSubTab::OpenAISub => {
                        render_openai_sub_card(wb, oai, cx).into_any_element()
                    }
                    ProvidersSubTab::Gemini => render_gemini_card(wb, gem, cx).into_any_element(),
                    ProvidersSubTab::OpenAICompat => {
                        render_openai_compat_card(wb, oc, cx).into_any_element()
                    }
                    ProvidersSubTab::LocalHarness => {
                        render_local_harness_card(wb, cx).into_any_element()
                    }
                    ProvidersSubTab::Ollama => render_ollama_card(wb, cx).into_any_element(),
                })
                // ---------------- MULTI-AGENT CONCURRENCY LIMIT CARD ----------------
                .child(render_multi_agent_settings_card(wb, cx)),
        )
}

fn render_multi_agent_settings_card(
    wb: &VersyxDeskWorkbench,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement {
    let max_agents = wb.max_agents_per_session();
    let badge_text = if max_agents == 1 {
        "Solo Only".to_string()
    } else {
        format!("Up to {max_agents} Agents")
    };

    div()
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
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(theme::TEXT_SM))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(theme::text_white())
                        .child("Multi-Agent Collaboration"),
                )
                .child(
                    div()
                        .flex_none()
                        .px(px(6.))
                        .py(px(2.))
                        .rounded(px(theme::RADIUS_XS))
                        .bg(if max_agents > 1 {
                            theme::signal_live_bg()
                        } else {
                            theme::bg_pill()
                        })
                        .font_family(theme::MONO_FONT)
                        .text_size(px(theme::TEXT_2XS))
                        .text_color(if max_agents > 1 {
                            theme::signal_live_text()
                        } else {
                            theme::text_muted()
                        })
                        .child(badge_text),
                ),
        )
        .child(
            div()
                .text_size(px(theme::TEXT_XS))
                .text_color(theme::text_muted())
                .child(
                    "Max concurrent AI agents per desktop session. Set to 1 for solo-only mode with zero delegation prompt overhead.",
                ),
        )
        .child(
            div()
                .w_full()
                .p(px(2.))
                .rounded(px(theme::RADIUS_SM))
                .bg(theme::bg_input())
                .border_1()
                .border_color(theme::border_subtle())
                .grid()
                .grid_cols(MAX_AGENTS_PER_SESSION_HARD_CAP as u16)
                .gap(px(2.))
                .children((1..=MAX_AGENTS_PER_SESSION_HARD_CAP).map(|n| {
                    let is_selected = n == max_agents;
                    let is_in_range = n <= max_agents;
                    let slot_hex = agent_color_for_slot((n - 1) as usize);
                    let dot_col = theme::agent_color_hsla(
                        Some(slot_hex),
                        if is_in_range { 0xff } else { 0x40 },
                    );
                    div()
                        .id(("ag-max-slot", n as usize))
                        .min_w_0()
                        .h(px(30.))
                        .rounded(px(theme::RADIUS_XS))
                        .bg(if is_selected {
                            theme::bg_selected()
                        } else {
                            rgba(0x00000000).into()
                        })
                        .border_1()
                        .border_color(if is_selected {
                            theme::border_strong()
                        } else {
                            rgba(0x00000000).into()
                        })
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(2.))
                        .cursor_pointer()
                        .hover(|s| {
                            if is_selected {
                                s
                            } else {
                                s.bg(theme::bg_hover())
                            }
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.set_max_agents_per_session(n, cx);
                        }))
                        .child(
                            div()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(if is_selected {
                                    gpui::FontWeight::SEMIBOLD
                                } else {
                                    gpui::FontWeight::MEDIUM
                                })
                                .text_color(if is_selected {
                                    theme::text_white()
                                } else if is_in_range {
                                    theme::text_primary()
                                } else {
                                    theme::text_dim()
                                })
                                .child(n.to_string()),
                        )
                        .child(div().size(px(4.)).rounded_full().bg(dot_col))
                })),
        )
        .child(
            div()
                .text_size(px(theme::TEXT_2XS))
                .text_color(theme::text_dim())
                .child(if max_agents == 1 {
                    "Delegation disabled. Only one agent may run per session at a time."
                } else {
                    "Built-in providers can delegate depth-1 co-agents (approval-gated in Confirm mode); Local Harnesses coordinate native subagents via MCP."
                }),
        )
}

fn render_anthropic_card(
    wb: &VersyxDeskWorkbench,
    anth: &versyxdesk_core::types::SanitizedAnthropicConfig,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement {
    let cur_model = wb.provider_inputs.anthropic_model.read(cx).value().to_string();
    let display_model = wb
        .anthropic_models
        .iter()
        .find(|m| m.id == cur_model)
        .map(|m| m.display_name.clone())
        .unwrap_or_else(|| {
            if cur_model.trim().is_empty() {
                "Select Claude model…".to_string()
            } else {
                cur_model.clone()
            }
        });

    div()
        .rounded(px(theme::RADIUS_MD))
        .bg(theme::bg_card())
        .border_1()
        .border_color(theme::border_hairline())
        .p(px(14.))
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
                        .text_size(px(theme::TEXT_BASE))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(theme::text_white())
                        .child("Anthropic API"),
                )
                .child(
                    div()
                        .px(px(6.))
                        .py(px(2.))
                        .rounded(px(theme::RADIUS_XS))
                        .bg(if anth.has_api_key {
                            theme::signal_live_bg()
                        } else {
                            theme::amber_bg()
                        })
                        .font_family(theme::MONO_FONT)
                        .text_size(px(theme::TEXT_2XS))
                        .text_color(if anth.has_api_key {
                            theme::signal_live_text()
                        } else {
                            theme::amber_300()
                        })
                        .child(if anth.has_api_key {
                            format!("Key {}", anth.api_key_preview)
                        } else {
                            "No Key".to_string()
                        }),
                ),
        )
        .child(field(
            "Anthropic API Key",
            theme::styled_secret_input(&wb.provider_inputs.anthropic_key),
        ))
        .child(render_model_dropdown(
            "anth-model",
            "Model",
            None,
            &display_model,
            &cur_model,
            &wb.anthropic_models,
            wb.anthropic_model_dropdown_open,
            wb.anthropic_custom_model_mode,
            &wb.provider_inputs.anthropic_model,
            cx.listener(|this, _, _, cx| {
                let next = !this.anthropic_model_dropdown_open;
                this.close_provider_dropdowns();
                this.anthropic_model_dropdown_open = next;
                cx.notify();
            }),
            cx.listener(|this, _, _, cx| {
                this.anthropic_custom_model_mode = !this.anthropic_custom_model_mode;
                this.anthropic_model_dropdown_open = false;
                cx.notify();
            }),
            |mid, cx| {
                Box::new(cx.listener(move |this, _, window, cx| {
                    this.provider_inputs
                        .anthropic_model
                        .update(cx, |st, cx| st.set_value(mid.clone(), window, cx));
                    this.anthropic_model_dropdown_open = false;
                    this.anthropic_custom_model_mode = false;
                    cx.notify();
                }))
            },
            cx,
        ))
        .child(field(
            "API Base URL",
            theme::styled_input(&wb.provider_inputs.anthropic_base_url),
        ))
        .child(
            div()
                .flex()
                .gap(px(10.))
                .child(div().flex_1().min_w_0().child(field(
                    "Max Tokens",
                    theme::styled_input(&wb.provider_inputs.anthropic_max_tokens),
                )))
                .child(div().flex_1().min_w_0().child(field(
                    "Thinking Budget",
                    theme::styled_input(&wb.provider_inputs.anthropic_thinking),
                ))),
        )
        .child(provider_card_footer(
            wb.provider_testing,
            ProviderId::Anthropic,
            cx,
        ))
}

fn render_openai_sub_card(
    wb: &VersyxDeskWorkbench,
    oai: &versyxdesk_core::types::SanitizedOpenAISubConfig,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement {
    let is_sub = wb.openai_mode_draft == OpenAISubMode::Subscription;
    let cur_model = wb.provider_inputs.openai_model.read(cx).value().to_string();
    let display_model = wb
        .openai_models
        .iter()
        .find(|m| m.id == cur_model)
        .map(|m| m.display_name.clone())
        .unwrap_or_else(|| {
            if cur_model.trim().is_empty() {
                "Select OpenAI model…".to_string()
            } else {
                cur_model.clone()
            }
        });

    let source_pill: Option<&'static str> = match wb.openai_models_source.as_str() {
        "codex-live" => Some("LIVE CODEX"),
        "api" => Some("LIVE API"),
        _ => None,
    };

    div()
        .rounded(px(theme::RADIUS_MD))
        .bg(theme::bg_card())
        .border_1()
        .border_color(theme::border_hairline())
        .p(px(14.))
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
                        .text_size(px(theme::TEXT_BASE))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(theme::text_white())
                        .child("OpenAI Sub"),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .when(!is_sub, |hdr| {
                            hdr.child(
                                div()
                                    .px(px(6.))
                                    .py(px(2.))
                                    .rounded(px(theme::RADIUS_XS))
                                    .bg(if oai.has_api_key {
                                        theme::signal_live_bg()
                                    } else {
                                        theme::amber_bg()
                                    })
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(theme::TEXT_2XS))
                                    .text_color(if oai.has_api_key {
                                        theme::signal_live_text()
                                    } else {
                                        theme::amber_300()
                                    })
                                    .child(if oai.has_api_key {
                                        format!("Key {}", oai.api_key_preview)
                                    } else {
                                        "No Key".to_string()
                                    }),
                            )
                        })
                        .when_some(source_pill, |hdr, lbl| {
                            hdr.child(
                                div()
                                    .px(px(6.))
                                    .py(px(2.))
                                    .rounded(px(theme::RADIUS_XS))
                                    .bg(theme::signal_live_bg())
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(theme::TEXT_2XS))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::signal_live_text())
                                    .child(lbl),
                            )
                        }),
                ),
        )
        // 2-col flat segmented switcher: ChatGPT Sub (OAuth) | OpenAI API Key
        .child(
            div()
                .w_full()
                .p(px(2.))
                .rounded(px(theme::RADIUS_SM))
                .bg(theme::bg_input())
                .grid()
                .grid_cols(2)
                .gap(px(2.))
                .child(seg_btn(
                    ("oai-mode", 0),
                    "ChatGPT Sub (OAuth)",
                    is_sub,
                    cx.listener(|this, _, _, cx| {
                        this.openai_mode_draft = OpenAISubMode::Subscription;
                        this.openai_model_dropdown_open = false;
                        this.refresh_openai_models_for_mode(OpenAISubMode::Subscription, cx);
                        cx.notify();
                    }),
                ))
                .child(seg_btn(
                    ("oai-mode", 1),
                    "OpenAI API Key",
                    !is_sub,
                    cx.listener(|this, _, _, cx| {
                        this.openai_mode_draft = OpenAISubMode::ApiKey;
                        this.openai_model_dropdown_open = false;
                        this.refresh_openai_models_for_mode(OpenAISubMode::ApiKey, cx);
                        cx.notify();
                    }),
                )),
        )
        // Subscription Mode Body
        .when(is_sub, |card| {
            card.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(9.))
                    .child(
                        div()
                            .px(px(10.))
                            .py(px(8.))
                            .rounded(px(theme::RADIUS_SM))
                            .bg(theme::bg_input())
                            .border_1()
                            .border_color(if oai.oauth_connected {
                                theme::signal_live_border()
                            } else {
                                theme::border_subtle()
                            })
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex_1()
                                    .flex()
                                    .flex_col()
                                    .gap(px(3.))
                                    .min_w_0()
                                    .child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .items_center()
                                            .gap(px(6.))
                                            .child(
                                                div()
                                                    .size(px(7.))
                                                    .rounded_full()
                                                    .bg(if oai.oauth_connected {
                                                        theme::signal_live()
                                                    } else {
                                                        theme::text_dim()
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(theme::TEXT_SM))
                                                    .font_weight(gpui::FontWeight::MEDIUM)
                                                    .text_color(if oai.oauth_connected {
                                                        theme::signal_live_text()
                                                    } else {
                                                        theme::text_secondary()
                                                    })
                                                    .child(if oai.oauth_connected {
                                                        "Subscription Active"
                                                    } else {
                                                        "Not signed in"
                                                    }),
                                            )
                                            .when_some(
                                                oai.oauth_plan_type
                                                    .as_ref()
                                                    .filter(|_| oai.oauth_connected),
                                                |row, plan| {
                                                    row.child(
                                                        div()
                                                            .px(px(5.))
                                                            .py(px(1.))
                                                            .rounded(px(theme::RADIUS_XS))
                                                            .bg(theme::bg_selected())
                                                            .font_family(theme::MONO_FONT)
                                                            .text_size(px(theme::TEXT_2XS))
                                                            .font_weight(gpui::FontWeight::MEDIUM)
                                                            .text_color(theme::text_primary())
                                                            .child(plan.to_uppercase()),
                                                    )
                                                },
                                            ),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .truncate()
                                            .text_size(px(theme::TEXT_XS))
                                            .text_color(theme::text_muted())
                                            .child(if oai.oauth_connected {
                                                oai.oauth_email.clone().unwrap_or_else(|| {
                                                    "ChatGPT OAuth Connected".into()
                                                })
                                            } else if oai.codex_cli_auth_found {
                                                "Detected ~/.codex/auth.json — click Import ~/.codex."
                                                    .into()
                                            } else {
                                                "Sign in via ChatGPT OAuth, Device Code, or Codex CLI."
                                                    .into()
                                            }),
                                    ),
                            )
                            .when(oai.oauth_connected, |box_el| {
                                box_el.child(
                                    div()
                                        .id("oai-disconnect")
                                        .flex_none()
                                        .px(px(7.))
                                        .py(px(3.))
                                        .rounded(px(theme::RADIUS_SM))
                                        .text_size(px(theme::TEXT_XS))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(theme::rose_300())
                                        .cursor_pointer()
                                        .hover(|s| s.bg(theme::rose_bg()).text_color(theme::rose_200()))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            CONFIG_STORE.set_openai_oauth_tokens(None);
                                            this.provider_banner = Some((
                                                BannerKind::Success,
                                                "Disconnected OpenAI OAuth.".into(),
                                            ));
                                            this.refresh_openai_models_for_mode(
                                                OpenAISubMode::Subscription,
                                                cx,
                                            );
                                            this.refresh_all_snapshots(cx);
                                        }))
                                        .child("Disconnect"),
                                )
                            }),
                    )
                    // Full-width sleek ChatGPT OAuth CTA (elevated when already signed in)
                    .child({
                        let oauth_pending = wb.oauth_status.state == "pending";
                        div()
                            .id("oai-browser-login")
                            .w_full()
                            .h(px(32.))
                            .rounded(px(theme::RADIUS_SM))
                            .bg(if oai.oauth_connected || oauth_pending {
                                theme::btn_elevated_bg()
                            } else {
                                theme::btn_primary_bg()
                            })
                            .border_1()
                            .border_color(if oai.oauth_connected || oauth_pending {
                                theme::border_subtle()
                            } else {
                                theme::btn_primary_border()
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(px(6.))
                            .text_size(px(theme::TEXT_SM))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(if oauth_pending {
                                theme::text_muted()
                            } else {
                                theme::text_white()
                            })
                            .when(!oauth_pending, |b| {
                                b.cursor_pointer().hover(|s| {
                                    if oai.oauth_connected {
                                        s.bg(theme::btn_elevated_hover())
                                    } else {
                                        s.bg(theme::btn_primary_hover())
                                            .border_color(theme::btn_primary_border_hover())
                                    }
                                })
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.oauth_status.state == "pending" {
                                    return;
                                }
                                let rt = this.tokio_rt.clone();
                                let weak = cx.entity().downgrade();
                                cx.spawn(async move |_, cx| {
                                    let res = rt
                                        .spawn(openai_sub::start_openai_oauth_browser_flow())
                                        .await
                                        .unwrap_or_else(|e| Err(e.to_string()));
                                    let _ = weak.update(cx, |this, cx| match res {
                                        Ok(st) => {
                                            if let Some(ref url) = st.authorize_url {
                                                this.open_system_url(url, cx);
                                            }
                                            this.oauth_status = st;
                                            this.provider_banner = Some((
                                                BannerKind::Info,
                                                "Opened ChatGPT sign-in in your browser…".into(),
                                            ));
                                            cx.notify();
                                        }
                                        Err(e) => {
                                            this.provider_banner = Some((BannerKind::Error, e));
                                            cx.notify();
                                        }
                                    });
                                })
                                .detach();
                            }))
                            .child(if oauth_pending {
                                "Waiting for ChatGPT Browser Sign-In…"
                            } else if oai.oauth_connected {
                                "Re-authenticate with ChatGPT (OAuth)"
                            } else {
                                "Sign in with ChatGPT (OAuth)"
                            })
                    })
                    // 2-col row: Device Code Login | Import ~/.codex
                    .child(
                        div()
                            .w_full()
                            .grid()
                            .grid_cols(2)
                            .gap(px(8.))
                            .child(
                                div()
                                    .id("oai-device-start")
                                    .h(px(30.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(theme::bg_pill())
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(theme::TEXT_XS))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::text_secondary())
                                    .cursor_pointer()
                                    .hover(|s| {
                                        s.bg(theme::bg_pill_hover())
                                            .text_color(theme::text_white())
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let rt = this.tokio_rt.clone();
                                        let weak = cx.entity().downgrade();
                                        cx.spawn(async move |_, cx| {
                                            let res = rt
                                                .spawn(openai_sub::start_openai_device_auth())
                                                .await
                                                .unwrap_or_else(|e| Err(e.to_string()));
                                            let _ = weak.update(cx, |this, cx| match res {
                                                Ok(dc) => {
                                                    this.open_system_url(
                                                        &dc.verification_uri,
                                                        cx,
                                                    );
                                                    this.device_code = Some(dc);
                                                    cx.notify();
                                                }
                                                Err(e) => {
                                                    this.provider_banner =
                                                        Some((BannerKind::Error, e));
                                                    cx.notify();
                                                }
                                            });
                                        })
                                        .detach();
                                    }))
                                    .child("Device Code Login"),
                            )
                            .child(
                                div()
                                    .id("oai-import-codex")
                                    .h(px(30.))
                                    .rounded(px(theme::RADIUS_SM))
                                    .bg(if oai.codex_cli_auth_found {
                                        theme::signal_live_bg()
                                    } else {
                                        theme::bg_pill()
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(theme::TEXT_XS))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(if oai.codex_cli_auth_found {
                                        theme::signal_live_text()
                                    } else {
                                        theme::text_secondary()
                                    })
                                    .cursor_pointer()
                                    .hover(|s| {
                                        if oai.codex_cli_auth_found {
                                            s.bg(rgba(0x22c55e2e))
                                        } else {
                                            s.bg(theme::bg_pill_hover())
                                                .text_color(theme::text_white())
                                        }
                                    })
                                    .on_click(cx.listener(|_this, _, _, cx| {
                                        let weak = cx.entity().downgrade();
                                        cx.spawn(async move |_, cx| {
                                            let res = cx
                                                .background_executor()
                                                .spawn(async move {
                                                    openai_sub::import_codex_cli_auth()
                                                })
                                                .await;
                                            let _ = weak.update(cx, |this, cx| match res {
                                                Ok(t) => {
                                                    this.provider_banner = Some((
                                                        BannerKind::Success,
                                                        format!(
                                                            "Imported ~/.codex auth ({}). Fetching live models…",
                                                            t.email
                                                                .as_deref()
                                                                .unwrap_or("ChatGPT")
                                                        ),
                                                    ));
                                                    this.refresh_all_snapshots(cx);
                                                    this.refresh_openai_models_for_mode(
                                                        OpenAISubMode::Subscription,
                                                        cx,
                                                    );
                                                }
                                                Err(e) => {
                                                    this.provider_banner =
                                                        Some((BannerKind::Error, e));
                                                    cx.notify();
                                                }
                                            });
                                        })
                                        .detach();
                                    }))
                                    .child(if oai.codex_cli_auth_found {
                                        "Import ~/.codex ✓"
                                    } else {
                                        "Import ~/.codex"
                                    }),
                            ),
                    )
                    // Active Device Code Box
                    .when_some(wb.device_code.as_ref(), |col, dc| {
                        let da_id = dc.device_auth_id.clone();
                        let u_code = dc.user_code.clone();
                        col.child(
                            div()
                                .p(px(10.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(theme::bg_input())
                                .border_1()
                                .border_color(theme::border_strong())
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(theme::TEXT_BASE))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(theme::text_white())
                                        .child(format!("Code: {}", dc.user_code)),
                                )
                                .child(
                                    div()
                                        .id("oai-device-poll")
                                        .flex_none()
                                        .px(px(10.))
                                        .py(px(5.))
                                        .rounded(px(theme::RADIUS_SM))
                                        .bg(theme::btn_elevated_bg())
                                        .text_size(px(theme::TEXT_XS))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(theme::text_white())
                                        .cursor_pointer()
                                        .hover(|s| s.bg(theme::btn_elevated_hover()))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let rt = this.tokio_rt.clone();
                                            let da = da_id.clone();
                                            let uc = u_code.clone();
                                            let weak = cx.entity().downgrade();
                                            cx.spawn(async move |_, cx| {
                                                let res = rt
                                                    .spawn(async move {
                                                        openai_sub::poll_openai_device_auth(
                                                            &da, &uc,
                                                        )
                                                        .await
                                                    })
                                                    .await
                                                    .unwrap_or_else(|e| Err(e.to_string()));
                                                let _ = weak.update(cx, |this, cx| match res {
                                                    Ok(r) if r.status == "authorized" => {
                                                        this.device_code = None;
                                                        this.provider_banner = Some((
                                                            BannerKind::Success,
                                                            "Device sign-in complete. Loading live models…".into(),
                                                        ));
                                                        this.refresh_all_snapshots(cx);
                                                        this.refresh_openai_models_for_mode(
                                                            OpenAISubMode::Subscription,
                                                            cx,
                                                        );
                                                    }
                                                    Ok(r) => {
                                                        this.provider_banner = Some((
                                                            BannerKind::Info,
                                                            r.error.unwrap_or_else(|| {
                                                                "Still waiting in browser…".into()
                                                            }),
                                                        ));
                                                        cx.notify();
                                                    }
                                                    Err(e) => {
                                                        this.provider_banner =
                                                            Some((BannerKind::Error, e));
                                                        cx.notify();
                                                    }
                                                });
                                            })
                                            .detach();
                                        }))
                                        .child("Complete"),
                                ),
                        )
                    })
                    .child(field(
                        "Or Paste OAuth Access Token (optional)",
                        theme::styled_secret_input(&wb.provider_inputs.openai_oauth_token),
                    )),
            )
        })
        // API Key Mode Body
        .when(!is_sub, |card| {
            card.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(field(
                        "OpenAI API Key",
                        theme::styled_secret_input(&wb.provider_inputs.openai_api_key),
                    ))
                    .child(field(
                        "Base URL (OpenAI or compatible)",
                        theme::styled_input(&wb.provider_inputs.openai_base_url),
                    )),
            )
        })
        .child(render_model_dropdown(
            "oai-model",
            "Model",
            Some(
                div()
                    .id("oai-refresh-models")
                    .px(px(6.))
                    .py(px(2.))
                    .rounded(px(4.))
                    .font_family(theme::MONO_FONT)
                    .text_size(px(theme::TEXT_2XS))
                    .text_color(theme::text_muted())
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::bg_white_06()).text_color(theme::text_white()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        let mode = this.openai_mode_draft;
                        this.refresh_openai_models_for_mode(mode, cx);
                    }))
                    .child("Refresh")
                    .into_any_element(),
            ),
            &display_model,
            &cur_model,
            &wb.openai_models,
            wb.openai_model_dropdown_open,
            wb.openai_custom_model_mode,
            &wb.provider_inputs.openai_model,
            cx.listener(|this, _, _, cx| {
                let next = !this.openai_model_dropdown_open;
                this.close_provider_dropdowns();
                this.openai_model_dropdown_open = next;
                cx.notify();
            }),
            cx.listener(|this, _, _, cx| {
                this.openai_custom_model_mode = !this.openai_custom_model_mode;
                this.openai_model_dropdown_open = false;
                cx.notify();
            }),
            |mid, cx| {
                Box::new(cx.listener(move |this, _, window, cx| {
                    this.provider_inputs
                        .openai_model
                        .update(cx, |st, cx| st.set_value(mid.clone(), window, cx));
                    this.openai_model_dropdown_open = false;
                    this.openai_custom_model_mode = false;
                    cx.notify();
                }))
            },
            cx,
        ))
        .child(provider_card_footer(
            wb.provider_testing,
            ProviderId::OpenAISub,
            cx,
        ))
}

fn render_gemini_card(
    wb: &VersyxDeskWorkbench,
    gem: &versyxdesk_core::types::SanitizedGeminiConfig,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement {
    let cur_model = wb.provider_inputs.gemini_model.read(cx).value().to_string();
    let display_model = wb
        .gemini_models
        .iter()
        .find(|m| m.id == cur_model)
        .map(|m| m.display_name.clone())
        .unwrap_or_else(|| {
            if cur_model.trim().is_empty() {
                "Select Gemini model…".to_string()
            } else {
                cur_model.clone()
            }
        });
    let is_live = wb.gemini_models_source == "api";

    div()
        .rounded(px(theme::RADIUS_MD))
        .bg(theme::bg_card())
        .border_1()
        .border_color(theme::border_hairline())
        .p(px(14.))
        .flex()
        .flex_col()
        .gap(px(12.))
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
                        .truncate()
                        .text_size(px(theme::TEXT_BASE))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(theme::text_white())
                        .child("Google Gemini API"),
                )
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .child(
                            div()
                                .px(px(6.))
                                .py(px(2.))
                                .rounded(px(theme::RADIUS_XS))
                                .bg(if gem.has_api_key {
                                    theme::signal_live_bg()
                                } else {
                                    theme::amber_bg()
                                })
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_2XS))
                                .text_color(if gem.has_api_key {
                                    theme::signal_live_text()
                                } else {
                                    theme::amber_300()
                                })
                                .child(if gem.has_api_key {
                                    format!("Key {}", gem.api_key_preview)
                                } else {
                                    "No Key".to_string()
                                }),
                        )
                        .when(gem.has_api_key, |hdr| {
                            hdr.child(
                                div()
                                    .id("gem-clear-key")
                                    .px(px(5.))
                                    .py(px(2.))
                                    .rounded(px(theme::RADIUS_XS))
                                    .text_size(px(theme::TEXT_2XS))
                                    .text_color(theme::text_muted())
                                    .cursor_pointer()
                                    .hover(|s| {
                                        s.bg(theme::rose_bg()).text_color(theme::rose_300())
                                    })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.clear_saved_provider_api_key(
                                            ProviderId::Gemini,
                                            window,
                                            cx,
                                        );
                                    }))
                                    .child("Clear"),
                            )
                        })
                        .when(is_live, |hdr| {
                            hdr.child(cap_badge(
                                "LIVE",
                                theme::signal_live_bg(),
                                theme::signal_live_text(),
                            ))
                        }),
                ),
        )
        .child(field(
            "Gemini API Key (sent via x-goog-api-key header)",
            theme::styled_secret_input(&wb.provider_inputs.gemini_key),
        ))
        .child(render_model_dropdown(
            "gem-model",
            "Model",
            None,
            &display_model,
            &cur_model,
            &wb.gemini_models,
            wb.gemini_model_dropdown_open,
            wb.gemini_custom_model_mode,
            &wb.provider_inputs.gemini_model,
            cx.listener(|this, _, _, cx| {
                let next = !this.gemini_model_dropdown_open;
                this.close_provider_dropdowns();
                this.gemini_model_dropdown_open = next;
                cx.notify();
            }),
            cx.listener(|this, _, _, cx| {
                this.gemini_custom_model_mode = !this.gemini_custom_model_mode;
                this.gemini_model_dropdown_open = false;
                cx.notify();
            }),
            |mid, cx| {
                Box::new(cx.listener(move |this, _, window, cx| {
                    this.provider_inputs
                        .gemini_model
                        .update(cx, |st, cx| st.set_value(mid.clone(), window, cx));
                    this.gemini_model_dropdown_open = false;
                    this.gemini_custom_model_mode = false;
                    cx.notify();
                }))
            },
            cx,
        ))
        .child(field(
            "API Base URL",
            theme::styled_input(&wb.provider_inputs.gemini_base_url),
        ))
        .child(
            div()
                .flex()
                .gap(px(10.))
                .child(div().flex_1().min_w_0().child(field(
                    "Max Tokens",
                    theme::styled_input(&wb.provider_inputs.gemini_max_tokens),
                )))
                .child(div().flex_1().min_w_0().child(field(
                    "Thinking Budget",
                    theme::styled_input(&wb.provider_inputs.gemini_thinking),
                ))),
        )
        .child(provider_card_footer(
            wb.provider_testing,
            ProviderId::Gemini,
            cx,
        ))
}

fn render_openai_compat_card(
    wb: &VersyxDeskWorkbench,
    oc: &versyxdesk_core::types::SanitizedOpenAICompatConfig,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement {
    let cur_model = wb
        .provider_inputs
        .openai_compat_model
        .read(cx)
        .value()
        .to_string();
    let display_model = wb
        .openai_compat_models
        .iter()
        .find(|m| m.id == cur_model)
        .map(|m| m.display_name.clone())
        .unwrap_or_else(|| {
            if cur_model.trim().is_empty() {
                "Select or enter model ID…".to_string()
            } else {
                cur_model.clone()
            }
        });
    let auth = wb.openai_compat_auth_draft;
    let tools_on = wb.openai_compat_supports_tools_draft;
    let is_azure = wb.openai_compat_preset_draft.eq_ignore_ascii_case("azure");

    div()
        .rounded(px(theme::RADIUS_MD))
        .bg(theme::bg_card())
        .border_1()
        .border_color(theme::border_hairline())
        .p(px(14.))
        .flex()
        .flex_col()
        .gap(px(12.))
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
                        .truncate()
                        .text_size(px(theme::TEXT_BASE))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(theme::text_white())
                        .child("OpenAI-Compatible"),
                )
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .when(auth != OpenAICompatAuthStyle::None, |hdr| {
                            hdr.child(
                                div()
                                    .px(px(6.))
                                    .py(px(2.))
                                    .rounded(px(theme::RADIUS_XS))
                                    .bg(if oc.has_api_key {
                                        theme::signal_live_bg()
                                    } else {
                                        theme::amber_bg()
                                    })
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(theme::TEXT_2XS))
                                    .text_color(if oc.has_api_key {
                                        theme::signal_live_text()
                                    } else {
                                        theme::amber_300()
                                    })
                                    .child(if oc.has_api_key {
                                        format!("Key {}", oc.api_key_preview)
                                    } else {
                                        "No Key".to_string()
                                    }),
                            )
                            .when(oc.has_api_key, |h2| {
                                h2.child(
                                    div()
                                        .id("oc-clear-key")
                                        .px(px(5.))
                                        .py(px(2.))
                                        .rounded(px(theme::RADIUS_XS))
                                        .text_size(px(theme::TEXT_2XS))
                                        .text_color(theme::text_muted())
                                        .cursor_pointer()
                                        .hover(|s| {
                                            s.bg(theme::rose_bg()).text_color(theme::rose_300())
                                        })
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.clear_saved_provider_api_key(
                                                ProviderId::OpenAICompat,
                                                window,
                                                cx,
                                            );
                                        }))
                                        .child("Clear"),
                                )
                            })
                        }),
                ),
        )
        // Preset chips
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(5.))
                .child(
                    div()
                        .text_size(px(theme::TEXT_XS))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(theme::text_muted())
                        .child("Endpoint Preset"),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(4.))
                        .children(OPENAI_COMPAT_PRESETS.iter().enumerate().map(|(ix, p)| {
                            let pid = p.id;
                            let active = wb
                                .openai_compat_preset_draft
                                .eq_ignore_ascii_case(pid);
                            div()
                                .id(("oc-preset", ix))
                                .px(px(8.))
                                .py(px(4.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(if active {
                                    theme::bg_selected()
                                } else {
                                    theme::bg_input()
                                })
                                .border_1()
                                .border_color(if active {
                                    theme::border_strong()
                                } else {
                                    theme::border_subtle()
                                })
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(if active {
                                    theme::text_white()
                                } else {
                                    theme::text_muted()
                                })
                                .cursor_pointer()
                                .hover(|s| {
                                    if active {
                                        s
                                    } else {
                                        s.bg(theme::bg_hover()).text_color(theme::text_white())
                                    }
                                })
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.apply_openai_compat_preset(pid, window, cx);
                                }))
                                .child(p.label)
                        })),
                ),
        )
        .child(field(
            "Base URL",
            theme::styled_input(&wb.provider_inputs.openai_compat_base_url),
        ))
        // Auth style segmented switcher
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(5.))
                .child(
                    div()
                        .text_size(px(theme::TEXT_XS))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(theme::text_muted())
                        .child("Authentication Header"),
                )
                .child(
                    div()
                        .w_full()
                        .p(px(2.))
                        .rounded(px(theme::RADIUS_SM))
                        .bg(theme::bg_input())
                        .grid()
                        .grid_cols(3)
                        .gap(px(2.))
                        .child(seg_btn(
                            ("oc-auth", 0),
                            "Bearer",
                            auth == OpenAICompatAuthStyle::Bearer,
                            cx.listener(|this, _, _, cx| {
                                this.openai_compat_auth_draft = OpenAICompatAuthStyle::Bearer;
                                cx.notify();
                            }),
                        ))
                        .child(seg_btn(
                            ("oc-auth", 1),
                            "api-key",
                            auth == OpenAICompatAuthStyle::ApiKeyHeader,
                            cx.listener(|this, _, _, cx| {
                                this.openai_compat_auth_draft =
                                    OpenAICompatAuthStyle::ApiKeyHeader;
                                cx.notify();
                            }),
                        ))
                        .child(seg_btn(
                            ("oc-auth", 2),
                            "None (Local)",
                            auth == OpenAICompatAuthStyle::None,
                            cx.listener(|this, _, _, cx| {
                                this.openai_compat_auth_draft = OpenAICompatAuthStyle::None;
                                cx.notify();
                            }),
                        )),
                ),
        )
        .when(auth != OpenAICompatAuthStyle::None, |card| {
            card.child(field(
                if auth == OpenAICompatAuthStyle::ApiKeyHeader {
                    "API Key (api-key header)"
                } else {
                    "API Key (Bearer token)"
                },
                theme::styled_secret_input(&wb.provider_inputs.openai_compat_key),
            ))
        })
        .child(render_model_dropdown(
            "oc-model",
            "Model",
            Some(
                div()
                    .id("oc-refresh-btn")
                    .px(px(6.))
                    .py(px(2.))
                    .rounded(px(4.))
                    .font_family(theme::MONO_FONT)
                    .text_size(px(theme::TEXT_2XS))
                    .text_color(theme::text_muted())
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::bg_white_06()).text_color(theme::text_white()))
                    .on_click(cx.listener(|this, _, window, cx| {
                        if let Err(err) =
                            this.persist_provider_draft(ProviderId::OpenAICompat, window, cx)
                        {
                            this.provider_banner = Some((BannerKind::Error, err));
                            cx.notify();
                            return;
                        }
                        this.refresh_openai_compat_models(true, cx);
                    }))
                    .child("Fetch Models")
                    .into_any_element(),
            ),
            &display_model,
            &cur_model,
            &wb.openai_compat_models,
            wb.openai_compat_model_dropdown_open,
            wb.openai_compat_custom_model_mode || wb.openai_compat_models.is_empty(),
            &wb.provider_inputs.openai_compat_model,
            cx.listener(|this, _, _, cx| {
                let next = !this.openai_compat_model_dropdown_open;
                this.close_provider_dropdowns();
                this.openai_compat_model_dropdown_open = next;
                cx.notify();
            }),
            cx.listener(|this, _, _, cx| {
                this.openai_compat_custom_model_mode = !this.openai_compat_custom_model_mode;
                this.openai_compat_model_dropdown_open = false;
                cx.notify();
            }),
            |mid, cx| {
                Box::new(cx.listener(move |this, _, window, cx| {
                    this.provider_inputs
                        .openai_compat_model
                        .update(cx, |st, cx| st.set_value(mid.clone(), window, cx));
                    this.openai_compat_model_dropdown_open = false;
                    this.openai_compat_custom_model_mode = false;
                    cx.notify();
                }))
            },
            cx,
        ))
        .child(
            div()
                .flex()
                .gap(px(10.))
                .child(div().flex_1().min_w_0().child(field(
                    "Max Tokens",
                    theme::styled_input(&wb.provider_inputs.openai_compat_max_tokens),
                )))
                .child(div().flex_1().min_w_0().child(field(
                    if is_azure {
                        "Azure api-version"
                    } else {
                        "API Version (optional)"
                    },
                    theme::styled_input(&wb.provider_inputs.openai_compat_api_version),
                ))),
        )
        // Native tool calling toggle
        .child(
            div()
                .id("oc-tools-toggle")
                .px(px(10.))
                .py(px(7.))
                .rounded(px(theme::RADIUS_SM))
                .bg(theme::bg_input())
                .border_1()
                .border_color(theme::border_subtle())
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .cursor_pointer()
                .hover(|s| s.border_color(theme::border_strong()))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.openai_compat_supports_tools_draft =
                        !this.openai_compat_supports_tools_draft;
                    cx.notify();
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(theme::TEXT_XS))
                        .text_color(theme::text_primary())
                        .child("Native Function Calling (auto-falls back to JSON if unsupported)"),
                )
                .child(
                    div()
                        .flex_none()
                        .px(px(6.))
                        .py(px(1.5))
                        .rounded(px(theme::RADIUS_XS))
                        .bg(if tools_on {
                            theme::signal_live_bg()
                        } else {
                            theme::bg_pill()
                        })
                        .font_family(theme::MONO_FONT)
                        .text_size(px(theme::TEXT_2XS))
                        .text_color(if tools_on {
                            theme::signal_live_text()
                        } else {
                            theme::text_muted()
                        })
                        .child(if tools_on { "TOOLS ON" } else { "JSON MODE" }),
                ),
        )
        .child(provider_card_footer(
            wb.provider_testing,
            ProviderId::OpenAICompat,
            cx,
        ))
}

fn render_local_harness_card(
    wb: &VersyxDeskWorkbench,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement {
    let is_mcp_only = wb.harness_preset_draft.is_mcp_only();
    let is_antigravity = wb.harness_preset_draft == HarnessPreset::Antigravity;
    let is_mcp = is_mcp_only || wb.harness_mode_draft == HarnessMode::Mcp;
    let is_custom = wb.harness_preset_draft == HarnessPreset::Custom;
    let effective_timeout_ms = wb
        .provider_inputs
        .harness_custom_mins
        .read(cx)
        .value()
        .trim()
        .parse::<u64>()
        .map(|mins| {
            if mins == 0 {
                0
            } else {
                mins.saturating_mul(60_000).min(2_147_000_000)
            }
        })
        .unwrap_or(wb.harness_timeout_ms_draft);
    let timeout_summary = format_timeout_summary(effective_timeout_ms);

    div()
        .rounded(px(theme::RADIUS_MD))
        .bg(theme::bg_card())
        .border_1()
        .border_color(theme::border_hairline())
        .p(px(14.))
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
                        .text_size(px(theme::TEXT_BASE))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(theme::text_white())
                        .child("Local CLI Harness"),
                )
                .child(
                    div()
                        .id("cli-rescan-btn")
                        .px(px(7.))
                        .py(px(3.))
                        .rounded(px(theme::RADIUS_SM))
                        .text_size(px(theme::TEXT_XS))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(theme::text_muted())
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_white()))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.trigger_discovery(cx);
                        }))
                        .child("Rescan"),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .children(wb.discovered_harnesses.iter().enumerate().map(|(ix, h)| {
                    let preset = h.id;
                    let active = wb.harness_preset_draft == preset;
                    let mcp_capable = harness_supports_mcp(preset);
                    let subtitle = if h.found {
                        h.version
                            .clone()
                            .or_else(|| h.path.clone())
                            .unwrap_or_else(|| "installed".into())
                    } else {
                        "Not found on PATH".to_string()
                    };
                    div()
                        .id(("harness-row", ix))
                        .w_full()
                        .px(px(9.))
                        .py(px(7.))
                        .rounded(px(theme::RADIUS_SM))
                        .bg(if active {
                            theme::bg_selected()
                        } else {
                            theme::bg_input()
                        })
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .cursor_pointer()
                        .hover(|s| {
                            if active {
                                s
                            } else {
                                s.bg(theme::bg_card_hover())
                            }
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.harness_preset_draft = preset;
                            if preset.is_mcp_only() {
                                this.harness_mode_draft = HarnessMode::Mcp;
                                if this.antigravity_models.is_empty() {
                                    this.refresh_antigravity_models(cx);
                                }
                            }
                            cx.notify();
                        }))
                        .child(
                            div()
                                .flex_1()
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .min_w_0()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .child(
                                            div()
                                                .truncate()
                                                .text_size(px(theme::TEXT_SM))
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(if active {
                                                    theme::text_white()
                                                } else {
                                                    theme::text_primary()
                                                })
                                                .child(h.name),
                                        )
                                        .when(mcp_capable, |r| {
                                            r.child(
                                                div()
                                                    .flex_none()
                                                    .px(px(5.))
                                                    .py(px(1.))
                                                    .rounded(px(theme::RADIUS_XS))
                                                    .bg(theme::bg_pill())
                                                    .font_family(theme::MONO_FONT)
                                                    .text_size(px(theme::TEXT_2XS))
                                                    .font_weight(gpui::FontWeight::MEDIUM)
                                                    .text_color(theme::text_secondary())
                                                    .child("MCP"),
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .truncate()
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(theme::TEXT_XS))
                                        .text_color(theme::text_dim())
                                        .child(subtitle),
                                ),
                        )
                        .child(
                            div()
                                .flex_none()
                                .px(px(5.))
                                .py(px(1.))
                                .rounded(px(theme::RADIUS_XS))
                                .bg(if h.found {
                                    theme::signal_live_bg()
                                } else {
                                    theme::bg_white_03()
                                })
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_2XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(if h.found {
                                    theme::signal_live_text()
                                } else {
                                    theme::text_dim()
                                })
                                .child(if h.found { "INSTALLED" } else { "MISSING" }),
                        )
                }))
                .child(
                    div()
                        .id("harness-row-custom")
                        .w_full()
                        .px(px(9.))
                        .py(px(7.))
                        .rounded(px(theme::RADIUS_SM))
                        .bg(if is_custom {
                            theme::bg_selected()
                        } else {
                            theme::bg_input()
                        })
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .cursor_pointer()
                        .hover(|s| {
                            if is_custom {
                                s
                            } else {
                                s.bg(theme::bg_card_hover())
                            }
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.harness_preset_draft = HarnessPreset::Custom;
                            cx.notify();
                        }))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .w_full()
                                        .truncate()
                                        .text_size(px(theme::TEXT_SM))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(if is_custom {
                                            theme::text_white()
                                        } else {
                                            theme::text_primary()
                                        })
                                        .child("Custom CLI Harness"),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .truncate()
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(theme::TEXT_XS))
                                        .text_color(theme::text_dim())
                                        .child("Custom command template with {{prompt}}"),
                                ),
                        )
                        .child(
                            div()
                                .flex_none()
                                .px(px(5.))
                                .py(px(1.))
                                .rounded(px(theme::RADIUS_XS))
                                .bg(theme::bg_pill())
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_2XS))
                                .text_color(theme::text_secondary())
                                .child("CUSTOM"),
                        ),
                ),
        )
        .child(
            div()
                .w_full()
                .p(px(2.))
                .rounded(px(theme::RADIUS_SM))
                .bg(theme::bg_input())
                .grid()
                .grid_cols(2)
                .gap(px(2.))
                .child(seg_btn(
                    ("hmode", 0),
                    "MCP Native Tools",
                    is_mcp,
                    cx.listener(|this, _, _, cx| {
                        this.harness_mode_draft = HarnessMode::Mcp;
                        cx.notify();
                    }),
                ))
                .child(if is_mcp_only {
                    div()
                        .id(("hmode", 1usize))
                        .min_w_0()
                        .h(px(28.))
                        .px(px(6.))
                        .rounded(px(theme::RADIUS_SM))
                        .flex()
                        .items_center()
                        .justify_center()
                        .tooltip(|window, cx| {
                            Tooltip::new(
                                "Antigravity CLI (agy) runs exclusively in MCP Native mode so Antigravity remains the agent harness (ToS Section 6 compliant).",
                            )
                            .build(window, cx)
                        })
                        .child(
                            div()
                                .truncate()
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text_dim())
                                .child("MCP Only (ToS)"),
                        )
                        .into_any_element()
                } else {
                    seg_btn(
                        ("hmode", 1),
                        "Vision-Loop JSON",
                        !is_mcp,
                        cx.listener(|this, _, _, cx| {
                            this.harness_mode_draft = HarnessMode::VisionLoop;
                            cx.notify();
                        }),
                    )
                    .into_any_element()
                }),
        )
        .when(is_antigravity, |card| {
            let cur_model = wb
                .provider_inputs
                .harness_model
                .read(cx)
                .value()
                .trim()
                .to_string();
            card.child(
                div()
                    .rounded(px(theme::RADIUS_SM))
                    .bg(theme::bg_input())
                    .border_1()
                    .border_color(theme::border_subtle())
                    .p(px(9.))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(6.))
                            .child(
                                div()
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(theme::TEXT_2XS))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::text_secondary())
                                    .child(format!(
                                        "ANTIGRAVITY MODELS ({})",
                                        wb.antigravity_models.len()
                                    )),
                            )
                            .child(
                                div()
                                    .id("agy-models-refresh")
                                    .px(px(6.))
                                    .py(px(2.))
                                    .rounded(px(theme::RADIUS_XS))
                                    .text_size(px(theme::TEXT_2XS))
                                    .text_color(theme::text_muted())
                                    .cursor_pointer()
                                    .hover(|s| {
                                        s.bg(theme::bg_hover()).text_color(theme::text_white())
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.refresh_antigravity_models(cx);
                                    }))
                                    .child(if wb.antigravity_models_loading {
                                        "Loading…"
                                    } else {
                                        "Refresh `agy models`"
                                    }),
                            ),
                    )
                    .when(wb.antigravity_models.is_empty(), |box_div| {
                        box_div.child(
                            div()
                                .text_size(px(theme::TEXT_XS))
                                .text_color(theme::text_dim())
                                .child("Leave Model Override blank to use your default Antigravity model, or click Refresh to list live `agy models`."),
                        )
                    })
                    .when(!wb.antigravity_models.is_empty(), |box_div| {
                        box_div.child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap(px(4.))
                                .children(wb.antigravity_models.iter().take(12).enumerate().map(
                                    |(ix, m)| {
                                        let mid = m.id.clone();
                                        let active = cur_model == m.id;
                                        div()
                                            .id(("agy-mchip", ix))
                                            .px(px(7.))
                                            .py(px(3.))
                                            .rounded(px(theme::RADIUS_XS))
                                            .bg(if active {
                                                theme::bg_selected()
                                            } else {
                                                theme::bg_card()
                                            })
                                            .border_1()
                                            .border_color(if active {
                                                theme::border_strong()
                                            } else {
                                                theme::border_subtle()
                                            })
                                            .font_family(theme::MONO_FONT)
                                            .text_size(px(10.))
                                            .text_color(if active {
                                                theme::text_white()
                                            } else {
                                                theme::text_secondary()
                                            })
                                            .cursor_pointer()
                                            .hover(|s| {
                                                s.bg(theme::bg_hover())
                                                    .text_color(theme::text_white())
                                            })
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.provider_inputs.harness_model.update(
                                                    cx,
                                                    |st, cx| st.set_value(mid.clone(), window, cx),
                                                );
                                                cx.notify();
                                            }))
                                            .child(m.display_name.clone())
                                    },
                                )),
                        )
                    }),
            )
        })
        .child(field(
            "Binary Override",
            theme::styled_input(&wb.provider_inputs.harness_binary),
        ))
        .child(
            div()
                .flex()
                .gap(px(8.))
                .child(div().flex_1().min_w_0().child(field(
                    "Model Override",
                    theme::styled_input(&wb.provider_inputs.harness_model),
                )))
                .child(div().flex_1().min_w_0().child(field(
                    "Extra CLI Args",
                    theme::styled_input(&wb.provider_inputs.harness_extra_args),
                ))),
        )
        .when(is_custom, |card| {
            card.child(field(
                "Custom Command Template",
                theme::styled_input(&wb.provider_inputs.harness_custom_cmd),
            ))
        })
        .child(
            div()
                .rounded(px(theme::RADIUS_SM))
                .bg(theme::bg_input())
                .p(px(10.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text_secondary())
                                .child("Run Timeout"),
                        )
                        .child(
                            div()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text_white())
                                .child(timeout_summary),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(3.))
                        .children(HARNESS_TIMEOUT_PRESETS.iter().enumerate().map(|(ix, tp)| {
                            let ms = tp.timeout_ms;
                            let active = effective_timeout_ms == ms;
                            div()
                                .id(("htp", ix))
                                .px(px(8.))
                                .py(px(4.))
                                .rounded(px(theme::RADIUS_SM))
                                .bg(if active {
                                    theme::bg_selected()
                                } else {
                                    rgba(0x00000000).into()
                                })
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_2XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(if active {
                                    theme::text_white()
                                } else {
                                    theme::text_muted()
                                })
                                .cursor_pointer()
                                .hover(|s| {
                                    if active {
                                        s
                                    } else {
                                        s.bg(theme::bg_hover())
                                            .text_color(theme::text_white())
                                    }
                                })
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.harness_timeout_ms_draft = ms;
                                    this.provider_inputs
                                        .harness_custom_mins
                                        .update(cx, |st, cx| {
                                            st.set_value((ms / 60_000).to_string(), window, cx)
                                        });
                                    cx.notify();
                                }))
                                .child(tp.label)
                        })),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .w(px(92.))
                                .flex_none()
                                .child(theme::styled_compact_input(
                                    &wb.provider_inputs.harness_custom_mins,
                                )),
                        )
                        .child(
                            div()
                                .text_size(px(theme::TEXT_XS))
                                .text_color(theme::text_muted())
                                .child("minutes (set 0 for no timeout)"),
                        ),
                ),
        )
        .child(provider_card_footer(
            wb.provider_testing,
            ProviderId::LocalHarness,
            cx,
        ))
}

fn render_ollama_card(
    wb: &VersyxDeskWorkbench,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement {
    let ol_online = wb
        .ollama_discovery
        .as_ref()
        .map(|o| o.reachable)
        .unwrap_or(false);
    let ol_models = wb
        .ollama_discovery
        .as_ref()
        .map(|o| o.models.as_slice())
        .unwrap_or(&[]);
    let cur_model = wb.provider_inputs.ollama_model.read(cx).value().to_string();

    div()
        .rounded(px(theme::RADIUS_MD))
        .bg(theme::bg_card())
        .border_1()
        .border_color(theme::border_hairline())
        .p(px(14.))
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
                        .text_size(px(theme::TEXT_BASE))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(theme::text_white())
                        .child("Local Ollama"),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .px(px(6.))
                                .py(px(2.))
                                .rounded(px(theme::RADIUS_XS))
                                .bg(if ol_online {
                                    theme::signal_live_bg()
                                } else {
                                    theme::rose_bg()
                                })
                                .font_family(theme::MONO_FONT)
                                .text_size(px(theme::TEXT_2XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(if ol_online {
                                    theme::signal_live_text()
                                } else {
                                    theme::rose_300()
                                })
                                .child(if ol_online { "ONLINE" } else { "OFFLINE" }),
                        )
                        .child(
                            div()
                                .id("ol-refresh-btn")
                                .px(px(7.))
                                .py(px(3.))
                                .rounded(px(theme::RADIUS_SM))
                                .text_size(px(theme::TEXT_XS))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text_muted())
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::bg_hover()).text_color(theme::text_white()))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.trigger_discovery(cx);
                                }))
                                .child("Refresh"),
                        ),
                ),
        )
        .child(
            div()
                .flex()
                .gap(px(8.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(field(
                            "Ollama Base URL",
                            theme::styled_input(&wb.provider_inputs.ollama_base_url),
                        )),
                )
                .child(
                    div()
                        .w(px(96.))
                        .flex_none()
                        .child(field(
                            "num_ctx",
                            theme::styled_input(&wb.provider_inputs.ollama_num_ctx),
                        )),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .font_family(theme::MONO_FONT)
                        .text_size(px(theme::TEXT_2XS))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(theme::text_muted())
                        .child(format!("INSTALLED MODELS ({})", ol_models.len())),
                )
                .when(ol_models.is_empty(), |col| {
                    col.child(
                        div()
                            .px(px(10.))
                            .py(px(10.))
                            .rounded(px(theme::RADIUS_SM))
                            .bg(theme::bg_input())
                            .text_size(px(theme::TEXT_XS))
                            .text_color(theme::text_dim())
                            .child(if ol_online {
                                "No Ollama models installed yet — pull a vision model below."
                            } else {
                                "Ollama not reachable. Start Ollama or check Base URL."
                            }),
                    )
                })
                .children(ol_models.iter().enumerate().map(|(ix, m)| {
                    let mname = m.name.clone();
                    let active = mname == cur_model;
                    let sz = format_bytes_gb(m.size_bytes);
                    div()
                        .id(("ol-model-card", ix))
                        .w_full()
                        .px(px(9.))
                        .py(px(7.))
                        .rounded(px(theme::RADIUS_SM))
                        .bg(if active {
                            theme::bg_selected()
                        } else {
                            theme::bg_input()
                        })
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .cursor_pointer()
                        .hover(|s| {
                            if active {
                                s
                            } else {
                                s.bg(theme::bg_card_hover())
                            }
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.provider_inputs
                                .ollama_model
                                .update(cx, |st, cx| st.set_value(mname.clone(), window, cx));
                            // Persist edited baseUrl / num_ctx / keep_alive along with selected model!
                            let _ = this.persist_provider_draft(ProviderId::Ollama, window, cx);
                            let _ = CONFIG_STORE.update_agent_defaults(
                                serde_json::json!({ "activeProvider": ProviderId::Ollama }),
                            );
                            this.provider_banner = Some((
                                BannerKind::Success,
                                format!("Active Ollama model set to {mname}."),
                            ));
                            this.refresh_all_snapshots(cx);
                        }))
                        .child(
                            div()
                                .flex_1()
                                .flex()
                                .flex_col()
                                .gap(px(4.))
                                .min_w_0()
                                .child(
                                    div()
                                        .w_full()
                                        .truncate()
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(theme::TEXT_SM))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(if active {
                                            theme::text_white()
                                        } else {
                                            theme::text_primary()
                                        })
                                        .child(m.name.clone()),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(px(4.))
                                        .when(m.capabilities.vision, |r| {
                                            r.child(cap_badge(
                                                "VISION",
                                                theme::signal_live_bg(),
                                                theme::signal_live_text(),
                                            ))
                                        })
                                        .when(m.capabilities.tools, |r| {
                                            r.child(cap_badge(
                                                "TOOLS",
                                                theme::bg_pill(),
                                                theme::text_secondary(),
                                            ))
                                        })
                                        .when(m.capabilities.thinking, |r| {
                                            r.child(cap_badge(
                                                "THINK",
                                                theme::bg_pill(),
                                                theme::text_secondary(),
                                            ))
                                        }),
                                ),
                        )
                        .when(!sz.is_empty(), |card| {
                            card.child(
                                div()
                                    .flex_none()
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(theme::TEXT_XS))
                                    .text_color(theme::text_dim())
                                    .child(sz),
                            )
                        })
                })),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(theme::styled_input(&wb.provider_inputs.ollama_pull_model)),
                )
                .child(
                    div()
                        .id("ol-pull-btn")
                        .flex_none()
                        .h(px(32.))
                        .px(px(13.))
                        .rounded(px(theme::RADIUS_SM))
                        .bg(theme::btn_elevated_bg())
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(theme::TEXT_XS))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(if wb.ollama_pulling {
                            theme::text_dim()
                        } else {
                            theme::text_white()
                        })
                        .when(!wb.ollama_pulling, |b| {
                            b.cursor_pointer().hover(|s| s.bg(theme::btn_elevated_hover()))
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            if this.ollama_pulling {
                                return;
                            }
                            let model = this
                                .provider_inputs
                                .ollama_pull_model
                                .read(cx)
                                .value()
                                .trim()
                                .to_string();
                            if model.is_empty() {
                                this.provider_banner = Some((
                                    BannerKind::Error,
                                    "Enter an Ollama model tag to pull (e.g. qwen2.5vl:7b).".into(),
                                ));
                                cx.notify();
                                return;
                            }
                            let url = this
                                .provider_inputs
                                .ollama_base_url
                                .read(cx)
                                .value()
                                .trim()
                                .to_string();
                            let rt = this.tokio_rt.clone();
                            let weak = cx.entity().downgrade();
                            this.ollama_pulling = true;
                            this.provider_banner = Some((
                                BannerKind::Info,
                                format!("Pulling Ollama model {model}…"),
                            ));
                            cx.notify();
                            cx.spawn(async move |_, cx| {
                                let res = rt
                                    .spawn(async move {
                                        ollama::pull_ollama_model(&model, Some(&url)).await
                                    })
                                    .await
                                    .unwrap_or_else(|e| Err(e.to_string()));
                                let _ = weak.update(cx, |this, cx| {
                                    this.ollama_pulling = false;
                                    match res {
                                        Ok(_) => {
                                            this.provider_banner = Some((
                                                BannerKind::Success,
                                                "Ollama model pull completed.".into(),
                                            ));
                                            this.trigger_discovery(cx);
                                        }
                                        Err(e) => {
                                            this.provider_banner = Some((BannerKind::Error, e));
                                            cx.notify();
                                        }
                                    }
                                });
                            })
                            .detach();
                        }))
                        .child(if wb.ollama_pulling { "Pulling…" } else { "Pull" }),
                ),
        )
        .child(provider_card_footer(
            wb.provider_testing,
            ProviderId::Ollama,
            cx,
        ))
}

#[allow(clippy::too_many_arguments)]
fn render_model_dropdown(
    id_prefix: &'static str,
    label: &'static str,
    right_action: Option<gpui::AnyElement>,
    display_label: &str,
    current_id: &str,
    models: &[DiscoveredModel],
    is_open: bool,
    custom_mode: bool,
    input_entity: &gpui::Entity<gpui_component::input::InputState>,
    on_toggle_open: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
    on_toggle_custom: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
    mut make_pick_handler: impl FnMut(
        String,
        &mut Context<VersyxDeskWorkbench>,
    ) -> Box<dyn Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App)>,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement {
    let mut col = div()
        .flex()
        .flex_col()
        .gap(px(5.))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(theme::TEXT_XS))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(theme::text_muted())
                        .child(label),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .when_some(right_action, |r, act| r.child(act))
                        .when(!models.is_empty() || !custom_mode, |r| {
                            r.child(
                                div()
                                    .id((id_prefix, 900usize))
                                    .px(px(6.))
                                    .py(px(2.))
                                    .rounded(px(4.))
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(theme::TEXT_2XS))
                                    .text_color(theme::text_muted())
                                    .cursor_pointer()
                                    .hover(|s| {
                                        s.bg(theme::bg_white_06()).text_color(theme::text_white())
                                    })
                                    .on_click(on_toggle_custom)
                                    .child(if custom_mode { "Dropdown" } else { "Custom" }),
                            )
                        }),
                ),
        );

    if custom_mode {
        col = col.child(theme::styled_input(input_entity));
        return col;
    }

    col = col.child(
        div()
            .id((id_prefix, 901usize))
            .w_full()
            .h(px(32.))
            .px(px(9.))
            .rounded(px(theme::RADIUS_SM))
            .bg(theme::bg_input())
            .border_1()
            .border_color(if is_open {
                theme::border_strong()
            } else {
                theme::border_hairline()
            })
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .cursor_pointer()
            .hover(|s| s.border_color(theme::border_strong()))
            .on_click(on_toggle_open)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family(theme::MONO_FONT)
                    .text_size(px(theme::TEXT_SM))
                    .text_color(theme::text_primary())
                    .child(display_label.to_string()),
            )
            .child(
                Icon::new(IconName::ChevronDown)
                    .size(px(13.))
                    .flex_none()
                    .text_color(theme::text_muted()),
            ),
    );

    if is_open {
        let mut inner = div().w_full().flex().flex_col();

        for (ix, m) in models.iter().enumerate() {
            let selected = m.id == current_id;
            let handler = make_pick_handler(m.id.clone(), cx);
            inner = inner.child(
                div()
                    .id((id_prefix, ix))
                    .w_full()
                    .px(px(10.))
                    .py(px(7.))
                    .bg(if selected {
                        theme::bg_tab_active()
                    } else {
                        rgba(0x00000000).into()
                    })
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::bg_pill_hover()))
                    .on_click(move |ev, win, app| handler(ev, win, app))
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
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(theme::TEXT_XS))
                                    .font_weight(if selected {
                                        gpui::FontWeight::SEMIBOLD
                                    } else {
                                        gpui::FontWeight::NORMAL
                                    })
                                    .text_color(if selected {
                                        theme::text_white()
                                    } else {
                                        theme::text_primary()
                                    })
                                    .child(m.display_name.clone()),
                            )
                            .when(m.display_name != m.id, |col| {
                                col.child(
                                    div()
                                        .w_full()
                                        .truncate()
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(theme::TEXT_2XS))
                                        .text_color(theme::text_dim())
                                        .child(m.id.clone()),
                                )
                            }),
                    )
                    .when(selected, |row| {
                        row.child(
                            Icon::new(IconName::Check)
                                .size(px(13.))
                                .flex_none()
                                .text_color(theme::signal_live_text()),
                        )
                    }),
            );
        }

        if models.is_empty() {
            inner = inner.child(
                div()
                    .px(px(11.))
                    .py(px(8.))
                    .text_size(px(theme::TEXT_XS))
                    .text_color(theme::text_dim())
                    .child("No models discovered — click Custom to type any model ID."),
            );
        }

        // Scrollable height cap prevents long model lists from pushing Save/Test off-screen
        col = col.child(
            div()
                .w_full()
                .max_h(px(220.))
                .min_h(px(0.))
                .rounded(px(theme::RADIUS_SM))
                .bg(theme::bg_input())
                .border_1()
                .border_color(theme::border_strong())
                .shadow_md()
                .flex()
                .flex_col()
                .overflow_hidden()
                .child(
                    div()
                        .id((id_prefix, 902usize))
                        .size_full()
                        .overflow_y_scrollbar()
                        .child(inner),
                ),
        );
    }

    col
}

fn provider_card_footer(
    testing: bool,
    provider: ProviderId,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> impl IntoElement {
    div()
        .pt(px(2.))
        .flex()
        .items_center()
        .gap(px(6.))
        .child(
            div()
                .id("prov-save-use")
                .flex_1()
                .h(px(32.))
                .rounded(px(theme::RADIUS_SM))
                .bg(theme::btn_primary_bg())
                .border_1()
                .border_color(theme::btn_primary_border())
                .flex()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .text_size(px(theme::TEXT_SM))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(theme::text_white())
                .cursor_pointer()
                .hover(|s| {
                    s.bg(theme::btn_primary_hover())
                        .border_color(theme::btn_primary_border_hover())
                })
                .on_click(cx.listener(|this, _, window, cx| {
                    this.save_provider_settings(window, cx);
                }))
                .child("Save & Use"),
        )
        .child(
            div()
                .id("prov-test-btn")
                .flex_none()
                .h(px(32.))
                .px(px(13.))
                .rounded(px(theme::RADIUS_SM))
                .bg(theme::bg_pill())
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(theme::TEXT_SM))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(if testing {
                    theme::text_dim()
                } else {
                    theme::text_primary()
                })
                .when(!testing, |b| {
                    b.cursor_pointer().hover(|s| {
                        s.bg(theme::bg_pill_hover())
                            .text_color(theme::text_white())
                    })
                })
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.test_provider_connection(provider, window, cx);
                }))
                .child(if testing { "Testing…" } else { "Test" }),
        )
}

fn seg_btn(
    id: (&'static str, usize),
    label: &'static str,
    active: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .min_w_0()
        .h(px(28.))
        .px(px(6.))
        .rounded(px(theme::RADIUS_SM))
        .bg(if active {
            theme::bg_selected()
        } else {
            rgba(0x00000000).into()
        })
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(|s| {
            if !active {
                s.bg(theme::bg_hover())
            } else {
                s
            }
        })
        .on_click(on_click)
        .child(
            div()
                .truncate()
                .text_size(px(theme::TEXT_XS))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(if active {
                    theme::text_white()
                } else {
                    theme::text_muted()
                })
                .child(label),
        )
}

fn cap_badge(label: &'static str, bg: gpui::Hsla, fg: gpui::Hsla) -> impl IntoElement {
    div()
        .px(px(5.))
        .py(px(1.))
        .rounded(px(theme::RADIUS_XS))
        .bg(bg)
        .font_family(theme::MONO_FONT)
        .text_size(px(theme::TEXT_2XS))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(fg)
        .child(label)
}

fn field(label: &'static str, control: impl IntoElement) -> impl IntoElement {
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
                .text_color(theme::text_muted())
                .child(label),
        )
        .child(control)
}
