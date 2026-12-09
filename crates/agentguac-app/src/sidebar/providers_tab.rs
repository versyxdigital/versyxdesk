use crate::state::AgentGuacWorkbench;
use crate::theme::{
    ProvidersSubTab, accent_cyan, bg_card, bg_elevated, border_subtle, status_amber, status_green,
    text_muted, text_primary,
};
use agentguac_core::agent::providers::harness::HARNESS_TIMEOUT_PRESETS;
use agentguac_core::agent::providers::ollama;
use agentguac_core::agent::providers::openai_sub;
use agentguac_core::store::config::CONFIG_STORE;
use agentguac_core::types::{HarnessMode, HarnessPreset, OpenAISubMode, ProviderId};
use gpui::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::input::Input;
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::Sizable as _;

fn lbl_input(title: &'static str, input: impl IntoElement) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(div().text_xs().text_color(text_muted()).child(title))
        .child(input)
}

pub fn render_providers_tab(
    wb: &AgentGuacWorkbench,
    _window: &mut Window,
    cx: &mut Context<AgentGuacWorkbench>,
) -> impl IntoElement {
    let subtabs = [
        ("pt-anth", "Anthropic", ProvidersSubTab::Anthropic),
        ("pt-oai", "OpenAI", ProvidersSubTab::OpenAISub),
        ("pt-cli", "Harness", ProvidersSubTab::LocalHarness),
        ("pt-ol", "Ollama", ProvidersSubTab::Ollama),
    ];

    let cfg = &wb.sanitized_config;
    let anth = &cfg.providers.anthropic;
    let oai = &cfg.providers.openai_sub;

    div()
        .id("providers-tab-scroll")
        .size_full()
        .p_3()
        .overflow_y_scrollbar()
        .flex()
        .flex_col()
        .gap_3()
        // Provider Subtab Pills
        .child(
            div()
                .grid()
                .grid_cols(4)
                .gap_1()
                .children(subtabs.into_iter().map(|(id, lbl, st)| {
                    let b = Button::new(id).label(lbl).xsmall();
                    (if wb.providers_subtab == st {
                        b.primary()
                    } else {
                        b.ghost()
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.providers_subtab = st;
                        cx.notify();
                    }))
                })),
        )
        // Active Subtab Body
        .child(match wb.providers_subtab {
            ProvidersSubTab::Anthropic => div()
                .p_3()
                .rounded_md()
                .bg(bg_card())
                .border_1()
                .border_color(border_subtle())
                .flex()
                .flex_col()
                .gap_2p5()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(text_primary())
                                .child("Anthropic Messages API"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(if anth.has_api_key { status_green() } else { status_amber() })
                                .child(if anth.has_api_key {
                                    format!("Key: {}", anth.api_key_preview)
                                } else {
                                    "No Key Set".into()
                                }),
                        ),
                )
                .child(lbl_input("API Key (leave blank to keep existing)", Input::new(&wb.provider_inputs.anthropic_key).small()))
                .child(lbl_input("Base URL", Input::new(&wb.provider_inputs.anthropic_base_url).small()))
                .child(lbl_input("Model", Input::new(&wb.provider_inputs.anthropic_model).small()))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .children(wb.anthropic_models.iter().take(6).enumerate().map(|(i, m)| {
                            let mid = m.id.clone();
                            Button::new(("anth-m", i))
                                .label(m.display_name.clone())
                                .xsmall()
                                .ghost()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.provider_inputs
                                        .anthropic_model
                                        .update(cx, |st, cx| st.set_value(mid.clone(), window, cx));
                                }))
                        })),
                )
                .child(
                    div()
                        .grid()
                        .grid_cols(2)
                        .gap_2()
                        .child(lbl_input("Max Tokens", Input::new(&wb.provider_inputs.anthropic_max_tokens).small()))
                        .child(lbl_input("Thinking Budget", Input::new(&wb.provider_inputs.anthropic_thinking).small())),
                )
                .into_any_element(),

            ProvidersSubTab::OpenAISub => div()
                .p_3()
                .rounded_md()
                .bg(bg_card())
                .border_1()
                .border_color(border_subtle())
                .flex()
                .flex_col()
                .gap_2p5()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(text_primary())
                                .child("OpenAI / ChatGPT Subscription"),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(
                                    Button::new("oai-mode-sub")
                                        .label("Subscription")
                                        .xsmall()
                                        .with_variant(if wb.openai_mode_draft == OpenAISubMode::Subscription {
                                            gpui_component::button::ButtonVariant::Primary
                                        } else {
                                            gpui_component::button::ButtonVariant::Ghost
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.openai_mode_draft = OpenAISubMode::Subscription;
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Button::new("oai-mode-key")
                                        .label("API Key")
                                        .xsmall()
                                        .with_variant(if wb.openai_mode_draft == OpenAISubMode::ApiKey {
                                            gpui_component::button::ButtonVariant::Primary
                                        } else {
                                            gpui_component::button::ButtonVariant::Ghost
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.openai_mode_draft = OpenAISubMode::ApiKey;
                                            cx.notify();
                                        })),
                                ),
                        ),
                )
                .child(
                    div()
                        .p_2()
                        .rounded_sm()
                        .bg(bg_elevated())
                        .text_xs()
                        .text_color(if oai.oauth_connected { status_green() } else { text_muted() })
                        .child(if oai.oauth_connected {
                            format!(
                                "Connected: {} ({})",
                                oai.oauth_email.as_deref().unwrap_or("ChatGPT Account"),
                                oai.oauth_plan_type.as_deref().unwrap_or("Subscription")
                            )
                        } else if oai.codex_cli_auth_found {
                            format!("Detected Codex CLI session at {}", oai.codex_cli_auth_path)
                        } else {
                            "Not connected. Sign in via Browser, Device Code, or Import Codex CLI.".into()
                        }),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_1p5()
                        .child(
                            Button::new("oai-browser-login")
                                .label("Sign in with ChatGPT")
                                .xsmall()
                                .primary()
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
                                            Err(e) => this.show_toast(e, "warning", cx),
                                        });
                                    })
                                    .detach();
                                })),
                        )
                        .child(
                            Button::new("oai-import-codex")
                                .label("Import Codex CLI")
                                .xsmall()
                                .ghost()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    match openai_sub::import_codex_cli_auth() {
                                        Ok(t) => {
                                            this.refresh_all_snapshots(cx);
                                            this.show_toast(
                                                format!("Imported Codex auth ({})", t.email.unwrap_or_default()),
                                                "info",
                                                cx,
                                            );
                                        }
                                        Err(e) => this.show_toast(e, "warning", cx),
                                    }
                                })),
                        )
                        .child(
                            Button::new("oai-device-start")
                                .label("Device Code")
                                .xsmall()
                                .ghost()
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
                                            Err(e) => this.show_toast(e, "warning", cx),
                                        });
                                    })
                                    .detach();
                                })),
                        )
                        .when(oai.oauth_connected, |row| {
                            row.child(
                                Button::new("oai-disconnect")
                                    .label("Disconnect")
                                    .xsmall()
                                    .danger()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        CONFIG_STORE.set_openai_oauth_tokens(None);
                                        this.refresh_all_snapshots(cx);
                                    })),
                            )
                        }),
                )
                .when_some(wb.device_code.as_ref(), |col, dc| {
                    let da_id = dc.device_auth_id.clone();
                    let u_code = dc.user_code.clone();
                    col.child(
                        div()
                            .p_2()
                            .rounded_sm()
                            .bg(bg_elevated())
                            .border_1()
                            .border_color(accent_cyan())
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(div().text_xs().text_color(text_primary()).child(format!("Enter code: {}", dc.user_code)))
                            .child(
                                Button::new("oai-device-poll")
                                    .label("Complete Sign-In")
                                    .xsmall()
                                    .primary()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let rt = this.tokio_rt.clone();
                                        let da = da_id.clone();
                                        let uc = u_code.clone();
                                        let weak = cx.entity().downgrade();
                                        cx.spawn(async move |_, cx| {
                                            let res = rt
                                                .spawn(async move { openai_sub::poll_openai_device_auth(&da, &uc).await })
                                                .await
                                                .unwrap_or_else(|e| Err(e.to_string()));
                                            let _ = weak.update(cx, |this, cx| match res {
                                                Ok(r) if r.status == "authorized" => {
                                                    this.device_code = None;
                                                    this.refresh_all_snapshots(cx);
                                                    this.show_toast("Device sign-in complete!", "info", cx);
                                                }
                                                Ok(r) => this.show_toast(
                                                    r.error.unwrap_or_else(|| "Still pending in browser...".into()),
                                                    "info",
                                                    cx,
                                                ),
                                                Err(e) => this.show_toast(e, "warning", cx),
                                            });
                                        })
                                        .detach();
                                    })),
                            ),
                    )
                })
                .child(lbl_input("Model", Input::new(&wb.provider_inputs.openai_model).small()))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .children(wb.openai_models.iter().take(6).enumerate().map(|(i, m)| {
                            let mid = m.id.clone();
                            Button::new(("oai-m", i))
                                .label(m.display_name.clone())
                                .xsmall()
                                .ghost()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.provider_inputs
                                        .openai_model
                                        .update(cx, |st, cx| st.set_value(mid.clone(), window, cx));
                                }))
                        })),
                )
                .when(wb.openai_mode_draft == OpenAISubMode::ApiKey, |col| {
                    col.child(lbl_input("OpenAI API Key", Input::new(&wb.provider_inputs.openai_api_key).small()))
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
                    .p_3()
                    .rounded_md()
                    .bg(bg_card())
                    .border_1()
                    .border_color(border_subtle())
                    .flex()
                    .flex_col()
                    .gap_2p5()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(text_primary())
                                    .child("Local CLI Agent Harness"),
                            )
                            .child(
                                Button::new("cli-scan")
                                    .label("Scan CLIs")
                                    .xsmall()
                                    .ghost()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.trigger_discovery(cx);
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_1()
                            .children(presets.into_iter().enumerate().map(|(i, hp)| {
                                Button::new(("hp", i))
                                    .label(hp.command_name())
                                    .xsmall()
                                    .with_variant(if wb.harness_preset_draft == hp {
                                        gpui_component::button::ButtonVariant::Primary
                                    } else {
                                        gpui_component::button::ButtonVariant::Ghost
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.harness_preset_draft = hp;
                                        cx.notify();
                                    }))
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                Button::new("hm-mcp")
                                    .label("MCP Native")
                                    .xsmall()
                                    .with_variant(if wb.harness_mode_draft == HarnessMode::Mcp {
                                        gpui_component::button::ButtonVariant::Primary
                                    } else {
                                        gpui_component::button::ButtonVariant::Ghost
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.harness_mode_draft = HarnessMode::Mcp;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("hm-vis")
                                    .label("Vision Loop")
                                    .xsmall()
                                    .with_variant(if wb.harness_mode_draft == HarnessMode::VisionLoop {
                                        gpui_component::button::ButtonVariant::Primary
                                    } else {
                                        gpui_component::button::ButtonVariant::Ghost
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.harness_mode_draft = HarnessMode::VisionLoop;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(div().text_xs().text_color(text_muted()).child("Harness Timeout"))
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap_1()
                                    .children(HARNESS_TIMEOUT_PRESETS.iter().enumerate().map(|(i, tp)| {
                                        let active = wb.harness_timeout_ms_draft == tp.timeout_ms;
                                        let ms = tp.timeout_ms;
                                        Button::new(("htp", i))
                                            .label(tp.label)
                                            .xsmall()
                                            .with_variant(if active {
                                                gpui_component::button::ButtonVariant::Primary
                                            } else {
                                                gpui_component::button::ButtonVariant::Ghost
                                            })
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.harness_timeout_ms_draft = ms;
                                                this.provider_inputs.harness_custom_mins.update(
                                                    cx,
                                                    |st, cx| st.set_value((ms / 60_000).to_string(), window, cx),
                                                );
                                                cx.notify();
                                            }))
                                    })),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(div().flex_1().child(Input::new(&wb.provider_inputs.harness_custom_mins).xsmall()))
                                    .child(
                                        Button::new("ht-apply-mins")
                                            .label("Set Mins")
                                            .xsmall()
                                            .ghost()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                let mins = this
                                                    .provider_inputs
                                                    .harness_custom_mins
                                                    .read(cx)
                                                    .value()
                                                    .trim()
                                                    .parse::<u64>()
                                                    .unwrap_or(2);
                                                this.harness_timeout_ms_draft =
                                                    if mins == 0 { 0 } else { (mins * 60_000).min(2_147_000_000) };
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    )
                    .child(lbl_input("Binary Path Override", Input::new(&wb.provider_inputs.harness_binary).small()))
                    .child(lbl_input("Model Override", Input::new(&wb.provider_inputs.harness_model).small()))
                    .child(lbl_input("Extra Args", Input::new(&wb.provider_inputs.harness_extra_args).small()))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .children(wb.discovered_harnesses.iter().map(|h| {
                                div()
                                    .text_xs()
                                    .text_color(if h.found { status_green() } else { text_muted() })
                                    .child(if h.found {
                                        format!(
                                            "✓ {} — {}",
                                            h.name,
                                            h.version.as_deref().unwrap_or(h.path.as_deref().unwrap_or("found"))
                                        )
                                    } else {
                                        format!("· {} (not found)", h.name)
                                    })
                            })),
                    )
                    .into_any_element()
            }

            ProvidersSubTab::Ollama => div()
                .p_3()
                .rounded_md()
                .bg(bg_card())
                .border_1()
                .border_color(border_subtle())
                .flex()
                .flex_col()
                .gap_2p5()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(text_primary())
                                .child("Local Ollama (Vision + Tools)"),
                        )
                        .child(
                            Button::new("ol-refresh")
                                .label("Probe Models")
                                .xsmall()
                                .ghost()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.trigger_discovery(cx);
                                })),
                        ),
                )
                .child(lbl_input("Ollama URL", Input::new(&wb.provider_inputs.ollama_base_url).small()))
                .child(lbl_input("Active Model", Input::new(&wb.provider_inputs.ollama_model).small()))
                .when_some(wb.ollama_discovery.as_ref(), |col, disc| {
                    col.children(disc.models.iter().enumerate().map(|(i, m)| {
                        let mname = m.name.clone();
                        let caps = &m.capabilities;
                        let badges = format!(
                            "{}{}{}",
                            if caps.vision { "[Vision] " } else { "" },
                            if caps.tools { "[Tools] " } else { "" },
                            if caps.thinking { "[Think]" } else { "" },
                        );
                        Button::new(("ol-m", i))
                            .label(format!("{}  {}", m.name, badges))
                            .xsmall()
                            .ghost()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.provider_inputs
                                    .ollama_model
                                    .update(cx, |st, cx| st.set_value(mname.clone(), window, cx));
                            }))
                    }))
                })
                .child(
                    div()
                        .grid()
                        .grid_cols(2)
                        .gap_2()
                        .child(lbl_input("Context Size", Input::new(&wb.provider_inputs.ollama_num_ctx).small()))
                        .child(lbl_input("Keep Alive", Input::new(&wb.provider_inputs.ollama_keep_alive).small())),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(div().flex_1().child(Input::new(&wb.provider_inputs.ollama_pull_model).xsmall()))
                        .child(
                            Button::new("ol-pull")
                                .label("Pull Model")
                                .xsmall()
                                .primary()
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
                                    this.show_toast(format!("Pulling {tag}..."), "info", cx);
                                    cx.spawn(async move |_, cx| {
                                        let res = rt
                                            .spawn(async move { ollama::pull_ollama_model(&tag, Some(&url)).await })
                                            .await
                                            .unwrap_or_else(|e| Err(e.to_string()));
                                        let _ = weak.update(cx, |this, cx| match res {
                                            Ok(_) => {
                                                this.trigger_discovery(cx);
                                                this.show_toast("Ollama model pull complete!", "info", cx);
                                            }
                                            Err(e) => this.show_toast(e, "warning", cx),
                                        });
                                    })
                                    .detach();
                                })),
                        ),
                )
                .into_any_element(),
        })
        // Apache guacd Daemon Configuration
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
                        .child(div().text_xs().font_weight(gpui::FontWeight::SEMIBOLD).text_color(text_primary()).child("Apache guacd Daemon"))
                        .child(
                            div()
                                .text_xs()
                                .text_color(if wb.guacd_probe.as_ref().map(|p| p.reachable).unwrap_or(false) {
                                    status_green()
                                } else {
                                    accent_cyan()
                                })
                                .child(if wb.guacd_probe.as_ref().map(|p| p.reachable).unwrap_or(false) {
                                    "ONLINE"
                                } else {
                                    "OFFLINE / SANDBOX OK"
                                }),
                        ),
                )
                .child(
                    div()
                        .grid()
                        .grid_cols(2)
                        .gap_2()
                        .child(lbl_input("guacd Host", Input::new(&wb.provider_inputs.guacd_host).xsmall()))
                        .child(lbl_input("guacd Port", Input::new(&wb.provider_inputs.guacd_port).xsmall())),
                ),
        )
        // Save All Settings Action Button
        .child(
            Button::new("prov-save")
                .label("Save & Activate Provider")
                .small()
                .primary()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.save_provider_settings(cx);
                })),
        )
        .when(
            wb.sanitized_config.agent.active_provider != ProviderId::LocalHarness,
            |d| d,
        )
}
