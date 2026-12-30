package digital.versyx.versyxdesk

import android.content.Intent
import android.graphics.Color
import android.os.Bundle
import android.view.WindowManager
import androidx.activity.SystemBarStyle
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.fragment.app.FragmentActivity
import androidx.lifecycle.lifecycleScope
import digital.versyx.versyxdesk.core.SavedTarget
import digital.versyx.versyxdesk.ui.missioncontrol.AddEditTargetSheet
import digital.versyx.versyxdesk.ui.missioncontrol.MissionControlScreen
import digital.versyx.versyxdesk.ui.missioncontrol.MissionControlUiState
import digital.versyx.versyxdesk.ui.missioncontrol.MissionControlViewModel
import digital.versyx.versyxdesk.ui.scanner.QrScannerScreen
import digital.versyx.versyxdesk.ui.session.SessionScreen
import digital.versyx.versyxdesk.ui.session.SessionViewModel
import digital.versyx.versyxdesk.ui.theme.VersyxTheme
import digital.versyx.versyxdesk.ui.vault.VaultBackupSheet
import digital.versyx.versyxdesk.ui.vault.VaultLockScreen
import digital.versyx.versyxdesk.vault.BackupCoordinator
import digital.versyx.versyxdesk.vault.VaultLockState
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

private enum class AppRoute {
    MISSION_CONTROL,
    QR_SCANNER,
    SESSION,
}

/**
 * Primary activity extending [FragmentActivity] (required by AndroidX `BiometricPrompt`),
 * configured with `singleTask` + `configChanges` for seamless portrait/landscape streaming,
 * dynamic `FLAG_SECURE` secret protection, SAF background-lock suppression, and
 * `versyxdesk://pair` / `versyxdesk://companion` deep-link handling.
 */
class MainActivity : FragmentActivity() {

    private lateinit var missionControlVm: MissionControlViewModel
    private var activeSessionVmState = mutableStateOf<SessionViewModel?>(null)
    private var activeRouteState = mutableStateOf(AppRoute.MISSION_CONTROL)
    private var vaultErrorState = mutableStateOf<String?>(null)
    private var suppressNextBackgroundLock: Boolean = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // Fail-closed FLAG_SECURE from frame 0 until Vault initialization confirms unlock state.
        window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
        enableEdgeToEdge(
            statusBarStyle = SystemBarStyle.dark(Color.TRANSPARENT),
            navigationBarStyle = SystemBarStyle.dark(Color.TRANSPARENT),
        )

        val app = application as VersyxDeskApp
        missionControlVm = MissionControlViewModel(
            coreBridge = app.coreBridge,
            vaultManager = app.vaultManager,
            backupCoordinator = app.backupCoordinator,
            preferencesStore = app.preferencesStore,
            nsdDiscovery = app.nsdHostDiscovery,
        )

        lifecycleScope.launch {
            val prefs = app.preferencesStore.preferencesFlow.first()
            app.vaultManager.initialize(requireBiometricUnlock = prefs.biometricLockEnabled)
            extractDeepLink(intent)?.let { uri ->
                missionControlVm.handlePairingUriString(uri)
            }
        }

