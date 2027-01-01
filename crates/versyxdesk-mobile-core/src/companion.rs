use crate::error::MobileError;
use crate::types::MobileSshTunnelConfig;
use std::sync::{Arc, Mutex};
use tokio::sync::watch;
use versyxdesk_core::companion::{
    COMPANION_WS_CLOSE_VAULT_LOCKED, CompanionBridgeClient, CompanionClientConfig,
    CompanionClientError, CompanionDisconnectReason, CompanionPostCoopNoteRequest,
    CompanionResolveApprovalRequest, CompanionRunPlaybookRequest,
    CompanionSendThreadMessageRequest, CompanionStopRunRequest, CompanionStreamEvent,
    CompanionWsFrame, encode_hex32,
};
use versyxdesk_core::types::{PendingApprovalKind, SshTunnelConfig};
use zeroize::{Zeroize as _, Zeroizing};

/// RAII guard ensuring decrypted/parsed playbook parameter values (including secret parameters) are
/// deterministically zeroized on every return/error/cancellation path.
struct ZeroizingPlaybookRequest(CompanionRunPlaybookRequest);

impl Drop for ZeroizingPlaybookRequest {
    fn drop(&mut self) {
        for v in self.0.params.values_mut() {
            v.zeroize();
        }
    }
}

#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileCompanionConfig {
    pub host: String,
    pub port: u16,
    pub pinned_cert_sha256: String,
    pub device_token: String,
    pub device_name: Option<String>,
    pub ssh_tunnel: Option<MobileSshTunnelConfig>,
}

