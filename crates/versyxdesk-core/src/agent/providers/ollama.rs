use crate::agent::tools::{
    ProviderTurnResult, StepTurnContext, build_desktop_system_prompt,
    build_json_fallback_suffix_for, build_turn_user_text, parse_json_action_from_text,
    to_ollama_tools_for, tool_call_to_desktop_action,
};
use crate::store::config::{CONFIG_STORE, normalize_ollama_base_url};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OllamaCapabilities {
    pub vision: bool,
    pub tools: bool,
    pub thinking: bool,
    pub family: Option<String>,
    pub parameter_size: Option<String>,
    pub raw_capabilities: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OllamaModelInfo {
    pub name: String,
    pub size_bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parameter_size: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quantization: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub family: Option<String>,
    pub capabilities: OllamaCapabilities,
}

static CAP_CACHE: LazyLock<Mutex<HashMap<String, OllamaCapabilities>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub async fn probe_ollama_capabilities(
    base_url: &str,
    model_name: &str,
    family_hint: Option<&str>,
    param_hint: Option<&str>,
) -> OllamaCapabilities {
    let norm_base = normalize_ollama_base_url(Some(base_url));
    let key = format!("{norm_base}|{model_name}");
    if let Some(cached) = CAP_CACHE.lock().unwrap().get(&key).cloned() {
        return cached;
    }

    let mut caps = OllamaCapabilities {
        vision: false,
        tools: false,
        thinking: false,
        family: family_hint.map(String::from),
        parameter_size: param_hint.map(String::from),
        raw_capabilities: vec![],
    };

    let mut probe_succeeded = false;
    if let Ok(resp) = crate::agent::SHARED_HTTP
        .post(format!("{norm_base}/api/show"))
        .timeout(Duration::from_secs(6))
        .json(&json!({ "model": model_name }))
        .send()
        .await
        && resp.status().is_success()
        && let Ok(data) = resp.json::<Value>().await
    {
        probe_succeeded = true;
        if let Some(raw) = data.get("capabilities").and_then(|v| v.as_array()) {
            for c in raw {
                if let Some(s) = c.as_str() {
                    caps.raw_capabilities.push(s.to_string());
                    match s.to_lowercase().as_str() {
                        "vision" => caps.vision = true,
                        "tools" => caps.tools = true,
                        "thinking" => caps.thinking = true,
                        _ => {}
                    }
                }
            }
        }
        if let Some(details) = data.get("details") {
            if caps.family.is_none() {
                caps.family = details
                    .get("family")
                    .and_then(|v| v.as_str())
                    .map(String::from);
            }
            if caps.parameter_size.is_none() {
                caps.parameter_size = details
                    .get("parameter_size")
                    .and_then(|v| v.as_str())
                    .map(String::from);
            }
        }
        if let Some(info) = data.get("model_info").and_then(|v| v.as_object())
            && info
                .keys()
                .any(|k| k.contains("vision") || k.contains("projector"))
        {
            caps.vision = true;
        }
    }

    let lower = model_name.to_lowercase();
    if lower.contains("vl")
        || lower.contains("vision")
        || lower.contains("llava")
        || lower.contains("minicpm-v")
        || lower.contains("moondream")
        || lower.contains("gemma3")
    {
        caps.vision = true;
    }
    if lower.contains("qwen3")
        || lower.contains("r1")
        || lower.contains("thinking")
        || lower.contains("gpt-oss")
    {
        caps.thinking = true;
    }
    if lower.contains("qwen2.5") || lower.contains("qwen3") || lower.contains("llama3") {
        caps.tools = true;
    }

    if probe_succeeded {
        CAP_CACHE.lock().unwrap().insert(key, caps.clone());
    }
    caps
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OllamaDiscoveryResult {
    pub reachable: bool,
    pub base_url: String,
    pub models: Vec<OllamaModelInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

pub async fn fetch_ollama_models(base_url_override: Option<&str>) -> OllamaDiscoveryResult {
    let cfg = CONFIG_STORE.get_config().providers.ollama;
    let normalized = normalize_ollama_base_url(Some(base_url_override.unwrap_or(&cfg.base_url)));
    let base_url = match crate::agent::validate_outbound_provider_url(&normalized) {
        Ok(u) => u,
        Err(err) => {
            return OllamaDiscoveryResult {
                reachable: false,
                base_url: normalized,
                models: vec![],
                error: Some(err),
            };
        }
    };

    let resp = match crate::agent::SHARED_HTTP
        .get(format!("{base_url}/api/tags"))
        .timeout(Duration::from_secs(6))
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => {
            return OllamaDiscoveryResult {
                reachable: false,
                base_url,
                models: vec![],
                error: Some(e.to_string()),
            };
        }
    };

    if !resp.status().is_success() {
        return OllamaDiscoveryResult {
            reachable: false,
            base_url,
            models: vec![],
            error: Some(format!("HTTP {}", resp.status().as_u16())),
        };
    }

    let Ok(val) = resp.json::<Value>().await else {
        return OllamaDiscoveryResult {
            reachable: false,
            base_url,
            models: vec![],
            error: Some("Invalid /api/tags JSON".into()),
        };
    };

    let raw_models = val
        .get("models")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    let probe_futs = raw_models.into_iter().filter_map(|item| {
        let name = item
            .get("name")
            .or_else(|| item.get("model"))
            .and_then(|v| v.as_str())?
            .to_string();
        let size_bytes = item.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
        let details = item.get("details");
        let family = details
            .and_then(|d| d.get("family"))
            .and_then(|v| v.as_str())
            .map(String::from);
        let param_size = details
            .and_then(|d| d.get("parameter_size"))
            .and_then(|v| v.as_str())
            .map(String::from);
        let quant = details
            .and_then(|d| d.get("quantization_level"))
            .and_then(|v| v.as_str())
            .map(String::from);
        let base_ref = base_url.clone();

        Some(async move {
            let caps = probe_ollama_capabilities(
                &base_ref,
                &name,
                family.as_deref(),
                param_size.as_deref(),
            )
            .await;
            OllamaModelInfo {
                name,
                size_bytes,
                parameter_size: caps.parameter_size.clone(),
                quantization: quant,
                family: caps.family.clone(),
                capabilities: caps,
            }
        })
    });
    let out = futures_util::future::join_all(probe_futs).await;

    OllamaDiscoveryResult {
        reachable: true,
        base_url,
        models: out,
        error: None,
    }
}

pub async fn run_ollama_step(ctx: &StepTurnContext) -> Result<ProviderTurnResult, String> {
    let cfg = CONFIG_STORE.get_config().providers.ollama;
    let base_url = normalize_ollama_base_url(Some(&cfg.base_url));
    if cfg.model.trim().is_empty() {
        return Err("No Ollama model selected. Open Providers -> Local Ollama to pick or pull a model.".into());
    }

    let caps = probe_ollama_capabilities(&base_url, &cfg.model, None, None).await;
    let base_system = build_desktop_system_prompt(
        ctx.desktop_width,
        ctx.desktop_height,
        ctx.grid_overlay_enabled,
        ctx.ask_only,
    );
    let system_prompt = if caps.tools {
        base_system
    } else {
        format!(
            "{base_system}\n\n{}",
            build_json_fallback_suffix_for(ctx.ui_automation_enabled)
        )
    };
    let user_text = build_turn_user_text(ctx);

    let mut payload = json!({
        "model": cfg.model,
        "stream": false,
        "keep_alive": cfg.keep_alive,
        "options": {
            "num_ctx": cfg.num_ctx.max(4096),
            "temperature": 0.1,
        },
        "messages": [
            { "role": "system", "content": system_prompt },
            {
                "role": "user",
                "content": user_text,
                "images": [ctx.screenshot_base64],
            }
        ]
    });

    if caps.tools {
        payload["tools"] = Value::Array(to_ollama_tools_for(ctx.ui_automation_enabled));
    }

    let client = &*crate::agent::SHARED_HTTP;
    let mut resp = client
        .post(format!("{base_url}/api/chat"))
        .timeout(Duration::from_secs(180))
        .json(&payload)
        .send()
        .await
        .map_err(|e| format!("Ollama chat failed ({base_url}): {e}"))?;

    // If model rejects native tools parameter, retry cleanly with JSON fallback prompt
    if !resp.status().is_success() && caps.tools {
        let err_txt = resp.text().await.unwrap_or_default();
        if err_txt.to_lowercase().contains("does not support tools") {
            let mut retry_payload = payload.clone();
            if let Some(obj) = retry_payload.as_object_mut() {
                obj.remove("tools");
            }
            if let Some(msgs) = retry_payload
                .get_mut("messages")
                .and_then(|m| m.as_array_mut())
                && let Some(sys) = msgs.first_mut() {
                    let prev = sys.get("content").and_then(|c| c.as_str()).unwrap_or("");
                    sys["content"] = Value::String(format!(
                        "{prev}\n\n{}",
                        build_json_fallback_suffix_for(ctx.ui_automation_enabled)
                    ));
                }
            resp = client
                .post(format!("{base_url}/api/chat"))
                .timeout(Duration::from_secs(180))
                .json(&retry_payload)
                .send()
                .await
                .map_err(|e| format!("Ollama retry failed: {e}"))?;
        } else {
            return Err(format!("Ollama error: {err_txt}"));
        }
    }

    let status = resp.status();
    let txt = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(format!(
            "Ollama error ({}): {}",
            status.as_u16(),
            txt.chars().take(400).collect::<String>()
        ));
    }

    let val: Value =
        serde_json::from_str(&txt).map_err(|e| format!("Invalid Ollama response JSON: {e}"))?;
    let msg = val.get("message").unwrap_or(&val);

    let mut thought = msg
        .get("thinking")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let content = msg
        .get("content")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let mut action = None;
    if let Some(calls) = msg.get("tool_calls").and_then(|v| v.as_array()) {
        for call in calls {
            let func = call.get("function").unwrap_or(call);
            let name = func.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let args = match func.get("arguments") {
                Some(Value::String(s)) => {
                    serde_json::from_str::<Value>(s).unwrap_or_else(|_| json!({}))
                }
                Some(other) => other.clone(),
                None => json!({}),
            };
            if let Some(act) =
                tool_call_to_desktop_action(name, &args, ctx.desktop_width, ctx.desktop_height)
            {
                action = Some(act);
                break;
            }
        }
    }

    if action.is_none()
        && let Some(ref c) = content
            && let Some((act, th)) =
                parse_json_action_from_text(c, ctx.desktop_width, ctx.desktop_height)
            {
                action = Some(act);
                if thought.is_none() {
                    thought = th;
                }
            }

    Ok(ProviderTurnResult {
        thought,
        assistant_text: content,
        action,
        raw_model: Some(cfg.model),
    })
}

pub async fn pull_ollama_model(model: &str, base_url_override: Option<&str>) -> Result<Value, String> {
    let cfg = CONFIG_STORE.get_config().providers.ollama;
    let normalized = normalize_ollama_base_url(Some(base_url_override.unwrap_or(&cfg.base_url)));
    let base_url = crate::agent::validate_outbound_provider_url(&normalized)?;
    let resp = crate::agent::SHARED_HTTP
        .post(format!("{base_url}/api/pull"))
        .timeout(Duration::from_secs(600))
        .json(&json!({ "model": model.trim(), "stream": true }))
        .send()
        .await
        .map_err(|e| format!("Failed contacting Ollama pull: {e}"))?;

    if !resp.status().is_success() {
        let txt = resp.text().await.unwrap_or_default();
        return Err(format!("Ollama pull failed: {txt}"));
    }

    let mut stream = resp.bytes_stream();
    let mut raw_buf: Vec<u8> = Vec::new();
    let mut last_status = json!({ "status": "completed" });
    let mut handle_ndjson_line = |line: &str| -> Result<(), String> {
        let trimmed = line.trim();
        if !trimmed.is_empty()
            && let Ok(v) = serde_json::from_str::<Value>(trimmed)
        {
            if let Some(err) = v.get("error").and_then(|e| e.as_str()) {
                return Err(err.to_string());
            }
            last_status = v;
        }
        Ok(())
    };
    const MAX_NDJSON_LINE_BYTES: usize = 1024 * 1024;
    while let Some(chunk_res) = stream.next().await {
        let chunk = chunk_res.map_err(|e| format!("Ollama pull stream error: {e}"))?;
        if raw_buf.len().saturating_add(chunk.len()) > MAX_NDJSON_LINE_BYTES {
            return Err("Ollama pull stream exceeded 1 MiB line buffer limit.".into());
        }
        raw_buf.extend_from_slice(&chunk);
        while let Some(pos) = raw_buf.iter().position(|&b| b == b'\n') {
            let line_bytes: Vec<u8> = raw_buf.drain(..=pos).collect();
            let line = String::from_utf8_lossy(&line_bytes[..pos]);
            handle_ndjson_line(&line)?;
        }
    }
    if !raw_buf.is_empty() {
        let line = String::from_utf8_lossy(&raw_buf);
        handle_ndjson_line(&line)?;
    }

    CAP_CACHE.lock().unwrap().clear();
    Ok(last_status)
}
