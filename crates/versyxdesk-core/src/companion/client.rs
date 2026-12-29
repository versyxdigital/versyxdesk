//! Cross-platform pure-Rust TLS 1.3 + channel-bound mutual HMAC-SHA256 client for the
//! opt-in Mobile AI Co-Pilot Companion Bridge.
//!
//! Compiles on Windows, iOS, and Android with `--no-default-features` (zero `reqwest` or `axum`).
//! Supports connecting directly over TCP or through an in-process SSH jump-host `direct-tcpip`
//! `DuplexStream` (`desktop::ssh_tunnel::open_ssh_tunnel`) — enforcing mandatory pre-auth
//! constant-time TLS 1.3 certificate SHA-256 pinning and mutual `VXDC-AUTH-V1`/`VXDC-SERVER-V1`
//! HMAC-SHA256 verification before any HTTP request or WebSocket upgrade.

use crate::companion::proto::{
    COMPANION_PROTOCOL_VERSION, CompanionApprovalDetail, CompanionChallengeRequest,
    CompanionChallengeResponse, CompanionPostCoopNoteRequest, CompanionResolveApprovalRequest,
    CompanionRunPlaybookRequest, CompanionSendThreadMessageRequest,
    CompanionSessionDetailResponse, CompanionSnapshotImage, CompanionStopRunRequest,
    CompanionStreamEvent, CompanionSummaryResponse, CompanionTakeOverResponse,
    CompanionVerifyRequest, CompanionVerifyResponse, compute_companion_client_hmac, decode_hex32,
    encode_hex32, verify_companion_server_hmac,
};
use crate::desktop::discovery::verify_pinned_cert_sha256;
use crate::desktop::native_proto::{build_client_tls_config_with_alpn, cert_sha256_bytes};
use crate::desktop::ssh_tunnel::open_ssh_tunnel_with_known_hosts;
use crate::types::{
    AgentRunState, ConversationThread, Playbook, SessionCoopSnapshot, SshTunnelConfig,
    ThreadSummary,
};
use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use http::{HeaderMap, HeaderName, HeaderValue, Method, Request, StatusCode, header};
use http_body_util::{BodyExt, Full, LengthLimitError, Limited};
use hyper_util::rt::TokioIo;
use rand::RngCore;
use rustls::pki_types::ServerName;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use zeroize::Zeroizing;

const COMPANION_CONNECT_TIMEOUT: Duration = Duration::from_secs(12);
const COMPANION_REQUEST_TIMEOUT: Duration = Duration::from_secs(25);
const MAX_COMPANION_RESPONSE_BYTES: usize = 8 * 1024 * 1024;

pub trait CompanionTransportStream: AsyncRead + AsyncWrite + Unpin + Send + 'static {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send + 'static> CompanionTransportStream for T {}

pub type BoxedTransportStream = Box<dyn CompanionTransportStream>;
pub type TransportConnectorFn = Arc<
    dyn Fn() -> Pin<Box<dyn Future<Output = Result<BoxedTransportStream, CompanionClientError>> + Send>>
        + Send
        + Sync,
>;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CompanionClientError {
    #[error("TLS certificate fingerprint mismatch: {0}")]
    CertPinMismatch(String),
    #[error("Desktop Security Vault is locked: {0}")]
    VaultLocked(String),
    #[error("Authentication failed or session revoked: {0}")]
    Unauthorized(String),
    #[error("Rate limited (retry after {retry_after_secs}s): {message}")]
    RateLimited {
        retry_after_secs: u64,
        message: String,
    },
    #[error("Forbidden: {0}")]
    Forbidden(String),
    #[error("Not found: {0}")]
    NotFound(String),
    #[error("Conflict: {0}")]
    Conflict(String),
    #[error("Bad request: {0}")]
    BadRequest(String),
    #[error("Server error ({status}): {message}")]
    ServerError { status: u16, message: String },
    #[error("Network error: {0}")]
    Network(String),
    #[error("Protocol error: {0}")]
    Protocol(String),
}

#[derive(Clone)]
pub struct CompanionClientConfig {
    pub host: String,
    pub port: u16,
    /// Mandatory 64-hex (or colon-separated) SHA-256 leaf certificate pin.
    pub pinned_cert_sha256: String,
    /// Paired `VXDC-...` device secret (never transmitted on wire).
    pub device_token: Zeroizing<String>,
    /// Optional device label sent during `/auth/verify`.
    pub device_name: Option<String>,
    /// Optional SSH jump-host bastion tunnel (for loopback-only desktop bridges).
    pub ssh_tunnel: Option<SshTunnelConfig>,
}

impl std::fmt::Debug for CompanionClientConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CompanionClientConfig")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("pinned_cert_sha256", &self.pinned_cert_sha256)
            .field("device_token", &"[REDACTED]")
            .field("device_name", &self.device_name)
            .field(
                "ssh_tunnel",
                &self.ssh_tunnel.as_ref().map(|s| (&s.jump_host, s.jump_port)),
            )
            .finish()
    }
}

