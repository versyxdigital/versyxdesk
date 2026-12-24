use crate::agent::providers::{anthropic, gemini, harness, ollama, openai_compat, openai_sub};
use crate::store::config::CONFIG_STORE;
use crate::types::ProviderId;
use axum::extract::{Path, Query};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};

pub fn router() -> Router<()> {
    Router::new()
        .route("/api/providers", get(get_providers))
        .route("/api/providers/config", get(get_providers))
        .route("/api/providers/agent-defaults", put(update_agent_defaults))
        .route("/api/providers/{provider}", put(update_provider))
        .route("/api/providers/{provider}/test", post(test_provider_route))
        .route("/api/providers/anthropic/models", get(anthropic_models))
        .route("/api/providers/openai-sub/models", get(openai_sub_models))
        .route("/api/providers/gemini/models", get(gemini_models))
        .route(
            "/api/providers/openai-compat/models",
            get(openai_compat_models),
        )
        .route(
            "/api/providers/local-harness/antigravity/models",
            get(antigravity_models),
        )
        .route(
            "/api/providers/openai-sub/oauth/status",
            get(openai_oauth_status),
        )
        .route(
            "/api/providers/openai-sub/oauth/start",
            post(openai_oauth_start),
        )
        .route(
            "/api/providers/openai-sub/oauth/cancel",
            post(openai_oauth_cancel),
        )
        .route(
            "/api/providers/openai-sub/oauth/disconnect",
            post(openai_oauth_disconnect),
        )
        .route(
            "/api/providers/openai-sub/oauth/import-codex",
            post(openai_import_codex),
        )
        .route(
            "/api/providers/openai-sub/oauth/device/start",
            post(openai_device_start),
        )
        .route(
            "/api/providers/openai-sub/oauth/device/poll",
            post(openai_device_poll),
        )
        .route("/api/providers/local-harness/scan", get(harness_scan))
        .route("/api/providers/ollama/models", get(ollama_models))
        .route("/api/providers/ollama/pull", post(ollama_pull))
}

async fn get_providers() -> impl IntoResponse {
    Json(CONFIG_STORE.get_sanitized_config())
}

async fn update_agent_defaults(Json(patch): Json<Value>) -> impl IntoResponse {
    let agent = CONFIG_STORE.update_agent_defaults(patch);
    Json(json!({ "agent": agent, "config": CONFIG_STORE.get_sanitized_config() }))
}

async fn update_provider(
    Path(provider): Path<String>,
    Json(patch): Json<Value>,
) -> impl IntoResponse {
    let parsed = match provider.as_str() {
        "anthropic" => ProviderId::Anthropic,
        "openai-sub" => ProviderId::OpenAISub,
        "gemini" => ProviderId::Gemini,
        "openai-compat" => ProviderId::OpenAICompat,
        "local-harness" => ProviderId::LocalHarness,
        "ollama" => ProviderId::Ollama,
        other => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": format!("Unknown provider: {other}") })),
            );
        }
    };

    match CONFIG_STORE.update_provider_config(parsed, patch) {
        Ok(()) => (StatusCode::OK, Json(json!(CONFIG_STORE.get_sanitized_config()))),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))),
    }
}

async fn test_provider_route(Path(provider): Path<String>) -> impl IntoResponse {
    let parsed = match provider.as_str() {
        "anthropic" => ProviderId::Anthropic,
        "openai-sub" => ProviderId::OpenAISub,
        "gemini" => ProviderId::Gemini,
        "openai-compat" => ProviderId::OpenAICompat,
        "local-harness" => ProviderId::LocalHarness,
        "ollama" => ProviderId::Ollama,
        other => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "ok": false, "message": format!("Unknown provider: {other}") })),
            );
        }
    };
    match crate::agent::providers::test_provider(parsed).await {
        Ok(msg) => (StatusCode::OK, Json(json!({ "ok": true, "message": msg }))),
        Err(err) => (StatusCode::OK, Json(json!({ "ok": false, "message": err }))),
    }
}

