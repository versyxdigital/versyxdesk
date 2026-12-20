use crate::agent::providers::anthropic::DiscoveredModel;
use crate::agent::tools::{
    ProviderTurnResult, StepTurnContext, build_desktop_system_prompt, build_turn_user_text,
    parse_json_action_from_text, to_openai_responses_tools_for, tool_call_to_desktop_action,
};
use crate::store::config::{
    CONFIG_STORE, detect_codex_cli_auth, extract_openai_account_meta,
};
use crate::types::{OpenAIOAuthTokens, OpenAISubMode};
use axum::extract::{Query, State};
use axum::response::Html;
use axum::routing::get;
use axum::Router;
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::Utc;
use futures_util::StreamExt;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;
use tokio::sync::oneshot;

const OPENAI_CLIENT_ID: &str = "app_EMoamEEZ73f0CkXaXp7hrann";
const OPENAI_AUTH_ISSUER: &str = "https://auth.openai.com";
const OPENAI_REDIRECT_PORT: u16 = 1455;
const OPENAI_REDIRECT_URI: &str = "http://localhost:1455/auth/callback";
const CODEX_CLIENT_VERSION: &str = "0.174.0";

const SUBSCRIPTION_MODELS: &[(&str, &str)] = &[
    ("gpt-6.2-sol", "GPT-6.2 Sol"),
    ("gpt-6.2-astra", "GPT-6.2 Astra"),
    ("gpt-6.1-sol", "GPT-6.1 Sol"),
    ("gpt-6.1-terra", "GPT-6.1 Terra"),
    ("gpt-6-luna", "GPT-6 Luna"),
    ("gpt-5.4", "GPT-5.4"),
    ("gpt-5.3-codex", "GPT-5.3 Codex"),
];

const API_FALLBACK_MODELS: &[(&str, &str)] = &[
    ("gpt-6.2-sol", "GPT-6.2 Sol"),
    ("gpt-6.2-astra", "GPT-6.2 Astra"),
    ("gpt-6-luna", "GPT-6 Luna"),
    ("gpt-5.4", "GPT-5.4"),
    ("gpt-4.1", "GPT-4.1"),
    ("gpt-4o", "GPT-4o"),
    ("o4-mini", "o4-mini"),
];

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OAuthFlowStatus {
    pub state: String, // "idle" | "pending" | "success" | "error" | "cancelled"
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub authorize_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan_type: Option<String>,
}

struct OAuthFlowRuntime {
    status: OAuthFlowStatus,
    shutdown_tx: Option<oneshot::Sender<()>>,
}

static OAUTH_FLOW: LazyLock<Mutex<OAuthFlowRuntime>> = LazyLock::new(|| {
    Mutex::new(OAuthFlowRuntime {
        status: OAuthFlowStatus {
            state: "idle".into(),
            message: None,
            authorize_url: None,
            email: None,
            plan_type: None,
        },
        shutdown_tx: None,
    })
});

pub fn get_openai_oauth_flow_status() -> OAuthFlowStatus {
    OAUTH_FLOW.lock().unwrap().status.clone()
}

pub fn cancel_openai_oauth_browser_flow() -> OAuthFlowStatus {
    let mut rt = OAUTH_FLOW.lock().unwrap();
    if let Some(tx) = rt.shutdown_tx.take() {
        let _ = tx.send(());
    }
    if rt.status.state == "pending" {
        rt.status = OAuthFlowStatus {
            state: "cancelled".into(),
            message: Some("Sign-in cancelled.".into()),
            authorize_url: None,
            email: None,
            plan_type: None,
        };
    }
    rt.status.clone()
}

#[derive(Debug, Clone)]
struct PkceState {
    verifier: String,
    expected_state: String,
    shutdown_tx: std::sync::Arc<Mutex<Option<oneshot::Sender<()>>>>,
}

fn generate_pkce_pair() -> (String, String, String) {
    let mut verifier_bytes = [0u8; 32];
    let mut state_bytes = [0u8; 16];
    let mut rng = rand::rng();
    rng.fill_bytes(&mut verifier_bytes);
    rng.fill_bytes(&mut state_bytes);
    let verifier = URL_SAFE_NO_PAD.encode(verifier_bytes);
    let mut hasher = Sha256::new();
    hasher.update(verifier.as_bytes());
    let challenge = URL_SAFE_NO_PAD.encode(hasher.finalize());
    let state = hex_lower(&state_bytes);
    (verifier, challenge, state)
}