#[derive(Debug, Clone)]
pub struct CompanionRawResponse {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Bytes,
}

#[derive(Debug, Clone)]
pub struct CompanionSessionMeta {
    pub device_id: String,
    pub device_label: String,
    pub desktop_version: String,
    pub desktop_name: String,
    pub expires_in_secs: u64,
    pub cert_sha256: [u8; 32],
}

struct CachedHttp1Conn {
    sender: hyper::client::conn::http1::SendRequest<Full<Bytes>>,
    conn_task: tokio::task::JoinHandle<()>,
}

impl Drop for CachedHttp1Conn {
    fn drop(&mut self) {
        self.conn_task.abort();
    }
}

/// Authenticated TLS 1.3 + channel-bound mutual HMAC-SHA256 Companion Bridge client.
#[derive(Clone)]
pub struct CompanionBridgeClient {
    host_header: String,
    pinned_cert_sha256: String,
    connector: TransportConnectorFn,
    tls_connector: TlsConnector,
    session_token: Arc<Zeroizing<String>>,
    meta: CompanionSessionMeta,
    http_conn: Arc<tokio::sync::Mutex<Option<CachedHttp1Conn>>>,
}

impl std::fmt::Debug for CompanionBridgeClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CompanionBridgeClient")
            .field("host_header", &self.host_header)
            .field("meta", &self.meta)
            .field("session_token", &"[REDACTED]")
            .finish()
    }
}

impl CompanionBridgeClient {
    /// Connects to a desktop Companion Bridge (directly over TCP or through an optional in-process
    /// SSH jump-host `direct-tcpip` tunnel), enforces mandatory TLS 1.3 + constant-time certificate
    /// SHA-256 pinning, and performs channel-bound mutual HMAC-SHA256 authentication.
    pub async fn connect(config: CompanionClientConfig) -> Result<Self, CompanionClientError> {
        let host = config.host.trim().to_string();
        let port = config.port;
        let ssh = config.ssh_tunnel.clone().filter(|s| s.enabled);

        let host_header = if host.contains(':') && !host.starts_with('[') {
            format!("[{host}]:{port}")
        } else {
            format!("{host}:{port}")
        };

        let connector: TransportConnectorFn = Arc::new(move || {
            let host = host.clone();
            let ssh = ssh.clone();
            Box::pin(async move {
                if let Some(ref ssh_cfg) = ssh {
                    let stream = open_ssh_tunnel_with_known_hosts(
                        ssh_cfg,
                        &host,
                        port,
                        COMPANION_CONNECT_TIMEOUT,
                        None,
                    )
                    .await
                    .map_err(|e| CompanionClientError::Network(format!("SSH tunnel failed: {e}")))?;
                    return Ok(Box::new(stream) as BoxedTransportStream);
                }
                let addr = if host.contains(':') && !host.starts_with('[') {
                    format!("[{host}]:{port}")
                } else {
                    format!("{host}:{port}")
                };
                let stream = tokio::time::timeout(COMPANION_CONNECT_TIMEOUT, TcpStream::connect(&addr))
                    .await
                    .map_err(|_| {
                        CompanionClientError::Network(format!(
                            "Timed out connecting to Companion Bridge at {addr}"
                        ))
                    })?
                    .map_err(|e| {
                        CompanionClientError::Network(format!(
                            "Failed connecting to Companion Bridge at {addr}: {e}"
                        ))
                    })?;
                let _ = stream.set_nodelay(true);
                Ok(Box::new(stream) as BoxedTransportStream)
            })
        });

        Self::connect_with_connector(
            host_header,
            config.pinned_cert_sha256,
            config.device_token,
            config.device_name,
            connector,
        )
        .await
    }

