use crate::agent::providers::anthropic::DiscoveredModel;
use crate::agent::tools::{
    ProviderTurnResult, StepTurnContext, build_desktop_system_prompt,
    build_json_fallback_suffix_for, build_turn_user_text, parse_json_action_from_text,
    to_openai_chat_tools_for, tool_call_to_desktop_action,
};
use crate::agent::validate_outbound_provider_url;
use crate::store::config::CONFIG_STORE;
use crate::types::{OpenAICompatAuthStyle, OpenAICompatProviderConfig};
use serde::Serialize;
use serde_json::{Value, json};
use std::time::Duration;

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenAICompatPresetInfo {
    pub id: &'static str,
    pub label: &'static str,
    pub default_base_url: &'static str,
    pub default_model: &'static str,
    pub default_auth_style: OpenAICompatAuthStyle,
    pub default_api_version: Option<&'static str>,
    pub default_supports_tools: bool,
}

pub const OPENAI_COMPAT_PRESETS: &[OpenAICompatPresetInfo] = &[
    OpenAICompatPresetInfo {
        id: "openrouter",
        label: "OpenRouter",
        default_base_url: "https://openrouter.ai/api/v1",
        default_model: "google/gemini-2.5-flash",
        default_auth_style: OpenAICompatAuthStyle::Bearer,
        default_api_version: None,
        default_supports_tools: true,
    },
    OpenAICompatPresetInfo {
        id: "lmstudio",
        label: "LM Studio",
        default_base_url: "http://127.0.0.1:1234/v1",
        default_model: "",
        default_auth_style: OpenAICompatAuthStyle::None,
        default_api_version: None,
        default_supports_tools: true,
    },
    OpenAICompatPresetInfo {
        id: "vllm",
        label: "vLLM",
        default_base_url: "http://127.0.0.1:8000/v1",
        default_model: "",
        default_auth_style: OpenAICompatAuthStyle::Bearer,
        default_api_version: None,
        default_supports_tools: true,
    },
    OpenAICompatPresetInfo {
        id: "azure",
        label: "Azure OpenAI",
        default_base_url: "https://YOUR-RESOURCE.openai.azure.com/openai/deployments/YOUR-DEPLOYMENT",
        default_model: "",
        default_auth_style: OpenAICompatAuthStyle::ApiKeyHeader,
        default_api_version: Some("2024-10-21"),
        default_supports_tools: true,
    },
    OpenAICompatPresetInfo {
        id: "litellm",
        label: "LiteLLM",
        default_base_url: "http://127.0.0.1:4000/v1",
        default_model: "",
        default_auth_style: OpenAICompatAuthStyle::Bearer,
        default_api_version: None,
        default_supports_tools: true,
    },
    OpenAICompatPresetInfo {
        id: "custom",
        label: "Custom",
        default_base_url: "",
        default_model: "",
        default_auth_style: OpenAICompatAuthStyle::Bearer,
        default_api_version: None,
        default_supports_tools: true,
    },
];

