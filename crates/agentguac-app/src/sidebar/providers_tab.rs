use crate::state::AgentGuacWorkbench;
use crate::theme::{self, ProvidersSubTab};
use agentguac_core::agent::providers::anthropic::DiscoveredModel;
use agentguac_core::agent::providers::harness::HARNESS_TIMEOUT_PRESETS;
use agentguac_core::agent::providers::ollama;
use agentguac_core::agent::providers::openai_sub;
use agentguac_core::store::config::CONFIG_STORE;
use agentguac_core::types::{HarnessMode, HarnessPreset, OpenAISubMode, ProviderId};
use gpui::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
    rgba,
};
use gpui_component::scroll::ScrollableElement as _;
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
        HarnessPreset::Claude | HarnessPreset::Codex | HarnessPreset::Opencode | HarnessPreset::Gemini
    )
}

pub fn render_providers_tab(
    wb: &AgentGuacWorkbench,
    _window: &mut Window,
    cx: &mut Context<AgentGuacWorkbench>,
) -> impl IntoElement {
    let cfg = &wb.sanitized_config;
    let active_prov = cfg.agent.active_provider;
    let anth = &cfg.providers.anthropic;
    let oai = &cfg.providers.openai_sub;
    let guacd_ok = wb.guacd_probe.as_ref().map(|p| p.reachable).unwrap_or(false);
    let guacd_ver = wb
        .guacd_probe
        .as_ref()
        .and_then(|p| p.protocol_version.as_deref())
        .unwrap_or("ready");
    let guacd_ms = wb
        .guacd_probe
        .as_ref()
        .and_then(|p| p.latency_ms)
        .unwrap_or(0);

    let cards: [(&str, &str, ProvidersSubTab, ProviderId); 4] = [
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
            "Local Harness",
            "Claude Code, OpenCode, CLI",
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
                // ---------------- 2x2 PROVIDER SELECTOR CARDS (Matches ProvidersTab.tsx) ----------------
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
                                    .px(px(10.))
                                    .py(px(9.))
                                    .rounded_xl()
                                    .bg(if selected || is_active_engine {
                                        rgba(0x10b9811a)
                                    } else {
                                        rgba(0x10151fff)
                                    })
                                    .border_1()
                                    .border_color(if selected || is_active_engine {
                                        theme::emerald_border()
                                    } else {
                                        theme::border_hairline()
                                    })
                                    .flex()
                                    .flex_col()
                                    .gap(px(3.))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::bg_card_hover()))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.select_provider_card(st, pid, cx);
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(4.))
                                            .child(
                                                div()
                                                    .text_size(px(12.))
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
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
                                                        .size(px(8.))
                                                        .rounded_full()
                                                        .bg(theme::emerald_400()),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.))
                                            .text_color(theme::text_muted())
                                            .child(sub),
                                    )
                            },
                        )),
                )
                // ---------------- STATUS FEEDBACK BANNER ----------------
                .when_some(wb.provider_banner.as_ref(), |col, (ok, msg)| {
                    col.child(
                        div()
                            .px(px(10.))
                            .py(px(8.))
                            .rounded_lg()
                            .bg(if *ok {
                                theme::emerald_bg_soft()
                            } else {
                                theme::rose_bg()
                            })
                            .border_1()
                            .border_color(if *ok {
                                theme::emerald_border()
                            } else {
                                theme::rose_border()
                            })
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .child(
                                Icon::new(if *ok {
                                    IconName::CircleCheck
                                } else {
                                    IconName::CircleX
                                })
                                .size(px(13.))
                                .text_color(if *ok {
                                    theme::emerald_400()
                                } else {
                                    theme::rose_400()
                                }),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .text_size(px(11.))
                                    .text_color(if *ok {
                                        theme::emerald_200()
                                    } else {
                                        theme::rose_200()
                                    })
                                    .child(msg.clone()),
                            ),
                    )
                })
                // ---------------- DEDICATED ACTIVE PROVIDER CARD ----------------
                .child(match wb.providers_subtab {
                    ProvidersSubTab::Anthropic => render_anthropic_card(wb, anth, cx).into_any_element(),
                    ProvidersSubTab::OpenAISub => render_openai_sub_card(wb, oai, cx).into_any_element(),
                    ProvidersSubTab::LocalHarness => render_local_harness_card(wb, cx).into_any_element(),
                    ProvidersSubTab::Ollama => render_ollama_card(wb, cx).into_any_element(),
                })
                // ---------------- APACHE GUACD DAEMON CARD (Exact PWA Bottom Card) ----------------
                .child(
                    div()
                        .rounded_xl()
                        .bg(rgba(0x0e131cff))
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
                                .gap(px(6.))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .child(
                                            Icon::new(IconName::Globe)
                                                .size(px(13.))
                                                .text_color(if guacd_ok {
                                                    theme::emerald_400()
                                                } else {
                                                    theme::text_dim()
                                                }),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(12.))
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(theme::text_white())
                                                .child("Apache guacd (Optional Fallback)"),
                                        ),
                                )
                                .child(
                                    div()
                                        .font_family("Consolas")
                                        .text_size(px(10.))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(if guacd_ok {
                                            theme::emerald_300()
                                        } else {
                                            theme::rose_300()
                                        })
                                        .child(if guacd_ok {
                                            format!("Online ({guacd_ver} · {guacd_ms}ms)")
                                        } else {
                                            "Offline".to_string()
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .flex_grow()
                                        .flex_basis(px(0.))
                                        .child(field("Host", theme::styled_input(&wb.provider_inputs.guacd_host))),
                                )
                                .child(
                                    div()
                                        .w(px(96.))
                                        .flex_none()
                                        .child(field("Port", theme::styled_input(&wb.provider_inputs.guacd_port))),
                                ),
                        )
                        .child(
                            div()
                                .id("prov-save-probe-guacd")
                                .w_full()
                                .h(px(34.))
                                .rounded_lg()
                                .bg(rgba(0x141b26ff))
                                .border_1()
                                .border_color(rgba(0xffffff1f))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(12.))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text_primary())
                                .cursor_pointer()
                                .hover(|s| {
                                    s.bg(rgba(0x1b2535ff))
                                        .border_color(rgba(0xffffff33))
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.save_and_probe_guacd(cx);
                                }))
                                .child("Save & Probe guacd"),
                        ),
                ),
        )
}

