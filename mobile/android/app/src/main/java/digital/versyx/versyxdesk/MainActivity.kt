package digital.versyx.versyxdesk

import android.Manifest
import android.content.Intent
import android.graphics.Color
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.WindowManager
import androidx.activity.SystemBarStyle
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Computer
import androidx.compose.material.icons.outlined.SmartToy
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import androidx.fragment.app.FragmentActivity
import androidx.lifecycle.lifecycleScope
import digital.versyx.versyxdesk.core.L10n
import digital.versyx.versyxdesk.core.LocalL10nLocale
import digital.versyx.versyxdesk.core.ParsedVersyxUri
import digital.versyx.versyxdesk.core.SavedTarget
import digital.versyx.versyxdesk.files.FileTransferManager
import digital.versyx.versyxdesk.notifications.CompanionNotificationManager
import digital.versyx.versyxdesk.ui.companion.CompanionHomeScreen
import digital.versyx.versyxdesk.ui.companion.CompanionPlaybooksSheet
import digital.versyx.versyxdesk.ui.companion.CompanionThreadScreen
import digital.versyx.versyxdesk.ui.companion.CompanionViewModel
import digital.versyx.versyxdesk.ui.missioncontrol.AddEditTargetSheet
import digital.versyx.versyxdesk.ui.missioncontrol.MissionControlScreen
import digital.versyx.versyxdesk.ui.missioncontrol.MissionControlUiState
import digital.versyx.versyxdesk.ui.missioncontrol.MissionControlViewModel
import digital.versyx.versyxdesk.ui.scanner.QrScannerScreen
import digital.versyx.versyxdesk.ui.session.SessionScreen
import digital.versyx.versyxdesk.ui.session.SessionViewModel
import digital.versyx.versyxdesk.ui.settings.LanguagePickerSheet
import digital.versyx.versyxdesk.ui.theme.VersyxColors
import digital.versyx.versyxdesk.ui.theme.VersyxMonoStyles
import digital.versyx.versyxdesk.ui.theme.VersyxRadius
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
    COMPANION,
    QR_SCANNER,
    SESSION,
}

/**
 * Primary activity extending [FragmentActivity] (required by AndroidX `BiometricPrompt`),
 * configured with `singleTask` + `configChanges` for seamless portrait/landscape streaming,
 * hardware keyboard/gamepad/pointer-capture dispatch, dynamic `FLAG_SECURE` secret protection,
 * SAF background-lock suppression, Android Share Sheet (`ACTION_SEND`/`ACTION_SEND_MULTIPLE`)
 * file-upload queueing, `versyxdesk://pair` & `versyxdesk://companion` deep-link handling, and
 * live 12-language switching via [LocalL10nLocale].
 */
class MainActivity : FragmentActivity() {

    private lateinit var missionControlVm: MissionControlViewModel
    private lateinit var companionVm: CompanionViewModel
    private var activeSessionVmState = mutableStateOf<SessionViewModel?>(null)
    private var activeRouteState = mutableStateOf(AppRoute.MISSION_CONTROL)
    private var vaultErrorState = mutableStateOf<String?>(null)
    private var showLanguagePickerState = mutableStateOf(false)
    private var suppressNextBackgroundLock: Boolean = false
    private val pendingSharedUris = mutableListOf<Uri>()
    private val pendingLockedSharedUris = mutableListOf<Uri>()
    private var pendingLockedDeepLinkUri: String? = null
    private var requestNotifPermissionCallback: (() -> Unit)? = null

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
        companionVm = CompanionViewModel(
            coreBridge = app.coreBridge,
            vaultManager = app.vaultManager,
            notificationManager = app.companionNotificationManager,
            notificationsEnabledProvider = {
                missionControlVm.uiState.value.preferences.companionNotificationsEnabled
            },
        )