    /// Connects using a custom async transport stream factory (used for in-memory `DuplexStream`
    /// tests and external tunnel adapters) while enforcing identical TLS 1.3 + pinning + mutual HMAC.
    pub async fn connect_with_connector(
        host_header: String,
        pinned_cert_sha256: String,
        device_token: Zeroizing<String>,
        device_name: Option<String>,
        connector: TransportConnectorFn,
    ) -> Result<Self, CompanionClientError> {
        crate::ensure_rustls_crypto_provider();
        if device_token.trim().is_empty() {
            return Err(CompanionClientError::BadRequest(
                "Companion device token cannot be empty.".into(),
            ));
        }

        let tls_cfg = build_client_tls_config_with_alpn(&[b"http/1.1"]);
        let tls_connector = TlsConnector::from(tls_cfg);

        // 1. Open pinned TLS 1.3 stream for challenge + verify (reused over HTTP/1.1 keep-alive).
        let (tls_stream, cert_sha256) =
            open_pinned_tls_stream(&connector, &tls_connector, &pinned_cert_sha256).await?;

        let (sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(tls_stream))
            .await
            .map_err(|e| CompanionClientError::Network(format!("HTTP/1.1 handshake failed: {e}")))?;
        let conn_task = tokio::spawn(async move {
            let _ = conn.await;
        });
        let mut cached_conn = CachedHttp1Conn { sender, conn_task };

        // 2. Request pre-auth server nonce (zero metadata).
        let ch_body = serde_json::to_vec(&CompanionChallengeRequest {
            protocol_version: Some(COMPANION_PROTOCOL_VERSION),
        })
        .map_err(|e| CompanionClientError::Protocol(e.to_string()))?;
        let ch_resp = send_on_sender(
            &mut cached_conn.sender,
            &host_header,
            Method::POST,
            "/companion/v1/auth/challenge",
            Some(Bytes::from(ch_body)),
            &[],
        )
        .await
        .map_err(|e| e.err)?;
        let challenge: CompanionChallengeResponse = decode_json_response(ch_resp)?;
        if challenge.protocol_version != COMPANION_PROTOCOL_VERSION {
            return Err(CompanionClientError::Protocol(format!(
                "Unsupported Companion Bridge protocol version {}",
                challenge.protocol_version
            )));
        }
        let server_nonce = decode_hex32(&challenge.server_nonce).ok_or_else(|| {
            CompanionClientError::Protocol("Malformed serverNonce from Companion Bridge.".into())
        })?;

        // 3. Generate non-zero CSPRNG client_nonce and compute channel-bound HMAC.
        let mut client_nonce = [0u8; 32];
        loop {
            rand::rng().fill_bytes(&mut client_nonce);
            if !crate::companion::proto::is_all_zero_nonce(&client_nonce) {
                break;
            }
        }
        let client_hmac = compute_companion_client_hmac(
            device_token.as_str(),
            &cert_sha256,
            &server_nonce,
            &client_nonce,
        );
        let verify_req = CompanionVerifyRequest {
            challenge_id: challenge.challenge_id,
            client_nonce: encode_hex32(&client_nonce),
            client_hmac: encode_hex32(&client_hmac),
            device_name,
        };
        let verify_body = serde_json::to_vec(&verify_req)
            .map_err(|e| CompanionClientError::Protocol(e.to_string()))?;
        let verify_resp = send_on_sender(
            &mut cached_conn.sender,
            &host_header,
            Method::POST,
            "/companion/v1/auth/verify",
            Some(Bytes::from(verify_body)),
            &[],
        )
        .await
        .map_err(|e| e.err)?;
        let keep_conn =
            !response_closes_connection(&verify_resp.headers) && !cached_conn.sender.is_closed();

        let verified: CompanionVerifyResponse = decode_json_response(verify_resp)?;
        if !verified.ok || verified.session_token.trim().is_empty() {
            return Err(CompanionClientError::Unauthorized(
                "Companion Bridge rejected authentication.".into(),
            ));
        }

        // 4. Mandatory mutual server HMAC verification — defeats rogue server impersonation.
        let server_hmac_bytes = decode_hex32(&verified.server_hmac).ok_or_else(|| {
            CompanionClientError::Protocol("Malformed serverHmac from Companion Bridge.".into())
        })?;
        if !verify_companion_server_hmac(
            device_token.as_str(),
            &cert_sha256,
            &server_nonce,
            &client_nonce,
            &server_hmac_bytes,
        ) {
            return Err(CompanionClientError::Unauthorized(
                "Companion Bridge failed mutual server HMAC verification (possible impersonation)."
                    .into(),
            ));
        }

        let initial_conn = if keep_conn { Some(cached_conn) } else { None };
        Ok(Self {
            host_header,
            pinned_cert_sha256,
            connector,
            tls_connector,
            session_token: Arc::new(Zeroizing::new(verified.session_token)),
            meta: CompanionSessionMeta {
                device_id: verified.device_id,
                device_label: verified.device_label,
                desktop_version: verified.desktop_version,
                desktop_name: verified.desktop_name,
                expires_in_secs: verified.expires_in_secs,
                cert_sha256,
            },
            http_conn: Arc::new(tokio::sync::Mutex::new(initial_conn)),
        })
    }

    pub fn meta(&self) -> &CompanionSessionMeta {
        &self.meta
    }

    async fn open_pinned_http1_conn(&self) -> Result<CachedHttp1Conn, CompanionClientError> {
        let (tls_stream, _) =
            open_pinned_tls_stream(&self.connector, &self.tls_connector, &self.pinned_cert_sha256)
                .await?;
        let (sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(tls_stream))
            .await
            .map_err(|e| CompanionClientError::Network(format!("HTTP/1.1 handshake failed: {e}")))?;
        let conn_task = tokio::spawn(async move {
            let _ = conn.await;
        });
        Ok(CachedHttp1Conn { sender, conn_task })
    }

