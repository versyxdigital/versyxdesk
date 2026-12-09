use crate::agent::tools::{
    ProviderTurnResult, StepTurnContext, build_desktop_system_prompt, build_turn_user_text,
    parse_json_action_from_text, to_anthropic_tools, tool_call_to_desktop_action,
};
use crate::store::config::CONFIG_STORE;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredModel {
    pub id: String,
    pub display_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
}

const FALLBACK_MODELS: &[(&str, &str)] = &[
    ("claude-sonnet-4-5-20250929", "Claude Sonnet 4.5"),
    ("claude-opus-4-1-20250805", "Claude Opus 4.1"),
    ("claude-haiku-4-5-20251001", "Claude Haiku 4.5"),
    ("claude-3-7-sonnet-20250219", "Claude 3.7 Sonnet"),
];

pub async fn fetch_anthropic_models() -> (Vec<DiscoveredModel>, &'static str) {
    let cfg = CONFIG_STORE.get_config().providers.anthropic;
    let fallback: Vec<DiscoveredModel> = FALLBACK_MODELS
        .iter()
        .map(|(id, name)| DiscoveredModel {
            id: (*id).to_string(),
            display_name: (*name).to_string(),
            created_at: None,
        })
        .collect();

    if cfg.api_key.trim().is_empty() {
        return (fallback, "fallback");
    }

    let base = cfg.base_url.trim_end_matches('/');
    let client = match reqwest::Client::builder()
        .timeout(Duration::from_secs(12))
        .build()
    {
        Ok(c) => c,
        Err(_) => return (fallback, "fallback"),
    };

    let resp = client
        .get(format!("{base}/v1/models"))
        .header("x-api-key", cfg.api_key.trim())
        .header("anthropic-version", "2023-06-01")
        .send()
        .await;

    let Ok(res) = resp else {
        return (fallback, "fallback");
    };
    if !res.status().is_success() {
        return (fallback, "fallback");
    }

    let Ok(body) = res.json::<Value>().await else {
        return (fallback, "fallback");
    };

    let models: Vec<DiscoveredModel> = body
        .get("data")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|m| {
                    let id = m.get("id").and_then(|v| v.as_str())?;
                    let display = m
                        .get("display_name")
                        .and_then(|v| v.as_str())
                        .unwrap_or(id);
                    let created_at = m
                        .get("created_at")
                        .and_then(|v| v.as_str())
                        .map(String::from);
                    Some(DiscoveredModel {
                        id: id.to_string(),
                        display_name: display.to_string(),
                        created_at,
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    if models.is_empty() {
        (fallback, "fallback")
    } else {
        (models, "api")
    }
}

pub async fn run_anthropic_step(ctx: &StepTurnContext) -> Result<ProviderTurnResult, String> {
    let cfg = CONFIG_STORE.get_config().providers.anthropic;
    if cfg.api_key.trim().is_empty() {
        return Err("Anthropic API key is not configured. Open Providers -> Anthropic API to add your key.".into());
    }

    let system_prompt = build_desktop_system_prompt(
        ctx.desktop_width,
        ctx.desktop_height,
        ctx.grid_overlay_enabled,
        ctx.ask_only,
    );
    let user_text = build_turn_user_text(ctx);
    let base = cfg.base_url.trim_end_matches('/');

    let mut payload = json!({
        "model": cfg.model,
        "max_tokens": cfg.max_tokens.max(1024),
        "system": system_prompt,
        "tools": to_anthropic_tools(),
        "messages": [
            {
                "role": "user",
                "content": [
                    {
                        "type": "image",
                        "source": {
                            "type": "base64",
                            "media_type": "image/png",
                            "data": ctx.screenshot_base64,
                        }
                    },
                    {
                        "type": "text",
                        "text": user_text,
                    }
                ]
            }
        ]
    });

    if let Some(budget) = cfg.thinking_budget
        && budget >= 1024 {
            payload["thinking"] = json!({
                "type": "enabled",
                "budget_tokens": budget.min(cfg.max_tokens.saturating_sub(512).max(1024)),
            });
        }

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(90))
        .build()
        .map_err(|e| format!("HTTP client build failed: {e}"))?;

    let resp = client
        .post(format!("{base}/v1/messages"))
        .header("content-type", "application/json")
        .header("x-api-key", cfg.api_key.trim())
        .header("anthropic-version", "2023-06-01")
        .json(&payload)
        .send()
        .await
        .map_err(|e| format!("Anthropic request failed: {e}"))?;

    let status = resp.status();
    let text_body = resp
        .text()
        .await
        .map_err(|e| format!("Failed reading Anthropic response: {e}"))?;

    if !status.is_success() {
        let msg = serde_json::from_str::<Value>(&text_body)
            .ok()
            .and_then(|v| {
                v.get("error")
                    .and_then(|e| e.get("message"))
                    .and_then(|m| m.as_str())
                    .map(String::from)
            })
            .unwrap_or_else(|| text_body.chars().take(400).collect());
        return Err(format!("Anthropic API error ({}): {msg}", status.as_u16()));
    }

    let data: Value = serde_json::from_str(&text_body)
        .map_err(|e| format!("Invalid Anthropic JSON response: {e}"))?;

    let mut thought_parts = Vec::new();
    let mut text_parts = Vec::new();
    let mut action = None;

    if let Some(blocks) = data.get("content").and_then(|c| c.as_array()) {
        for block in blocks {
            match block.get("type").and_then(|t| t.as_str()) {
                Some("thinking") => {
                    if let Some(t) = block.get("thinking").and_then(|v| v.as_str())
                        && !t.trim().is_empty() {
                            thought_parts.push(t.trim().to_string());
                        }
                }
                Some("text") => {
                    if let Some(t) = block.get("text").and_then(|v| v.as_str())
                        && !t.trim().is_empty() {
                            text_parts.push(t.trim().to_string());
                        }
                }
                Some("tool_use") if action.is_none() => {
                    let name = block.get("name").and_then(|v| v.as_str()).unwrap_or("");
                    let input = block.get("input").cloned().unwrap_or_else(|| json!({}));
                    action = tool_call_to_desktop_action(
                        name,
                        &input,
                        ctx.desktop_width,
                        ctx.desktop_height,
                    );
                }
                _ => {}
            }
        }
    }

    let combined_text = if text_parts.is_empty() {
        None
    } else {
        Some(text_parts.join("\n"))
    };

    if action.is_none()
        && let Some(ref txt) = combined_text
            && let Some((parsed_action, parsed_thought)) =
                parse_json_action_from_text(txt, ctx.desktop_width, ctx.desktop_height)
            {
                action = Some(parsed_action);
                if let Some(pt) = parsed_thought {
                    thought_parts.push(pt);
                }
            }

    Ok(ProviderTurnResult {
        thought: if thought_parts.is_empty() {
            None
        } else {
            Some(thought_parts.join("\n"))
        },
        assistant_text: combined_text,
        action,
        raw_model: data
            .get("model")
            .and_then(|m| m.as_str())
            .map(String::from)
            .or(Some(cfg.model)),
    })
}
