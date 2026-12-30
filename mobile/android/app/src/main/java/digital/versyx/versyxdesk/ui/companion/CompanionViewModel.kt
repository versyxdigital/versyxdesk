package digital.versyx.versyxdesk.ui.companion

import digital.versyx.versyxdesk.companion.CompanionAgentRunDto
import digital.versyx.versyxdesk.companion.CompanionApprovalDto
import digital.versyx.versyxdesk.companion.CompanionApprovalsEnvelope
import digital.versyxdesk.versyxdesk.companion.CompanionConversationThreadDto
import digital.versyxdesk.versyxdesk.companion.CompanionCoopBoardDto
import digital.versyxdesk.versyxdesk.companion.CompanionCoopSnapshotDto
import digital.versyxdesk.versyxdesk.companion.CompanionHostDto
import digital.versyxdesk.versyxdesk.companion.CompanionJson
import digital.versyxdesk.versyxdesk.companion.CompanionPlaybookDto
import digital.versyxdesk.versyxdesk.companion.CompanionPlaybooksEnvelope
import digital.versyxdesk.versyxdesk.companion.CompanionRunPlaybookRequestDto
import digital.versyxdesk.versyxdesk.companion.CompanionSendMessageRequestDto
import digital.versyxdesk.versyxdesk.companion.CompanionSessionDto
import digital.versyxdesk.versyxdesk.companion.CompanionSummaryDto
import digital.versyxdesk.versyxdesk.companion.CompanionThreadEnvelope
import digital.versyxdesk.versyxdesk.companion.CompanionThreadSummaryDto
import digital.versyxdesk.versyxdesk.companion.CompanionThreadsEnvelope
import digital.versyxdesk.versyxdesk.companion.CompanionWatcherAlertDto
import digital.versyxdesk.versyxdesk.companion.CompanionWsApprovalsDto
import digital.versyxdesk.versyxdesk.companion.CompanionWsBoardUpdateDto
import digital.versyxdesk.versyxdesk.companion.CompanionWsBridgeDisconnectDto
import digital.versyxdesk.versyxdesk.companion.CompanionWsHelloDto
import digital.versyxdesk.versyxdesk.companion.CompanionWsRunUpdateDto
import digital.versyxdesk.versyxdesk.companion.CompanionWsThreadUpdatedDto
import digital.versyxdesk.versyxdesk.companion.CompanionWsWatcherAlertDto
import digital.versyxdesk.versyxdesk.core.CompanionClientHandle
import digital.versyx.versyxdesk.core.CompanionConnectConfig
import digital.versyx.versyxdesk.core.CompanionEventCallbacks
import digital.versyxdesk.versyxdesk.core.CompanionSessionMetaInfo
import digital.versyx.versyxdesk.core.CompanionSnapshotResult
import digital.versyx.versyxdesk.core.CoreBridgeException
import digital.versyxdesk.versyxdesk.core.MobileCoreBridge
import digital.versyxdesk.versyxdesk.core.ParsedCompanionPairing
import digital.versyx.versyxdesk.core.SavedCompanionBridge
import digital.versyxdesk.versyxdesk.notifications.CompanionNotificationManager
import digital.versyx.versyxdesk.vault.BiometricVaultManager
import digital.versyx.versyxdesk.vault.VaultLockState
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.Closeable
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import java.util.TimeZone

enum class CompanionConnectionState {
    IDLE,
    CONNECTING,
    CONNECTED,
    DESKTOP_VAULT_LOCKED,
    ERROR,
}