    /// Issues an authenticated HTTP/1.1 request over a cached pinned TLS 1.3 keep-alive
    /// connection, transparently reconnecting once if the cached idle socket was closed.
    pub async fn raw_request(
        &self,
        method: Method,
        path: &str,
        body: Option<Bytes>,
        extra_headers: &[(&str, &str)],
    ) -> Result<CompanionRawResponse, CompanionClientError> {
        let auth_val = format!("Bearer {}", self.session_token.as_str());
        let mut headers_owned: Vec<(&str, &str)> = Vec::with_capacity(extra_headers.len() + 1);
        headers_owned.push(("authorization", auth_val.as_str()));
        headers_owned.extend_from_slice(extra_headers);

        let mut guard = self.http_conn.lock().await;
        if let Some(mut cached) = guard.take()
            && !cached.sender.is_closed()
            && cached.sender.ready().await.is_ok()
        {
            match send_on_sender(
                &mut cached.sender,
                &self.host_header,
                method.clone(),
                path,
                body.clone(),
                &headers_owned,
            )
            .await
            {
                Ok(resp) => {
                    if !response_closes_connection(&resp.headers) && !cached.sender.is_closed() {
                        *guard = Some(cached);
                    }
                    return Ok(resp);
                }
                Err(send_err)
                    if send_err.retryable_stale_conn
                        && matches!(method, Method::GET | Method::HEAD | Method::OPTIONS) =>
                {
                    // Cached keep-alive socket failed pre-response on an idempotent read;
                    // drop and reconnect once. Non-idempotent writes (POST/PATCH/DELETE)
                    // and timeouts/post-header body errors are NEVER automatically replayed.
                    drop(cached);
                }
                Err(send_err) => {
                    drop(cached);
                    return Err(send_err.err);
                }
            }
        }

        let mut fresh = self.open_pinned_http1_conn().await?;
        let resp = send_on_sender(
            &mut fresh.sender,
            &self.host_header,
            method,
            path,
            body,
            &headers_owned,
        )
        .await
        .map_err(|e| e.err)?;
        if !response_closes_connection(&resp.headers) && !fresh.sender.is_closed() {
            *guard = Some(fresh);
        }
        Ok(resp)
    }

    /// Issues an unauthenticated HTTP/1.1 request over a pinned TLS 1.3 stream (for probing/tests).
    pub async fn raw_unauthenticated_request(
        &self,
        method: Method,
        path: &str,
        body: Option<Bytes>,
        extra_headers: &[(&str, &str)],
    ) -> Result<CompanionRawResponse, CompanionClientError> {
        let mut conn = self.open_pinned_http1_conn().await?;
        send_on_sender(
            &mut conn.sender,
            &self.host_header,
            method,
            path,
            body,
            extra_headers,
        )
        .await
        .map_err(|e| e.err)
    }

    async fn json_get<T: DeserializeOwned>(&self, path: &str) -> Result<T, CompanionClientError> {
        let resp = self.raw_request(Method::GET, path, None, &[]).await?;
        decode_json_response(resp)
    }

