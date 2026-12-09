pub mod anthropic;
pub mod harness;
pub mod ollama;
pub mod openai_sub;

use crate::store::config::CONFIG_STORE;
use crate::types::{HarnessPreset, OpenAISubMode, ProviderId};

/// Tests connectivity and readiness for the specified provider using its currently saved config.
pub async fn test_provider(provider: ProviderId) -> Result<String, String> {
    let cfg = CONFIG_STORE.get_config();
    match provider {
        ProviderId::Anthropic => {
            if cfg.providers.anthropic.api_key.trim().is_empty() {
                return Err("Anthropic API key is not configured.".into());
            }
            let (models, src) = anthropic::fetch_anthropic_models().await;
            if src == "api" {
                Ok(format!(
                    "Anthropic API connected ({} Claude models available, active: {}).",
                    models.len(),
                    cfg.providers.anthropic.model
                ))
            } else {
                Err("Could not reach Anthropic /v1/models — check your API key and Base URL.".into())
            }
        }
        ProviderId::OpenAISub => {
            if cfg.providers.openai_sub.mode == OpenAISubMode::Subscription {
                let tokens = openai_sub::get_valid_openai_oauth_tokens().await?;
                let (models, src) =
                    openai_sub::fetch_openai_sub_models_for_mode(OpenAISubMode::Subscription).await;
                let who = tokens
                    .email
                    .as_deref()
                    .unwrap_or("ChatGPT Account");
                let plan = tokens
                    .plan_type
                    .as_deref()
                    .unwrap_or("Subscription");
                if src == "codex-live" {
                    Ok(format!(
                        "ChatGPT Subscription active ({who} · {plan}) — {} live Codex models discovered.",
                        models.len()
                    ))
                } else {
                    Ok(format!(
                        "ChatGPT Subscription tokens valid ({who} · {plan}); using {} fallback models.",
                        models.len()
                    ))
                }
            } else {
                if cfg.providers.openai_sub.api_key.trim().is_empty() {
                    return Err("OpenAI API key is not configured.".into());
                }
                let (models, src) =
                    openai_sub::fetch_openai_sub_models_for_mode(OpenAISubMode::ApiKey).await;
                if src == "api" {
                    Ok(format!(
                        "OpenAI API connected ({} models available, active: {}).",
                        models.len(),
                        cfg.providers.openai_sub.model
                    ))
                } else {
                    Err("Could not reach OpenAI /models — check your API key and Base URL.".into())
                }
            }
        }
        ProviderId::LocalHarness => {
            let h = &cfg.providers.local_harness;
            if h.harness == HarnessPreset::Custom {
                if h.custom_command_template.trim().is_empty() {
                    return Err("Custom harness selected, but command template is blank.".into());
                }
                return Ok("Custom CLI harness command template configured.".into());
            }
            let scanned = harness::scan_local_harnesses().await;
            if let Some(found) = scanned.into_iter().find(|d| d.id == h.harness && d.found) {
                Ok(format!(
                    "{} ready ({}).",
                    found.name,
                    found
                        .version
                        .as_deref()
                        .or(found.path.as_deref())
                        .unwrap_or("installed")
                ))
            } else {
                Err(format!(
                    "Harness `{}` was not found on PATH. Install it or set Binary Override.",
                    h.harness.command_name()
                ))
            }
        }
        ProviderId::Ollama => {
            let res = ollama::fetch_ollama_models(None).await;
            if res.reachable {
                let vision_count = res
                    .models
                    .iter()
                    .filter(|m| m.capabilities.vision)
                    .count();
                Ok(format!(
                    "Ollama online at {} ({} models, {} vision-capable).",
                    res.base_url,
                    res.models.len(),
                    vision_count
                ))
            } else {
                Err(res
                    .error
                    .unwrap_or_else(|| format!("Ollama unreachable at {}", res.base_url)))
            }
        }
    }
}
