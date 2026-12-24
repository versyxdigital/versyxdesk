use crate::agent::providers::anthropic::DiscoveredModel;
use crate::agent::tools::{
    ProviderTurnResult, StepTurnContext, build_desktop_system_prompt, build_turn_user_text,
    parse_json_action_from_text, to_gemini_tools_for, tool_call_to_desktop_action,
};
use crate::agent::validate_outbound_provider_url;
use crate::store::config::CONFIG_STORE;
use crate::types::GeminiProviderConfig;
use serde_json::{Value, json};
use std::time::Duration;

pub const DEFAULT_GEMINI_BASE_URL: &str = "https://generativelanguage.googleapis.com";
pub const DEFAULT_GEMINI_MODEL: &str = "gemini-2.5-flash";

const FALLBACK_MODELS: &[(&str, &str)] = &[
    ("gemini-2.5-flash", "Gemini 2.5 Flash"),
    ("gemini-2.5-pro", "Gemini 2.5 Pro"),
    ("gemini-2.5-flash-lite", "Gemini 2.5 Flash-Lite"),
    ("gemini-2.0-flash", "Gemini 2.0 Flash"),
];

pub fn fallback_gemini_models() -> Vec<DiscoveredModel> {
    FALLBACK_MODELS
        .iter()
        .map(|(id, name)| DiscoveredModel {
            id: (*id).to_string(),
            display_name: (*name).to_string(),
            created_at: None,
        })
        .collect()
}

/// Validates and normalizes a Gemini API base URL against SSRF, embedded credentials, query strings,
/// and accidental trailing `/v1beta` duplication.
pub fn normalize_gemini_base_url(raw: &str) -> Result<String, String> {
    let candidate = if raw.trim().is_empty() {
        DEFAULT_GEMINI_BASE_URL
    } else {
        raw.trim()
    };
    let validated = validate_outbound_provider_url(candidate)?;
    let parsed = url::Url::parse(&validated)
        .map_err(|e| format!("Invalid Gemini base URL: {e}"))?;
    if parsed.query().is_some() {
        return Err("Gemini base URL must not include query parameters (API keys are sent via x-goog-api-key header).".into());
    }
    let trimmed = validated.trim_end_matches('/');
    let stripped = trimmed
        .strip_suffix("/v1beta")
        .or_else(|| trimmed.strip_suffix("/v1"))
        .unwrap_or(trimmed);
    Ok(stripped.to_string())
}

/// Validates a Gemini model identifier before interpolating it into the REST URL path segment
/// (`/v1beta/models/{model}:generateContent`).
pub fn validate_gemini_model_id(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    let stripped = trimmed.strip_prefix("models/").unwrap_or(trimmed).trim();
    if stripped.is_empty() {
        return Err("Gemini model ID cannot be empty.".into());
    }
    if stripped.len() > 128
        || stripped.contains("..")
        || !stripped.chars().any(|c| c.is_ascii_alphanumeric())
        || !stripped
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    {
        return Err(format!(
            "Invalid Gemini model ID \"{trimmed}\" — only ASCII letters, digits, '.', '_', and '-' are allowed."
        ));
    }
    Ok(stripped.to_string())
}

fn supports_gemini_thinking_budget(model: &str) -> bool {
    let lower = model.trim().to_ascii_lowercase();
    lower.contains("gemini-2.5") || lower.contains("gemini-3") || lower.contains("thinking")
}

fn is_non_chat_gemini_model(id_lower: &str) -> bool {
    id_lower.contains("embedding")
        || id_lower.contains("aqa")
        || id_lower.starts_with("imagen")
        || id_lower.starts_with("veo")
        || id_lower.contains("-tts")
        || id_lower.contains("lyria")
}