    async fn json_request<B: serde::Serialize, T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: &B,
    ) -> Result<T, CompanionClientError> {
        let bytes = serde_json::to_vec(body)
            .map_err(|e| CompanionClientError::Protocol(format!("Serialize request failed: {e}")))?;
        let resp = self
            .raw_request(method, path, Some(Bytes::from(bytes)), &[])
            .await?;
        decode_json_response(resp)
    }

    pub async fn logout(&self) -> Result<(), CompanionClientError> {
        let resp = self
            .raw_request(Method::POST, "/companion/v1/auth/logout", None, &[])
            .await?;
        let _: Value = decode_json_response(resp)?;
        Ok(())
    }

    pub async fn summary(&self) -> Result<CompanionSummaryResponse, CompanionClientError> {
        self.json_get("/companion/v1/summary").await
    }

    pub async fn session_detail(
        &self,
        session_id: &str,
    ) -> Result<CompanionSessionDetailResponse, CompanionClientError> {
        self.json_get(&format!(
            "/companion/v1/sessions/{}",
            url_encode_segment(session_id)
        ))
        .await
    }

    pub async fn list_threads(
        &self,
        host_id: Option<&str>,
        include_archived: bool,
    ) -> Result<Vec<ThreadSummary>, CompanionClientError> {
        let query = {
            let mut qs = url::form_urlencoded::Serializer::new(String::new());
            if let Some(hid) = host_id
                && !hid.is_empty()
            {
                qs.append_pair("hostId", hid);
            }
            if include_archived {
                qs.append_pair("includeArchived", "true");
            }
            qs.finish()
        };
        let path = if query.is_empty() {
            "/companion/v1/threads".to_string()
        } else {
            format!("/companion/v1/threads?{query}")
        };
        #[derive(serde::Deserialize)]
        struct Wrap {
            threads: Vec<ThreadSummary>,
        }
        Ok(self.json_get::<Wrap>(&path).await?.threads)
    }

    pub async fn create_thread(
        &self,
        host_id: &str,
        title: Option<&str>,
    ) -> Result<ConversationThread, CompanionClientError> {
        #[derive(serde::Deserialize)]
        struct Wrap {
            thread: ConversationThread,
        }
        let body = json!({ "hostId": host_id, "title": title });
        Ok(self
            .json_request::<_, Wrap>(Method::POST, "/companion/v1/threads", &body)
            .await?
            .thread)
    }

    pub async fn get_thread(
        &self,
        thread_id: &str,
    ) -> Result<ConversationThread, CompanionClientError> {
        #[derive(serde::Deserialize)]
        struct Wrap {
            thread: ConversationThread,
        }
        Ok(self
            .json_get::<Wrap>(&format!(
                "/companion/v1/threads/{}",
                url_encode_segment(thread_id)
            ))
            .await?
            .thread)
    }

    pub async fn patch_thread(
        &self,
        thread_id: &str,
        title: Option<&str>,
        archived: Option<bool>,
    ) -> Result<ConversationThread, CompanionClientError> {
        #[derive(serde::Deserialize)]
        struct Wrap {
            thread: ConversationThread,
        }
        let body = json!({ "title": title, "archived": archived });
        Ok(self
            .json_request::<_, Wrap>(
                Method::PATCH,
                &format!("/companion/v1/threads/{}", url_encode_segment(thread_id)),
                &body,
            )
            .await?
            .thread)
    }

    pub async fn delete_thread(&self, thread_id: &str) -> Result<(), CompanionClientError> {
        let resp = self
            .raw_request(
                Method::DELETE,
                &format!("/companion/v1/threads/{}", url_encode_segment(thread_id)),
                None,
                &[],
            )
            .await?;
        let _: Value = decode_json_response(resp)?;
        Ok(())
    }

    pub async fn branch_thread(
        &self,
        thread_id: &str,
        message_id: &str,
        title: Option<&str>,
    ) -> Result<ConversationThread, CompanionClientError> {
        #[derive(serde::Deserialize)]
        struct Wrap {
            thread: ConversationThread,
        }
        let body = json!({ "messageId": message_id, "title": title });
        Ok(self
            .json_request::<_, Wrap>(
                Method::POST,
                &format!(
                    "/companion/v1/threads/{}/branch",
                    url_encode_segment(thread_id)
                ),
                &body,
            )
            .await?
            .thread)
    }

    pub async fn send_thread_message(
        &self,
        thread_id: &str,
        req: &CompanionSendThreadMessageRequest,
    ) -> Result<AgentRunState, CompanionClientError> {
        #[derive(serde::Deserialize)]
        struct Wrap {
            run: AgentRunState,
        }
        Ok(self
            .json_request::<_, Wrap>(
                Method::POST,
                &format!(
                    "/companion/v1/threads/{}/send",
                    url_encode_segment(thread_id)
                ),
                req,
            )
            .await?
            .run)
    }

    pub async fn list_playbooks(
        &self,
        host_id: Option<&str>,
    ) -> Result<Vec<Playbook>, CompanionClientError> {
        let path = match host_id.filter(|s| !s.is_empty()) {
            Some(hid) => {
                let mut qs = url::form_urlencoded::Serializer::new(String::new());
                qs.append_pair("hostId", hid);
                format!("/companion/v1/playbooks?{}", qs.finish())
            }
            None => "/companion/v1/playbooks".to_string(),
        };
        #[derive(serde::Deserialize)]
        struct Wrap {
            playbooks: Vec<Playbook>,
        }
        Ok(self.json_get::<Wrap>(&path).await?.playbooks)
    }

    pub async fn run_playbook(
        &self,
        playbook_id: &str,
        req: &CompanionRunPlaybookRequest,
    ) -> Result<Value, CompanionClientError> {
        self.json_request(
            Method::POST,
            &format!(
                "/companion/v1/playbooks/{}/run",
                url_encode_segment(playbook_id)
            ),
            req,
        )
        .await
    }

    pub async fn list_runs(
        &self,
        session_id: Option<&str>,
        include_history: bool,
    ) -> Result<Value, CompanionClientError> {
        let query = {
            let mut qs = url::form_urlencoded::Serializer::new(String::new());
            if let Some(sid) = session_id.filter(|s| !s.is_empty()) {
                qs.append_pair("sessionId", sid);
            }
            if include_history {
                qs.append_pair("includeHistory", "true");
            }
            qs.finish()
        };
        let path = if query.is_empty() {
            "/companion/v1/runs".to_string()
        } else {
            format!("/companion/v1/runs?{query}")
        };
        self.json_get(&path).await
    }

    pub async fn get_run(
        &self,
        run_id: &str,
        include_screenshots: bool,
    ) -> Result<AgentRunState, CompanionClientError> {
        #[derive(serde::Deserialize)]
        struct Wrap {
            run: AgentRunState,
        }
        let suffix = if include_screenshots {
            "?includeScreenshots=true"
        } else {
            ""
        };
        Ok(self
            .json_get::<Wrap>(&format!(
                "/companion/v1/runs/{}{suffix}",
                url_encode_segment(run_id)
            ))
            .await?
            .run)
    }

    pub async fn get_coop(
        &self,
        session_id: &str,
    ) -> Result<SessionCoopSnapshot, CompanionClientError> {
        self.json_get(&format!(
            "/companion/v1/sessions/{}/coop",
            url_encode_segment(session_id)
        ))
        .await
    }

    pub async fn post_coop_note(
        &self,
        session_id: &str,
        req: &CompanionPostCoopNoteRequest,
    ) -> Result<Value, CompanionClientError> {
        self.json_request(
            Method::POST,
            &format!(
                "/companion/v1/sessions/{}/coop/notes",
                url_encode_segment(session_id)
            ),
            req,
        )
        .await
    }

    pub async fn list_approvals(&self) -> Result<Vec<CompanionApprovalDetail>, CompanionClientError> {
        #[derive(serde::Deserialize)]
        struct Wrap {
            approvals: Vec<CompanionApprovalDetail>,
        }
        Ok(self.json_get::<Wrap>("/companion/v1/approvals").await?.approvals)
    }

    pub async fn get_snapshot(
        &self,
        session_id: &str,
        max_width: Option<u32>,
        format: Option<&str>,
        with_grid: bool,
    ) -> Result<CompanionSnapshotImage, CompanionClientError> {
        let query = {
            let mut qs = url::form_urlencoded::Serializer::new(String::new());
            if let Some(mw) = max_width {
                qs.append_pair("maxWidth", &mw.to_string());
            }
            if let Some(fmt) = format {
                qs.append_pair("format", fmt);
            }
            if with_grid {
                qs.append_pair("withGrid", "true");
            }
            qs.finish()
        };
        let path = if query.is_empty() {
            format!(
                "/companion/v1/sessions/{}/snapshot",
                url_encode_segment(session_id)
            )
        } else {
            format!(
                "/companion/v1/sessions/{}/snapshot?{query}",
                url_encode_segment(session_id)
            )
        };
        let resp = self.raw_request(Method::GET, &path, None, &[]).await?;
        if !resp.status.is_success() {
            return Err(map_http_error(resp.status, &resp.headers, &resp.body));
        }
        let parse_u32 = |name: &str| {
            resp.headers
                .get(name)
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.parse::<u32>().ok())
                .unwrap_or(0)
        };
        let parse_u64 = |name: &str| {
            resp.headers
                .get(name)
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(0)
        };
        let content_type = resp
            .headers
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("image/jpeg")
            .to_string();
        Ok(CompanionSnapshotImage {
            bytes: resp.body.to_vec(),
            content_type,
            desktop_width: parse_u32("x-desktop-width"),
            desktop_height: parse_u32("x-desktop-height"),
            frame_seq: parse_u64("x-frame-seq"),
            input_epoch: parse_u64("x-input-epoch"),
        })
    }

    pub async fn resolve_approval(
        &self,
        req: &CompanionResolveApprovalRequest,
    ) -> Result<(), CompanionClientError> {
        let _: Value = self
            .json_request(Method::POST, "/companion/v1/approvals/resolve", req)
            .await?;
        Ok(())
    }

    pub async fn take_over_session(
        &self,
        session_id: &str,
    ) -> Result<CompanionTakeOverResponse, CompanionClientError> {
        let resp = self
            .raw_request(
                Method::POST,
                &format!(
                    "/companion/v1/sessions/{}/take-over",
                    url_encode_segment(session_id)
                ),
                None,
                &[],
            )
            .await?;
        decode_json_response(resp)
    }

    pub async fn stop_runs(
        &self,
        req: &CompanionStopRunRequest,
    ) -> Result<Value, CompanionClientError> {
        self.json_request(Method::POST, "/companion/v1/runs/stop", req)
            .await
    }

    /// Opens an authenticated real-time WebSocket stream (`/companion/v1/events/ws`) over a
    /// freshly pinned TLS 1.3 connection (`Authorization: Bearer <sessionToken>` header only).
    pub async fn connect_events_ws(&self) -> Result<CompanionEventsStream, CompanionClientError> {
        let (tls_stream, _) =
            open_pinned_tls_stream(&self.connector, &self.tls_connector, &self.pinned_cert_sha256)
                .await?;
        let uri = format!("wss://{}/companion/v1/events/ws", self.host_header);
        let ws_key = tokio_tungstenite::tungstenite::handshake::client::generate_key();
        let req = Request::builder()
            .method(Method::GET)
            .uri(&uri)
            .header(header::HOST, &self.host_header)
            .header(header::CONNECTION, "Upgrade")
            .header(header::UPGRADE, "websocket")
            .header("sec-websocket-version", "13")
            .header("sec-websocket-key", ws_key)
            .header(
                header::AUTHORIZATION,
                format!("Bearer {}", self.session_token.as_str()),
            )
            .body(())
            .map_err(|e| CompanionClientError::Protocol(format!("WS request build error: {e}")))?;

        let mut ws_cfg = WebSocketConfig::default();
        ws_cfg.max_message_size = Some(4 * 1024 * 1024);
        ws_cfg.max_frame_size = Some(1024 * 1024);

        let (ws, _) = tokio_tungstenite::client_async_with_config(req, tls_stream, Some(ws_cfg))
            .await
            .map_err(|err| match err {
                tokio_tungstenite::tungstenite::Error::Http(resp) => {
                    let status = resp.status();
                    let body = resp.body().as_deref().unwrap_or(&[]);
                    map_http_error(status, resp.headers(), body)
                }
                other => CompanionClientError::Network(format!("Companion WS upgrade failed: {other}")),
            })?;
        Ok(CompanionEventsStream { ws })
    }
}

