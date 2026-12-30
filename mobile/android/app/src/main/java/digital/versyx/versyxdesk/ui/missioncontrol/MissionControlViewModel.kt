package digital.versyx.versyxdesk.ui.missioncontrol

import digital.versyx.versyxdesk.core.AppPreferencesStore
import digital.versyx.versyxdesk.core.AppUiPreferences
import digital.versyx.versyxdesk.core.BackupImportData
import digital.versyx.versyxdesk.core.BackupRestoreMode
import digital.versyx.versyxdesk.core.DiscoveredTarget
import digital.versyx.versyxdesk.core.HostReachabilityInfo
import digital.versyx.versyxdesk.core.MobileCoreBridge
import digital.versyx.versyxdesk.core.ParsedCompanionPairing
import digital.versyx.versyxdesk.core.ParsedHostPairing
import digital.versyx.versyxdesk.core.ParsedVersyxUri
import digital.versyx.versyxdesk.core.SavedTarget
import digital.versyx.versyxdesk.core.SshProbeResult
import digital.versyx.versyxdesk.core.TargetProtocol
import digital.versyx.versyxdesk.core.distinctSortedTags
import digital.versyx.versyxdesk.core.groupTargetsByTag
import digital.versyx.versyxdesk.discovery.LocalTailscaleStatus
import digital.versyx.versyxdesk.discovery.NsdHostDiscovery
import digital.versyx.versyxdesk.vault.BackupCoordinator
import digital.versyx.versyxdesk.vault.BiometricVaultManager
import digital.versyx.versyxdesk.vault.VaultLockState
import digital.versyx.versyxdesk.vault.VaultSnapshot
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

data class MissionControlUiState(
    val vaultLockState: VaultLockState = VaultLockState.Initializing,
    val allTargets: List<SavedTarget> = emptyList(),
    val filteredTargets: List<SavedTarget> = emptyList(),
    val groupedTargets: List<Pair<String, List<SavedTarget>>> = emptyList(),
    val distinctTags: List<Pair<String, Int>> = emptyList(),
    val searchQuery: String = "",
    val selectedTag: String? = null,
    val groupByTag: Boolean = false,
    val reachabilityByHostId: Map<String, HostReachabilityInfo> = emptyMap(),
    val isProbingReachability: Boolean = false,
    val discoveredLanHosts: List<DiscoveredTarget> = emptyList(),
    val tailscaleStatus: LocalTailscaleStatus = LocalTailscaleStatus(false),
    val preferences: AppUiPreferences = AppUiPreferences(),
    val editingTarget: SavedTarget? = null,
    val pairingPrefill: ParsedHostPairing? = null,
    val showAddEditSheet: Boolean = false,
    val showVaultSheet: Boolean = false,
    val pendingCompanionPairing: ParsedCompanionPairing? = null,
    val statusBanner: String? = null,
    val errorBanner: String? = null,
    val sshProbing: Boolean = false,
    val backupPreview: BackupImportData? = null,
)