fn hex_lower(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn build_openai_oauth_authorize_url(challenge: &str, state: &str) -> String {
    let mut u = url::Url::parse(&format!("{OPENAI_AUTH_ISSUER}/oauth/authorize"))
        .expect("valid auth issuer URL");
    u.query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", OPENAI_CLIENT_ID)
        .append_pair("redirect_uri", OPENAI_REDIRECT_URI)
        .append_pair("scope", "openid profile email offline_access")
        .append_pair("code_challenge", challenge)
        .append_pair("code_challenge_method", "S256")
        .append_pair("id_token_add_organizations", "true")
        .append_pair("codex_cli_simplified_flow", "true")
        .append_pair("originator", "codex_cli_rs")
        .append_pair("state", state);
    u.to_string()
}

fn parse_token_payload(
    json_body: &Value,
    source: &str,
    fallback_refresh: Option<&str>,
) -> Result<OpenAIOAuthTokens, String> {
    let access_token = json_body
        .get("access_token")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "OAuth response missing access_token".to_string())?
        .to_string();
    let refresh_token = json_body
        .get("refresh_token")
        .and_then(|v| v.as_str())
        .map(String::from)
        .or_else(|| fallback_refresh.map(String::from));
    let id_token = json_body
        .get("id_token")
        .and_then(|v| v.as_str())
        .map(String::from);
    let meta = extract_openai_account_meta(&access_token, id_token.as_deref());
    let expires_in = json_body
        .get("expires_in")
        .and_then(|v| v.as_i64())
        .map(|secs| Utc::now().timestamp_millis() + secs * 1000);

    Ok(OpenAIOAuthTokens {
        access_token,
        refresh_token,
        id_token,
        account_id: meta.account_id,
        email: meta.email,
        plan_type: meta.plan_type,
        expires_at: meta.expires_at.or(expires_in),
        source: Some(source.to_string()),
    })
}

async fn post_oauth_form(
    params: &[(&str, &str)],
    source: &str,
    fallback_refresh: Option<&str>,
) -> Result<OpenAIOAuthTokens, String> {
    let body = {
        let mut serializer = url::form_urlencoded::Serializer::new(String::new());
        for &(k, v) in params {
            serializer.append_pair(k, v);
        }
        serializer.finish()
    };

    let resp = crate::agent::SHARED_HTTP
        .post(format!("{OPENAI_AUTH_ISSUER}/oauth/token"))
        .timeout(Duration::from_secs(20))
        .header("content-type", "application/x-www-form-urlencoded")
        .body(body)
        .send()
        .await
        .map_err(|e| format!("Token request failed: {e}"))?;

    let status = resp.status();
    let txt = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(format!("OAuth token error ({}): {txt}", status.as_u16()));
    }
    let val: Value =
        serde_json::from_str(&txt).map_err(|e| format!("Invalid token JSON: {e}"))?;
    parse_token_payload(&val, source, fallback_refresh)
}

async fn exchange_authorization_code(
    code: &str,
    code_verifier: &str,
    redirect_uri: &str,
    source: &str,
) -> Result<OpenAIOAuthTokens, String> {
    post_oauth_form(
        &[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", redirect_uri),
            ("client_id", OPENAI_CLIENT_ID),
            ("code_verifier", code_verifier),
        ],
        source,
        None,
    )
    .await
}

fn html_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