        setContent {
            VersyxTheme {
                val mcState by missionControlVm.uiState.collectAsState()
                var route by activeRouteState
                val currentSessionVm by activeSessionVmState
                var pendingPemCallback by remember { mutableStateOf<((String) -> Unit)?>(null) }
                var pendingImportPassphrase by remember { mutableStateOf<String?>(null) }
                var pendingExportPayload by remember { mutableStateOf<Pair<Boolean, String>?>(null) }

                val vaultUnlocked = mcState.vaultLockState is VaultLockState.Unlocked

                // Dynamically apply FLAG_SECURE when Vault Lock, startup veil, or secret sheets are visible.
                val protectScreen = !vaultUnlocked || mcState.showAddEditSheet || mcState.showVaultSheet
                LaunchedEffect(protectScreen) {
                    if (protectScreen) {
                        window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
                    } else {
                        window.clearFlags(WindowManager.LayoutParams.FLAG_SECURE)
                    }
                }

                // Dismiss secret-bearing sheets immediately whenever Vault locks.
                LaunchedEffect(vaultUnlocked) {
                    if (!vaultUnlocked) {
                        missionControlVm.dismissAddEditSheet()
                        missionControlVm.dismissVaultSheet()
                    }
                }

                // SAF OpenDocument for SSH private key PEM (strictly in-memory, 1 MiB cap)
                val pemPicker = rememberLauncherForActivityResult(
                    ActivityResultContracts.OpenDocument(),
                ) { uri ->
                    suppressNextBackgroundLock = false
                    val cb = pendingPemCallback
                    pendingPemCallback = null
                    if (uri != null && cb != null) {
                        lifecycleScope.launch {
                            val pemRes = withContext(Dispatchers.IO) {
                                app.backupCoordinator.readBoundedPemFromUri(contentResolver, uri)
                            }
                            pemRes
                                .onSuccess { cb(it) }
                                .onFailure { err ->
                                    missionControlVm.reportError(err.message ?: "Failed reading SSH private key.")
                                }
                        }
                    }
                }

                // SAF OpenDocument for encrypted .vxdbackup import (16 MiB cap)
                val backupImportPicker = rememberLauncherForActivityResult(
                    ActivityResultContracts.OpenDocument(),
                ) { uri ->
                    suppressNextBackgroundLock = false
                    val pass = pendingImportPassphrase
                    pendingImportPassphrase = null
                    if (uri != null && !pass.isNullOrEmpty()) {
                        lifecycleScope.launch {
                            val bytesRes = withContext(Dispatchers.IO) {
                                app.backupCoordinator.readBoundedFromUri(contentResolver, uri)
                            }
                            bytesRes
                                .onSuccess { raw -> missionControlVm.previewBackup(raw, pass) }
                                .onFailure { err ->
                                    missionControlVm.reportError(err.message ?: "Failed reading backup archive.")
                                }
                        }
                    }
                }

                // SAF CreateDocument for encrypted .vxdbackup export
                val backupExportCreator = rememberLauncherForActivityResult(
                    ActivityResultContracts.CreateDocument("application/octet-stream"),
                ) { uri ->
                    suppressNextBackgroundLock = false
                    val req = pendingExportPayload
                    pendingExportPayload = null
                    if (uri != null && req != null) {
                        val (includeSecrets, pass) = req
                        lifecycleScope.launch {
                            val writeRes = withContext(Dispatchers.IO) {
                                app.backupCoordinator
                                    .exportArchiveBytes(includeSecrets, pass)
                                    .mapCatching { bytes ->
                                        app.backupCoordinator.writeToUri(contentResolver, uri, bytes).getOrThrow()
                                    }
                            }
                            writeRes
                                .onSuccess { missionControlVm.dismissVaultSheet() }
                                .onFailure { err ->
                                    missionControlVm.reportError(err.message ?: "Failed writing encrypted backup.")
                                }
                        }
                    }
                }

                Box(modifier = Modifier.fillMaxSize()) {
                    // Keep active route mounted beneath the occluding Vault Lock overlay so
                    // disconnectOnLock == false preserves live remote sessions across unlocks.
                    if (vaultUnlocked || route == AppRoute.SESSION) {
                        when (route) {
                            AppRoute.MISSION_CONTROL -> {
                                MissionControlScreen(
                                    state = mcState,
                                    onSearchChanged = missionControlVm::onSearchQueryChanged,
                                    onSelectTag = missionControlVm::onTagSelected,
                                    onToggleGroupByTag = missionControlVm::onToggleGroupByTag,
                                    onRefreshReachability = missionControlVm::probeReachability,
                                    onAddTarget = { missionControlVm.openAddTargetSheet() },
                                    onScanQr = { route = AppRoute.QR_SCANNER },
                                    onOpenVault = missionControlVm::openVaultSheet,
                                    onLockVault = {
                                        disconnectSessionIfRequested(mcState.preferences.disconnectOnLock)
                                        missionControlVm.lockVaultNow()
                                    },
                                    onConnectTarget = { target ->
                                        openSession(app, target, mcState)
                                        route = AppRoute.SESSION
                                    },
                                    onWakeTarget = missionControlVm::sendWakeOnLan,
                                    onEditTarget = missionControlVm::openEditTargetSheet,
                                    onDeleteTarget = { target -> missionControlVm.deleteTarget(target.id) },
                                    onDismissBanner = missionControlVm::clearBanners,
                                )

                                if (vaultUnlocked && mcState.showAddEditSheet) {
                                    AddEditTargetSheet(
                                        editingTarget = mcState.editingTarget,
                                        pairingPrefill = mcState.pairingPrefill,
                                        discoveredLanHosts = mcState.discoveredLanHosts,
                                        tailscaleStatus = mcState.tailscaleStatus,
                                        sshProbing = mcState.sshProbing,
                                        onDismiss = missionControlVm::dismissAddEditSheet,
                                        onSave = { target -> missionControlVm.saveTarget(target) },
                                        onOpenQrScanner = {
                                            missionControlVm.dismissAddEditSheet()
                                            route = AppRoute.QR_SCANNER
                                        },
                                        onPickSshPemFile = { cb ->
                                            pendingPemCallback = cb
                                            suppressNextBackgroundLock = true
                                            runCatching { pemPicker.launch(arrayOf("*/*")) }
                                                .onFailure { err ->
                                                    suppressNextBackgroundLock = false
                                                    pendingPemCallback = null
                                                    missionControlVm.reportError(
                                                        err.message ?: "No document picker available for SSH PEM import.",
                                                    )
                                                }
                                        },
                                        onProbeSshHostKey = missionControlVm::probeSshHostKey,
                                    )
                                }

                                if (vaultUnlocked && mcState.showVaultSheet) {
                                    VaultBackupSheet(
                                        preferences = mcState.preferences,
                                        biometricAvailable = app.vaultManager.isDeviceBiometricAvailable(this@MainActivity),
                                        backupPreview = mcState.backupPreview,
                                        onDismiss = missionControlVm::dismissVaultSheet,
                                        onSaveLockSettings = missionControlVm::updateVaultSettings,
                                        onRequestExportBackup = { includeSecrets, pass ->
                                            pendingExportPayload = includeSecrets to pass
                                            suppressNextBackgroundLock = true
                                            runCatching {
                                                backupExportCreator.launch(BackupCoordinator.suggestedBackupFilename())
                                            }.onFailure { err ->
                                                suppressNextBackgroundLock = false
                                                pendingExportPayload = null
                                                missionControlVm.reportError(
                                                    err.message ?: "No document picker available for backup export.",
                                                )
                                            }
                                        },
                                        onRequestPickImportBackup = { pass ->
                                            pendingImportPassphrase = pass
                                            suppressNextBackgroundLock = true
                                            runCatching { backupImportPicker.launch(arrayOf("*/*")) }
                                                .onFailure { err ->
                                                    suppressNextBackgroundLock = false
                                                    pendingImportPassphrase = null
                                                    missionControlVm.reportError(
                                                        err.message ?: "No document picker available for backup import.",
                                                    )
                                                }
                                        },
                                        onConfirmApplyBackup = missionControlVm::applyBackupPreview,
                                    )
                                }
                            }

                            AppRoute.QR_SCANNER -> {
                                if (vaultUnlocked) {
                                    QrScannerScreen(
                                        onScannedUri = { uri ->
                                            route = AppRoute.MISSION_CONTROL
                                            missionControlVm.handlePairingUriString(uri)
                                        },
                                        onClose = { route = AppRoute.MISSION_CONTROL },
                                    )
                                }
                            }

                            AppRoute.SESSION -> {
                                val vm = currentSessionVm
                                if (vm != null) {
                                    SessionScreen(
                                        viewModel = vm,
                                        onExitSession = {
                                            closeActiveSession()
                                            route = AppRoute.MISSION_CONTROL
                                        },
                                    )
                                } else {
                                    route = AppRoute.MISSION_CONTROL
                                }
                            }
                        }
                    }

                    // Full-screen occluding Biometric Vault Lock & startup veil sits above every route.
                    if (!vaultUnlocked) {
                        VaultLockScreen(
                            lockState = mcState.vaultLockState,
                            errorMessage = vaultErrorState.value,
                            onUnlockClick = {
                                vaultErrorState.value = null
                                app.vaultManager.promptBiometricUnlock(
                                    activity = this@MainActivity,
                                    onSuccess = { vaultErrorState.value = null },
                                    onError = { msg -> vaultErrorState.value = msg },
                                )
                            },
                            onResetInvalidatedVault = {
                                vaultErrorState.value = null
                                missionControlVm.resetInvalidatedVault()
                            },
                        )
                    }
                }
            }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        extractDeepLink(intent)?.let { uri ->
            missionControlVm.handlePairingUriString(uri)
        }
    }