async fn anthropic_models() -> impl IntoResponse {
    let (models, source) = anthropic::fetch_anthropic_models().await;
    Json(json!({ "models": models, "source": source }))
}

async fn openai_sub_models() -> impl IntoResponse {
    let (models, source) = openai_sub::fetch_openai_sub_models().await;
    Json(json!({ "models": models, "source": source }))
}

async fn gemini_models() -> impl IntoResponse {
    let (models, source) = gemini::fetch_gemini_models().await;
    Json(json!({ "models": models, "source": source }))
}

async fn openai_compat_models() -> impl IntoResponse {
    let res = openai_compat::fetch_openai_compat_models().await;
    Json(json!({
        "models": res.models,
        "source": res.source,
        "error": res.error,
        "presets": openai_compat::OPENAI_COMPAT_PRESETS,
    }))
}

async fn antigravity_models() -> impl IntoResponse {
    let bin = CONFIG_STORE.get_config().providers.local_harness.binary_path;
    match harness::list_antigravity_models((!bin.trim().is_empty()).then_some(bin.as_str())).await {
        Ok(models) => (
            StatusCode::OK,
            Json(json!({ "ok": true, "models": models })),
        ),
        Err(err) => (
            StatusCode::OK,
            Json(json!({ "ok": false, "models": [], "error": err })),
        ),
    }
}

async fn openai_oauth_status() -> impl IntoResponse {
    Json(openai_sub::get_openai_oauth_flow_status())
}

async fn openai_oauth_start() -> impl IntoResponse {
    match openai_sub::start_openai_oauth_browser_flow().await {
        Ok(status) => (StatusCode::OK, Json(json!(status))),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))),
    }
}

async fn openai_oauth_cancel() -> impl IntoResponse {
    Json(openai_sub::cancel_openai_oauth_browser_flow())
}

async fn openai_oauth_disconnect() -> impl IntoResponse {
    CONFIG_STORE.set_openai_oauth_tokens(None);
    Json(json!({ "ok": true, "config": CONFIG_STORE.get_sanitized_config() }))
}

async fn openai_import_codex() -> impl IntoResponse {
    match openai_sub::import_codex_cli_auth() {
        Ok(tokens) => (
            StatusCode::OK,
            Json(json!({
                "ok": true,
                "email": tokens.email,
                "planType": tokens.plan_type,
                "config": CONFIG_STORE.get_sanitized_config(),
            })),
        ),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))),
    }
}

async fn openai_device_start() -> impl IntoResponse {
    match openai_sub::start_openai_device_auth().await {
        Ok(resp) => (StatusCode::OK, Json(json!(resp))),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DevicePollBody {
    device_auth_id: String,
    user_code: String,
}

async fn openai_device_poll(Json(body): Json<DevicePollBody>) -> impl IntoResponse {
    match openai_sub::poll_openai_device_auth(&body.device_auth_id, &body.user_code).await {
        Ok(res) => (
            StatusCode::OK,
            Json(json!({
                "poll": res,
                "config": CONFIG_STORE.get_sanitized_config(),
            })),
        ),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))),
    }
}

async fn harness_scan() -> impl IntoResponse {
    let harnesses = harness::scan_local_harnesses().await;
    Json(json!({
        "harnesses": harnesses,
        "timeoutPresets": harness::HARNESS_TIMEOUT_PRESETS,
    }))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OllamaQuery {
    base_url: Option<String>,
}

async fn ollama_models(Query(q): Query<OllamaQuery>) -> impl IntoResponse {
    Json(ollama::fetch_ollama_models(q.base_url.as_deref()).await)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OllamaPullBody {
    model: String,
    base_url: Option<String>,
}

async fn ollama_pull(Json(body): Json<OllamaPullBody>) -> impl IntoResponse {
    match ollama::pull_ollama_model(&body.model, body.base_url.as_deref()).await {
        Ok(result) => (StatusCode::OK, Json(json!({ "ok": true, "result": result }))),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))),
    }
}
