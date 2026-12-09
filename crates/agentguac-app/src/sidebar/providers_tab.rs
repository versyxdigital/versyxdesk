use crate::state::AgentGuacWorkbench;
use crate::theme::{self, ProvidersSubTab};
use agentguac_core::agent::providers::harness::HARNESS_TIMEOUT_PRESETS;
use agentguac_core::agent::providers::ollama;
use agentguac_core::agent::providers::openai_sub;
use agentguac_core::store::config::CONFIG_STORE;
use agentguac_core::types::{HarnessMode, HarnessPreset, OpenAISubMode, ProviderId};
use gpui::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::scroll::ScrollableElement as _;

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
    let guacd_ms = wb
        .guacd_probe
        .as_ref()
        .and_then(|p| p.latency_ms)
        .unwrap_or(0);

    let cards: [(&str, &str, ProvidersSubTab, ProviderId); 4] = [
        ("Anthropic API", "Claude Vision", ProvidersSubTab::Anthropic, ProviderId::Anthropic),
        ("OpenAI Sub", "ChatGPT / Codex", ProvidersSubTab::OpenAISub, ProviderId::OpenAISub),
        ("Local Harness", "CLI + MCP", ProvidersSubTab::LocalHarness, ProviderId::LocalHarness),
        ("Local Ollama", "Self-Hosted VL", ProvidersSubTab::Ollama, ProviderId::Ollama),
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
                // ---------------- 2x2 PROVIDER SELECTOR CARDS ----------------
                .child(
                    div()
                        .w_full()
                        .grid()
                        .grid_cols(2)
                        .gap(px(8.))
                        .children(cards.into_iter().enumerate().map(|(ix, (title, sub, st, pid))| {
                            let selected = wb.providers_subtab == st;
                            let is_active_engine = active_prov == pid;
                            div()
                                .id(("prov-card", ix))
                                .w_full()
                                .px(px(10.))
                                .py(px(9.))
                                .rounded_xl()
                                .bg(if selected {
                                    theme::emerald_bg_soft()
                                } else {
                                    theme::bg_card()
                                })
                                .border_1()
                                .border_color(if selected {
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
                                    this.providers_subtab = st;
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .text_size(px(12.))
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(theme::text_white())
                                                .child(title),
                                        )
                                        .when(is_active_engine, |r| {
                                            r.child(
                                                div()
                                                    .size(px(7.))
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
                        })),
                )
                // ---------------- STATUS FEEDBACK BANNER ----------------
                .when_some(wb.provider_banner.as_ref(), |col, (ok, msg)| {
                    col.child(
                        div()
                            .px(px(10.))
                            .py(px(7.))
                            .rounded_lg()
                            .bg(if *ok {
                                theme::emerald_bg_soft()
                            } else {
                                theme::amber_bg()
                            })
                            .border_1()
                            .border_color(if *ok {
                                theme::emerald_border()
                            } else {
                                theme::amber_border()
                            })
                            .text_size(px(11.))
                            .text_color(if *ok {
                                theme::emerald_200()
                            } else {
                                theme::amber_200()
                            })
                            .child(msg.clone()),
                    )
                })
                // ---------------- DEDICATED PROVIDER CONFIG CARD ----------------
                .child(match wb.providers_subtab {
                    ProvidersSubTab::Anthropic => div()
                        .rounded_xl()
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
                                        .text_size(px(12.))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(theme::text_white())
                                        .child("Anthropic Messages API"),
                                )
                                .child(
                                    div()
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
                        .child(field("API Key", theme::styled_secret_input(&wb.provider_inputs.anthropic_key)))
                        .child(field("Base URL", theme::styled_input(&wb.provider_inputs.anthropic_base_url)))
                        .child(field("Model ID", theme::styled_input(&wb.provider_inputs.anthropic_model)))
                        .when(!wb.anthropic_models.is_empty(), |c| {
                            c.child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap(px(5.))
                                    .children(wb.anthropic_models.iter().take(6).enumerate().map(
                                        |(ix, m)| {
                                            let mid = m.id.clone();
                                            chip_btn(("anth-m", ix), m.display_name.clone(), false, cx.listener(
                                                move |this, _, window, cx| {
                                                    this.provider_inputs.anthropic_model.update(cx, |st, cx| {
                                                        st.set_value(mid.clone(), window, cx)
                                                    });
                                                },
                                            ))
                                        },
                                    )),
                            )
                        })
                        .child(
                            div()
                                .flex()
                                .gap(px(10.))
                                .child(div().flex_1().child(field("Max Tokens", theme::styled_input(&wb.provider_inputs.anthropic_max_tokens))))
                                .child(div().flex_1().child(field("Thinking Budget", theme::styled_input(&wb.provider_inputs.anthropic_thinking)))),
                        )
                        .into_any_element(),

                    ProvidersSubTab::OpenAISub => div()
                        .rounded_xl()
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
                                        .text_size(px(12.))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(theme::text_white())
                                        .child("OpenAI / ChatGPT Subscription"),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .gap(px(4.))
                                        .child(chip_btn(
                                            ("oai-mode", 0),
                                            "Sub".to_string(),
                                            wb.openai_mode_draft == OpenAISubMode::Subscription,
                                            cx.listener(|this, _, _, cx| {
                                                this.openai_mode_draft = OpenAISubMode::Subscription;
                                                cx.notify();
                                            }),
                                        ))
                                        .child(chip_btn(
                                            ("oai-mode", 1),
                                            "API Key".to_string(),
                                            wb.openai_mode_draft == OpenAISubMode::ApiKey,
                                            cx.listener(|this, _, _, cx| {
                                                this.openai_mode_draft = OpenAISubMode::ApiKey;
                                                cx.notify();
                                            }),
                                        )),
                                ),
                        )
                        .child(
                            div()
                                .px(px(10.))
                                .py(px(8.))
                                .rounded_lg()
                                .bg(theme::bg_input())
                                .border_1()
                                .border_color(if oai.oauth_connected {
                                    theme::emerald_border()
                                } else {
                                    theme::border_subtle()
                                })
                                .text_size(px(11.))
                                .text_color(if oai.oauth_connected {
                                    theme::emerald_300()
                                } else {
                                    theme::text_muted()
                                })
                                .child(if oai.oauth_connected {
                                    format!(
                                        "Connected: {} ({})",
                                        oai.oauth_email.as_deref().unwrap_or("ChatGPT Account"),
                                        oai.oauth_plan_type.as_deref().unwrap_or("Subscription")
                                    )
                                } else if oai.codex_cli_auth_found {
                                    "Detected ~/.codex/auth.json — click Import Codex CLI.".to_string()
                                } else {
                                    "Sign in with ChatGPT OAuth, Device Code, or Import Codex CLI.".to_string()
                                }),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .id("oai-browser-login")
                                        .px(px(10.))
                                        .py(px(5.))
                                        .rounded_lg()
                                        .bg(theme::emerald_500())
                                        .text_size(px(11.))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(theme::text_dark())
                                        .cursor_pointer()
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
                                        .child("Sign in with ChatGPT"),
                                )
                                .child(chip_btn(
                                    ("oai-act", 0),
                                    "Import Codex CLI".to_string(),
                                    false,
                                    cx.listener(|this, _, _, cx| {
                                        match openai_sub::import_codex_cli_auth() {
                                            Ok(t) => {
                                                this.provider_banner = Some((
                                                    true,
                                                    format!(
                                                        "Imported Codex auth ({})",
                                                        t.email.unwrap_or_default()
                                                    ),
                                                ));
                                                this.refresh_all_snapshots(cx);
                                            }
                                            Err(e) => {
                                                this.provider_banner = Some((false, e));
                                                cx.notify();
                                            }
                                        }
                                    }),
                                ))
                                .child(chip_btn(
                                    ("oai-act", 1),
                                    "Device Code".to_string(),
                                    false,
                                    cx.listener(|this, _, _, cx| {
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
                                    }),
                                ))
                                .when(oai.oauth_connected, |r| {
                                    r.child(
                                        div()
                                            .id("oai-disconnect")
                                            .px(px(9.))
                                            .py(px(5.))
                                            .rounded_lg()
                                            .bg(theme::rose_bg())
                                            .border_1()
                                            .border_color(theme::rose_border())
                                            .text_size(px(11.))
                                            .text_color(theme::rose_300())
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                CONFIG_STORE.set_openai_oauth_tokens(None);
                                                this.provider_banner = Some((true, "Disconnected OpenAI OAuth.".into()));
                                                this.refresh_all_snapshots(cx);
                                            }))
                                            .child("Disconnect"),
                                    )
                                }),
                        )
                        .when_some(wb.device_code.as_ref(), |col, dc| {
                            let da_id = dc.device_auth_id.clone();
                            let u_code = dc.user_code.clone();
                            col.child(
                                div()
                                    .p(px(9.))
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
                                            .text_size(px(12.))
                                            .text_color(theme::sky_200())
                                            .child(format!("Code: {}", dc.user_code)),
                                    )
                                    .child(
                                        div()
                                            .id("oai-device-poll")
                                            .px(px(10.))
                                            .py(px(4.))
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
                                                            this.provider_banner =
                                                                Some((true, "Device sign-in complete!".into()));
                                                            this.refresh_all_snapshots(cx);
                                                        }
                                                        Ok(r) => {
                                                            this.provider_banner = Some((
                                                                false,
                                                                r.error.unwrap_or_else(|| "Still waiting in browser…".into()),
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
                        .child(field("Model", theme::styled_input(&wb.provider_inputs.openai_model)))
                        .when(!wb.openai_models.is_empty(), |col| {
                            col.child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap(px(5.))
                                    .children(wb.openai_models.iter().take(6).enumerate().map(|(ix, m)| {
                                        let mid = m.id.clone();
                                        chip_btn(("oai-m", ix), m.display_name.clone(), false, cx.listener(
                                            move |this, _, window, cx| {
                                                this.provider_inputs.openai_model.update(cx, |st, cx| {
                                                    st.set_value(mid.clone(), window, cx)
                                                });
                                            },
                                        ))
                                    })),
                            )
                        })
                        .when(wb.openai_mode_draft == OpenAISubMode::ApiKey, |col| {
                            col.child(field("OpenAI API Key", theme::styled_secret_input(&wb.provider_inputs.openai_api_key)))
                        })
                        .into_any_element(),

                    ProvidersSubTab::LocalHarness => {
                        let presets = [
                            HarnessPreset::Claude,
                            HarnessPreset::Codex,
                            HarnessPreset::Opencode,
                            HarnessPreset::Gemini,
                            HarnessPreset::Copilot,
                            HarnessPreset::Aider,
                            HarnessPreset::Goose,
                            HarnessPreset::Custom,
                        ];
                        div()
                            .rounded_xl()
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
                                            .text_size(px(12.))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(theme::text_white())
                                            .child("Local CLI Harness"),
                                    )
                                    .child(chip_btn(
                                        ("cli-scan", 0),
                                        "Rescan CLIs".to_string(),
                                        false,
                                        cx.listener(|this, _, _, cx| {
                                            this.trigger_discovery(cx);
                                        }),
                                    )),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap(px(5.))
                                    .children(presets.into_iter().enumerate().map(|(ix, hp)| {
                                        chip_btn(
                                            ("hp", ix),
                                            hp.command_name().to_string(),
                                            wb.harness_preset_draft == hp,
                                            cx.listener(move |this, _, _, cx| {
                                                this.harness_preset_draft = hp;
                                                cx.notify();
                                            }),
                                        )
                                    })),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap(px(6.))
                                    .child(chip_btn(
                                        ("hmode", 0),
                                        "MCP Native".to_string(),
                                        wb.harness_mode_draft == HarnessMode::Mcp,
                                        cx.listener(|this, _, _, cx| {
                                            this.harness_mode_draft = HarnessMode::Mcp;
                                            cx.notify();
                                        }),
                                    ))
                                    .child(chip_btn(
                                        ("hmode", 1),
                                        "Vision Loop".to_string(),
                                        wb.harness_mode_draft == HarnessMode::VisionLoop,
                                        cx.listener(|this, _, _, cx| {
                                            this.harness_mode_draft = HarnessMode::VisionLoop;
                                            cx.notify();
                                        }),
                                    )),
                            )
                            // Timeout chips + custom mins
                            .child(
                                field(
                                    "Run Timeout",
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(6.))
                                        .child(
                                            div()
                                                .flex()
                                                .flex_wrap()
                                                .gap(px(4.))
                                                .children(HARNESS_TIMEOUT_PRESETS.iter().enumerate().map(
                                                    |(ix, tp)| {
                                                        let ms = tp.timeout_ms;
                                                        chip_btn(
                                                            ("htp", ix),
                                                            tp.label.to_string(),
                                                            wb.harness_timeout_ms_draft == ms,
                                                            cx.listener(move |this, _, window, cx| {
                                                                this.harness_timeout_ms_draft = ms;
                                                                this.provider_inputs
                                                                    .harness_custom_mins
                                                                    .update(cx, |st, cx| {
                                                                        st.set_value(
                                                                            (ms / 60_000).to_string(),
                                                                            window,
                                                                            cx,
                                                                        )
                                                                    });
                                                                cx.notify();
                                                            }),
                                                        )
                                                    },
                                                )),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(8.))
                                                .child(
                                                    div().flex_1().child(theme::styled_input(
                                                        &wb.provider_inputs.harness_custom_mins,
                                                    )),
                                                )
                                                .child(
                                                    div()
                                                        .id("ht-set-mins")
                                                        .h(px(34.))
                                                        .px(px(14.))
                                                        .rounded_lg()
                                                        .bg(theme::bg_pill())
                                                        .border_1()
                                                        .border_color(theme::border_hairline())
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .font_family("Consolas")
                                                        .text_size(px(11.))
                                                        .font_weight(gpui::FontWeight::MEDIUM)
                                                        .text_color(theme::text_secondary())
                                                        .cursor_pointer()
                                                        .hover(|s| s.bg(theme::bg_pill_hover()))
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            let mins = this
                                                                .provider_inputs
                                                                .harness_custom_mins
                                                                .read(cx)
                                                                .value()
                                                                .trim()
                                                                .parse::<u64>()
                                                                .unwrap_or(2);
                                                            this.harness_timeout_ms_draft = if mins == 0 {
                                                                0
                                                            } else {
                                                                (mins * 60_000).min(2_147_000_000)
                                                            };
                                                            this.provider_banner = Some((
                                                                true,
                                                                if mins == 0 {
                                                                    "Harness timeout set to Unlimited (click Save to persist).".into()
                                                                } else {
                                                                    format!("Harness timeout set to {mins}m (click Save to persist).")
                                                                },
                                                            ));
                                                            cx.notify();
                                                        }))
                                                        .child("Set Mins"),
                                                ),
                                        ),
                                ),
                            )
                            .child(field("Binary Override", theme::styled_input(&wb.provider_inputs.harness_binary)))
                            .child(field("Model Override", theme::styled_input(&wb.provider_inputs.harness_model)))
                            .child(field("Extra CLI Args", theme::styled_input(&wb.provider_inputs.harness_extra_args)))
                            .when(wb.harness_preset_draft == HarnessPreset::Custom, |c| {
                                c.child(field(
                                    "Custom Command Template",
                                    theme::styled_input(&wb.provider_inputs.harness_custom_cmd),
                                ))
                            })
                            // Discovered local CLIs list
                            .child(
                                div()
                                    .pt(px(4.))
                                    .border_t_1()
                                    .border_color(theme::border_subtle())
                                    .flex()
                                    .flex_col()
                                    .gap(px(3.))
                                    .children(wb.discovered_harnesses.iter().map(|h| {
                                        div()
                                            .font_family("Consolas")
                                            .text_size(px(10.))
                                            .text_color(if h.found {
                                                theme::emerald_300()
                                            } else {
                                                theme::text_dim()
                                            })
                                            .child(if h.found {
                                                format!(
                                                    "✓ {} ({})",
                                                    h.name,
                                                    h.version
                                                        .as_deref()
                                                        .or(h.path.as_deref())
                                                        .unwrap_or("installed")
                                                )
                                            } else {
                                                format!("· {} — not on PATH", h.name)
                                            })
                                    })),
                            )
                            .into_any_element()
                    }

                    ProvidersSubTab::Ollama => div()
                        .rounded_xl()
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
                                        .text_size(px(12.))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(theme::text_white())
                                        .child("Local Ollama (Vision + Tools)"),
                                )
                                .child(chip_btn(
                                    ("ol-probe", 0),
                                    "Probe".to_string(),
                                    false,
                                    cx.listener(|this, _, _, cx| {
                                        this.trigger_discovery(cx);
                                    }),
                                )),
                        )
                        .child(field("Ollama Base URL", theme::styled_input(&wb.provider_inputs.ollama_base_url)))
                        .child(field("Active Model", theme::styled_input(&wb.provider_inputs.ollama_model)))
                        .when_some(wb.ollama_discovery.as_ref(), |col, disc| {
                            col.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.))
                                    .children(disc.models.iter().enumerate().map(|(ix, m)| {
                                        let mname = m.name.clone();
                                        let caps = &m.capabilities;
                                        div()
                                            .id(("ol-m", ix))
                                            .px(px(8.))
                                            .py(px(5.))
                                            .rounded_md()
                                            .bg(theme::bg_white_03())
                                            .border_1()
                                            .border_color(theme::border_subtle())
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap_2()
                                            .cursor_pointer()
                                            .hover(|s| s.bg(theme::bg_white_06()))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.provider_inputs.ollama_model.update(cx, |st, cx| {
                                                    st.set_value(mname.clone(), window, cx)
                                                });
                                            }))
                                            .child(
                                                div()
                                                    .truncate()
                                                    .font_family("Consolas")
                                                    .text_size(px(11.))
                                                    .text_color(theme::text_primary())
                                                    .child(m.name.clone()),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .gap(px(3.))
                                                    .when(caps.vision, |b| b.child(cap_pill("VL", theme::emerald_300())))
                                                    .when(caps.tools, |b| b.child(cap_pill("Tools", theme::sky_300())))
                                                    .when(caps.thinking, |b| b.child(cap_pill("Think", theme::violet_300()))),
                                            )
                                    })),
                            )
                        })
                        .child(
                            div()
                                .flex()
                                .gap(px(10.))
                                .child(div().flex_1().child(field("Context (num_ctx)", theme::styled_input(&wb.provider_inputs.ollama_num_ctx))))
                                .child(div().flex_1().child(field("Keep Alive", theme::styled_input(&wb.provider_inputs.ollama_keep_alive)))),
                        )
                        .child(
                            field(
                                "Pull New Model",
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(div().flex_1().child(theme::styled_input(&wb.provider_inputs.ollama_pull_model)))
                                    .child(
                                        div()
                                            .id("ol-pull")
                                            .h(px(34.))
                                            .px(px(14.))
                                            .rounded_lg()
                                            .bg(theme::sky_bg_soft())
                                            .border_1()
                                            .border_color(theme::sky_border())
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_size(px(12.))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(theme::sky_300())
                                            .cursor_pointer()
                                            .hover(|s| s.bg(theme::sky_bg()))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                let tag = this
                                                    .provider_inputs
                                                    .ollama_pull_model
                                                    .read(cx)
                                                    .value()
                                                    .trim()
                                                    .to_string();
                                                let url = this
                                                    .provider_inputs
                                                    .ollama_base_url
                                                    .read(cx)
                                                    .value()
                                                    .trim()
                                                    .to_string();
                                                if tag.is_empty() {
                                                    return;
                                                }
                                                let rt = this.tokio_rt.clone();
                                                let weak = cx.entity().downgrade();
                                                this.provider_banner = Some((true, format!("Pulling {tag}…")));
                                                cx.notify();
                                                cx.spawn(async move |_, cx| {
                                                    let res = rt
                                                        .spawn(async move {
                                                            ollama::pull_ollama_model(&tag, Some(&url)).await
                                                        })
                                                        .await
                                                        .unwrap_or_else(|e| Err(e.to_string()));
                                                    let _ = weak.update(cx, |this, cx| match res {
                                                        Ok(_) => {
                                                            this.provider_banner =
                                                                Some((true, "Ollama model pulled successfully!".into()));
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
                            ),
                        )
                        .into_any_element(),
                })
                // ---------------- SAVE & ACTIVATE BUTTON ----------------
                .child(
                    div()
                        .id("prov-save-btn")
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .px_4()
                        .py(px(10.))
                        .rounded_xl()
                        .bg(theme::emerald_500())
                        .text_size(px(13.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(theme::text_dark())
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::emerald_400()))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.save_provider_settings(window, cx);
                        }))
                        .child("Save & Set Active Provider"),
                )
                // ---------------- APACHE GUACD DAEMON CARD ----------------
                .child(
                    div()
                        .rounded_xl()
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
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(theme::text_primary())
                                        .child("Apache guacd Daemon"),
                                )
                                .child(
                                    div()
                                        .font_family("Consolas")
                                        .text_size(px(10.))
                                        .text_color(if guacd_ok {
                                            theme::emerald_300()
                                        } else {
                                            theme::amber_300()
                                        })
                                        .child(if guacd_ok {
                                            format!("ONLINE · {guacd_ms}ms")
                                        } else {
                                            "OFFLINE · SANDBOX OK".to_string()
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .gap(px(10.))
                                .child(div().flex_1().child(field("Host", theme::styled_input(&wb.provider_inputs.guacd_host))))
                                .child(div().w(px(104.)).child(field("Port", theme::styled_input(&wb.provider_inputs.guacd_port)))),
                        ),
                ),
        )
}

fn field(label: &'static str, content: impl IntoElement) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(
            div()
                .text_size(px(11.))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(theme::text_secondary())
                .child(label),
        )
        .child(content)
}

fn chip_btn(
    id: (&'static str, usize),
    label: String,
    active: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .px(px(9.))
        .py(px(5.))
        .rounded_lg()
        .bg(if active {
            theme::emerald_bg()
        } else {
            theme::bg_pill()
        })
        .border_1()
        .border_color(if active {
            theme::emerald_border()
        } else {
            theme::border_subtle()
        })
        .font_family("Consolas")
        .text_size(px(11.))
        .text_color(if active {
            theme::emerald_300()
        } else {
            theme::text_secondary()
        })
        .cursor_pointer()
        .hover(|s| s.bg(theme::bg_pill_hover()))
        .on_click(on_click)
        .child(label)
}

fn cap_pill(label: &'static str, col: gpui::Hsla) -> impl IntoElement + use<> {
    div()
        .px(px(5.))
        .py(px(1.))
        .rounded_sm()
        .bg(theme::bg_white_06())
        .font_family("Consolas")
        .text_size(px(9.))
        .text_color(col)
        .child(label)
}