pub fn find_openai_compat_preset(id: &str) -> Option<&'static OpenAICompatPresetInfo> {
    let lower = id.trim().to_ascii_lowercase();
    OPENAI_COMPAT_PRESETS.iter().find(|p| p.id == lower)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenAICompatDiscoveryResult {
    pub models: Vec<DiscoveredModel>,
    pub source: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

fn is_loopback_url(url: &url::Url) -> bool {
    match url.host_str().map(|h| h.trim_start_matches('[').trim_end_matches(']')) {
        Some("localhost") => true,
        Some(h) => h
            .parse::<std::net::IpAddr>()
            .map(|ip| ip.is_loopback())
            .unwrap_or(false),
        None => false,
    }
}

/// Validates an OpenAI-Compatible base URL against SSRF and rejects arbitrary query parameters
/// (only an optional `api-version` query parameter is permitted so secrets like `?api_key=...`
/// are never persisted in plaintext inside `config.json`).
pub fn validate_openai_compat_base_url(base_url: &str) -> Result<String, String> {
    let validated = validate_outbound_provider_url(base_url)?;
    let parsed =
        url::Url::parse(&validated).map_err(|e| format!("Invalid OpenAI-Compatible URL: {e}"))?;
    for (k, v) in parsed.query_pairs() {
        if k != "api-version" {
            return Err(format!(
                "OpenAI-Compatible base URL must not contain query parameter \"{k}\" (put API keys in the API Key field instead)."
            ));
        }
        if v.is_empty()
            || v.len() > 64
            || !v
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_'))
        {
            return Err(format!("Invalid api-version \"{v}\"."));
        }
    }
    Ok(validated)
}

/// Validates the OpenAI-Compatible base URL against SSRF and builds the full endpoint URL
/// (deduplicating trailing path segments, resolving Azure OpenAI `/openai/models` correctly,
/// and safely encoding optional Azure `api-version`).
pub fn build_openai_compat_url(
    base_url: &str,
    suffix: &str,
    api_version: Option<&str>,
) -> Result<url::Url, String> {
    let validated = validate_openai_compat_base_url(base_url)?;
    let mut parsed =
        url::Url::parse(&validated).map_err(|e| format!("Invalid OpenAI-Compatible URL: {e}"))?;

    let clean_suffix = suffix.trim_start_matches('/');
    let cur_path = parsed.path().trim_end_matches('/');
    let target_suffix = format!("/{clean_suffix}");
    let new_path = if clean_suffix == "models"
        && let Some(idx) = cur_path.find("/openai/deployments/")
    {
        // Azure OpenAI serves model listing at `/openai/models?api-version=...`, not under `/deployments/{id}/models`.
        format!("{}/openai/models", &cur_path[..idx])
    } else if cur_path.ends_with(&target_suffix) {
        cur_path.to_string()
    } else if clean_suffix == "models" && cur_path.ends_with("/chat/completions") {
        format!(
            "{}/models",
            cur_path.trim_end_matches("/chat/completions")
        )
    } else if cur_path.is_empty() || cur_path == "/" {
        target_suffix
    } else {
        format!("{cur_path}{target_suffix}")
    };
    parsed.set_path(&new_path);

    if let Some(ver) = api_version.map(str::trim).filter(|v| !v.is_empty()) {
        if ver.len() > 64
            || !ver
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_'))
        {
            return Err(format!("Invalid api-version \"{ver}\"."));
        }
        let has_api_ver = parsed.query_pairs().any(|(k, _)| k == "api-version");
        if !has_api_ver {
            parsed.query_pairs_mut().append_pair("api-version", ver);
        }
    }
    Ok(parsed)
}

fn apply_auth_headers(
    mut req: reqwest::RequestBuilder,
    cfg: &OpenAICompatProviderConfig,
) -> reqwest::RequestBuilder {
    let key = cfg.api_key.trim();
    match cfg.auth_style {
        OpenAICompatAuthStyle::Bearer => {
            if !key.is_empty() {
                req = req.header("authorization", format!("Bearer {key}"));
            }
        }
        OpenAICompatAuthStyle::ApiKeyHeader => {
            if !key.is_empty() {
                req = req.header("api-key", key);
            }
        }
        OpenAICompatAuthStyle::None => {}
    }
    if cfg.preset.eq_ignore_ascii_case("openrouter") {
        req = req.header("x-title", "VersyxDesk");
    }
    req
}

pub fn parse_openai_compat_models_response(body: &Value) -> Vec<DiscoveredModel> {
    let arr = body
        .get("data")
        .and_then(|v| v.as_array())
        .or_else(|| body.as_array());

    let Some(items) = arr else {
        return Vec::new();
    };
    let mut out: Vec<DiscoveredModel> = items
        .iter()
        .filter_map(|m| {
            let id = m.get("id").and_then(|v| v.as_str())?.trim();
            if id.is_empty() {
                return None;
            }
            let display = m
                .get("name")
                .or_else(|| m.get("display_name"))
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
        .collect();
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out.dedup_by(|a, b| a.id == b.id);
    out
}

pub async fn fetch_openai_compat_models() -> OpenAICompatDiscoveryResult {
    let cfg = CONFIG_STORE.get_config().providers.openai_compat;
    fetch_openai_compat_models_with_config(&cfg).await
}

pub async fn fetch_openai_compat_models_with_config(
    cfg: &OpenAICompatProviderConfig,
) -> OpenAICompatDiscoveryResult {
    let url = match build_openai_compat_url(&cfg.base_url, "models", cfg.api_version.as_deref()) {
        Ok(u) => u,
        Err(err) => {
            return OpenAICompatDiscoveryResult {
                models: Vec::new(),
                source: "error",
                error: Some(err),
            };
        }
    };

    let req = apply_auth_headers(
        crate::agent::SHARED_HTTP
            .get(url)
            .timeout(Duration::from_secs(12)),
        cfg,
    );
    let resp = match req.send().await {
        Ok(r) => r,
        Err(e) => {
            return OpenAICompatDiscoveryResult {
                models: Vec::new(),
                source: "error",
                error: Some(format!("Could not reach /models: {e}")),
            };
        }
    };

    let status = resp.status();
    let text_body = match resp.text().await {
        Ok(t) => t,
        Err(e) => {
            return OpenAICompatDiscoveryResult {
                models: Vec::new(),
                source: "error",
                error: Some(format!("Failed reading /models response: {e}")),
            };
        }
    };
    if !status.is_success() {
        let msg = extract_openai_error_message(&text_body);
        return OpenAICompatDiscoveryResult {
            models: Vec::new(),
            source: "error",
            error: Some(format!("Endpoint returned HTTP {}: {msg}", status.as_u16())),
        };
    }
    let body: Value = match serde_json::from_str(&text_body) {
        Ok(v) => v,
        Err(e) => {
            return OpenAICompatDiscoveryResult {
                models: Vec::new(),
                source: "error",
                error: Some(format!("Invalid /models JSON: {e}")),
            };
        }
    };
    let models = parse_openai_compat_models_response(&body);
    OpenAICompatDiscoveryResult {
        source: if models.is_empty() { "empty" } else { "api" },
        models,
        error: None,
    }
}

fn extract_openai_error_message(text_body: &str) -> String {
    serde_json::from_str::<Value>(text_body)
        .ok()
        .and_then(|v| {
            v.get("error")
                .and_then(|e| {
                    e.get("message")
                        .and_then(|m| m.as_str())
                        .or_else(|| e.as_str())
                })
                .or_else(|| v.get("message").and_then(|m| m.as_str()))
                .map(String::from)
        })
        .unwrap_or_else(|| text_body.chars().take(400).collect())
}

fn looks_like_tools_unsupported(status: reqwest::StatusCode, body: &str) -> bool {
    if !matches!(status.as_u16(), 400 | 404 | 422) {
        return false;
    }
    let lower = body.to_ascii_lowercase();
    (lower.contains("tool") || lower.contains("function"))
        && (lower.contains("not support")
            || lower.contains("unsupported")
            || lower.contains("not allowed")
            || lower.contains("unrecognized")
            || lower.contains("invalid")
            || lower.contains("no endpoints found"))
}

pub fn build_openai_compat_chat_payload(
    ctx: &StepTurnContext,
    cfg: &OpenAICompatProviderConfig,
    use_tools: bool,
) -> Value {
    let mut system_prompt = build_desktop_system_prompt(
        ctx.desktop_width,
        ctx.desktop_height,
        ctx.grid_overlay_enabled,
        ctx.ask_only,
    );
    if !use_tools {
        system_prompt.push_str("\n\n");
        system_prompt.push_str(&build_json_fallback_suffix_for(ctx.ui_automation_enabled));
    }
    let user_text = build_turn_user_text(ctx);

    let mut payload = json!({
        "messages": [
            {
                "role": "system",
                "content": system_prompt,
            },
            {
                "role": "user",
                "content": [
                    {
                        "type": "text",
                        "text": user_text,
                    },
                    {
                        "type": "image_url",
                        "image_url": {
                            "url": format!("data:image/png;base64,{}", ctx.screenshot_base64),
                        }
                    }
                ]
            }
        ],
        "max_tokens": cfg.max_tokens.clamp(128, 32_768),
    });

    if !cfg.model.trim().is_empty() {
        payload["model"] = json!(cfg.model.trim());
    }
    if use_tools {
        payload["tools"] = json!(to_openai_chat_tools_for(ctx.ui_automation_enabled));
        payload["tool_choice"] = json!("auto");
    }
    payload
}

pub fn parse_openai_compat_chat_response(
    data: &Value,
    desktop_width: u32,
    desktop_height: u32,
    fallback_model: &str,
) -> Result<ProviderTurnResult, String> {
    let choice = data
        .get("choices")
        .and_then(|c| c.as_array())
        .and_then(|arr| arr.first())
        .ok_or_else(|| "OpenAI-Compatible endpoint returned no choices[0].message.".to_string())?;
    let message = choice
        .get("message")
        .ok_or_else(|| "OpenAI-Compatible endpoint returned no choices[0].message.".to_string())?;

    let mut thought_parts = Vec::new();
    for k in ["reasoning_content", "reasoning"] {
        if let Some(r) = message.get(k).and_then(|v| v.as_str())
            && !r.trim().is_empty()
        {
            thought_parts.push(r.trim().to_string());
        }
    }

    let mut text_parts = Vec::new();
    match message.get("content") {
        Some(Value::String(s)) if !s.trim().is_empty() => {
            text_parts.push(s.trim().to_string());
        }
        Some(Value::Array(arr)) => {
            for item in arr {
                if let Some(t) = item.get("text").and_then(|v| v.as_str())
                    && !t.trim().is_empty()
                {
                    text_parts.push(t.trim().to_string());
                }
            }
        }
        _ => {}
    }

    let mut action = None;
    if let Some(tool_calls) = message.get("tool_calls").and_then(|v| v.as_array()) {
        for tc in tool_calls {
            let Some(func) = tc.get("function") else {
                continue;
            };
            let name = func.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let args_val = match func.get("arguments") {
                Some(Value::String(s)) => serde_json::from_str::<Value>(s).unwrap_or_else(|_| json!({})),
                Some(other) => other.clone(),
                None => json!({}),
            };
            if let Some(act) =
                tool_call_to_desktop_action(name, &args_val, desktop_width, desktop_height)
            {
                action = Some(act);
                break;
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
        && let Some(finish_reason) = choice.get("finish_reason").and_then(|v| v.as_str())
    {
        match finish_reason {
            "content_filter" => {
                return Err("OpenAI-Compatible endpoint blocked the response (content_filter).".into());
            }
            "length" => {
                return Err("OpenAI-Compatible endpoint hit max_tokens before emitting an action or reply (increase Max Tokens).".into());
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
            .get("model")
            .and_then(|m| m.as_str())
            .map(String::from)
            .or_else(|| {
                (!fallback_model.trim().is_empty()).then(|| fallback_model.trim().to_string())
            }),
    })
}

pub async fn run_openai_compat_step(ctx: &StepTurnContext) -> Result<ProviderTurnResult, String> {
    let cfg = CONFIG_STORE.get_config().providers.openai_compat;
    run_openai_compat_step_with_config(ctx, &cfg).await
}

pub async fn run_openai_compat_step_with_config(
    ctx: &StepTurnContext,
    cfg: &OpenAICompatProviderConfig,
) -> Result<ProviderTurnResult, String> {
    let url = build_openai_compat_url(
        &cfg.base_url,
        "chat/completions",
        cfg.api_version.as_deref(),
    )?;

    if cfg.auth_style != OpenAICompatAuthStyle::None
        && cfg.api_key.trim().is_empty()
        && !is_loopback_url(&url)
    {
        return Err(
            "OpenAI-Compatible API key is required for remote endpoints (or set Auth Style to None for keyless local servers)."
                .into(),
        );
    }

    let is_azure_deployment = url.path().contains("/openai/deployments/");
    if cfg.model.trim().is_empty() && !is_azure_deployment {
        return Err(
            "OpenAI-Compatible model ID is empty. Open Providers -> OpenAI-Compatible to pick or type a model."
                .into(),
        );
    }

    let send_once = |use_tools: bool| {
        let payload = build_openai_compat_chat_payload(ctx, cfg, use_tools);
        let req = apply_auth_headers(
            crate::agent::SHARED_HTTP
                .post(url.clone())
                .timeout(Duration::from_secs(90))
                .header("content-type", "application/json")
                .json(&payload),
            cfg,
        );
        async move {
            let resp = req
                .send()
                .await
                .map_err(|e| format!("OpenAI-Compatible request failed: {e}"))?;
            let status = resp.status();
            let text_body = resp
                .text()
                .await
                .map_err(|e| format!("Failed reading OpenAI-Compatible response: {e}"))?;
            Ok::<_, String>((status, text_body))
        }
    };

    let (mut status, mut text_body) = send_once(cfg.supports_tools).await?;

    // Automatic JSON-block fallback if server rejects `tools` parameter
    if cfg.supports_tools && looks_like_tools_unsupported(status, &text_body) {
        let retry = send_once(false).await?;
        status = retry.0;
        text_body = retry.1;
    }

    if !status.is_success() {
        let msg = extract_openai_error_message(&text_body);
        return Err(format!(
            "OpenAI-Compatible API error ({}): {msg}",
            status.as_u16()
        ));
    }

    let data: Value = serde_json::from_str(&text_body)
        .map_err(|e| format!("Invalid OpenAI-Compatible JSON response: {e}"))?;

    parse_openai_compat_chat_response(&data, ctx.desktop_width, ctx.desktop_height, &cfg.model)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::DesktopAction;

    fn sample_ctx() -> StepTurnContext {
        StepTurnContext {
            goal: "Open Run dialog".into(),
            desktop_width: 1280,
            desktop_height: 720,
            grid_overlay_enabled: true,
            ui_automation_enabled: true,
            step_number: 1,
            max_steps: 10,
            screenshot_base64: "iVBORw0KGgo=".into(),
            ui_context: None,
            history: vec![],
            ask_only: false,
        }
    }

    #[test]
    fn builds_urls_safely_and_blocks_ssrf() {
        // Loopback local servers (LM Studio / vLLM / LiteLLM) are allowed
        let local = build_openai_compat_url("http://127.0.0.1:1234/v1", "chat/completions", None)
            .unwrap();
        assert_eq!(local.as_str(), "http://127.0.0.1:1234/v1/chat/completions");

        // Deduplicates if user pasted full /chat/completions URL
        let dedup = build_openai_compat_url(
            "http://127.0.0.1:1234/v1/chat/completions",
            "chat/completions",
            None,
        )
        .unwrap();
        assert_eq!(dedup.as_str(), "http://127.0.0.1:1234/v1/chat/completions");

        // Azure OpenAI deployment chat/completions + top-level /openai/models
        let azure = build_openai_compat_url(
            "https://demo.openai.azure.com/openai/deployments/gpt4o",
            "chat/completions",
            Some("2024-10-21"),
        )
        .unwrap();
        assert_eq!(
            azure.as_str(),
            "https://demo.openai.azure.com/openai/deployments/gpt4o/chat/completions?api-version=2024-10-21"
        );
        let azure_models = build_openai_compat_url(
            "https://demo.openai.azure.com/openai/deployments/gpt4o",
            "models",
            Some("2024-10-21"),
        )
        .unwrap();
        assert_eq!(
            azure_models.as_str(),
            "https://demo.openai.azure.com/openai/models?api-version=2024-10-21"
        );

        // SSRF link-local / cloud metadata / embedded creds / query-param API keys blocked
        assert!(build_openai_compat_url("http://169.254.169.254/v1", "models", None).is_err());
        assert!(build_openai_compat_url("http://metadata.google.internal/v1", "models", None).is_err());
        assert!(build_openai_compat_url("http://metadata.google.internal./v1", "models", None).is_err());
        assert!(build_openai_compat_url("http://[fd00:ec2::254]/v1", "models", None).is_err());
        assert!(build_openai_compat_url("https://user:pass@openrouter.ai/api/v1", "models", None).is_err());
        assert!(build_openai_compat_url("https://openrouter.ai/api/v1?api_key=leak", "models", None).is_err());
        assert!(build_openai_compat_url("http://127.0.0.1:1234/v1", "models", Some("bad&ver=1")).is_err());

        // OpenRouter HTTP 404 tool-unsupported message triggers fallback
        assert!(looks_like_tools_unsupported(
            reqwest::StatusCode::NOT_FOUND,
            r#"{"error":{"message":"No endpoints found that support tool use."}}"#
        ));
    }

    #[test]
    fn parses_tool_calls_reasoning_and_json_fallback() {
        let resp = json!({
            "model": "qwen/qwen2.5-vl-72b",
            "choices": [{
                "message": {
                    "reasoning_content": "Press Win+R to open Run.",
                    "content": "",
                    "tool_calls": [{
                        "id": "call_1",
                        "type": "function",
                        "function": {
                            "name": "hotkey",
                            "arguments": "{\"keys\":[\"win\",\"r\"]}"
                        }
                    }]
                }
            }]
        });
        let turn = parse_openai_compat_chat_response(&resp, 1280, 720, "fallback").unwrap();
        assert_eq!(turn.thought.as_deref(), Some("Press Win+R to open Run."));
        assert_eq!(turn.raw_model.as_deref(), Some("qwen/qwen2.5-vl-72b"));
        assert!(matches!(
            turn.action,
            Some(DesktopAction::Hotkey { ref keys }) if keys == &vec!["win".to_string(), "r".to_string()]
        ));

        let json_fallback = json!({
            "choices": [{
                "message": {
                    "content": "```json\n{\"thought\":\"Done\",\"tool\":\"finish\",\"args\":{\"summary\":\"Completed\",\"success\":true}}\n```"
                }
            }]
        });
        let fb = parse_openai_compat_chat_response(&json_fallback, 1280, 720, "local-vl").unwrap();
        assert!(matches!(
            fb.action,
            Some(DesktopAction::Finish { ref summary, success: Some(true) }) if summary == "Completed"
        ));

        let filtered = json!({
            "choices": [{
                "finish_reason": "content_filter",
                "message": { "content": "" }
            }]
        });
        assert!(parse_openai_compat_chat_response(&filtered, 1280, 720, "local-vl").is_err());
    }

    #[tokio::test]
    async fn mock_http_azure_auth_and_tools_unsupported_fallback() {
        use axum::extract::Query;
        use axum::http::{HeaderMap, StatusCode};
        use axum::routing::{get, post};
        use axum::{Json, Router};
        use std::collections::HashMap;
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let calls = Arc::new(AtomicUsize::new(0));
        let calls_clone = calls.clone();

        let app = Router::new()
            .route(
                "/openai/models",
                get(|headers: HeaderMap, Query(q): Query<HashMap<String, String>>| async move {
                    assert_eq!(
                        headers.get("api-key").and_then(|v| v.to_str().ok()),
                        Some("azure-demo-key")
                    );
                    assert_eq!(q.get("api-version").map(String::as_str), Some("2024-10-21"));
                    Json(json!({ "data": [{ "id": "gpt-4o" }] }))
                }),
            )
            .route(
                "/openai/deployments/gpt4o/chat/completions",
                post(move |headers: HeaderMap, Query(q): Query<HashMap<String, String>>, body: String| {
                    let calls = calls_clone.clone();
                    async move {
                        assert_eq!(
                            headers.get("api-key").and_then(|v| v.to_str().ok()),
                            Some("azure-demo-key")
                        );
                        assert_eq!(q.get("api-version").map(String::as_str), Some("2024-10-21"));
                        let req: Value = serde_json::from_str(&body).unwrap();
                        let n = calls.fetch_add(1, Ordering::SeqCst);
                        if n == 0 {
                            assert!(req.get("tools").is_some());
                            return (
                                StatusCode::BAD_REQUEST,
                                Json(json!({ "error": { "message": "Tools are not supported by this model" } })),
                            );
                        }
                        assert!(req.get("tools").is_none());
                        (
                            StatusCode::OK,
                            Json(json!({
                                "model": "gpt-4o",
                                "choices": [{
                                    "message": {
                                        "content": "```json\n{\"thought\":\"Fallback works\",\"tool\":\"finish\",\"args\":{\"summary\":\"Azure OK\",\"success\":true}}\n```"
                                    }
                                }]
                            })),
                        )
                    }
                }),
            );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let cfg = OpenAICompatProviderConfig {
            preset: "azure".into(),
            api_key: "azure-demo-key".into(),
            auth_style: OpenAICompatAuthStyle::ApiKeyHeader,
            base_url: format!("http://{addr}/openai/deployments/gpt4o"),
            model: "gpt-4o".into(),
            api_version: Some("2024-10-21".into()),
            max_tokens: 1024,
            supports_tools: true,
        };

        let disc = fetch_openai_compat_models_with_config(&cfg).await;
        assert_eq!(disc.source, "api");
        assert_eq!(disc.models.len(), 1);
        assert_eq!(disc.models[0].id, "gpt-4o");

        let turn = run_openai_compat_step_with_config(&sample_ctx(), &cfg)
            .await
            .unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert!(matches!(
            turn.action,
            Some(DesktopAction::Finish { ref summary, success: Some(true) }) if summary == "Azure OK"
        ));

        server.abort();
    }
}