pub struct CompanionEventsStream {
    ws: WebSocketStream<TlsStream<BoxedTransportStream>>,
}

impl CompanionEventsStream {
    /// Reads the next `CompanionStreamEvent` or returns `Ok(None)` cleanly on close (carrying
    /// any server-supplied WebSocket close code via `next_event_or_close`).
    pub async fn next_event(&mut self) -> Result<Option<CompanionStreamEvent>, CompanionClientError> {
        match self.next_event_or_close().await? {
            CompanionWsFrame::Event(ev) => Ok(Some(*ev)),
            CompanionWsFrame::Closed { .. } => Ok(None),
        }
    }

    pub async fn next_event_or_close(
        &mut self,
    ) -> Result<CompanionWsFrame, CompanionClientError> {
        loop {
            match self.ws.next().await {
                Some(Ok(WsMessage::Text(txt))) => {
                    let ev: CompanionStreamEvent = serde_json::from_str(txt.as_str()).map_err(|e| {
                        CompanionClientError::Protocol(format!(
                            "Malformed Companion WS event JSON: {e}"
                        ))
                    })?;
                    return Ok(CompanionWsFrame::Event(Box::new(ev)));
                }
                Some(Ok(WsMessage::Ping(payload))) => {
                    let _ = self.ws.send(WsMessage::Pong(payload)).await;
                }
                Some(Ok(WsMessage::Pong(_))) | Some(Ok(WsMessage::Binary(_))) => continue,
                Some(Ok(WsMessage::Close(frame))) => {
                    let (code, reason) = match frame {
                        Some(cf) => (Some(u16::from(cf.code)), cf.reason.to_string()),
                        None => (None, String::new()),
                    };
                    return Ok(CompanionWsFrame::Closed { code, reason });
                }
                Some(Ok(WsMessage::Frame(_))) => continue,
                Some(Err(err)) => {
                    return Err(CompanionClientError::Network(format!(
                        "Companion WS stream error: {err}"
                    )));
                }
                None => {
                    return Ok(CompanionWsFrame::Closed {
                        code: None,
                        reason: String::new(),
                    });
                }
            }
        }
    }