    override fun onUserInteraction() {
        super.onUserInteraction()
        (application as VersyxDeskApp).vaultManager.recordUserActivity()
    }

    override fun onResume() {
        super.onResume()
        val app = application as VersyxDeskApp
        val prefs = missionControlVm.uiState.value.preferences
        val locked = app.vaultManager.checkIdleAutoLock(
            timeoutMinutes = prefs.autoLockTimeoutMinutes,
            biometricLockEnabled = prefs.biometricLockEnabled,
        )
        if (locked) {
            disconnectSessionIfRequested(prefs.disconnectOnLock)
        }
    }

    override fun onStop() {
        super.onStop()
        activeSessionVmState.value?.releaseAllHeldInput()
        if (suppressNextBackgroundLock) {
            return
        }
        val prefs = missionControlVm.uiState.value.preferences
        if (prefs.biometricLockEnabled && prefs.lockOnBackground) {
            disconnectSessionIfRequested(prefs.disconnectOnLock)
            (application as VersyxDeskApp).vaultManager.lockVault("Locked on background")
        }
    }

    override fun onDestroy() {
        closeActiveSession()
        missionControlVm.close()
        super.onDestroy()
    }

    private fun openSession(
        app: VersyxDeskApp,
        target: SavedTarget,
        mcState: MissionControlUiState,
    ) {
        closeActiveSession()
        activeSessionVmState.value = SessionViewModel(
            context = applicationContext,
            coreBridge = app.coreBridge,
            preferencesStore = app.preferencesStore,
            target = target,
            keyDeck = app.vaultManager.currentKeyDeck(),
            initialScaleMode = mcState.preferences.defaultScaleMode,
            initialInputMode = mcState.preferences.defaultInputMode,
            initialShowHud = mcState.preferences.showTelemetryHud,
            initialShowFloatingMouse = mcState.preferences.showFloatingMouse,
            initialLowBandwidthAbr = mcState.preferences.lowBandwidthCellularAbr,
            initialFloatingMouseXFraction = mcState.preferences.floatingMouseXFraction,
            initialFloatingMouseYFraction = mcState.preferences.floatingMouseYFraction,
            initialMenuHandleRightEdge = mcState.preferences.menuHandleRightEdge,
            initialMenuHandleYFraction = mcState.preferences.menuHandleYFraction,
        )
    }

    private fun closeActiveSession() {
        activeSessionVmState.value?.disconnectAndClose()
        activeSessionVmState.value = null
    }

    private fun disconnectSessionIfRequested(disconnectOnLock: Boolean) {
        if (disconnectOnLock && activeSessionVmState.value != null) {
            closeActiveSession()
            activeRouteState.value = AppRoute.MISSION_CONTROL
        }
    }

    private fun extractDeepLink(intent: Intent?): String? {
        if (intent?.action != Intent.ACTION_VIEW) return null
        val data = intent.dataString ?: return null
        return data.takeIf { it.startsWith("versyxdesk://", ignoreCase = true) }
    }
}