async fn oauth_callback_handler(
    State(pkce): State<std::sync::Arc<PkceState>>,
    Query(params): Query<HashMap<String, String>>,
) -> (axum::http::StatusCode, Html<String>) {
    use subtle::ConstantTimeEq;

    // Validate OAuth CSRF `state` in constant time FIRST — even on `?error=` callbacks — so an
    // untrusted local/cross-site page cannot abort an active sign-in flow or spoof error text.
    let state = params.get("state").map(String::as_str).unwrap_or("");
    let state_valid = state.len() == pkce.expected_state.len()
        && bool::from(state.as_bytes().ct_eq(pkce.expected_state.as_bytes()));
    if !state_valid {
        return (
            axum::http::StatusCode::BAD_REQUEST,
            Html("<html><body><h2>Invalid OAuth state</h2></body></html>".into()),
        );
    }

    if let Some(err) = params.get("error") {
        let desc = params.get("error_description").cloned().unwrap_or_else(|| err.clone());
        let mut rt = OAUTH_FLOW.lock().unwrap();
        rt.status = OAuthFlowStatus {
            state: "error".into(),
            message: Some(desc.clone()),
            authorize_url: None,
            email: None,
            plan_type: None,
        };
        if let Some(tx) = pkce.shutdown_tx.lock().unwrap().take() {
            let _ = tx.send(());
        }
        let safe_desc = html_escape(&desc);
        return (
            axum::http::StatusCode::OK,
            Html(format!(
                "<html><body style='background:#0b1220;color:#fca5a5;font-family:sans-serif;padding:40px'><h2>Sign-in Failed</h2><p>{safe_desc}</p></body></html>"
            )),
        );
    }

    let code = params.get("code").map(String::as_str).unwrap_or("");
    if code.is_empty() {
        let mut rt = OAUTH_FLOW.lock().unwrap();
        rt.status = OAuthFlowStatus {
            state: "error".into(),
            message: Some("Missing authorization code in OAuth callback.".into()),
            authorize_url: None,
            email: None,
            plan_type: None,
        };
        if let Some(tx) = pkce.shutdown_tx.lock().unwrap().take() {
            let _ = tx.send(());
        }
        return (
            axum::http::StatusCode::BAD_REQUEST,
            Html("<html><body><h2>Missing OAuth authorization code</h2></body></html>".into()),
        );
    }

    match exchange_authorization_code(code, &pkce.verifier, OPENAI_REDIRECT_URI, "browser-oauth").await
    {
        Ok(tokens) => {
            CONFIG_STORE.set_openai_oauth_tokens(Some(tokens.clone()));
            let mut rt = OAUTH_FLOW.lock().unwrap();
            rt.status = OAuthFlowStatus {
                state: "success".into(),
                message: Some("Signed in with ChatGPT Subscription.".into()),
                authorize_url: None,
                email: tokens.email.clone(),
                plan_type: tokens.plan_type.clone(),
            };
            if let Some(tx) = pkce.shutdown_tx.lock().unwrap().take() {
                let _ = tx.send(());
            }
            let safe_who = tokens
                .email
                .as_deref()
                .map(|e| format!(" as {}", html_escape(e)))
                .unwrap_or_default();
            (
                axum::http::StatusCode::OK,
                Html(format!(
                    "<html><body style='background:#0b1220;color:#86efac;font-family:sans-serif;padding:40px'><h2>VersyxDesk Connected</h2><p>Signed in{safe_who}. You can close this window.</p></body></html>"
                )),
            )
        }
        Err(err) => {
            let mut rt = OAUTH_FLOW.lock().unwrap();
            rt.status = OAuthFlowStatus {
                state: "error".into(),
                message: Some(err.clone()),
                authorize_url: None,
                email: None,
                plan_type: None,
            };
            if let Some(tx) = pkce.shutdown_tx.lock().unwrap().take() {
                let _ = tx.send(());
            }
            let safe_err = html_escape(&err);
            (
                axum::http::StatusCode::BAD_GATEWAY,
                Html(format!(
                    "<html><body style='background:#0b1220;color:#fca5a5;font-family:sans-serif;padding:40px'><h2>Token Exchange Failed</h2><p>{safe_err}</p></body></html>"
                )),
            )
        }
    }
}