impl std::fmt::Debug for MobileCompanionConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MobileCompanionConfig")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("pinned_cert_sha256", &self.pinned_cert_sha256)
            .field("device_token", &"[REDACTED]")
            .field("device_name", &self.device_name)
            .field("ssh_tunnel", &self.ssh_tunnel)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileCompanionSessionMeta {
    pub device_id: String,
    pub device_label: String,
    pub desktop_version: String,
    pub desktop_name: String,
    pub expires_in_secs: u64,
    pub cert_sha256_hex: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MobileCompanionSnapshot {
    pub bytes: Vec<u8>,
    pub content_type: String,
    pub desktop_width: u32,
    pub desktop_height: u32,
    pub frame_seq: u64,
    pub input_epoch: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum MobileApprovalKind {
    AgentStep,
    McpCall,
}

impl From<MobileApprovalKind> for PendingApprovalKind {
    fn from(k: MobileApprovalKind) -> Self {
        match k {
            MobileApprovalKind::AgentStep => Self::AgentStep,
            MobileApprovalKind::McpCall => Self::McpCall,
        }
    }
}

/// Foreign callback trait implemented in Swift (iOS) or Kotlin (Android) to receive real-time
/// Companion Bridge WebSocket events and immediate fail-closed Security Vault lock notifications.
#[uniffi::export(with_foreign)]
pub trait MobileCompanionObserver: Send + Sync {
    /// Delivers a canonical JSON `CompanionStreamEvent` (`event_type` matches the JSON `"type"`
    /// discriminator: `companion_hello`, `approval_queue_update`, `agent_run_update`, etc.).
    fn on_event_json(&self, event_type: String, payload_json: String);
    /// Fired immediately whenever the desktop Security Vault locks (HTTP `423 Locked`, WS close
    /// code `4423`, or `bridge_disconnect` with `reason == "vault_locked"`).
    fn on_vault_locked(&self, reason: String);
    /// Fired when the real-time Companion WebSocket closes for any reason.
    fn on_disconnected(&self, close_code: Option<u16>, reason: String);
}

struct StreamState {
    stream_gen: u64,
    shutdown_tx: Option<watch::Sender<bool>>,
    observer: Option<Arc<dyn MobileCompanionObserver>>,
}

/// Authenticated TLS 1.3 + channel-bound mutual HMAC-SHA256 Mobile AI Co-Pilot Companion Bridge
/// client wrapping `versyxdesk_core::companion::CompanionBridgeClient` with zero duplicated crypto.
#[derive(uniffi::Object)]
pub struct MobileCompanionClient {
    client: CompanionBridgeClient,
    stream_state: Arc<Mutex<StreamState>>,
}

impl Drop for MobileCompanionClient {
    fn drop(&mut self) {
        if let Ok(mut st) = self.stream_state.lock()
            && let Some(tx) = st.shutdown_tx.take()
        {
            let _ = tx.send(true);
        }
    }
}

fn companion_event_type(ev: &CompanionStreamEvent) -> &'static str {
    match ev {
        CompanionStreamEvent::CompanionHello { .. } => "companion_hello",
        CompanionStreamEvent::SessionListChanged { .. } => "session_list_changed",
        CompanionStreamEvent::SessionUpdate { .. } => "session_update",
        CompanionStreamEvent::ThreadUpdated { .. } => "thread_updated",
        CompanionStreamEvent::ThreadDeleted { .. } => "thread_deleted",
        CompanionStreamEvent::AgentRunUpdate { .. } => "agent_run_update",
        CompanionStreamEvent::AgentStepUpdate { .. } => "agent_step_update",
        CompanionStreamEvent::AgentLeaseUpdate { .. } => "agent_lease_update",
        CompanionStreamEvent::CoopBoardUpdate { .. } => "coop_board_update",
        CompanionStreamEvent::ApprovalQueueUpdate { .. } => "approval_queue_update",
        CompanionStreamEvent::RegionWatcherUpdate { .. } => "region_watcher_update",
        CompanionStreamEvent::RegionWatcherTriggered { .. } => "region_watcher_triggered",
        CompanionStreamEvent::TelemetryUpdate { .. } => "telemetry_update",
        CompanionStreamEvent::BridgeDisconnect { .. } => "bridge_disconnect",
    }
}

impl MobileCompanionClient {
    fn map_err_and_notify(&self, err: CompanionClientError) -> MobileError {
        if let CompanionClientError::VaultLocked(ref reason) = err {
            let obs = {
                let mut st = self.stream_state.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(tx) = st.shutdown_tx.take() {
                    let _ = tx.send(true);
                }
                st.observer.clone()
            };
            if let Some(observer) = obs {
                observer.on_vault_locked(reason.clone());
            }
        }
        MobileError::from(err)
    }

    fn to_json<T: serde::Serialize>(&self, value: &T) -> Result<String, MobileError> {
        serde_json::to_string(value).map_err(|e| MobileError::Internal {
            detail: format!("Failed serializing Companion response: {e}"),
        })
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl MobileCompanionClient {
    /// Connects to a desktop Companion Bridge (directly over TLS 1.3 or through an optional SSH
    /// jump-host tunnel), enforces mandatory SHA-256 certificate pinning, and completes channel-bound
    /// mutual HMAC-SHA256 authentication (`VXDC-AUTH-V1` / `VXDC-SERVER-V1`).
    #[uniffi::constructor]
    pub async fn connect(config: MobileCompanionConfig) -> Result<Arc<Self>, MobileError> {
        versyxdesk_core::ensure_rustls_crypto_provider();
        let host = config.host.trim().to_string();
        if host.is_empty() {
            return Err(MobileError::invalid("Companion Bridge host cannot be empty."));
        }
        if config.port == 0 {
            return Err(MobileError::invalid(
                "Companion Bridge port must be in 1..=65535.",
            ));
        }
        if config.pinned_cert_sha256.trim().is_empty() {
            return Err(MobileError::invalid(
                "Pinned TLS SHA-256 certificate fingerprint is mandatory for Companion Bridge.",
            ));
        }
        let ssh_tunnel = match config.ssh_tunnel {
            Some(ssh) => Some(SshTunnelConfig::try_from(ssh)?),
            None => None,
        };
        let core_cfg = CompanionClientConfig {
            host,
            port: config.port,
            pinned_cert_sha256: config.pinned_cert_sha256,
            device_token: Zeroizing::new(config.device_token),
            device_name: config.device_name,
            ssh_tunnel,
        };
        let client = CompanionBridgeClient::connect(core_cfg)
            .await
            .map_err(MobileError::from)?;
        Ok(Arc::new(Self {
            client,
            stream_state: Arc::new(Mutex::new(StreamState {
                stream_gen: 0,
                shutdown_tx: None,
                observer: None,
            })),
        }))
    }

    pub fn meta(&self) -> MobileCompanionSessionMeta {
        let m = self.client.meta();
        MobileCompanionSessionMeta {
            device_id: m.device_id.clone(),
            device_label: m.device_label.clone(),
            desktop_version: m.desktop_version.clone(),
            desktop_name: m.desktop_name.clone(),
            expires_in_secs: m.expires_in_secs,
            cert_sha256_hex: encode_hex32(&m.cert_sha256),
        }
    }

    /// Opens the real-time multiplexed WebSocket stream (`/companion/v1/events/ws`) and forwards
    /// live approval, run, thread, board, watcher, and Vault-lock events to `observer`.
    pub async fn start_events_stream(
        &self,
        observer: Arc<dyn MobileCompanionObserver>,
    ) -> Result<(), MobileError> {
        let mut ws = self
            .client
            .connect_events_ws()
            .await
            .map_err(|e| self.map_err_and_notify(e))?;

        let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
        let my_gen = {
            let mut st = self.stream_state.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(prev) = st.shutdown_tx.take() {
                let _ = prev.send(true);
            }
            st.stream_gen = st.stream_gen.wrapping_add(1);
            st.shutdown_tx = Some(shutdown_tx);
            st.observer = Some(observer.clone());
            st.stream_gen
        };
        let state_ref = self.stream_state.clone();

        tokio::spawn(async move {
            let is_current = || {
                state_ref
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .stream_gen
                    == my_gen
            };
            let mut vault_lock_reported = false;
            loop {
                tokio::select! {
                    biased;
                    changed = shutdown_rx.changed() => {
                        if changed.is_err() || *shutdown_rx.borrow() {
                            ws.close().await;
                            break;
                        }
                    }
                    frame = ws.next_event_or_close() => {
                        if !is_current() {
                            ws.close().await;
                            break;
                        }
                        match frame {
                            Ok(CompanionWsFrame::Event(ev)) => {
                                let is_vault_lock = matches!(
                                    *ev,
                                    CompanionStreamEvent::BridgeDisconnect {
                                        reason: CompanionDisconnectReason::VaultLocked
                                    }
                                );
                                let ev_type = companion_event_type(&ev).to_string();
                                if let Ok(json) = serde_json::to_string(&*ev) {
                                    observer.on_event_json(ev_type, json);
                                }
                                if is_vault_lock {
                                    vault_lock_reported = true;
                                    observer.on_vault_locked(
                                        CompanionDisconnectReason::VaultLocked
                                            .close_text()
                                            .to_string(),
                                    );
                                }
                            }
                            Ok(CompanionWsFrame::Closed { code, reason }) => {
                                if code == Some(COMPANION_WS_CLOSE_VAULT_LOCKED)
                                    && !vault_lock_reported
                                {
                                    let msg = if reason.is_empty() {
                                        CompanionDisconnectReason::VaultLocked
                                            .close_text()
                                            .to_string()
                                    } else {
                                        reason.clone()
                                    };
                                    observer.on_vault_locked(msg);
                                }
                                observer.on_disconnected(code, reason);
                                break;
                            }
                            Err(err) => {
                                if let CompanionClientError::VaultLocked(ref msg) = err
                                    && !vault_lock_reported
                                {
                                    observer.on_vault_locked(msg.clone());
                                }
                                observer.on_disconnected(None, err.to_string());
                                break;
                            }
                        }
                    }
                }
            }
        });

        Ok(())
    }

    pub fn stop_events_stream(&self) {
        if let Ok(mut st) = self.stream_state.lock() {
            st.stream_gen = st.stream_gen.wrapping_add(1);
            if let Some(tx) = st.shutdown_tx.take() {
                let _ = tx.send(true);
            }
            st.observer = None;
        }
    }

    pub async fn logout(&self) -> Result<(), MobileError> {
        self.stop_events_stream();
        self.client
            .logout()
            .await
            .map_err(|e| self.map_err_and_notify(e))
    }

    pub async fn summary_json(&self) -> Result<String, MobileError> {
        let res = self
            .client
            .summary()
            .await
            .map_err(|e| self.map_err_and_notify(e))?;
        self.to_json(&res)
    }

    pub async fn session_detail_json(&self, session_id: String) -> Result<String, MobileError> {
        let res = self
            .client
            .session_detail(&session_id)
            .await
            .map_err(|e| self.map_err_and_notify(e))?;
        self.to_json(&res)
    }

    pub async fn list_threads_json(
        &self,
        host_id: Option<String>,
        include_archived: bool,
    ) -> Result<String, MobileError> {
        let res = self
            .client
            .list_threads(host_id.as_deref(), include_archived)
            .await
            .map_err(|e| self.map_err_and_notify(e))?;
        self.to_json(&res)
    }

    pub async fn create_thread_json(
        &self,
        host_id: String,
        title: Option<String>,
    ) -> Result<String, MobileError> {
        let res = self
            .client
            .create_thread(&host_id, title.as_deref())
            .await
            .map_err(|e| self.map_err_and_notify(e))?;
        self.to_json(&res)
    }

    pub async fn get_thread_json(&self, thread_id: String) -> Result<String, MobileError> {
        let res = self
            .client
            .get_thread(&thread_id)
            .await
            .map_err(|e| self.map_err_and_notify(e))?;
        self.to_json(&res)
    }

    pub async fn patch_thread_json(
        &self,
        thread_id: String,
        title: Option<String>,
        archived: Option<bool>,
    ) -> Result<String, MobileError> {
        let res = self
            .client
            .patch_thread(&thread_id, title.as_deref(), archived)
            .await
            .map_err(|e| self.map_err_and_notify(e))?;
        self.to_json(&res)
    }

    pub async fn delete_thread(&self, thread_id: String) -> Result<(), MobileError> {
        self.client
            .delete_thread(&thread_id)
            .await
            .map_err(|e| self.map_err_and_notify(e))
    }

    pub async fn branch_thread_json(
        &self,
        thread_id: String,
        message_id: String,
        title: Option<String>,
    ) -> Result<String, MobileError> {
        let res = self
            .client
            .branch_thread(&thread_id, &message_id, title.as_deref())
            .await
            .map_err(|e| self.map_err_and_notify(e))?;
        self.to_json(&res)
    }

    pub async fn send_thread_message_json(
        &self,
        thread_id: String,
        request_json: String,
    ) -> Result<String, MobileError> {
        let req: CompanionSendThreadMessageRequest = serde_json::from_str(&request_json)
            .map_err(|e| MobileError::invalid(format!("Invalid send-thread request JSON: {e}")))?;
        let res = self
            .client
            .send_thread_message(&thread_id, &req)
            .await
            .map_err(|e| self.map_err_and_notify(e))?;
        self.to_json(&res)
    }

    pub async fn list_playbooks_json(
        &self,
        host_id: Option<String>,
    ) -> Result<String, MobileError> {
        let res = self
            .client
            .list_playbooks(host_id.as_deref())
            .await
            .map_err(|e| self.map_err_and_notify(e))?;
        self.to_json(&res)
    }

    pub async fn run_playbook_json(
        &self,
        playbook_id: String,
        request_json: String,
    ) -> Result<String, MobileError> {
        let request_json = Zeroizing::new(request_json);
        let req = ZeroizingPlaybookRequest(
            serde_json::from_str(&request_json).map_err(|e| {
                MobileError::invalid(format!("Invalid run-playbook request JSON: {e}"))
            })?,
        );
        let res = self
            .client
            .run_playbook(&playbook_id, &req.0)
            .await
            .map_err(|e| self.map_err_and_notify(e))?;
        self.to_json(&res)
    }

    pub async fn list_runs_json(
        &self,
        session_id: Option<String>,
        include_history: bool,
    ) -> Result<String, MobileError> {
        let res = self
            .client
            .list_runs(session_id.as_deref(), include_history)
            .await
            .map_err(|e| self.map_err_and_notify(e))?;
        self.to_json(&res)
    }

    pub async fn get_run_json(
        &self,
        run_id: String,
        include_screenshots: bool,
    ) -> Result<String, MobileError> {
        let res = self
            .client
            .get_run(&run_id, include_screenshots)
            .await
            .map_err(|e| self.map_err_and_notify(e))?;
        self.to_json(&res)
    }

    pub async fn get_coop_json(&self, session_id: String) -> Result<String, MobileError> {
        let res = self
            .client
            .get_coop(&session_id)
            .await
            .map_err(|e| self.map_err_and_notify(e))?;
        self.to_json(&res)
    }

    pub async fn post_coop_note_json(
        &self,
        session_id: String,
        text: String,
        author: Option<String>,
    ) -> Result<String, MobileError> {
        let req = CompanionPostCoopNoteRequest { text, author };
        let res = self
            .client
            .post_coop_note(&session_id, &req)
            .await
            .map_err(|e| self.map_err_and_notify(e))?;
        self.to_json(&res)
    }

    pub async fn list_approvals_json(&self) -> Result<String, MobileError> {
        let res = self
            .client
            .list_approvals()
            .await
            .map_err(|e| self.map_err_and_notify(e))?;
        self.to_json(&res)
    }

    pub async fn get_snapshot(
        &self,
        session_id: String,
        max_width: Option<u32>,
        format: Option<String>,
        with_grid: bool,
    ) -> Result<MobileCompanionSnapshot, MobileError> {
        let snap = self
            .client
            .get_snapshot(&session_id, max_width, format.as_deref(), with_grid)
            .await
            .map_err(|e| self.map_err_and_notify(e))?;
        Ok(MobileCompanionSnapshot {
            bytes: snap.bytes,
            content_type: snap.content_type,
            desktop_width: snap.desktop_width,
            desktop_height: snap.desktop_height,
            frame_seq: snap.frame_seq,
            input_epoch: snap.input_epoch,
        })
    }

    pub async fn resolve_approval(
        &self,
        kind: MobileApprovalKind,
        session_id: Option<String>,
        item_id: String,
        approved: bool,
    ) -> Result<(), MobileError> {
        let req = CompanionResolveApprovalRequest {
            kind: kind.into(),
            session_id,
            item_id,
            approved,
        };
        self.client
            .resolve_approval(&req)
            .await
            .map_err(|e| self.map_err_and_notify(e))
    }

    pub async fn take_over_session_json(&self, session_id: String) -> Result<String, MobileError> {
        let res = self
            .client
            .take_over_session(&session_id)
            .await
            .map_err(|e| self.map_err_and_notify(e))?;
        self.to_json(&res)
    }

    pub async fn stop_runs_json(
        &self,
        session_id: Option<String>,
        run_id: Option<String>,
        all: bool,
    ) -> Result<String, MobileError> {
        let req = CompanionStopRunRequest {
            session_id,
            run_id,
            all,
        };
        let res = self
            .client
            .stop_runs(&req)
            .await
            .map_err(|e| self.map_err_and_notify(e))?;
        self.to_json(&res)
    }
}