data class CompanionUiState(
    val pairedBridges: List<SavedCompanionBridge> = emptyList(),
    val activeBridgeId: String? = null,
    val connectionState: CompanionConnectionState = CompanionConnectionState.IDLE,
    val sessionMeta: CompanionSessionMetaInfo? = null,
    val hosts: List<CompanionHostDto> = emptyList(),
    val sessions: List<CompanionSessionDto> = emptyList(),
    val activeRuns: List<CompanionAgentRunDto> = emptyList(),
    val pendingApprovals: List<CompanionApprovalDto> = emptyList(),
    val approvalSnapshots: Map<String, CompanionSnapshotResult> = emptyMap(),
    val threads: List<CompanionThreadSummaryDto> = emptyList(),
    val activeThread: CompanionConversationThreadDto? = null,
    val playbooks: List<CompanionPlaybookDto> = emptyList(),
    val coopBoardBySessionId: Map<String, CompanionCoopBoardDto> = emptyMap(),
    val recentAlerts: List<CompanionWatcherAlertDto> = emptyList(),
    val showPlaybooksSheet: Boolean = false,
    val statusBanner: String? = null,
    val errorBanner: String? = null,
    val vaultLockedReason: String? = null,
) {
    val activeBridge: SavedCompanionBridge?
        get() = pairedBridges.firstOrNull { it.id == activeBridgeId } ?: pairedBridges.firstOrNull()
}

/**
 * ViewModel orchestrating paired desktop VersyxDesk AI Co-Pilot Companion Bridges (`TLS 1.3` +
 * channel-bound mutual HMAC-SHA256 `VXDC-AUTH-V1`/`VXDC-SERVER-V1`).
 *
 * Security invariants:
 * - Immediately wipes all live threads, runs, approvals, snapshots, and Shared Board entries from
 *   RAM whenever the desktop Vault locks (`423 Locked` / WS `4423`) OR the local mobile Vault locks.
 * - Never persists Companion tokens outside Android Keystore `vault.vxdenc`.
 */