class MissionControlViewModel(
    private val coreBridge: MobileCoreBridge,
    val vaultManager: BiometricVaultManager,
    val backupCoordinator: BackupCoordinator,
    private val preferencesStore: AppPreferencesStore,
    private val nsdDiscovery: NsdHostDiscovery?,
) {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)

    private val _uiState = MutableStateFlow(MissionControlUiState())
    val uiState: StateFlow<MissionControlUiState> = _uiState.asStateFlow()

    private var lanScanJob: Job? = null
    private var pendingDeepLinkUri: String? = null

    init {
        scope.launch {
            combine(
                vaultManager.snapshot,
                preferencesStore.preferencesFlow,
            ) { vaultSnap, prefs -> vaultSnap to prefs }.collect { (vaultSnap, prefs) ->
                applyVaultAndPrefs(vaultSnap, prefs)
                if (vaultSnap.lockState is VaultLockState.Unlocked) {
                    val queued = pendingDeepLinkUri
                    if (queued != null) {
                        pendingDeepLinkUri = null
                        handlePairingUriString(queued)
                    }
                }
            }
        }
        refreshTailscaleStatus()
    }

    private fun applyVaultAndPrefs(vaultSnap: VaultSnapshot, prefs: AppUiPreferences) {
        _uiState.update { prev ->
            val targets = vaultSnap.targets
            val filtered = filterTargets(targets, prev.searchQuery, prev.selectedTag)
            prev.copy(
                vaultLockState = vaultSnap.lockState,
                allTargets = targets,
                filteredTargets = filtered,
                groupedTargets = groupTargetsByTag(filtered),
                distinctTags = distinctSortedTags(targets),
                groupByTag = prefs.groupByTag,
                preferences = prefs,
            )
        }
    }

    fun onSearchQueryChanged(query: String) {
        _uiState.update { prev ->
            val filtered = filterTargets(prev.allTargets, query, prev.selectedTag)
            prev.copy(
                searchQuery = query,
                filteredTargets = filtered,
                groupedTargets = groupTargetsByTag(filtered),
            )
        }
    }

    fun onTagSelected(tag: String?) {
        _uiState.update { prev ->
            val nextTag = if (prev.selectedTag == tag) null else tag
            val filtered = filterTargets(prev.allTargets, prev.searchQuery, nextTag)
            prev.copy(
                selectedTag = nextTag,
                filteredTargets = filtered,
                groupedTargets = groupTargetsByTag(filtered),
            )
        }
    }

    fun onToggleGroupByTag() {
        val next = !_uiState.value.groupByTag
        scope.launch { preferencesStore.setGroupByTag(next) }
    }

    fun openAddTargetSheet(prefill: ParsedHostPairing? = null) {
        refreshTailscaleStatus()
        startLanDiscovery()
        _uiState.update {
            it.copy(
                editingTarget = null,
                pairingPrefill = prefill,
                showAddEditSheet = true,
                errorBanner = null,
            )
        }
    }

    fun openEditTargetSheet(target: SavedTarget) {
        refreshTailscaleStatus()
        startLanDiscovery()
        _uiState.update {
            it.copy(
                editingTarget = target,
                pairingPrefill = null,
                showAddEditSheet = true,
                errorBanner = null,
            )
        }
    }

    fun dismissAddEditSheet() {
        stopLanDiscovery()
        _uiState.update {
            it.copy(
                showAddEditSheet = false,
                editingTarget = null,
                pairingPrefill = null,
                sshProbing = false,
            )
        }
    }

    fun openVaultSheet() {
        _uiState.update { it.copy(showVaultSheet = true, backupPreview = null, errorBanner = null) }
    }

    fun dismissVaultSheet() {
        _uiState.update { it.copy(showVaultSheet = false, backupPreview = null) }
    }

    fun clearBanners() {
        _uiState.update { it.copy(statusBanner = null, errorBanner = null) }
    }

    fun reportError(message: String) {
        _uiState.update { it.copy(errorBanner = message) }
    }

    fun saveTarget(target: SavedTarget): Boolean {
        val normalizedFp = target.pinnedCertSha256?.takeIf { it.isNotBlank() }?.let { raw ->
            runCatching { coreBridge.normalizeCertFingerprint(raw) }
                .onFailure { err ->
                    _uiState.update { it.copy(errorBanner = err.message ?: "Invalid SHA-256 fingerprint.") }
                }
                .getOrNull() ?: return false
        }

        val cleanTarget = target.copy(
            name = target.name.trim().ifBlank { target.hostname.trim() },
            hostname = target.hostname.trim(),
            port = target.port.coerceIn(1, 65535),
            pinnedCertSha256 = normalizedFp,
            macAddress = target.macAddress?.trim()?.ifBlank { null },
            wolBroadcast = target.wolBroadcast?.trim()?.ifBlank { null },
            tags = target.tags.map { it.trim() }.filter { it.isNotEmpty() }.distinct(),
        )

        val result = vaultManager.upsertTarget(cleanTarget)
        return if (result.isSuccess) {
            dismissAddEditSheet()
            _uiState.update { it.copy(statusBanner = "Saved ${cleanTarget.name}") }
            true
        } else {
            _uiState.update { it.copy(errorBanner = result.exceptionOrNull()?.message ?: "Unable to save target.") }
            false
        }
    }

    fun deleteTarget(targetId: String) {
        val result = vaultManager.deleteTarget(targetId)
        if (result.isFailure) {
            _uiState.update { it.copy(errorBanner = result.exceptionOrNull()?.message ?: "Delete failed.") }
        }
    }

    fun probeReachability() {
        val targets = _uiState.value.allTargets
        if (targets.isEmpty() || _uiState.value.isProbingReachability) return
        _uiState.update { it.copy(isProbingReachability = true) }
        scope.launch {
            val results = withContext(Dispatchers.IO) {
                runCatching { coreBridge.probeHostsReachability(targets, timeoutMs = 1500L) }
                    .getOrDefault(emptyList())
            }
            _uiState.update { prev ->
                prev.copy(
                    isProbingReachability = false,
                    reachabilityByHostId = results.associateBy { it.hostId },
                )
            }
        }
    }

    fun sendWakeOnLan(target: SavedTarget) {
        val mac = target.macAddress?.trim().orEmpty()
        if (mac.isEmpty()) {
            _uiState.update { it.copy(errorBanner = "No MAC address saved for ${target.name}.") }
            return
        }
        scope.launch {
            val res = withContext(Dispatchers.IO) {
                runCatching { coreBridge.sendWakeOnLan(mac, target.wolBroadcast) }
            }
            res.onSuccess { report ->
                _uiState.update {
                    it.copy(
                        statusBanner = "Wake-on-LAN sent to ${report.macAddress} (${report.broadcastTargets.size} target(s))",
                        errorBanner = null,
                    )
                }
            }.onFailure { err ->
                _uiState.update { it.copy(errorBanner = err.message ?: "Wake-on-LAN failed.") }
            }
        }
    }

    fun probeSshHostKey(
        jumpHost: String,
        jumpPort: Int,
        onResult: (Result<SshProbeResult>) -> Unit,
    ) {
        _uiState.update { it.copy(sshProbing = true) }
        scope.launch {
            val result = withContext(Dispatchers.IO) {
                runCatching { coreBridge.probeSshHostKey(jumpHost.trim(), jumpPort, timeoutMs = 5000L) }
            }
            _uiState.update { it.copy(sshProbing = false) }
            onResult(result)
        }
    }

    fun handlePairingUriString(rawUri: String): Boolean {
        if (rawUri.isBlank()) return false
        if (vaultManager.snapshot.value.lockState !is VaultLockState.Unlocked) {
            pendingDeepLinkUri = rawUri
            _uiState.update { it.copy(statusBanner = "Unlock Vault to apply pairing link.") }
            return true
        }
        return runCatching { coreBridge.parseVersyxUri(rawUri.trim()) }
            .onSuccess { parsed ->
                when (parsed) {
                    is ParsedVersyxUri.Host -> {
                        openAddTargetSheet(prefill = parsed.pairing)
                        if (parsed.pairing.isExpired()) {
                            _uiState.update {
                                it.copy(errorBanner = "Warning: Pairing link token appears expired.")
                            }
                        }
                    }
                    is ParsedVersyxUri.Companion -> {
                        _uiState.update {
                            it.copy(
                                pendingCompanionPairing = parsed.pairing,
                                statusBanner = "AI Co-Pilot Companion pairing detected for ${parsed.pairing.name ?: parsed.pairing.host} (Milestone 27).",
                            )
                        }
                    }
                }
            }
            .onFailure { err ->
                _uiState.update {
                    it.copy(errorBanner = err.message ?: "Invalid VersyxDesk pairing URI.")
                }
            }
            .isSuccess
    }

    fun previewBackup(rawBytes: ByteArray, passphrase: String) {
        scope.launch {
            val res = withContext(Dispatchers.IO) {
                backupCoordinator.previewImport(rawBytes, passphrase)
            }
            res.onSuccess { preview ->
                _uiState.update { it.copy(backupPreview = preview, errorBanner = null) }
            }.onFailure { err ->
                _uiState.update { it.copy(errorBanner = err.message ?: "Failed to decrypt backup.") }
            }
        }
    }

    fun applyBackupPreview(mode: BackupRestoreMode) {
        val preview = _uiState.value.backupPreview ?: return
        val res = backupCoordinator.applyImport(preview, mode)
        res.onSuccess { importedCount ->
            _uiState.update {
                it.copy(
                    backupPreview = null,
                    showVaultSheet = false,
                    statusBanner = "Imported $importedCount PC(s) (${mode.name.lowercase()}).",
                    errorBanner = null,
                )
            }
        }.onFailure { err ->
            _uiState.update { it.copy(errorBanner = err.message ?: "Backup restore failed.") }
        }
    }

    fun updateVaultSettings(
        biometricEnabled: Boolean,
        lockOnBackground: Boolean,
        disconnectOnLock: Boolean,
        autoLockMinutes: Int,
    ) {
        scope.launch {
            preferencesStore.updateVaultLockSettings(
                biometricEnabled = biometricEnabled,
                lockOnBackground = lockOnBackground,
                disconnectOnLock = disconnectOnLock,
                autoLockMinutes = autoLockMinutes,
            )
            _uiState.update { it.copy(statusBanner = "Security Vault settings updated.") }
        }
    }

    fun lockVaultNow() {
        vaultManager.lockVault("Locked manually")
    }

    fun resetInvalidatedVault() {
        val res = vaultManager.resetCorruptedOrInvalidatedVault()
        if (res.isFailure) {
            _uiState.update { it.copy(errorBanner = res.exceptionOrNull()?.message ?: "Vault reset failed.") }
        }
    }

    fun refreshTailscaleStatus() {
        val status = nsdDiscovery?.detectLocalTailscale() ?: LocalTailscaleStatus(false)
        _uiState.update { it.copy(tailscaleStatus = status) }
    }

    private fun startLanDiscovery() {
        stopLanDiscovery()
        val discovery = nsdDiscovery ?: return
        lanScanJob = scope.launch {
            discovery.observeLanHosts().collect { hosts ->
                _uiState.update { it.copy(discoveredLanHosts = hosts) }
            }
        }
    }

    private fun stopLanDiscovery() {
        lanScanJob?.cancel()
        lanScanJob = null
    }

    fun close() {
        stopLanDiscovery()
        scope.cancel()
    }

    companion object {
        fun filterTargets(
            targets: List<SavedTarget>,
            query: String,
            selectedTag: String?,
        ): List<SavedTarget> = targets.filter { target ->
            val tagOk = selectedTag == null || target.tags.any { it.equals(selectedTag, ignoreCase = true) }
            tagOk && target.matchesQuery(query)
        }

        fun targetFromPairing(pairing: ParsedHostPairing): SavedTarget = SavedTarget(
            name = pairing.name?.takeIf { it.isNotBlank() } ?: pairing.host,
            protocol = TargetProtocol.NATIVE,
            hostname = pairing.host,
            port = pairing.port.coerceIn(1, 65535),
            password = pairing.token,
            pinnedCertSha256 = pairing.fingerprint,
            advisoryRole = pairing.role,
            advisoryExpiresAtUnix = pairing.expiresAtUnix,
        )
    }
}