pub fn parse_gemini_models_response(body: &Value) -> Vec<DiscoveredModel> {
    body.get("models")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|m| {
                    let raw_name = m.get("name").and_then(|v| v.as_str())?;
                    let id = raw_name.strip_prefix("models/").unwrap_or(raw_name).trim();
                    if id.is_empty() {
                        return None;
                    }
                    let id_lower = id.to_ascii_lowercase();
                    if is_non_chat_gemini_model(&id_lower) {
                        return None;
                    }
                    if let Some(methods) = m
                        .get("supportedGenerationMethods")
                        .and_then(|v| v.as_array())
                    {
                        let supports_gen = methods
                            .iter()
                            .any(|x| x.as_str() == Some("generateContent"));
                        if !supports_gen {
                            return None;
                        }
                    }
                    let display = m
                        .get("displayName")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or(id);
                    Some(DiscoveredModel {
                        id: id.to_string(),
                        display_name: display.to_string(),
                        created_at: None,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

pub async fn fetch_gemini_models() -> (Vec<DiscoveredModel>, &'static str) {
    let cfg = CONFIG_STORE.get_config().providers.gemini;
    fetch_gemini_models_with_config(&cfg).await
}

pub async fn fetch_gemini_models_with_config(
    cfg: &GeminiProviderConfig,
) -> (Vec<DiscoveredModel>, &'static str) {
    let fallback = fallback_gemini_models();
    if cfg.api_key.trim().is_empty() {
        return (fallback, "fallback");
    }
    let Ok(base) = normalize_gemini_base_url(&cfg.base_url) else {
        return (fallback, "fallback");
    };

    // Always pass the API key via `x-goog-api-key` header (never URL query parameter).
    // Request pageSize=100 and follow bounded pagination so newer Gemini 2.5+ models aren't cut off.
    let mut all_models: Vec<DiscoveredModel> = Vec::new();
    let mut page_token: Option<String> = None;
    let mut got_any_page = false;

    for _ in 0..3 {
        let Ok(mut url) = url::Url::parse(&format!("{base}/v1beta/models")) else {
            break;
        };
        {
            let mut pairs = url.query_pairs_mut();
            pairs.append_pair("pageSize", "100");
            if let Some(ref tok) = page_token {
                pairs.append_pair("pageToken", tok);
            }
        }
        let resp = crate::agent::SHARED_HTTP
            .get(url)
            .timeout(Duration::from_secs(12))
            .header("x-goog-api-key", cfg.api_key.trim())
            .send()
            .await;

        let Ok(res) = resp else {
            break;
        };
        if !res.status().is_success() {
            break;
        }
        let Ok(body) = res.json::<Value>().await else {
            break;
        };
        got_any_page = true;
        for m in parse_gemini_models_response(&body) {
            if !all_models.iter().any(|existing| existing.id == m.id) {
                all_models.push(m);
            }
        }
        let next = body
            .get("nextPageToken")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from);
        if next.is_none() {
            break;
        }
        page_token = next;
    }

    if !got_any_page || all_models.is_empty() {
        (fallback, "fallback")
    } else {
        (all_models, "api")
    }
}

pub fn build_gemini_generate_payload(ctx: &StepTurnContext, cfg: &GeminiProviderConfig) -> Value {
    let system_prompt = build_desktop_system_prompt(
        ctx.desktop_width,
        ctx.desktop_height,
        ctx.grid_overlay_enabled,
        ctx.ask_only,
    );
    let user_text = build_turn_user_text(ctx);

    let thinking_budget = cfg
        .thinking_budget
        .filter(|&b| b > 0 && supports_gemini_thinking_budget(&cfg.model))
        .map(|b| b.min(32_768));

    let mut max_output_tokens = cfg.max_tokens.clamp(256, 65_536);
    if let Some(budget) = thinking_budget
        && max_output_tokens <= budget
    {
        max_output_tokens = budget.saturating_add(1024).min(65_536);
    }

    let mut gen_cfg = json!({
        "maxOutputTokens": max_output_tokens,
    });
    if let Some(budget) = thinking_budget {
        gen_cfg["thinkingConfig"] = json!({
            "thinkingBudget": budget,
            "includeThoughts": true,
        });
    }

    json!({
        "systemInstruction": {
            "parts": [{ "text": system_prompt }]
        },
        "contents": [
            {
                "role": "user",
                "parts": [
                    {
                        "inlineData": {
                            "mimeType": "image/png",
                            "data": ctx.screenshot_base64,
                        }
                    },
                    {
                        "text": user_text,
                    }
                ]
            }
        ],
        "tools": [
            {
                "functionDeclarations": to_gemini_tools_for(ctx.ui_automation_enabled)
            }
        ],
        "toolConfig": {
            "functionCallingConfig": {
                "mode": "AUTO"
            }
        },
        "generationConfig": gen_cfg,
    })
}

pub fn parse_gemini_generate_response(
    data: &Value,
    desktop_width: u32,
    desktop_height: u32,
    fallback_model: &str,
) -> Result<ProviderTurnResult, String> {
    if let Some(reason) = data
        .get("promptFeedback")
        .and_then(|pf| pf.get("blockReason"))
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
    {
        return Err(format!("Gemini blocked the prompt ({reason})."));
    }

    let candidate = data
        .get("candidates")
        .and_then(|c| c.as_array())
        .and_then(|arr| arr.first());

    let Some(candidate) = candidate else {
        return Err("Gemini returned no candidates in response.".into());
    };

    let mut thought_parts = Vec::new();
    let mut text_parts = Vec::new();
    let mut action = None;

    if let Some(parts) = candidate
        .get("content")
        .and_then(|c| c.get("parts"))
        .and_then(|p| p.as_array())
    {
        for part in parts {
            let is_thought = part
                .get("thought")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            if let Some(txt) = part.get("text").and_then(|v| v.as_str())
                && !txt.trim().is_empty()
            {
                if is_thought {
                    thought_parts.push(txt.trim().to_string());
                } else {
                    text_parts.push(txt.trim().to_string());
                }
            }
            if action.is_none()
                && let Some(fc) = part.get("functionCall")
            {
                let name = fc.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let args = fc.get("args").cloned().unwrap_or_else(|| json!({}));
                action = tool_call_to_desktop_action(name, &args, desktop_width, desktop_height);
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
            parse_json_action_from_text(txt, desktop_width, desktop_height)
    {
        action = Some(parsed_action);
        if let Some(pt) = parsed_thought {
            thought_parts.push(pt);
        }
    }

    if action.is_none()
        && combined_text.is_none()
        && let Some(finish_reason) = candidate.get("finishReason").and_then(|v| v.as_str())
    {
        match finish_reason {
            "SAFETY" | "RECITATION" | "PROHIBITED_CONTENT" | "BLOCKLIST" | "SPII"
            | "IMAGE_SAFETY" => {
                return Err(format!("Gemini stopped due to policy ({finish_reason})."));
            }
            "MALFORMED_FUNCTION_CALL" => {
                return Err("Gemini returned a malformed tool call (MALFORMED_FUNCTION_CALL).".into());
            }
            "MAX_TOKENS" => {
                return Err("Gemini exhausted maxOutputTokens before producing a response (raise Max Tokens or lower Thinking Budget).".into());
            }
            _ => {}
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
            .get("modelVersion")
            .and_then(|m| m.as_str())
            .map(String::from)
            .or_else(|| Some(fallback_model.to_string())),
    })
}

pub async fn run_gemini_step(ctx: &StepTurnContext) -> Result<ProviderTurnResult, String> {
    let cfg = CONFIG_STORE.get_config().providers.gemini;
    run_gemini_step_with_config(ctx, &cfg).await
}

pub async fn run_gemini_step_with_config(
    ctx: &StepTurnContext,
    cfg: &GeminiProviderConfig,
) -> Result<ProviderTurnResult, String> {
    if cfg.api_key.trim().is_empty() {
        return Err(
            "Google Gemini API key is not configured. Open Providers -> Google Gemini to add your key."
                .into(),
        );
    }

    let base = normalize_gemini_base_url(&cfg.base_url)?;
    let model = validate_gemini_model_id(&cfg.model)?;
    let payload = build_gemini_generate_payload(ctx, cfg);

    // Always send API key in `x-goog-api-key` header (never in URL query string).
    let url = format!("{base}/v1beta/models/{model}:generateContent");
    let resp = crate::agent::SHARED_HTTP
        .post(url)
        .timeout(Duration::from_secs(90))
        .header("content-type", "application/json")
        .header("x-goog-api-key", cfg.api_key.trim())
        .json(&payload)
        .send()
        .await
        .map_err(|e| format!("Gemini request failed: {e}"))?;

    let status = resp.status();
    let text_body = resp
        .text()
        .await
        .map_err(|e| format!("Failed reading Gemini response: {e}"))?;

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
        return Err(format!("Gemini API error ({}): {msg}", status.as_u16()));
    }

    let data: Value = serde_json::from_str(&text_body)
        .map_err(|e| format!("Invalid Gemini JSON response: {e}"))?;

    parse_gemini_generate_response(&data, ctx.desktop_width, ctx.desktop_height, &model)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::DesktopAction;

    fn sample_ctx() -> StepTurnContext {
        StepTurnContext {
            goal: "Click Save".into(),
            desktop_width: 1280,
            desktop_height: 720,
            grid_overlay_enabled: true,
            ui_automation_enabled: true,
            step_number: 1,
            max_steps: 10,
            screenshot_base64: "iVBORw0KGgo=".into(),
            ui_context: Some("[n1] button \"Save\" @(640,360)".into()),
            history: vec![],
            ask_only: false,
        }
    }

    #[test]
    fn validates_gemini_urls_and_model_ids_strictly() {
        assert_eq!(
            normalize_gemini_base_url("https://generativelanguage.googleapis.com/v1beta/").unwrap(),
            "https://generativelanguage.googleapis.com"
        );
        assert!(normalize_gemini_base_url("http://169.254.169.254/latest").is_err());
        assert!(normalize_gemini_base_url("http://metadata.google.internal").is_err());
        assert!(normalize_gemini_base_url("http://metadata.google.internal./").is_err());
        assert!(normalize_gemini_base_url("http://metadata.goog/").is_err());
        assert!(normalize_gemini_base_url("http://[fd00:ec2::254]/").is_err());
        assert!(normalize_gemini_base_url("http://[::169.254.169.254]/").is_err());
        assert!(normalize_gemini_base_url("http://100.100.100.200/").is_err());
        assert!(normalize_gemini_base_url("https://user:pass@generativelanguage.googleapis.com").is_err());
        assert!(normalize_gemini_base_url("https://generativelanguage.googleapis.com?key=abc").is_err());
        assert!(normalize_gemini_base_url("file:///etc/passwd").is_err());

        assert_eq!(
            validate_gemini_model_id("models/gemini-2.5-flash").unwrap(),
            "gemini-2.5-flash"
        );
        assert!(validate_gemini_model_id("../other").is_err());
        assert!(validate_gemini_model_id(".").is_err());
        assert!(validate_gemini_model_id("---").is_err());
        assert!(validate_gemini_model_id("gemini?key=leak").is_err());
        assert!(validate_gemini_model_id("").is_err());
    }

    #[test]
    fn gemini_thinking_budget_bumps_max_tokens_and_skips_non_thinking_models() {
        let ctx = sample_ctx();
        let cfg_25 = GeminiProviderConfig {
            api_key: "AIza-demo".into(),
            base_url: DEFAULT_GEMINI_BASE_URL.into(),
            model: "gemini-2.5-flash".into(),
            max_tokens: 4096,
            thinking_budget: Some(8192),
        };
        let p25 = build_gemini_generate_payload(&ctx, &cfg_25);
        assert_eq!(p25["generationConfig"]["thinkingConfig"]["thinkingBudget"], json!(8192));
        assert_eq!(p25["generationConfig"]["maxOutputTokens"], json!(9216));

        let cfg_20 = GeminiProviderConfig {
            model: "gemini-2.0-flash".into(),
            ..cfg_25
        };
        let p20 = build_gemini_generate_payload(&ctx, &cfg_20);
        assert!(p20["generationConfig"].get("thinkingConfig").is_none());
        assert_eq!(p20["generationConfig"]["maxOutputTokens"], json!(4096));
    }

    #[test]
    fn filters_gemini_models_list_to_generate_content_models() {
        let body = json!({
            "models": [
                {
                    "name": "models/gemini-2.5-flash",
                    "displayName": "Gemini 2.5 Flash",
                    "supportedGenerationMethods": ["generateContent", "countTokens"]
                },
                {
                    "name": "models/text-embedding-004",
                    "displayName": "Text Embedding 004",
                    "supportedGenerationMethods": ["embedContent"]
                },
                {
                    "name": "models/imagen-3.0-generate-002",
                    "displayName": "Imagen 3",
                    "supportedGenerationMethods": ["generateContent"]
                }
            ]
        });
        let parsed = parse_gemini_models_response(&body);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].id, "gemini-2.5-flash");
        assert_eq!(parsed[0].display_name, "Gemini 2.5 Flash");
    }

    #[test]
    fn parses_gemini_thoughts_function_call_and_json_fallback() {
        let resp = json!({
            "modelVersion": "gemini-2.5-flash-001",
            "candidates": [{
                "content": {
                    "parts": [
                        { "thought": true, "text": "Target button n1 is Save." },
                        { "text": "Clicking Save now." },
                        { "functionCall": { "name": "click_element", "args": { "nodeId": "n1" } } }
                    ]
                }
            }]
        });
        let turn = parse_gemini_generate_response(&resp, 1280, 720, "gemini-2.5-flash").unwrap();
        assert_eq!(turn.thought.as_deref(), Some("Target button n1 is Save."));
        assert_eq!(turn.assistant_text.as_deref(), Some("Clicking Save now."));
        assert_eq!(turn.raw_model.as_deref(), Some("gemini-2.5-flash-001"));
        assert!(matches!(
            turn.action,
            Some(DesktopAction::ClickElement { ref target, .. }) if target.node_id.as_deref() == Some("n1")
        ));

        // Safety / malformed / max-tokens empty candidates return clear errors
        let blocked = json!({ "promptFeedback": { "blockReason": "SAFETY" } });
        assert!(parse_gemini_generate_response(&blocked, 1280, 720, "gemini-2.5-flash").is_err());
        for reason in ["SPII", "IMAGE_SAFETY", "MALFORMED_FUNCTION_CALL", "MAX_TOKENS"] {
            let empty_err = json!({ "candidates": [{ "finishReason": reason }] });
            assert!(
                parse_gemini_generate_response(&empty_err, 1280, 720, "gemini-2.5-flash").is_err(),
                "expected error for finishReason={reason}"
            );
        }
    }

    #[tokio::test]
    async fn mock_http_gemini_uses_header_key_and_parses_turn_and_models() {
        use axum::http::HeaderMap;
        use axum::routing::{get, post};
        use axum::{Json, Router};

        let app = Router::new()
            .route(
                "/v1beta/models",
                get(|headers: HeaderMap| async move {
                    assert_eq!(
                        headers.get("x-goog-api-key").and_then(|v| v.to_str().ok()),
                        Some("AIza-demo-key")
                    );
                    Json(json!({
                        "models": [{
                            "name": "models/gemini-2.5-pro",
                            "displayName": "Gemini 2.5 Pro",
                            "supportedGenerationMethods": ["generateContent"]
                        }]
                    }))
                }),
            )
            .route(
                "/v1beta/models/gemini-2.5-pro:generateContent",
                post(|headers: HeaderMap, body: String| async move {
                    assert_eq!(
                        headers.get("x-goog-api-key").and_then(|v| v.to_str().ok()),
                        Some("AIza-demo-key")
                    );
                    let req: Value = serde_json::from_str(&body).unwrap();
                    assert_eq!(
                        req["contents"][0]["parts"][0]["inlineData"]["mimeType"],
                        json!("image/png")
                    );
                    assert!(req["tools"][0]["functionDeclarations"].as_array().unwrap().len() >= 10);
                    Json(json!({
                        "modelVersion": "gemini-2.5-pro",
                        "candidates": [{
                            "content": {
                                "parts": [{
                                    "functionCall": {
                                        "name": "finish",
                                        "args": { "summary": "Done", "success": true }
                                    }
                                }]
                            }
                        }]
                    }))
                }),
            );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let cfg = GeminiProviderConfig {
            api_key: "AIza-demo-key".into(),
            base_url: format!("http://{addr}"),
            model: "gemini-2.5-pro".into(),
            max_tokens: 2048,
            thinking_budget: Some(1024),
        };
        let (models, src) = fetch_gemini_models_with_config(&cfg).await;
        assert_eq!(src, "api");
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].id, "gemini-2.5-pro");

        let turn = run_gemini_step_with_config(&sample_ctx(), &cfg).await.unwrap();
        assert!(matches!(
            turn.action,
            Some(DesktopAction::Finish { ref summary, success: Some(true) }) if summary == "Done"
        ));

        server.abort();
    }
}