    pub async fn close(mut self) {
        let _ = self.ws.close(None).await;
    }
}

#[derive(Debug, Clone)]
pub enum CompanionWsFrame {
    Event(Box<CompanionStreamEvent>),
    Closed { code: Option<u16>, reason: String },
}

async fn open_pinned_tls_stream(
    connector: &TransportConnectorFn,
    tls_connector: &TlsConnector,
    pinned_cert_sha256: &str,
) -> Result<(TlsStream<BoxedTransportStream>, [u8; 32]), CompanionClientError> {
    let raw_stream = (connector)().await?;
    let server_name = ServerName::try_from("versyxdesk-companion.local")
        .expect("static valid companion SNI")
        .to_owned();
    let tls_stream = tokio::time::timeout(
        COMPANION_CONNECT_TIMEOUT,
        tls_connector.connect(server_name, raw_stream),
    )
    .await
    .map_err(|_| CompanionClientError::Network("TLS 1.3 handshake timed out.".into()))?
    .map_err(|e| CompanionClientError::Network(format!("TLS 1.3 handshake failed: {e}")))?;

    let (_, server_conn) = tls_stream.get_ref();
    let cert_der = server_conn
        .peer_certificates()
        .and_then(|certs| certs.first())
        .ok_or_else(|| {
            CompanionClientError::CertPinMismatch(
                "Companion Bridge presented no TLS certificate.".into(),
            )
        })?;
    let cert_sha256 = cert_sha256_bytes(cert_der.as_ref());
    verify_pinned_cert_sha256(pinned_cert_sha256, &cert_sha256)
        .map_err(CompanionClientError::CertPinMismatch)?;
    Ok((tls_stream, cert_sha256))
}

struct SendError {
    err: CompanionClientError,
    /// `true` ONLY on a non-timeout `sender.send_request(...)` failure before response headers
    /// arrived (e.g. peer closed an idle keep-alive socket). Never `true` on timeouts or
    /// post-header body read errors.
    retryable_stale_conn: bool,
}

impl SendError {
    fn non_retryable(err: CompanionClientError) -> Self {
        Self {
            err,
            retryable_stale_conn: false,
        }
    }