pub async fn start_openai_oauth_browser_flow() -> Result<OAuthFlowStatus, String> {
    let _ = cancel_openai_oauth_browser_flow();
    let (verifier, challenge, expected_state) = generate_pkce_pair();
    let authorize_url = build_openai_oauth_authorize_url(&challenge, &expected_state);

    let listener = tokio::net::TcpListener::bind(("127.0.0.1", OPENAI_REDIRECT_PORT))
        .await
        .map_err(|e| {
            format!(
                "Port {OPENAI_REDIRECT_PORT} unavailable for OpenAI OAuth callback ({e}). Use Device Code or Import Codex CLI instead."
            )
        })?;

    let (tx, rx) = oneshot::channel::<()>();
    let shared_tx = std::sync::Arc::new(Mutex::new(Some(tx)));
    let pkce_state = std::sync::Arc::new(PkceState {
        verifier,
        expected_state,
        shutdown_tx: shared_tx,
    });

    let app = Router::new()
        .route("/auth/callback", get(oauth_callback_handler))
        .with_state(pkce_state);

    let (stop_tx, stop_rx) = oneshot::channel::<()>();
    {
        let mut rt = OAUTH_FLOW.lock().unwrap();
        rt.shutdown_tx = Some(stop_tx);
        rt.status = OAuthFlowStatus {
            state: "pending".into(),
            message: Some("Complete sign-in in your browser window...".into()),
            authorize_url: Some(authorize_url),
            email: None,
            plan_type: None,
        };
    }

    tokio::spawn(async move {
        let server = axum::serve(listener, app).with_graceful_shutdown(async move {
            tokio::select! {
                _ = rx => {},
                _ = stop_rx => {},
                _ = tokio::time::sleep(Duration::from_secs(300)) => {
                    let mut rt = OAUTH_FLOW.lock().unwrap();
                    if rt.status.state == "pending" {
                        rt.status = OAuthFlowStatus {
                            state: "error".into(),
                            message: Some("Sign-in timed out after 5 minutes.".into()),
                            authorize_url: None,
                            email: None,
                            plan_type: None,
                        };
                    }
                }
            }
        });
        let _ = server.await;
    });

    Ok(get_openai_oauth_flow_status())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceCodeResponse {
    pub device_auth_id: String,
    pub user_code: String,
    pub verification_uri: String,
    pub interval_ms: u64,
    pub expires_in_sec: u64,
}

pub async fn start_openai_device_auth() -> Result<DeviceCodeResponse, String> {
    let resp = crate::agent::SHARED_HTTP
        .post(format!("{OPENAI_AUTH_ISSUER}/api/accounts/deviceauth/usercode"))
        .timeout(Duration::from_secs(15))
        .json(&json!({ "client_id": OPENAI_CLIENT_ID }))
        .send()
        .await
        .map_err(|e| format!("Failed starting device auth: {e}"))?;

    let status = resp.status();
    let txt = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(format!("Device code request failed ({}): {txt}", status.as_u16()));
    }
    let val: Value =
        serde_json::from_str(&txt).map_err(|e| format!("Invalid device code JSON: {e}"))?;

    let device_auth_id = val
        .get("device_auth_id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Missing device_auth_id".to_string())?
        .to_string();
    let user_code = val
        .get("user_code")
        .or_else(|| val.get("usercode"))
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Missing user_code".to_string())?
        .to_string();
    let interval_sec = val
        .get("interval")
        .and_then(|v| {
            v.as_u64()
                .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
        })
        .unwrap_or(5);

    Ok(DeviceCodeResponse {
        device_auth_id,
        user_code,
        verification_uri: format!("{OPENAI_AUTH_ISSUER}/codex/device"),
        interval_ms: (interval_sec.max(3)) * 1000,
        expires_in_sec: 900,
    })
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DevicePollResult {
    pub status: String, // "pending" | "authorized" | "error"
    #[serde(skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

pub async fn poll_openai_device_auth(
    device_auth_id: &str,
    user_code: &str,
) -> Result<DevicePollResult, String> {
    let resp = crate::agent::SHARED_HTTP
        .post(format!("{OPENAI_AUTH_ISSUER}/api/accounts/deviceauth/token"))
        .timeout(Duration::from_secs(15))
        .json(&json!({
            "device_auth_id": device_auth_id,
            "user_code": user_code,
        }))
        .send()
        .await
        .map_err(|e| format!("Device poll failed: {e}"))?;

    let code_status = resp.status().as_u16();
    if matches!(code_status, 403 | 404 | 428) {
        return Ok(DevicePollResult {
            status: "pending".into(),
            email: None,
            plan_type: None,
            error: None,
        });
    }

    let txt = resp.text().await.unwrap_or_default();
    if code_status >= 400 {
        return Ok(DevicePollResult {
            status: "error".into(),
            email: None,
            plan_type: None,
            error: Some(format!("Device authorization failed ({code_status}): {txt}")),
        });
    }

    let val: Value =
        serde_json::from_str(&txt).map_err(|e| format!("Invalid device poll JSON: {e}"))?;
    let auth_code = val
        .get("authorization_code")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Missing authorization_code in device response".to_string())?;
    let verifier = val
        .get("code_verifier")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Missing code_verifier in device response".to_string())?;

    let tokens = exchange_authorization_code(
        auth_code,
        verifier,
        &format!("{OPENAI_AUTH_ISSUER}/deviceauth/callback"),
        "device-code",
    )
    .await?;

    CONFIG_STORE.set_openai_oauth_tokens(Some(tokens.clone()));
    Ok(DevicePollResult {
        status: "authorized".into(),
        email: tokens.email,
        plan_type: tokens.plan_type,
        error: None,
    })
}

pub fn import_codex_cli_auth() -> Result<OpenAIOAuthTokens, String> {
    let detected = detect_codex_cli_auth();
    if !detected.found {
        return Err(format!(
            "Codex CLI credentials not found at {}. Run `codex login` first.",
            detected.path
        ));
    }
    let tokens = detected
        .tokens
        .ok_or_else(|| "Invalid Codex CLI auth.json format".to_string())?;
    CONFIG_STORE.set_openai_oauth_tokens(Some(tokens.clone()));
    Ok(tokens)
}

static OAUTH_REFRESH_MUTEX: LazyLock<tokio::sync::Mutex<()>> =
    LazyLock::new(|| tokio::sync::Mutex::new(()));

pub async fn refresh_openai_oauth_token(
    tokens: &OpenAIOAuthTokens,
) -> Result<OpenAIOAuthTokens, String> {
    let _guard = OAUTH_REFRESH_MUTEX.lock().await;
    // Check if another concurrent task already refreshed the stored token while we waited
    if let Some(latest) = CONFIG_STORE.get_config().providers.openai_sub.oauth_tokens
        && latest.access_token != tokens.access_token
        && !latest.access_token.is_empty()
    {
        let now_ms = Utc::now().timestamp_millis();
        if latest.expires_at.map(|exp| now_ms < exp - 60_000).unwrap_or(true) {
            return Ok(latest);
        }
    }
    let Some(ref refresh_token) = tokens.refresh_token else {
        return Err("No refresh token available. Please reconnect ChatGPT Subscription.".into());
    };
    let next = post_oauth_form(
        &[
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token.as_str()),
            ("client_id", OPENAI_CLIENT_ID),
        ],
        tokens.source.as_deref().unwrap_or("browser-oauth"),
        Some(refresh_token),
    )
    .await?;
    CONFIG_STORE.set_openai_oauth_tokens(Some(next.clone()));
    Ok(next)
}

pub async fn get_valid_openai_oauth_tokens() -> Result<OpenAIOAuthTokens, String> {
    let cfg = CONFIG_STORE.get_config().providers.openai_sub;
    let mut tokens = cfg.oauth_tokens.or_else(|| {
        let detected = detect_codex_cli_auth();
        if let Some(t) = detected.tokens {
            CONFIG_STORE.set_openai_oauth_tokens(Some(t.clone()));
            Some(t)
        } else {
            None
        }
    });

    let Some(mut t) = tokens.take() else {
        return Err(
            "OpenAI Subscription not connected. Open Providers -> OpenAI Sub to sign in or import ~/.codex/auth.json."
                .into(),
        );
    };

    let now_ms = Utc::now().timestamp_millis();
    if let Some(exp) = t.expires_at
        && now_ms >= exp - 60_000 && t.refresh_token.is_some()
            && let Ok(refreshed) = refresh_openai_oauth_token(&t).await {
                t = refreshed;
            }
    Ok(t)
}

pub fn parse_codex_models_payload(val: &Value) -> Vec<DiscoveredModel> {
    let arr = val
        .get("models")
        .or_else(|| val.get("data"))
        .and_then(|v| v.as_array());
    let Some(items) = arr else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for m in items {
        if m.get("visibility").and_then(|v| v.as_str()) == Some("hide") {
            continue;
        }
        let Some(slug) = m
            .get("slug")
            .or_else(|| m.get("id"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        if !seen.insert(slug.to_string()) {
            continue;
        }
        let display = m
            .get("display_name")
            .or_else(|| m.get("displayName"))
            .or_else(|| m.get("name"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(slug);
        out.push(DiscoveredModel {
            id: slug.to_string(),
            display_name: display.to_string(),
            created_at: None,
        });
    }
    out
}

async fn query_codex_models_endpoint(
    codex_base_url: &str,
    tokens: &OpenAIOAuthTokens,
) -> Result<Vec<DiscoveredModel>, (u16, String)> {
    let base = codex_base_url.trim_end_matches('/');
    let endpoint = if base.ends_with("/codex") {
        format!("{base}/models?client_version={CODEX_CLIENT_VERSION}")
    } else {
        format!("{base}/codex/models?client_version={CODEX_CLIENT_VERSION}")
    };

    let mut req = crate::agent::SHARED_HTTP
        .get(&endpoint)
        .timeout(Duration::from_secs(12))
        .header("Authorization", format!("Bearer {}", tokens.access_token))
        .header("Accept", "application/json")
        .header("originator", "codex_cli_rs")
        .header("version", CODEX_CLIENT_VERSION)
        .header(
            "User-Agent",
            format!("codex_cli_rs/{CODEX_CLIENT_VERSION} (Windows 10.0; x86_64)"),
        );

    if let Some(ref account_id) = tokens.account_id
        && !account_id.is_empty()
    {
        req = req.header("ChatGPT-Account-Id", account_id);
    }

    let resp = req
        .send()
        .await
        .map_err(|e| (0u16, format!("Codex models request failed: {e}")))?;
    let status = resp.status();
    if !status.is_success() {
        let txt = resp.text().await.unwrap_or_default();
        return Err((
            status.as_u16(),
            format!(
                "Codex models error ({}): {}",
                status.as_u16(),
                txt.chars().take(240).collect::<String>()
            ),
        ));
    }
    let val = resp
        .json::<Value>()
        .await
        .map_err(|e| (status.as_u16(), format!("Invalid Codex models JSON: {e}")))?;
    Ok(parse_codex_models_payload(&val))
}

pub async fn fetch_openai_sub_models() -> (Vec<DiscoveredModel>, &'static str) {
    let cfg = CONFIG_STORE.get_config().providers.openai_sub;
    fetch_openai_sub_models_for_mode(cfg.mode).await
}

pub async fn fetch_openai_sub_models_for_mode(
    mode: OpenAISubMode,
) -> (Vec<DiscoveredModel>, &'static str) {
    let cfg = CONFIG_STORE.get_config().providers.openai_sub;
    if mode == OpenAISubMode::Subscription {
        let fallback: Vec<DiscoveredModel> = SUBSCRIPTION_MODELS
            .iter()
            .map(|(id, name)| DiscoveredModel {
                id: (*id).to_string(),
                display_name: (*name).to_string(),
                created_at: None,
            })
            .collect();

        if let Ok(tokens) = get_valid_openai_oauth_tokens().await {
            match query_codex_models_endpoint(&cfg.codex_base_url, &tokens).await {
                Ok(models) if !models.is_empty() => return (models, "codex-live"),
                Err((code, _)) if (code == 401 || code == 403) && tokens.refresh_token.is_some() => {
                    if let Ok(refreshed) = refresh_openai_oauth_token(&tokens).await
                        && let Ok(models) =
                            query_codex_models_endpoint(&cfg.codex_base_url, &refreshed).await
                        && !models.is_empty()
                    {
                        return (models, "codex-live");
                    }
                }
                _ => {}
            }
        }
        return (fallback, "subscription-fallback");
    }

    let fallback: Vec<DiscoveredModel> = API_FALLBACK_MODELS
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
    let Ok(resp) = crate::agent::SHARED_HTTP
        .get(format!("{base}/models"))
        .timeout(Duration::from_secs(12))
        .header("Authorization", format!("Bearer {}", cfg.api_key.trim()))
        .send()
        .await
    else {
        return (fallback, "fallback");
    };

    if !resp.status().is_success() {
        return (fallback, "fallback");
    }
    let Ok(val) = resp.json::<Value>().await else {
        return (fallback, "fallback");
    };

    let mut models: Vec<DiscoveredModel> = val
        .get("data")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|m| {
                    let id = m.get("id").and_then(|v| v.as_str())?;
                    if !(id.starts_with("gpt-")
                        || id.starts_with("o1")
                        || id.starts_with("o3")
                        || id.starts_with("o4")
                        || id.starts_with("chatgpt")
                        || id.contains("codex"))
                    {
                        return None;
                    }
                    Some(DiscoveredModel {
                        id: id.to_string(),
                        display_name: id.to_string(),
                        created_at: None,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    models.sort_by(|a, b| b.id.cmp(&a.id));

    if models.is_empty() {
        (fallback, "fallback")
    } else {
        (models, "api")
    }
}

pub async fn run_openai_sub_step(ctx: &StepTurnContext) -> Result<ProviderTurnResult, String> {
    let cfg = CONFIG_STORE.get_config().providers.openai_sub;
    let system_prompt = build_desktop_system_prompt(
        ctx.desktop_width,
        ctx.desktop_height,
        ctx.grid_overlay_enabled,
        ctx.ask_only,
    );
    let user_text = build_turn_user_text(ctx);
    let tools = to_openai_responses_tools_for(ctx.ui_automation_enabled);
    let image_url = format!("data:image/png;base64,{}", ctx.screenshot_base64);

    if cfg.mode == OpenAISubMode::ApiKey {
        if cfg.api_key.trim().is_empty() {
            return Err("OpenAI API key is not configured.".into());
        }
        return run_openai_responses_json(
            &cfg.base_url,
            &cfg.api_key,
            &cfg.model,
            &system_prompt,
            &user_text,
            &image_url,
            &tools,
            ctx,
        )
        .await;
    }

    let tokens = get_valid_openai_oauth_tokens().await?;
    match run_codex_responses_sse(
        &cfg.codex_base_url,
        &tokens,
        &cfg.model,
        &system_prompt,
        &user_text,
        &image_url,
        &tools,
        ctx,
    )
    .await
    {
        Ok(res) => Ok(res),
        Err(err) if (err.contains("401") || err.contains("403")) && tokens.refresh_token.is_some() => {
            if let Ok(refreshed) = refresh_openai_oauth_token(&tokens).await {
                run_codex_responses_sse(
                    &cfg.codex_base_url,
                    &refreshed,
                    &cfg.model,
                    &system_prompt,
                    &user_text,
                    &image_url,
                    &tools,
                    ctx,
                )
                .await
            } else {
                Err(err)
            }
        }
        Err(err) => Err(err),
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_openai_responses_json(
    base_url: &str,
    api_key: &str,
    model: &str,
    system_prompt: &str,
    user_text: &str,
    image_url: &str,
    tools: &[Value],
    ctx: &StepTurnContext,
) -> Result<ProviderTurnResult, String> {
    let body = json!({
        "model": model,
        "instructions": system_prompt,
        "tools": tools,
        "tool_choice": "auto",
        "parallel_tool_calls": false,
        "input": [{
            "role": "user",
            "content": [
                { "type": "input_text", "text": user_text },
                { "type": "input_image", "image_url": image_url, "detail": "high" }
            ]
        }]
    });

    let resp = crate::agent::SHARED_HTTP
        .post(format!("{}/responses", base_url.trim_end_matches('/')))
        .timeout(Duration::from_secs(90))
        .header("Authorization", format!("Bearer {}", api_key.trim()))
        .header("Content-Type", "application/json")
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("OpenAI API request failed: {e}"))?;

    let status = resp.status();
    let txt = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(format!(
            "OpenAI API error ({}): {}",
            status.as_u16(),
            txt.chars().take(400).collect::<String>()
        ));
    }

    let val: Value =
        serde_json::from_str(&txt).map_err(|e| format!("Invalid OpenAI JSON: {e}"))?;
    Ok(extract_responses_output(&val, model, ctx))
}

#[allow(clippy::too_many_arguments)]
async fn run_codex_responses_sse(
    codex_base_url: &str,
    tokens: &OpenAIOAuthTokens,
    model: &str,
    system_prompt: &str,
    user_text: &str,
    image_url: &str,
    tools: &[Value],
    ctx: &StepTurnContext,
) -> Result<ProviderTurnResult, String> {
    let client = &*crate::agent::SHARED_HTTP;
    let base = codex_base_url.trim_end_matches('/');
    let url = if base.ends_with("/codex") {
        format!("{base}/responses")
    } else {
        format!("{base}/codex/responses")
    };

    let body = json!({
        "model": model,
        "instructions": system_prompt,
        "stream": true,
        "store": false,
        "tools": tools,
        "tool_choice": "auto",
        "parallel_tool_calls": false,
        "input": [{
            "role": "user",
            "content": [
                { "type": "input_text", "text": user_text },
                { "type": "input_image", "image_url": image_url }
            ]
        }]
    });

    let mut req = client
        .post(url)
        .timeout(Duration::from_secs(120))
        .header("Authorization", format!("Bearer {}", tokens.access_token))
        .header("Content-Type", "application/json")
        .header("Accept", "text/event-stream")
        .header("OpenAI-Beta", "responses=experimental")
        .header("originator", "codex_cli_rs")
        .header("version", CODEX_CLIENT_VERSION)
        .header(
            "User-Agent",
            format!("codex_cli_rs/{CODEX_CLIENT_VERSION} (Windows 10.0; x86_64)"),
        );

    if let Some(ref account_id) = tokens.account_id
        && !account_id.is_empty() {
            req = req.header("ChatGPT-Account-Id", account_id);
        }

    let resp = req
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("Codex backend request failed: {e}"))?;

    let status = resp.status();
    if !status.is_success() {
        let err_txt = resp.text().await.unwrap_or_default();
        return Err(format!(
            "ChatGPT Codex error ({}): {}",
            status.as_u16(),
            err_txt.chars().take(400).collect::<String>()
        ));
    }

    let mut stream = resp.bytes_stream();
    let mut sse_bytes: Vec<u8> = Vec::new();
    let mut text_buf = String::new();
    let mut tool_calls: Vec<(String, Value)> = Vec::new();
    let mut completed_response: Option<Value> = None;

    let mut process_sse_line = |line: &str| -> Result<(), String> {
        let Some(data_str) = line.strip_prefix("data:") else {
            return Ok(());
        };
        let payload = data_str.trim();
        if payload.is_empty() || payload == "[DONE]" {
            return Ok(());
        }
        let Ok(evt) = serde_json::from_str::<Value>(payload) else {
            return Ok(());
        };

        let evt_type = evt.get("type").and_then(|v| v.as_str()).unwrap_or("");
        match evt_type {
            "response.output_text.delta" => {
                if let Some(d) = evt.get("delta").and_then(|v| v.as_str()) {
                    text_buf.push_str(d);
                }
            }
            "response.output_item.done" => {
                if let Some(item) = evt.get("item")
                    && item.get("type").and_then(|v| v.as_str()) == Some("function_call")
                {
                    let name = item.get("name").and_then(|v| v.as_str()).unwrap_or("");
                    let args_val = parse_function_args(item.get("arguments"));
                    tool_calls.push((name.to_string(), args_val));
                }
            }
            "response.completed" => {
                if let Some(r) = evt.get("response") {
                    completed_response = Some(r.clone());
                }
            }
            "error" => {
                let msg = evt
                    .get("error")
                    .and_then(|e| e.get("message"))
                    .or_else(|| evt.get("message"))
                    .and_then(|m| m.as_str())
                    .unwrap_or("Codex SSE error");
                return Err(msg.to_string());
            }
            _ => {}
        }
        Ok(())
    };

    const MAX_SSE_LINE_BYTES: usize = 1024 * 1024;
    while let Some(chunk_res) = stream.next().await {
        let chunk = chunk_res.map_err(|e| format!("Codex SSE stream error: {e}"))?;
        if sse_bytes.len().saturating_add(chunk.len()) > MAX_SSE_LINE_BYTES {
            return Err("Codex SSE stream exceeded 1 MiB line buffer limit.".into());
        }
        sse_bytes.extend_from_slice(&chunk);

        while let Some(nl_pos) = sse_bytes.iter().position(|&b| b == b'\n') {
            let raw_line: Vec<u8> = sse_bytes.drain(..=nl_pos).collect();
            let decoded = String::from_utf8_lossy(&raw_line[..nl_pos]);
            process_sse_line(decoded.trim_end_matches('\r'))?;
        }
    }
    if !sse_bytes.is_empty() {
        let decoded = String::from_utf8_lossy(&sse_bytes);
        process_sse_line(decoded.trim_end_matches('\r'))?;
    }

    if let Some(ref resp_val) = completed_response {
        let mut parsed = extract_responses_output(resp_val, model, ctx);
        if parsed.assistant_text.is_none() && !text_buf.trim().is_empty() {
            parsed.assistant_text = Some(text_buf.trim().to_string());
        }
        if parsed.action.is_none() {
            for (name, args) in &tool_calls {
                if let Some(act) =
                    tool_call_to_desktop_action(name, args, ctx.desktop_width, ctx.desktop_height)
                {
                    parsed.action = Some(act);
                    break;
                }
            }
        }
        if parsed.action.is_none()
            && let Some(ref txt) = parsed.assistant_text
                && let Some((act, th)) =
                    parse_json_action_from_text(txt, ctx.desktop_width, ctx.desktop_height)
                {
                    parsed.action = Some(act);
                    if parsed.thought.is_none() {
                        parsed.thought = th;
                    }
                }
        return Ok(parsed);
    }

    let assistant_text = if text_buf.trim().is_empty() {
        None
    } else {
        Some(text_buf.trim().to_string())
    };
    let mut action = tool_calls.iter().find_map(|(n, a)| {
        tool_call_to_desktop_action(n, a, ctx.desktop_width, ctx.desktop_height)
    });
    let mut thought = None;
    if action.is_none()
        && let Some(ref txt) = assistant_text
            && let Some((act, th)) =
                parse_json_action_from_text(txt, ctx.desktop_width, ctx.desktop_height)
            {
                action = Some(act);
                thought = th;
            }

    Ok(ProviderTurnResult {
        thought,
        assistant_text,
        action,
        raw_model: Some(model.to_string()),
    })
}

fn parse_function_args(v: Option<&Value>) -> Value {
    match v {
        Some(Value::String(s)) => serde_json::from_str::<Value>(s).unwrap_or_else(|_| json!({})),
        Some(other) => other.clone(),
        None => json!({}),
    }
}

fn extract_responses_output(
    resp_val: &Value,
    default_model: &str,
    ctx: &StepTurnContext,
) -> ProviderTurnResult {
    let mut texts = Vec::new();
    let mut action = None;
    let mut thought = None;

    if let Some(output) = resp_val.get("output").and_then(|v| v.as_array()) {
        for item in output {
            match item.get("type").and_then(|v| v.as_str()) {
                Some("function_call") if action.is_none() => {
                    let name = item.get("name").and_then(|v| v.as_str()).unwrap_or("");
                    let args = parse_function_args(item.get("arguments"));
                    action = tool_call_to_desktop_action(
                        name,
                        &args,
                        ctx.desktop_width,
                        ctx.desktop_height,
                    );
                }
                Some("message") => {
                    if let Some(content) = item.get("content").and_then(|v| v.as_array()) {
                        for c in content {
                            if let Some(t) = c.get("text").and_then(|v| v.as_str())
                                && !t.trim().is_empty() {
                                    texts.push(t.trim().to_string());
                                }
                        }
                    }
                }
                _ => {}
            }
        }
    }

    if texts.is_empty()
        && let Some(t) = resp_val.get("output_text").and_then(|v| v.as_str())
            && !t.trim().is_empty() {
                texts.push(t.trim().to_string());
            }

    let assistant_text = if texts.is_empty() {
        None
    } else {
        Some(texts.join("\n"))
    };

    if action.is_none()
        && let Some(ref txt) = assistant_text
            && let Some((act, th)) =
                parse_json_action_from_text(txt, ctx.desktop_width, ctx.desktop_height)
            {
                action = Some(act);
                thought = th;
            }

    ProviderTurnResult {
        thought,
        assistant_text,
        action,
        raw_model: resp_val
            .get("model")
            .and_then(|v| v.as_str())
            .map(String::from)
            .or_else(|| Some(default_model.to_string())),
    }
}