fn render_anthropic_card(
    wb: &AgentGuacWorkbench,
    anth: &agentguac_core::types::SanitizedAnthropicConfig,
    cx: &mut Context<AgentGuacWorkbench>,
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
        .rounded_xl()
        .bg(rgba(0x10151fff))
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
                        .text_size(px(12.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(theme::amber_300())
                        .child("Anthropic API"),
                )
                .child(
                    div()
                        .px(px(7.))
                        .py(px(2.))
                        .rounded_md()
                        .bg(if anth.has_api_key {
                            theme::emerald_bg_soft()
                        } else {
                            theme::amber_bg()
                        })
                        .border_1()
                        .border_color(if anth.has_api_key {
                            theme::emerald_border()
                        } else {
                            theme::amber_border()
                        })
                        .font_family("Consolas")
                        .text_size(px(10.))
                        .text_color(if anth.has_api_key {
                            theme::emerald_300()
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
        // Model dropdown matching PWA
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
                this.anthropic_model_dropdown_open = !this.anthropic_model_dropdown_open;
                this.openai_model_dropdown_open = false;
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
            None,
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
                .child(div().flex_1().child(field(
                    "Max Tokens",
                    theme::styled_input(&wb.provider_inputs.anthropic_max_tokens),
                )))
                .child(div().flex_1().child(field(
                    "Thinking Budget",
                    theme::styled_input(&wb.provider_inputs.anthropic_thinking),
                ))),
        )
        .child(provider_card_footer(wb.provider_testing, ProviderId::Anthropic, cx))
}

fn render_openai_sub_card(
    wb: &AgentGuacWorkbench,
    oai: &agentguac_core::types::SanitizedOpenAISubConfig,
    cx: &mut Context<AgentGuacWorkbench>,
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

    let source_pill: Option<(&'static str, bool)> = match wb.openai_models_source.as_str() {
        "codex-live" => Some(("LIVE CODEX", true)),
        "api" => Some(("LIVE API", true)),
        _ => None,
    };

    div()
        .rounded_xl()
        .bg(rgba(0x10151fff))
        .border_1()
        .border_color(theme::border_hairline())
        .p(px(14.))
        .flex()
        .flex_col()
        .gap(px(12.))
        // Header
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(12.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(theme::emerald_300())
                        .child("OpenAI Sub"),
                )
                .when_some(source_pill, |hdr, (lbl, _)| {
                    hdr.child(
                        div()
                            .px(px(6.))
                            .py(px(2.))
                            .rounded_md()
                            .bg(theme::emerald_bg_soft())
                            .border_1()
                            .border_color(theme::emerald_border())
                            .font_family("Consolas")
                            .text_size(px(9.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme::emerald_300())
                            .child(lbl),
                    )
                }),
        )
        // 2-col segmented switcher: ChatGPT Sub (OAuth) | OpenAI API Key
        .child(
            div()
                .w_full()
                .p(px(3.))
                .rounded_lg()
                .bg(rgba(0x090c12ff))
                .border_1()
                .border_color(theme::border_subtle())
                .grid()
                .grid_cols(2)
                .gap(px(4.))
                .child(seg_btn(
                    ("oai-mode", 0),
                    "ChatGPT Sub (OAuth)",
                    is_sub,
                    theme::emerald_bg(),
                    theme::emerald_border(),
                    theme::emerald_200(),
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
                    theme::emerald_bg(),
                    theme::emerald_border(),
                    theme::emerald_200(),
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
                    // #0a0e16 Auth Status Card
                    .child(
                        div()
                            .px(px(11.))
                            .py(px(9.))
                            .rounded_lg()
                            .bg(rgba(0x0a0e16ff))
                            .border_1()
                            .border_color(if oai.oauth_connected {
                                theme::emerald_border()
                            } else {
                                theme::border_subtle()
                            })
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(3.))
                                    .min_w_0()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.))
                                            .child(
                                                div()
                                                    .size(px(7.))
                                                    .rounded_full()
                                                    .bg(if oai.oauth_connected {
                                                        theme::emerald_400()
                                                    } else {
                                                        theme::text_dim()
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.))
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_color(if oai.oauth_connected {
                                                        theme::emerald_300()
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
                                                            .rounded(px(4.))
                                                            .bg(theme::emerald_bg())
                                                            .font_family("Consolas")
                                                            .text_size(px(9.))
                                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                                            .text_color(theme::emerald_200())
                                                            .child(plan.to_uppercase()),
                                                    )
                                                },
                                            ),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(10.))
                                            .text_color(theme::text_muted())
                                            .child(if oai.oauth_connected {
                                                oai.oauth_email
                                                    .clone()
                                                    .unwrap_or_else(|| "ChatGPT OAuth Connected".into())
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
                                        .px(px(8.))
                                        .py(px(5.))
                                        .rounded_md()
                                        .bg(theme::rose_bg())
                                        .border_1()
                                        .border_color(theme::rose_border())
                                        .text_size(px(10.))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(theme::rose_300())
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            CONFIG_STORE.set_openai_oauth_tokens(None);
                                            this.provider_banner =
                                                Some((true, "Disconnected OpenAI OAuth.".into()));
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
                    // Full-width crisp white Sign in with ChatGPT (OAuth) button
                    .child(
                        div()
                            .id("oai-browser-login")
                            .w_full()
                            .h(px(34.))
                            .rounded_lg()
                            .bg(rgba(0xffffffff))
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(px(6.))
                            .text_size(px(12.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme::text_dark())
                            .cursor_pointer()
                            .hover(|s| s.bg(rgba(0xe2e8f0ff)))
                            .on_click(cx.listener(|this, _, _, cx| {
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
                                                this.open_system_url(url);
                                            }
                                            this.oauth_status = st;
                                            this.provider_banner = Some((
                                                true,
                                                "Opened ChatGPT sign-in in your browser…".into(),
                                            ));
                                            cx.notify();
                                        }
                                        Err(e) => {
                                            this.provider_banner = Some((false, e));
                                            cx.notify();
                                        }
                                    });
                                })
                                .detach();
                            }))
                            .child(if wb.oauth_status.state == "pending" {
                                "Waiting for ChatGPT Browser Sign-In…"
                            } else {
                                "Sign in with ChatGPT (OAuth)"
                            }),
                    )
                    // 2-col row: Device Code Login | Import ~/.codex ✓
                    .child(
                        div()
                            .w_full()
                            .grid()
                            .grid_cols(2)
                            .gap(px(8.))
                            .child(
                                div()
                                    .id("oai-device-start")
                                    .h(px(32.))
                                    .rounded_lg()
                                    .bg(rgba(0x141b26ff))
                                    .border_1()
                                    .border_color(theme::border_hairline())
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(11.))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::text_secondary())
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::bg_pill_hover()))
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
                                                    this.open_system_url(&dc.verification_uri);
                                                    this.device_code = Some(dc);
                                                    cx.notify();
                                                }
                                                Err(e) => {
                                                    this.provider_banner = Some((false, e));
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
                                    .h(px(32.))
                                    .rounded_lg()
                                    .bg(if oai.codex_cli_auth_found {
                                        theme::emerald_bg_soft()
                                    } else {
                                        rgba(0x141b26ff).into()
                                    })
                                    .border_1()
                                    .border_color(if oai.codex_cli_auth_found {
                                        theme::emerald_border()
                                    } else {
                                        theme::border_hairline()
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(11.))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(if oai.codex_cli_auth_found {
                                        theme::emerald_200()
                                    } else {
                                        theme::text_secondary()
                                    })
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme::bg_pill_hover()))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        match openai_sub::import_codex_cli_auth() {
                                            Ok(t) => {
                                                this.provider_banner = Some((
                                                    true,
                                                    format!(
                                                        "Imported ~/.codex auth ({}). Fetching live models…",
                                                        t.email.as_deref().unwrap_or("ChatGPT")
                                                    ),
                                                ));
                                                this.refresh_all_snapshots(cx);
                                                this.refresh_openai_models_for_mode(
                                                    OpenAISubMode::Subscription,
                                                    cx,
                                                );
                                            }
                                            Err(e) => {
                                                this.provider_banner = Some((false, e));
                                                cx.notify();
                                            }
                                        }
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
                                .rounded_lg()
                                .bg(theme::sky_bg_soft())
                                .border_1()
                                .border_color(theme::sky_border())
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .font_family("Consolas")
                                        .text_size(px(13.))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(theme::sky_200())
                                        .child(format!("Code: {}", dc.user_code)),
                                )
                                .child(
                                    div()
                                        .id("oai-device-poll")
                                        .px(px(10.))
                                        .py(px(5.))
                                        .rounded_md()
                                        .bg(theme::emerald_500())
                                        .text_size(px(11.))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(theme::text_dark())
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let rt = this.tokio_rt.clone();
                                            let da = da_id.clone();
                                            let uc = u_code.clone();
                                            let weak = cx.entity().downgrade();
                                            cx.spawn(async move |_, cx| {
                                                let res = rt
                                                    .spawn(async move {
                                                        openai_sub::poll_openai_device_auth(&da, &uc).await
                                                    })
                                                    .await
                                                    .unwrap_or_else(|e| Err(e.to_string()));
                                                let _ = weak.update(cx, |this, cx| match res {
                                                    Ok(r) if r.status == "authorized" => {
                                                        this.device_code = None;
                                                        this.provider_banner = Some((
                                                            true,
                                                            "Device sign-in complete! Loading live models…".into(),
                                                        ));
                                                        this.refresh_all_snapshots(cx);
                                                        this.refresh_openai_models_for_mode(
                                                            OpenAISubMode::Subscription,
                                                            cx,
                                                        );
                                                    }
                                                    Ok(r) => {
                                                        this.provider_banner = Some((
                                                            false,
                                                            r.error.unwrap_or_else(|| {
                                                                "Still waiting in browser…".into()
                                                            }),
                                                        ));
                                                        cx.notify();
                                                    }
                                                    Err(e) => {
                                                        this.provider_banner = Some((false, e));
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
                    // Optional pasted OAuth token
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
        // Model Dropdown (Live ChatGPT Codex / OpenAI Models + Custom entry)
        .child(render_model_dropdown(
            "oai-model",
            "Model",
            Some(
                div()
                    .id("oai-refresh-models")
                    .px(px(6.))
                    .py(px(2.))
                    .rounded(px(4.))
                    .bg(theme::bg_white_03())
                    .border_1()
                    .border_color(theme::border_subtle())
                    .font_family("Consolas")
                    .text_size(px(9.))
                    .text_color(theme::text_muted())
                    .cursor_pointer()
                    .hover(|s| s.text_color(theme::text_white()))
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
                this.openai_model_dropdown_open = !this.openai_model_dropdown_open;
                this.anthropic_model_dropdown_open = false;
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
            None,
            cx,
        ))
        .child(provider_card_footer(wb.provider_testing, ProviderId::OpenAISub, cx))
}

fn render_local_harness_card(
    wb: &AgentGuacWorkbench,
    cx: &mut Context<AgentGuacWorkbench>,
) -> impl IntoElement {
    let is_mcp = wb.harness_mode_draft == HarnessMode::Mcp;
    let is_custom = wb.harness_preset_draft == HarnessPreset::Custom;
    let timeout_summary = format_timeout_summary(wb.harness_timeout_ms_draft);

    div()
        .rounded_xl()
        .bg(rgba(0x10151fff))
        .border_1()
        .border_color(theme::border_hairline())
        .p(px(14.))
        .flex()
        .flex_col()
        .gap(px(12.))
        // Header
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(12.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(theme::violet_300())
                        .child("Local CLI Harness"),
                )
                .child(
                    div()
                        .id("cli-rescan-btn")
                        .px(px(8.))
                        .py(px(4.))
                        .rounded_md()
                        .bg(theme::bg_pill())
                        .border_1()
                        .border_color(theme::border_hairline())
                        .text_size(px(10.))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(theme::text_secondary())
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::bg_pill_hover()))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.trigger_discovery(cx);
                        }))
                        .child("Rescan"),
                ),
        )
        // Vertical Clickable Detected Harnesses List (Matches ProvidersTab.tsx!)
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
                        .px(px(10.))
                        .py(px(8.))
                        .rounded_lg()
                        .bg(if active {
                            rgba(0x8b5cf624)
                        } else {
                            rgba(0x0b0f17ff)
                        })
                        .border_1()
                        .border_color(if active {
                            rgba(0xa78bfa80).into()
                        } else {
                            theme::border_subtle()
                        })
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .cursor_pointer()
                        .hover(|s| s.border_color(rgba(0xa78bfa66)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.harness_preset_draft = preset;
                            cx.notify();
                        }))
                        .child(
                            div()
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
                                                .text_size(px(12.))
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
                                                    .px(px(5.))
                                                    .py(px(1.))
                                                    .rounded(px(4.))
                                                    .bg(theme::emerald_bg())
                                                    .font_family("Consolas")
                                                    .text_size(px(9.))
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_color(theme::emerald_300())
                                                    .child("MCP"),
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .font_family("Consolas")
                                        .text_size(px(10.))
                                        .text_color(theme::text_dim())
                                        .child(subtitle),
                                ),
                        )
                        .child(
                            div()
                                .flex_none()
                                .px(px(6.))
                                .py(px(2.))
                                .rounded(px(4.))
                                .bg(if h.found {
                                    theme::emerald_bg_soft()
                                } else {
                                    theme::bg_white_03()
                                })
                                .border_1()
                                .border_color(if h.found {
                                    theme::emerald_border()
                                } else {
                                    theme::border_subtle()
                                })
                                .font_family("Consolas")
                                .text_size(px(9.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(if h.found {
                                    theme::emerald_300()
                                } else {
                                    theme::text_dim()
                                })
                                .child(if h.found { "INSTALLED" } else { "MISSING" }),
                        )
                }))
                // Custom CLI Harness card
                .child(
                    div()
                        .id("harness-row-custom")
                        .w_full()
                        .px(px(10.))
                        .py(px(8.))
                        .rounded_lg()
                        .bg(if is_custom {
                            rgba(0x8b5cf624)
                        } else {
                            rgba(0x0b0f17ff)
                        })
                        .border_1()
                        .border_color(if is_custom {
                            rgba(0xa78bfa80).into()
                        } else {
                            theme::border_subtle()
                        })
                        .flex()
                        .items_center()
                        .justify_between()
                        .cursor_pointer()
                        .hover(|s| s.border_color(rgba(0xa78bfa66)))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.harness_preset_draft = HarnessPreset::Custom;
                            cx.notify();
                        }))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .text_size(px(12.))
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
                                        .font_family("Consolas")
                                        .text_size(px(10.))
                                        .text_color(theme::text_dim())
                                        .child("Custom command template with {{prompt}}"),
                                ),
                        )
                        .child(
                            div()
                                .px(px(6.))
                                .py(px(2.))
                                .rounded(px(4.))
                                .bg(theme::violet_bg())
                                .border_1()
                                .border_color(theme::violet_border())
                                .font_family("Consolas")
                                .text_size(px(9.))
                                .text_color(theme::violet_300())
                                .child("CUSTOM"),
                        ),
                ),
        )
        // 2-col Violet Segmented Switcher: MCP Native Tools | Vision-Loop JSON
        .child(
            div()
                .w_full()
                .p(px(3.))
                .rounded_lg()
                .bg(rgba(0x090c12ff))
                .border_1()
                .border_color(theme::border_subtle())
                .grid()
                .grid_cols(2)
                .gap(px(4.))
                .child(seg_btn(
                    ("hmode", 0),
                    "MCP Native Tools",
                    is_mcp,
                    rgba(0x8b5cf62e).into(),
                    rgba(0xa78bfa77).into(),
                    theme::violet_300(),
                    cx.listener(|this, _, _, cx| {
                        this.harness_mode_draft = HarnessMode::Mcp;
                        cx.notify();
                    }),
                ))
                .child(seg_btn(
                    ("hmode", 1),
                    "Vision-Loop JSON",
                    !is_mcp,
                    rgba(0x8b5cf62e).into(),
                    rgba(0xa78bfa77).into(),
                    theme::violet_300(),
                    cx.listener(|this, _, _, cx| {
                        this.harness_mode_draft = HarnessMode::VisionLoop;
                        cx.notify();
                    }),
                )),
        )
        // 2-col row: Model Override | Extra CLI Args
        .child(
            div()
                .flex()
                .gap(px(8.))
                .child(div().flex_1().child(field(
                    "Model Override",
                    theme::styled_input(&wb.provider_inputs.harness_model),
                )))
                .child(div().flex_1().child(field(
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
        // #0b0f17 Run Timeout sub-card (Matches ProvidersTab.tsx — no clunky Set Mins button!)
        .child(
            div()
                .rounded_lg()
                .bg(rgba(0x0b0f17ff))
                .border_1()
                .border_color(theme::border_subtle())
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
                                .text_size(px(11.))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text_secondary())
                                .child("Run Timeout"),
                        )
                        .child(
                            div()
                                .font_family("Consolas")
                                .text_size(px(11.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(theme::violet_300())
                                .child(timeout_summary),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(5.))
                        .children(HARNESS_TIMEOUT_PRESETS.iter().enumerate().map(|(ix, tp)| {
                            let ms = tp.timeout_ms;
                            let active = wb.harness_timeout_ms_draft == ms;
                            div()
                                .id(("htp", ix))
                                .px(px(9.))
                                .py(px(4.))
                                .rounded_md()
                                .bg(if active {
                                    rgba(0x8b5cf62e).into()
                                } else {
                                    theme::bg_pill()
                                })
                                .border_1()
                                .border_color(if active {
                                    rgba(0xa78bfa80).into()
                                } else {
                                    theme::border_subtle()
                                })
                                .font_family("Consolas")
                                .text_size(px(10.))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(if active {
                                    theme::violet_300()
                                } else {
                                    theme::text_muted()
                                })
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::bg_pill_hover()))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.harness_timeout_ms_draft = ms;
                                    this.provider_inputs.harness_custom_mins.update(cx, |st, cx| {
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
                                .text_size(px(10.))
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
    wb: &AgentGuacWorkbench,
    cx: &mut Context<AgentGuacWorkbench>,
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
        .rounded_xl()
        .bg(rgba(0x10151fff))
        .border_1()
        .border_color(theme::border_hairline())
        .p(px(14.))
        .flex()
        .flex_col()
        .gap(px(12.))
        // Header
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(12.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(theme::sky_300())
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
                                .rounded(px(4.))
                                .bg(if ol_online {
                                    theme::emerald_bg_soft()
                                } else {
                                    theme::rose_bg()
                                })
                                .border_1()
                                .border_color(if ol_online {
                                    theme::emerald_border()
                                } else {
                                    theme::rose_border()
                                })
                                .font_family("Consolas")
                                .text_size(px(9.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(if ol_online {
                                    theme::emerald_300()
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
                                .rounded_md()
                                .bg(theme::bg_pill())
                                .border_1()
                                .border_color(theme::border_hairline())
                                .text_size(px(10.))
                                .text_color(theme::text_secondary())
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::bg_pill_hover()))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.trigger_discovery(cx);
                                }))
                                .child("Refresh"),
                        ),
                ),
        )
        // 3-col row: Ollama Base URL + num_ctx
        .child(
            div()
                .flex()
                .gap(px(8.))
                .child(
                    div()
                        .flex_grow()
                        .flex_basis(px(0.))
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
        // Installed Models clickable cards (Matches ProvidersTab.tsx!)
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .font_family("Consolas")
                        .text_size(px(10.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(theme::text_dim())
                        .child(format!("INSTALLED MODELS ({})", ol_models.len())),
                )
                .when(ol_models.is_empty(), |col| {
                    col.child(
                        div()
                            .px(px(10.))
                            .py(px(10.))
                            .rounded_lg()
                            .bg(rgba(0x0b0f17ff))
                            .border_1()
                            .border_color(theme::border_subtle())
                            .text_size(px(11.))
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
                        .px(px(10.))
                        .py(px(8.))
                        .rounded_lg()
                        .bg(if active {
                            theme::sky_bg_soft()
                        } else {
                            rgba(0x0b0f17ff).into()
                        })
                        .border_1()
                        .border_color(if active {
                            theme::sky_border()
                        } else {
                            theme::border_subtle()
                        })
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .cursor_pointer()
                        .hover(|s| s.border_color(theme::sky_border()))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.provider_inputs
                                .ollama_model
                                .update(cx, |st, cx| st.set_value(mname.clone(), window, cx));
                            let _ = CONFIG_STORE.update_provider_config(
                                ProviderId::Ollama,
                                serde_json::json!({ "model": mname }),
                            );
                            let _ = CONFIG_STORE.update_agent_defaults(
                                serde_json::json!({ "activeProvider": ProviderId::Ollama }),
                            );
                            this.provider_banner =
                                Some((true, format!("Active Ollama model set to {mname}.")));
                            this.refresh_all_snapshots(cx);
                        }))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(4.))
                                .min_w_0()
                                .child(
                                    div()
                                        .truncate()
                                        .font_family("Consolas")
                                        .text_size(px(11.))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(if active {
                                            theme::sky_200()
                                        } else {
                                            theme::text_primary()
                                        })
                                        .child(m.name.clone()),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(4.))
                                        .when(m.capabilities.vision, |r| {
                                            r.child(cap_badge(
                                                "VISION",
                                                theme::emerald_bg(),
                                                theme::emerald_300(),
                                            ))
                                        })
                                        .when(m.capabilities.tools, |r| {
                                            r.child(cap_badge(
                                                "TOOLS",
                                                theme::sky_bg(),
                                                theme::sky_300(),
                                            ))
                                        })
                                        .when(m.capabilities.thinking, |r| {
                                            r.child(cap_badge(
                                                "THINK",
                                                theme::violet_bg(),
                                                theme::violet_300(),
                                            ))
                                        }),
                                ),
                        )
                        .when(!sz.is_empty(), |card| {
                            card.child(
                                div()
                                    .flex_none()
                                    .font_family("Consolas")
                                    .text_size(px(10.))
                                    .text_color(theme::text_dim())
                                    .child(sz),
                            )
                        })
                })),
        )
        // Pull model row
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .flex_1()
                        .child(theme::styled_input(&wb.provider_inputs.ollama_pull_model)),
                )
                .child(
                    div()
                        .id("ol-pull-btn")
                        .h(px(34.))
                        .px(px(14.))
                        .rounded_lg()
                        .bg(theme::sky_bg())
                        .border_1()
                        .border_color(theme::sky_border())
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(11.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(theme::sky_200())
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::sky_bg_soft()))
                        .on_click(cx.listener(|this, _, _, cx| {
                            let model = this
                                .provider_inputs
                                .ollama_pull_model
                                .read(cx)
                                .value()
                                .trim()
                                .to_string();
                            if model.is_empty() {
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
                            this.provider_banner =
                                Some((true, format!("Pulling Ollama model {model}…")));
                            cx.notify();
                            cx.spawn(async move |_, cx| {
                                let res = rt
                                    .spawn(async move {
                                        ollama::pull_ollama_model(&model, Some(&url)).await
                                    })
                                    .await
                                    .unwrap_or_else(|e| Err(e.to_string()));
                                let _ = weak.update(cx, |this, cx| match res {
                                    Ok(_) => {
                                        this.provider_banner =
                                            Some((true, "Ollama model pull completed.".into()));
                                        this.trigger_discovery(cx);
                                    }
                                    Err(e) => {
                                        this.provider_banner = Some((false, e));
                                        cx.notify();
                                    }
                                });
                            })
                            .detach();
                        }))
                        .child("Pull"),
                ),
        )
        .child(provider_card_footer(wb.provider_testing, ProviderId::Ollama, cx))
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
        &mut Context<AgentGuacWorkbench>,
    ) -> Box<dyn Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App)>,
    _unused: Option<()>,
    cx: &mut Context<AgentGuacWorkbench>,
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
                        .text_size(px(11.))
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
                        .child(
                            div()
                                .id((id_prefix, 900usize))
                                .px(px(6.))
                                .py(px(2.))
                                .rounded(px(4.))
                                .bg(theme::bg_white_03())
                                .border_1()
                                .border_color(theme::border_subtle())
                                .font_family("Consolas")
                                .text_size(px(9.))
                                .text_color(theme::text_muted())
                                .cursor_pointer()
                                .hover(|s| s.text_color(theme::text_white()))
                                .on_click(on_toggle_custom)
                                .child(if custom_mode { "Dropdown" } else { "Custom" }),
                        ),
                ),
        );

    if custom_mode {
        col = col.child(theme::styled_input(input_entity));
        return col;
    }

    // Crisp dark dropdown trigger matching the PWA select control
    col = col.child(
        div()
            .id((id_prefix, 901usize))
            .w_full()
            .h(px(34.))
            .px(px(11.))
            .rounded(px(8.))
            .bg(theme::bg_input())
            .border_1()
            .border_color(if is_open {
                theme::emerald_border()
            } else {
                rgba(0xffffff24).into()
            })
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .cursor_pointer()
            .hover(|s| s.border_color(rgba(0xffffff38)))
            .on_click(on_toggle_open)
            .child(
                div()
                    .truncate()
                    .font_family("Consolas")
                    .text_size(px(12.))
                    .text_color(theme::text_primary())
                    .child(display_label.to_string()),
            )
            .child(
                Icon::new(IconName::ChevronDown)
                    .size(px(13.))
                    .text_color(theme::text_muted()),
            ),
    );

    if is_open {
        let mut menu = div()
            .w_full()
            .rounded(px(8.))
            .bg(rgba(0x0a0d14ff))
            .border_1()
            .border_color(rgba(0xffffff28))
            .shadow_md()
            .overflow_hidden()
            .flex()
            .flex_col();

        for (ix, m) in models.iter().enumerate() {
            let selected = m.id == current_id;
            let handler = make_pick_handler(m.id.clone(), cx);
            menu = menu.child(
                div()
                    .id((id_prefix, ix))
                    .w_full()
                    .px(px(11.))
                    .py(px(7.))
                    .bg(if selected {
                        theme::blue_600()
                    } else {
                        rgba(0x00000000).into()
                    })
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .cursor_pointer()
                    .hover(|s| {
                        if selected {
                            s.bg(theme::blue_600())
                        } else {
                            s.bg(rgba(0x1b2436ff))
                        }
                    })
                    .on_click(move |ev, win, app| handler(ev, win, app))
                    .child(
                        div()
                            .truncate()
                            .font_family("Consolas")
                            .text_size(px(12.))
                            .font_weight(if selected {
                                gpui::FontWeight::SEMIBOLD
                            } else {
                                gpui::FontWeight::NORMAL
                            })
                            .text_color(theme::text_white())
                            .child(m.display_name.clone()),
                    )
                    .when(m.display_name != m.id, |row| {
                        row.child(
                            div()
                                .flex_none()
                                .font_family("Consolas")
                                .text_size(px(10.))
                                .text_color(if selected {
                                    rgba(0xffffffcc).into()
                                } else {
                                    theme::text_dim()
                                })
                                .child(m.id.clone()),
                        )
                    }),
            );
        }

        if models.is_empty() {
            menu = menu.child(
                div()
                    .px(px(11.))
                    .py(px(8.))
                    .text_size(px(11.))
                    .text_color(theme::text_dim())
                    .child("No models discovered — click Custom to type any model ID."),
            );
        }

        col = col.child(menu);
    }

    col
}