class CompanionViewModel(
    private val coreBridge: MobileCoreBridge,
    private val vaultManager: BiometricVaultManager,
    private val notificationManager: CompanionNotificationManager? = null,
    private val notificationsEnabledProvider: () -> Boolean = { true },
) : Closeable {

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)

    private val _uiState = MutableStateFlow(CompanionUiState())
    val uiState: StateFlow<CompanionUiState> = _uiState.asStateFlow()

    @Volatile
    private var activeClient: CompanionClientHandle? = null

    init {
        scope.launch {
            vaultManager.snapshot.collect { snap ->
                if (snap.lockState !is VaultLockState.Unlocked) {
                    wipeSensitiveStateAndDisconnect(
                        nextState = CompanionConnectionState.IDLE,
                        lockReason = null,
                    )
                    _uiState.update { it.copy(pairedBridges = emptyList(), activeBridgeId = null) }
                } else {
                    val bridges = snap.companions
                    val prevActiveId = _uiState.value.activeBridgeId
                    val resolvedId = prevActiveId?.takeIf { id -> bridges.any { it.id == id } }
                        ?: bridges.firstOrNull()?.id
                    _uiState.update {
                        it.copy(
                            pairedBridges = bridges,
                            activeBridgeId = resolvedId,
                        )
                    }
                }
            }
        }
    }

    /** Saves a scanned `versyxdesk://companion?...` pairing into Android Keystore Vault and connects. */
    fun pairFromUri(pairing: ParsedCompanionPairing): Result<SavedCompanionBridge> {
        val fp = runCatching { coreBridge.normalizeCertFingerprint(pairing.fingerprint) }
            .getOrElse { return Result.failure(it) }
        val bridge = SavedCompanionBridge(
            name = pairing.name?.takeIf { it.isNotBlank() } ?: pairing.host,
            host = pairing.host.trim(),
            port = pairing.port.coerceIn(1, 65535),
            pinnedCertSha256 = fp,
            deviceToken = pairing.token,
            deviceName = pairing.device ?: "VersyxDesk Android",
            tunnelSshRecommended = pairing.tunnelSsh,
            pairedAtIso = utcNowIso(),
        )
        val saved = vaultManager.upsertCompanion(bridge)
        saved.onSuccess { stored ->
            _uiState.update {
                it.copy(
                    activeBridgeId = stored.id,
                    statusBanner = "Paired with ${stored.name}",
                    errorBanner = null,
                )
            }
            connectToBridge(stored)
        }.onFailure { err ->
            _uiState.update { it.copy(errorBanner = err.message ?: "Unable to save Companion pairing.") }
        }
        return saved
    }

    fun selectAndConnectBridge(bridgeId: String) {
        val bridge = _uiState.value.pairedBridges.firstOrNull { it.id == bridgeId } ?: return
        _uiState.update { it.copy(activeBridgeId = bridge.id, errorBanner = null) }
        connectToBridge(bridge)
    }

    fun connectActiveBridge() {
        val bridge = _uiState.value.activeBridge ?: return
        connectToBridge(bridge)
    }

    fun removeBridge(bridgeId: String) {
        if (_uiState.value.activeBridgeId == bridgeId) {
            disconnectClientOnly()
            wipeSensitiveStateAndDisconnect(CompanionConnectionState.IDLE, null)
        }
        vaultManager.deleteCompanion(bridgeId)
    }

    fun disconnectActiveBridge() {
        val client = activeClient
        activeClient = null
        scope.launch {
            withContext(Dispatchers.IO) {
                runCatching { client?.logout() }
                runCatching { client?.close() }
            }
        }
        wipeSensitiveStateAndDisconnect(CompanionConnectionState.IDLE, null)
    }

    fun refreshAll() {
        val client = activeClient ?: return
        scope.launch {
            runCompanionCall {
                val summaryRaw = withContext(Dispatchers.IO) { client.summaryJson() }
                val summary = CompanionJson.decodeFromString(CompanionSummaryDto.serializer(), summaryRaw)
                if (summary.vaultLocked) {
                    handleDesktopVaultLocked("Desktop Security Vault is locked.")
                    return@runCompanionCall
                }
                val threadsRaw = withContext(Dispatchers.IO) { client.listThreadsJson(null, false) }
                val threads = runCatching {
                    CompanionJson.decodeFromString(CompanionThreadsEnvelope.serializer(), threadsRaw).threads
                }.getOrDefault(emptyList())

                val playbooksRaw = withContext(Dispatchers.IO) { client.listPlaybooksJson(null) }
                val playbooks = runCatching {
                    CompanionJson.decodeFromString(CompanionPlaybooksEnvelope.serializer(), playbooksRaw).playbooks
                }.getOrDefault(emptyList())

                _uiState.update {
                    it.copy(
                        connectionState = CompanionConnectionState.CONNECTED,
                        hosts = summary.hosts,
                        sessions = summary.sessions,
                        activeRuns = summary.activeRuns,
                        pendingApprovals = summary.pendingApprovals,
                        recentAlerts = summary.recentAlerts,
                        threads = threads,
                        playbooks = playbooks,
                        vaultLockedReason = null,
                        errorBanner = null,
                    )
                }
                fetchSnapshotsForApprovals(client, summary.pendingApprovals)
            }
        }
    }

    fun openThread(threadId: String) {
        val client = activeClient ?: return
        scope.launch {
            runCompanionCall {
                val raw = withContext(Dispatchers.IO) { client.getThreadJson(threadId) }
                val thread = CompanionJson.decodeFromString(CompanionThreadEnvelope.serializer(), raw).thread
                _uiState.update { it.copy(activeThread = thread) }
                val matchingSession = _uiState.value.sessions.firstOrNull { it.hostId == thread.hostId }
                if (matchingSession != null) {
                    loadCoopBoard(matchingSession.sessionId)
                }
            }
        }
    }

    fun closeActiveThread() {
        _uiState.update { it.copy(activeThread = null) }
    }

    fun createThread(hostId: String, title: String? = null) {
        val client = activeClient ?: return
        scope.launch {
            runCompanionCall {
                val raw = withContext(Dispatchers.IO) { client.createThreadJson(hostId, title) }
                val thread = CompanionJson.decodeFromString(CompanionThreadEnvelope.serializer(), raw).thread
                _uiState.update { it.copy(activeThread = thread) }
                refreshAll()
            }
        }
    }

    fun branchThread(threadId: String, messageId: String, title: String? = null) {
        val client = activeClient ?: return
        scope.launch {
            runCompanionCall {
                val raw = withContext(Dispatchers.IO) { client.branchThreadJson(threadId, messageId, title) }
                val branched = CompanionJson.decodeFromString(CompanionThreadEnvelope.serializer(), raw).thread
                _uiState.update {
                    it.copy(
                        activeThread = branched,
                        statusBanner = "Branched thread: ${branched.title}",
                    )
                }
                refreshAll()
            }
        }
    }

    fun sendThreadMessage(
        threadId: String,
        goal: String,
        replyToMessageId: String? = null,
        targetAgentLabel: String? = null,
    ) {
        val client = activeClient ?: return
        val trimmed = goal.trim()
        if (trimmed.isEmpty()) return
        val activeHostId = _uiState.value.activeThread?.hostId
        val sessionId = _uiState.value.sessions.firstOrNull { it.hostId == activeHostId }?.sessionId
        val reqJson = CompanionJson.encodeToString(
            CompanionSendMessageRequestDto.serializer(),
            CompanionSendMessageRequestDto(
                sessionId = sessionId,
                goal = trimmed,
                replyToMessageId = replyToMessageId,
                targetAgentLabel = targetAgentLabel,
            ),
        )
        scope.launch {
            runCompanionCall {
                withContext(Dispatchers.IO) { client.sendThreadMessageJson(threadId, reqJson) }
                openThread(threadId)
            }
        }
    }

    fun openPlaybooksSheet() {
        _uiState.update { it.copy(showPlaybooksSheet = true) }
    }

    fun dismissPlaybooksSheet() {
        _uiState.update { it.copy(showPlaybooksSheet = false) }
    }

    fun runPlaybook(
        playbook: CompanionPlaybookDto,
        params: Map<String, String>,
        sessionId: String? = null,
        threadId: String? = null,
    ) {
        val client = activeClient ?: return
        val resolvedSessionId = sessionId
            ?: _uiState.value.sessions.firstOrNull { playbook.hostId == null || it.hostId == playbook.hostId }?.sessionId
        val reqJson = CompanionJson.encodeToString(
            CompanionRunPlaybookRequestDto.serializer(),
            CompanionRunPlaybookRequestDto(
                sessionId = resolvedSessionId,
                threadId = threadId ?: _uiState.value.activeThread?.id,
                params = params,
                allowCrossHost = playbook.hostId == null,
            ),
        )
        scope.launch {
            runCompanionCall {
                withContext(Dispatchers.IO) { client.runPlaybookJson(playbook.id, reqJson) }
                _uiState.update {
                    it.copy(
                        showPlaybooksSheet = false,
                        statusBanner = "Started Playbook: ${playbook.name}",
                    )
                }
                refreshAll()
            }
        }
    }

    fun resolveApproval(approval: CompanionApprovalDto, approved: Boolean) {
        val client = activeClient ?: return
        scope.launch {
            runCompanionCall {
                withContext(Dispatchers.IO) {
                    client.resolveApproval(
                        kind = approval.approvalKind(),
                        sessionId = approval.sessionId.takeIf { it.isNotBlank() },
                        itemId = approval.itemId,
                        approved = approved,
                    )
                }
                _uiState.update { prev ->
                    prev.copy(
                        pendingApprovals = prev.pendingApprovals.filterNot { it.itemId == approval.itemId },
                        approvalSnapshots = prev.approvalSnapshots - approval.itemId,
                        statusBanner = if (approved) "Approved action" else "Denied action",
                    )
                }
            }
        }
    }

    fun takeOverSession(sessionId: String) {
        val client = activeClient ?: return
        scope.launch {
            runCompanionCall {
                withContext(Dispatchers.IO) { client.takeOverSessionJson(sessionId) }
                _uiState.update { it.copy(statusBanner = "Human took over session — AI paused.") }
                refreshAll()
            }
        }
    }

    fun stopAllRuns() {
        val client = activeClient ?: return
        scope.launch {
            runCompanionCall {
                withContext(Dispatchers.IO) { client.stopRunsJson(sessionId = null, runId = null, all = true) }
                _uiState.update {
                    it.copy(
                        activeRuns = emptyList(),
                        statusBanner = "Stopped all active AI Co-Pilot runs.",
                    )
                }
                refreshAll()
            }
        }
    }

    fun postCoopNote(sessionId: String, text: String) {
        val client = activeClient ?: return
        val trimmed = text.trim()
        if (trimmed.isEmpty()) return
        scope.launch {
            runCompanionCall {
                withContext(Dispatchers.IO) {
                    client.postCoopNoteJson(sessionId, trimmed, "Human (Mobile)")
                }
                loadCoopBoard(sessionId)
            }
        }
    }

    fun clearBanners() {
        _uiState.update { it.copy(statusBanner = null, errorBanner = null) }
    }

    /** Handles live Companion WS events (public for deterministic unit tests). */
    fun handleStreamEvent(eventType: String, payloadJson: String) {
        when (eventType) {
            "companion_hello" -> {
                runCatching { CompanionJson.decodeFromString(CompanionWsHelloDto.serializer(), payloadJson) }
                    .onSuccess { hello ->
                        _uiState.update {
                            it.copy(
                                connectionState = CompanionConnectionState.CONNECTED,
                                sessions = hello.sessions,
                                activeRuns = hello.activeRuns,
                                pendingApprovals = hello.pendingApprovals,
                                recentAlerts = hello.recentAlerts,
                            )
                        }
                        activeClient?.let { c ->
                            scope.launch { fetchSnapshotsForApprovals(c, hello.pendingApprovals) }
                        }
                    }
            }

            "approval_queue_update" -> {
                runCatching { CompanionJson.decodeFromString(CompanionWsApprovalsDto.serializer(), payloadJson) }
                    .onSuccess { upd ->
                        val prevIds = _uiState.value.pendingApprovals.map { it.itemId }.toSet()
                        val newlyAdded = upd.approvals.filter { it.itemId !in prevIds }
                        _uiState.update { it.copy(pendingApprovals = upd.approvals) }
                        if (newlyAdded.isNotEmpty() && notificationsEnabledProvider()) {
                            notificationManager?.notifyPendingApproval(
                                hostName = newlyAdded.first().hostName,
                                pendingCount = upd.approvals.size,
                            )
                        }
                        activeClient?.let { c ->
                            scope.launch { fetchSnapshotsForApprovals(c, upd.approvals) }
                        }
                    }
            }

            "agent_run_update" -> {
                runCatching { CompanionJson.decodeFromString(CompanionWsRunUpdateDto.serializer(), payloadJson) }
                    .onSuccess { upd ->
                        _uiState.update { prev ->
                            val without = prev.activeRuns.filterNot { it.runId == upd.run.runId }
                            val isActive = upd.run.status.equals("running", ignoreCase = true) ||
                                upd.run.status.equals("awaiting_approval", ignoreCase = true) ||
                                upd.run.status.equals("awaitingApproval", ignoreCase = true)
                            prev.copy(activeRuns = if (isActive) listOf(upd.run) + without else without)
                        }
                    }
            }

            "coop_board_update" -> {
                runCatching { CompanionJson.decodeFromString(CompanionWsBoardUpdateDto.serializer(), payloadJson) }
                    .onSuccess { upd ->
                        _uiState.update { prev ->
                            prev.copy(coopBoardBySessionId = prev.coopBoardBySessionId + (upd.sessionId to upd.board))
                        }
                    }
            }

            "region_watcher_triggered" -> {
                runCatching { CompanionJson.decodeFromString(CompanionWsWatcherAlertDto.serializer(), payloadJson) }
                    .onSuccess { upd ->
                        _uiState.update { prev ->
                            val updated = (listOf(upd.alert) + prev.recentAlerts.filterNot { it.alertId == upd.alert.alertId }).take(25)
                            prev.copy(recentAlerts = updated)
                        }
                        if (notificationsEnabledProvider()) {
                            notificationManager?.notifyWatcherAlert(
                                hostName = upd.alert.hostName,
                                watcherName = upd.alert.watcherName,
                            )
                        }
                    }
            }

            "thread_updated" -> {
                runCatching { CompanionJson.decodeFromString(CompanionWsThreadUpdatedDto.serializer(), payloadJson) }
                    .onSuccess { upd ->
                        _uiState.update { prev ->
                            val merged = listOf(upd.thread) + prev.threads.filterNot { it.id == upd.thread.id }
                            val updatedActive = if (prev.activeThread?.id == upd.thread.id && upd.latestMessage != null) {
                                val existingMsgs = prev.activeThread.messages.filterNot { it.id == upd.latestMessage.id }
                                prev.activeThread.copy(
                                    title = upd.thread.title,
                                    updatedAt = upd.thread.updatedAt,
                                    messages = existingMsgs + upd.latestMessage,
                                )
                            } else {
                                prev.activeThread
                            }
                            prev.copy(threads = merged, activeThread = updatedActive)
                        }
                    }
            }

            "bridge_disconnect" -> {
                val reason = runCatching {
                    CompanionJson.decodeFromString(CompanionWsBridgeDisconnectDto.serializer(), payloadJson).reason
                }.getOrDefault("")
                if (reason.equals("vault_locked", ignoreCase = true)) {
                    handleDesktopVaultLocked("Desktop Security Vault locked.")
                } else {
                    wipeSensitiveStateAndDisconnect(CompanionConnectionState.IDLE, null)
                }
            }
        }
    }

    /** Fail-closed Vault Lock wipe (`HTTP 423` / `WS 4423` / `bridge_disconnect`). */
    fun handleDesktopVaultLocked(reason: String) {
        wipeSensitiveStateAndDisconnect(
            nextState = CompanionConnectionState.DESKTOP_VAULT_LOCKED,
            lockReason = reason.ifBlank { "Desktop Security Vault is locked." },
        )
    }

    private fun connectToBridge(bridge: SavedCompanionBridge) {
        disconnectClientOnly()
        _uiState.update {
            it.copy(
                connectionState = CompanionConnectionState.CONNECTING,
                errorBanner = null,
                vaultLockedReason = null,
            )
        }
        scope.launch {
            try {
                val client = withContext(Dispatchers.IO) {
                    coreBridge.connectCompanion(
                        CompanionConnectConfig(
                            host = bridge.host,
                            port = bridge.port,
                            pinnedCertSha256 = bridge.pinnedCertSha256,
                            deviceToken = bridge.deviceToken,
                            deviceName = bridge.deviceName ?: "VersyxDesk Android",
                            sshTunnel = bridge.sshTunnel,
                        ),
                    )
                }
                activeClient = client
                val meta = client.meta()
                _uiState.update {
                    it.copy(
                        connectionState = CompanionConnectionState.CONNECTED,
                        sessionMeta = meta,
                    )
                }
                withContext(Dispatchers.IO) {
                    client.startEventsStream(
                        object : CompanionEventCallbacks {
                            override fun onEventJson(eventType: String, payloadJson: String) {
                                scope.launch { handleStreamEvent(eventType, payloadJson) }
                            }

                            override fun onVaultLocked(reason: String) {
                                scope.launch { handleDesktopVaultLocked(reason) }
                            }

                            override fun onDisconnected(closeCode: Int?, reason: String) {
                                scope.launch {
                                    if (closeCode == 4423) {
                                        handleDesktopVaultLocked(reason)
                                    } else {
                                        // Fail closed on revocation (4401), expiry (4408), bridge shutdown (1001),
                                        // or transport drop: close handle & wipe sensitive threads/approvals/snapshots.
                                        wipeSensitiveStateAndDisconnect(
                                            nextState = CompanionConnectionState.IDLE,
                                            lockReason = null,
                                        )
                                        _uiState.update {
                                            it.copy(
                                                statusBanner = reason.ifBlank { "Companion disconnected." },
                                            )
                                        }
                                    }
                                }
                            }
                        },
                    )
                }
                refreshAll()
            } catch (e: CoreBridgeException) {
                if (e.kind == CoreBridgeException.Kind.VAULT_LOCKED) {
                    handleDesktopVaultLocked(e.message ?: "Desktop Security Vault is locked.")
                } else {
                    _uiState.update {
                        it.copy(
                            connectionState = CompanionConnectionState.ERROR,
                            errorBanner = e.message ?: "Unable to connect to Companion Bridge.",
                        )
                    }
                }
            } catch (e: Exception) {
                _uiState.update {
                    it.copy(
                        connectionState = CompanionConnectionState.ERROR,
                        errorBanner = e.message ?: "Unable to connect to Companion Bridge.",
                    )
                }
            }
        }
    }

    private suspend fun loadCoopBoard(sessionId: String) {
        val client = activeClient ?: return
        runCompanionCall {
            val raw = withContext(Dispatchers.IO) { client.getCoopJson(sessionId) }
            val snap = CompanionJson.decodeFromString(CompanionCoopSnapshotDto.serializer(), raw)
            _uiState.update { prev ->
                prev.copy(coopBoardBySessionId = prev.coopBoardBySessionId + (sessionId to snap.board))
            }
        }
    }

    private suspend fun fetchSnapshotsForApprovals(
        client: CompanionClientHandle,
        approvals: List<CompanionApprovalDto>,
    ) {
        for (item in approvals.take(4)) {
            if (item.sessionId.isBlank()) continue
            val snap = withContext(Dispatchers.IO) {
                runCatching { client.getSnapshot(item.sessionId, maxWidth = 960, format = "jpeg", withGrid = false) }
                    .getOrNull()
            }
            if (snap != null) {
                _uiState.update { prev ->
                    prev.copy(approvalSnapshots = prev.approvalSnapshots + (item.itemId to snap))
                }
            }
        }
    }

    private suspend fun runCompanionCall(block: suspend () -> Unit) {
        try {
            block()
        } catch (e: CoreBridgeException) {
            if (e.kind == CoreBridgeException.Kind.VAULT_LOCKED) {
                handleDesktopVaultLocked(e.message ?: "Desktop Security Vault is locked.")
            } else {
                _uiState.update { it.copy(errorBanner = e.message ?: "Companion request failed.") }
            }
        } catch (e: Exception) {
            _uiState.update { it.copy(errorBanner = e.message ?: "Companion request failed.") }
        }
    }

    private fun wipeSensitiveStateAndDisconnect(
        nextState: CompanionConnectionState,
        lockReason: String?,
    ) {
        disconnectClientOnly()
        notificationManager?.cancelAll()
        _uiState.update { prev ->
            prev.copy(
                connectionState = nextState,
                sessionMeta = null,
                hosts = emptyList(),
                sessions = emptyList(),
                activeRuns = emptyList(),
                pendingApprovals = emptyList(),
                approvalSnapshots = emptyMap(),
                threads = emptyList(),
                activeThread = null,
                playbooks = emptyList(),
                coopBoardBySessionId = emptyMap(),
                recentAlerts = emptyList(),
                showPlaybooksSheet = false,
                vaultLockedReason = lockReason,
            )
        }
    }

    private fun disconnectClientOnly() {
        val prev = activeClient
        activeClient = null
        runCatching { prev?.close() }
    }

    override fun close() {
        disconnectClientOnly()
        scope.cancel()
    }

    companion object {
        private fun utcNowIso(): String {
            val fmt = SimpleDateFormat("yyyy-MM-dd'T'HH:mm:ss'Z'", Locale.US)
            fmt.timeZone = TimeZone.getTimeZone("UTC")
            return fmt.format(Date())
        }
    }
}