    fn stale_conn(err: CompanionClientError) -> Self {
        Self {
            err,
            retryable_stale_conn: true,
        }
    }
}

async fn send_on_sender(
    sender: &mut hyper::client::conn::http1::SendRequest<Full<Bytes>>,
    host_header: &str,
    method: Method,
    path: &str,
    body: Option<Bytes>,
    extra_headers: &[(&str, &str)],
) -> Result<CompanionRawResponse, SendError> {
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header(header::HOST, host_header)
        .header(header::USER_AGENT, format!("VersyxDesk-Companion/{}", crate::core_version()));

    if body.is_some() {
        builder = builder.header(header::CONTENT_TYPE, "application/json");
    }
    for (k, v) in extra_headers {
        let hname = HeaderName::from_bytes(k.as_bytes()).map_err(|e| {
            SendError::non_retryable(CompanionClientError::Protocol(format!(
                "Invalid header name: {e}"
            )))
        })?;
        let hval = HeaderValue::from_str(v).map_err(|e| {
            SendError::non_retryable(CompanionClientError::Protocol(format!(
                "Invalid header value: {e}"
            )))
        })?;
        builder = builder.header(hname, hval);
    }
    let req = builder
        .body(Full::new(body.unwrap_or_default()))
        .map_err(|e| {
            SendError::non_retryable(CompanionClientError::Protocol(format!(
                "Request build failed: {e}"
            )))
        })?;

    let resp = tokio::time::timeout(COMPANION_REQUEST_TIMEOUT, sender.send_request(req))
        .await
        .map_err(|_| {
            SendError::non_retryable(CompanionClientError::Network(
                "Companion Bridge request timed out.".into(),
            ))
        })?
        .map_err(|e| {
            SendError::stale_conn(CompanionClientError::Network(format!(
                "Companion Bridge request failed: {e}"
            )))
        })?;

    let status = resp.status();
    let headers = resp.headers().clone();
    let limited_body = Limited::new(resp.into_body(), MAX_COMPANION_RESPONSE_BYTES);
    let collected = tokio::time::timeout(COMPANION_REQUEST_TIMEOUT, limited_body.collect())
        .await
        .map_err(|_| {
            SendError::non_retryable(CompanionClientError::Network(
                "Companion Bridge body read timed out.".into(),
            ))
        })?
        .map_err(|e| {
            if e.downcast_ref::<LengthLimitError>().is_some() {
                SendError::non_retryable(CompanionClientError::Protocol(
                    "Companion Bridge response exceeded maximum size.".into(),
                ))
            } else {
                SendError::non_retryable(CompanionClientError::Network(format!(
                    "Companion Bridge body read failed: {e}"
                )))
            }
        })?;
    let bytes = collected.to_bytes();
    Ok(CompanionRawResponse {
        status,
        headers,
        body: bytes,
    })
}

fn response_closes_connection(headers: &HeaderMap) -> bool {
    headers
        .get_all(header::CONNECTION)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .any(|val| {
            val.split(',')
                .any(|tok| tok.trim().eq_ignore_ascii_case("close"))
        })
}

fn decode_json_response<T: DeserializeOwned>(
    resp: CompanionRawResponse,
) -> Result<T, CompanionClientError> {
    if !resp.status.is_success() {
        return Err(map_http_error(resp.status, &resp.headers, &resp.body));
    }
    serde_json::from_slice(&resp.body).map_err(|e| {
        CompanionClientError::Protocol(format!("Invalid Companion JSON response: {e}"))
    })
}

fn map_http_error(status: StatusCode, headers: &HeaderMap, body: &[u8]) -> CompanionClientError {
    let msg = serde_json::from_slice::<Value>(body)
        .ok()
        .and_then(|v| v.get("error").and_then(|e| e.as_str()).map(String::from))
        .unwrap_or_else(|| String::from_utf8_lossy(body).trim().to_string());
    match status {
        StatusCode::LOCKED => CompanionClientError::VaultLocked(msg),
        StatusCode::UNAUTHORIZED => CompanionClientError::Unauthorized(msg),
        StatusCode::FORBIDDEN => CompanionClientError::Forbidden(msg),
        StatusCode::NOT_FOUND => CompanionClientError::NotFound(msg),
        StatusCode::CONFLICT => CompanionClientError::Conflict(msg),
        StatusCode::BAD_REQUEST => CompanionClientError::BadRequest(msg),
        StatusCode::TOO_MANY_REQUESTS => {
            let retry_after_secs = headers
                .get(header::RETRY_AFTER)
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(60);
            CompanionClientError::RateLimited {
                retry_after_secs,
                message: msg,
            }
        }
        other => CompanionClientError::ServerError {
            status: other.as_u16(),
            message: msg,
        },
    }
}

fn url_encode_segment(raw: &str) -> String {
    url::form_urlencoded::byte_serialize(raw.as_bytes()).collect()
}