        lifecycleScope.launch {
            withContext(Dispatchers.IO) {
                FileTransferManager.pruneStaleStagingFiles(FileTransferManager.defaultRoot(applicationContext))
            }
            val prefs = app.preferencesStore.preferencesFlow.first()
            L10n.configure(app.coreBridge, prefs.languageTag)
            app.vaultManager.initialize(requireBiometricUnlock = prefs.biometricLockEnabled)
            handleIncomingIntent(intent, app)
        }

        setContent {
            val activeLocale by L10n.localeFlow.collectAsState()
            CompositionLocalProvider(LocalL10nLocale provides activeLocale) {
                VersyxTheme {
                    val mcState by missionControlVm.uiState.collectAsState()
                    val compState by companionVm.uiState.collectAsState()
                    var route by activeRouteState
                    val currentSessionVm by activeSessionVmState
                    var showLanguagePicker by showLanguagePickerState
                    var pendingPemCallback by remember { mutableStateOf<((String) -> Unit)?>(null) }
                    var pendingImportPassphrase by remember { mutableStateOf<String?>(null) }
                    var pendingExportPayload by remember { mutableStateOf<Pair<Boolean, String>?>(null) }

                    val vaultUnlocked = mcState.vaultLockState is VaultLockState.Unlocked

                    // API 33+ POST_NOTIFICATIONS runtime prompt invoked ONLY when user pairs Companion Bridge.
                    val notifPermissionLauncher = rememberLauncherForActivityResult(
                        ActivityResultContracts.RequestPermission(),
                    ) { /* Notification manager gracefully checks permission before posting. */ }

                    LaunchedEffect(notifPermissionLauncher) {
                        requestNotifPermissionCallback = {
                            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU &&
                                !app.companionNotificationManager.hasNotificationPermission()
                            ) {
                                runCatching {
                                    notifPermissionLauncher.launch(Manifest.permission.POST_NOTIFICATIONS)
                                }
                            }
                        }
                    }

                    // Dynamically apply FLAG_SECURE when Vault Lock, startup veil, or secret sheets are visible.
                    val protectScreen = !vaultUnlocked ||
                        mcState.showAddEditSheet ||
                        mcState.showVaultSheet ||
                        compState.showPlaybooksSheet ||
                        compState.pendingPairing != null
                    LaunchedEffect(protectScreen) {
                        if (protectScreen) {
                            window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
                        } else {
                            window.clearFlags(WindowManager.LayoutParams.FLAG_SECURE)
                        }
                    }

                    // Dismiss secret-bearing & session modal sheets immediately whenever Vault locks,
                    // and replay deferred deep links / shared files once unlocked.
                    LaunchedEffect(vaultUnlocked) {
                        if (!vaultUnlocked) {
                            missionControlVm.dismissAddEditSheet()
                            missionControlVm.dismissVaultSheet()
                            companionVm.dismissPlaybooksSheet()
                            companionVm.dismissPendingPairing()
                            activeSessionVmState.value?.dismissAllSessionSheets()
                            showLanguagePicker = false
                        } else {
                            pendingLockedDeepLinkUri?.let { deferred ->
                                pendingLockedDeepLinkUri = null
                                routePairingUri(deferred, app)
                            }
                            if (pendingLockedSharedUris.isNotEmpty()) {
                                val drained = pendingLockedSharedUris.toList()
                                pendingLockedSharedUris.clear()
                                queueValidatedSharedUris(drained)
                            }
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
                                AppRoute.MISSION_CONTROL, AppRoute.COMPANION -> {
                                    val activeThread = compState.activeThread
                                    Column(modifier = Modifier.fillMaxSize()) {
                                        Box(modifier = Modifier.weight(1f).fillMaxWidth()) {
                                            if (route == AppRoute.MISSION_CONTROL) {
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
                                                    onOpenLanguagePicker = { showLanguagePicker = true },
                                                )
                                            } else if (activeThread != null) {
                                                val threadSessionId = compState.sessions
                                                    .firstOrNull { it.hostId == activeThread.hostId }?.sessionId
                                                CompanionThreadScreen(
                                                    thread = activeThread,
                                                    sessionId = threadSessionId,
                                                    coopBoard = threadSessionId?.let { compState.coopBoardBySessionId[it] },
                                                    onBack = companionVm::closeActiveThread,
                                                    onSendMessage = { goal, replyId, targetAgent ->
                                                        companionVm.sendThreadMessage(activeThread.id, goal, replyId, targetAgent)
                                                    },
                                                    onBranchFromMessage = { msgId ->
                                                        companionVm.branchThread(activeThread.id, msgId)
                                                    },
                                                    onPostCoopNote = companionVm::postCoopNote,
                                                    onOpenPlaybooks = companionVm::openPlaybooksSheet,
                                                )
                                            } else {
                                                CompanionHomeScreen(
                                                    state = compState,
                                                    onScanPairQr = { route = AppRoute.QR_SCANNER },
                                                    onSelectBridge = companionVm::selectAndConnectBridge,
                                                    onConnectActiveBridge = companionVm::connectActiveBridge,
                                                    onRemoveBridge = companionVm::removeBridge,
                                                    onRefresh = companionVm::refreshAll,
                                                    onApprove = { approval -> companionVm.resolveApproval(approval, true) },
                                                    onDeny = { approval -> companionVm.resolveApproval(approval, false) },
                                                    onTakeOverSession = companionVm::takeOverSession,
                                                    onStopAllRuns = companionVm::stopAllRuns,
                                                    onOpenThread = companionVm::openThread,
                                                    onCreateThread = { hostId -> companionVm.createThread(hostId) },
                                                    onOpenPlaybooks = companionVm::openPlaybooksSheet,
                                                    onDismissBanner = companionVm::clearBanners,
                                                    onConfirmPendingPairing = {
                                                        val res = companionVm.confirmPendingPairing()
                                                        if (res?.isSuccess == true) {
                                                            requestNotifPermissionCallback?.invoke()
                                                        }
                                                    },
                                                    onDismissPendingPairing = companionVm::dismissPendingPairing,
                                                )
                                            }
                                        }

                                        // Monochrome bottom navigation bar (hidden inside full-screen Thread chat)
                                        if (activeThread == null) {
                                            HorizontalDivider(color = VersyxColors.Hairline, thickness = 1.dp)
                                            Row(
                                                modifier = Modifier
                                                    .fillMaxWidth()
                                                    .background(VersyxColors.Surface)
                                                    .navigationBarsPadding()
                                                    .padding(vertical = 8.dp),
                                                horizontalArrangement = Arrangement.SpaceEvenly,
                                                verticalAlignment = Alignment.CenterVertically,
                                            ) {
                                                RootNavTab(
                                                    label = L10n.string("mobile.nav.mission_control", "Mission Control"),
                                                    icon = Icons.Outlined.Computer,
                                                    selected = route == AppRoute.MISSION_CONTROL,
                                                    badgeCount = 0,
                                                    testTag = "nav_tab_mission_control",
                                                    onClick = { route = AppRoute.MISSION_CONTROL },
                                                )
                                                RootNavTab(
                                                    label = L10n.string("mobile.nav.companion", "Co-Pilot"),
                                                    icon = Icons.Outlined.SmartToy,
                                                    selected = route == AppRoute.COMPANION,
                                                    badgeCount = compState.pendingApprovals.size,
                                                    testTag = "nav_tab_companion",
                                                    onClick = { route = AppRoute.COMPANION },
                                                )
                                            }
                                        }
                                    }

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
                                                            err.message ?: "No document picker available for private key import.",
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

                                    if (vaultUnlocked && compState.showPlaybooksSheet) {
                                        CompanionPlaybooksSheet(
                                            playbooks = compState.playbooks,
                                            onRunPlaybook = { pb, params ->
                                                companionVm.runPlaybook(pb, params)
                                            },
                                            onDismiss = companionVm::dismissPlaybooksSheet,
                                        )
                                    }

                                    if (vaultUnlocked && showLanguagePicker) {
                                        LanguagePickerSheet(
                                            selectedPreferenceTag = mcState.preferences.languageTag,
                                            systemDefaultLabel = L10n.systemDefaultLabel(activeLocale),
                                            locales = L10n.supportedLocales(activeLocale),
                                            onSelectLanguageTag = { tag ->
                                                L10n.configure(app.coreBridge, tag)
                                                lifecycleScope.launch {
                                                    app.preferencesStore.setLanguageTag(tag)
                                                    app.vaultManager.updateUiLanguage(
                                                        if (tag.equals("system", ignoreCase = true)) null else tag,
                                                    )
                                                }
                                                showLanguagePicker = false
                                            },
                                            onDismiss = { showLanguagePicker = false },
                                        )
                                    }
                                }

                                AppRoute.QR_SCANNER -> {
                                    if (vaultUnlocked) {
                                        QrScannerScreen(
                                            onScannedUri = { uri ->
                                                route = AppRoute.MISSION_CONTROL
                                                routePairingUri(uri, app)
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
                                            onSuppressBackgroundLock = { suppress ->
                                                suppressNextBackgroundLock = suppress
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
    }

    override fun dispatchKeyEvent(event: KeyEvent): Boolean {
        if (activeRouteState.value == AppRoute.SESSION) {
            val vm = activeSessionVmState.value
            if (vm != null && vm.handleHardwareKeyEvent(event)) {
                return true
            }
        }
        return super.dispatchKeyEvent(event)
    }

    override fun dispatchGenericMotionEvent(ev: MotionEvent): Boolean {
        if (activeRouteState.value == AppRoute.SESSION) {
            val vm = activeSessionVmState.value
            if (vm != null && vm.handleHardwareGenericMotionEvent(ev)) {
                return true
            }
        }
        return super.dispatchGenericMotionEvent(ev)
    }

    override fun onPointerCaptureChanged(hasCapture: Boolean) {
        super.onPointerCaptureChanged(hasCapture)
        activeSessionVmState.value?.pointerCaptureHost?.onSystemPointerCaptureChanged(hasCapture)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        handleIncomingIntent(intent, application as VersyxDeskApp)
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
        companionVm.close()
        missionControlVm.close()
        super.onDestroy()
    }

    private fun handleIncomingIntent(intent: Intent?, app: VersyxDeskApp) {
        if (intent == null) return
        val unlocked = app.vaultManager.snapshot.value.lockState is VaultLockState.Unlocked
        if (intent.getBooleanExtra(CompanionNotificationManager.EXTRA_OPEN_COMPANION_TAB, false)) {
            activeRouteState.value = AppRoute.COMPANION
        }
        extractDeepLink(intent)?.let { uri ->
            if (!unlocked) {
                pendingLockedDeepLinkUri = uri
            } else {
                routePairingUri(uri, app)
            }
            return
        }
        val shared = extractSharedFileUris(intent)
        if (shared.isNotEmpty()) {
            if (!unlocked) {
                val room = (FileTransferManager.MAX_SHARED_FILE_BATCH - pendingLockedSharedUris.size).coerceAtLeast(0)
                if (room > 0) {
                    pendingLockedSharedUris.addAll(shared.take(room))
                }
            } else {
                queueValidatedSharedUris(shared)
            }
        }
    }

    private fun queueValidatedSharedUris(uris: List<Uri>) {
        val room = (FileTransferManager.MAX_SHARED_FILE_BATCH - pendingSharedUris.size).coerceAtLeast(0)
        if (room > 0) {
            pendingSharedUris.addAll(uris.take(room))
        }
        val activeVm = activeSessionVmState.value
        if (activeVm != null && activeRouteState.value == AppRoute.SESSION) {
            activeVm.updatePendingShareCount(pendingSharedUris.size, notifyUser = true)
        } else {
            missionControlVm.reportError(
                "${pendingSharedUris.size} shared file(s) queued — connect to a PC and open Files to send.",
            )
        }
    }

    private fun routePairingUri(rawUri: String, app: VersyxDeskApp) {
        val parsed = runCatching { app.coreBridge.parseVersyxUri(rawUri.trim()) }.getOrNull()
        if (parsed is ParsedVersyxUri.Companion) {
            companionVm.receivePairingDraft(parsed.pairing)
            activeRouteState.value = AppRoute.COMPANION
        } else {
            missionControlVm.handlePairingUriString(rawUri)
        }
    }

    private fun openSession(
        app: VersyxDeskApp,
        target: SavedTarget,
        mcState: MissionControlUiState,
    ) {
        closeActiveSession()
        val prefs = mcState.preferences
        activeSessionVmState.value = SessionViewModel(
            context = applicationContext,
            coreBridge = app.coreBridge,
            preferencesStore = app.preferencesStore,
            target = target,
            keyDeck = app.vaultManager.currentKeyDeck(),
            initialScaleMode = prefs.defaultScaleMode,
            initialInputMode = prefs.defaultInputMode,
            initialShowHud = prefs.showTelemetryHud,
            initialShowFloatingMouse = prefs.showFloatingMouse,
            initialLowBandwidthAbr = prefs.lowBandwidthCellularAbr,
            initialFloatingMouseXFraction = prefs.floatingMouseXFraction,
            initialFloatingMouseYFraction = prefs.floatingMouseYFraction,
            initialMenuHandleRightEdge = prefs.menuHandleRightEdge,
            initialMenuHandleYFraction = prefs.menuHandleYFraction,
            keymapProfileStore = app.keymapProfileStore,
            initialKeymapOverlayEnabled = prefs.keymapOverlayEnabled,
            initialActiveKeymapProfileId = prefs.activeKeymapProfileId,
            initialClipboardAutoSync = prefs.clipboardAutoSync,
            initialControllerRumble = prefs.controllerRumbleEnabled,
            initialPendingShareUris = pendingSharedUris.toList(),
            onConsumePendingShareUris = {
                val copy = pendingSharedUris.toList()
                pendingSharedUris.clear()
                copy
            },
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

    @Suppress("DEPRECATION")
    private fun extractSharedFileUris(intent: Intent): List<Uri> {
        val raw = when (intent.action) {
            Intent.ACTION_SEND -> {
                val uri = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                    intent.getParcelableExtra(Intent.EXTRA_STREAM, Uri::class.java)
                } else {
                    intent.getParcelableExtra(Intent.EXTRA_STREAM)
                }
                listOfNotNull(uri)
            }
            Intent.ACTION_SEND_MULTIPLE -> {
                val list = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                    intent.getParcelableArrayListExtra(Intent.EXTRA_STREAM, Uri::class.java)
                } else {
                    intent.getParcelableArrayListExtra(Intent.EXTRA_STREAM)
                }
                list.orEmpty()
            }
            else -> emptyList()
        }
        return raw
            .filter { FileTransferManager.validateExternalContentUri(it, packageName) }
            .distinct()
            .take(FileTransferManager.MAX_SHARED_FILE_BATCH)
    }
}

@androidx.compose.runtime.Composable
private fun RootNavTab(
    label: String,
    icon: androidx.compose.ui.graphics.vector.ImageVector,
    selected: Boolean,
    badgeCount: Int,
    testTag: String,
    onClick: () -> Unit,
) {
    val tint = if (selected) VersyxColors.TextPrimary else VersyxColors.TextMuted
    Column(
        modifier = Modifier
            .clickable(onClick = onClick)
            .padding(horizontal = 20.dp, vertical = 4.dp)
            .testTag(testTag),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(2.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
            Icon(imageVector = icon, contentDescription = label, tint = tint, modifier = Modifier.size(20.dp))
            if (badgeCount > 0) {
                Text(
                    text = badgeCount.toString(),
                    style = VersyxMonoStyles.MicroBadge,
                    color = VersyxColors.Stage,
                    modifier = Modifier
                        .background(VersyxColors.AccentWarning, RoundedCornerShape(VersyxRadius.Badge))
                        .padding(horizontal = 5.dp, vertical = 1.dp),
                )
            }
        }
        Text(text = label, style = MaterialTheme.typography.labelSmall, color = tint)
    }
}