fn provider_card_footer(
    testing: bool,
    provider: ProviderId,
    cx: &mut Context<AgentGuacWorkbench>,
) -> impl IntoElement {
    div()
        .pt(px(2.))
        .flex()
        .items_center()
        .gap(px(8.))
        .child(
            div()
                .id("prov-save-use")
                .flex_1()
                .h(px(34.))
                .rounded_lg()
                .bg(theme::emerald_500())
                .flex()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .text_size(px(12.))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(theme::text_dark())
                .cursor_pointer()
                .hover(|s| s.bg(theme::emerald_400()))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.save_provider_settings(window, cx);
                }))
                .child("Save & Use"),
        )
        .child(
            div()
                .id("prov-test-btn")
                .h(px(34.))
                .px(px(14.))
                .rounded_lg()
                .bg(rgba(0x141b26ff))
                .border_1()
                .border_color(rgba(0xffffff1f))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(12.))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(theme::text_primary())
                .cursor_pointer()
                .hover(|s| s.bg(rgba(0x1c2536ff)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.test_provider_connection(provider, cx);
                }))
                .child(if testing { "Testing…" } else { "Test" }),
        )
}

fn seg_btn(
    id: (&'static str, usize),
    label: &'static str,
    active: bool,
    active_bg: gpui::Hsla,
    active_border: gpui::Hsla,
    active_text: gpui::Hsla,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .h(px(28.))
        .rounded_md()
        .bg(if active {
            active_bg
        } else {
            rgba(0x00000000).into()
        })
        .border_1()
        .border_color(if active {
            active_border
        } else {
            rgba(0x00000000).into()
        })
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(11.))
        .font_weight(if active {
            gpui::FontWeight::SEMIBOLD
        } else {
            gpui::FontWeight::MEDIUM
        })
        .text_color(if active {
            active_text
        } else {
            theme::text_muted()
        })
        .cursor_pointer()
        .hover(|s| {
            if !active {
                s.text_color(theme::text_primary())
            } else {
                s
            }
        })
        .on_click(on_click)
        .child(label)
}

fn cap_badge(label: &'static str, bg: gpui::Hsla, fg: gpui::Hsla) -> impl IntoElement {
    div()
        .px(px(5.))
        .py(px(1.))
        .rounded(px(4.))
        .bg(bg)
        .font_family("Consolas")
        .text_size(px(9.))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(fg)
        .child(label)
}

fn field(label: &'static str, control: impl IntoElement) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(px(5.))
        .child(
            div()
                .text_size(px(11.))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(theme::text_muted())
                .child(label),
        )
        .child(control)
}
