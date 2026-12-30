package digital.versyx.versyxdesk.ui.session

import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Close
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.dp
import digital.versyx.versyxdesk.core.L10n
import digital.versyx.versyxdesk.keymap.KeymapProfileStore
import digital.versyx.versyxdesk.ui.input.FloatingVirtualMouseOverlay
import digital.versyx.versyxdesk.ui.input.MobileKeyboardBar
import digital.versyx.versyxdesk.ui.keymap.KeymapControlInspectorSheet
import digital.versyx.versyxdesk.ui.keymap.KeymapEditorBar
import digital.versyx.versyxdesk.ui.keymap.VirtualKeymapOverlay
import digital.versyx.versyxdesk.ui.theme.VersyxColors
import digital.versyx.versyxdesk.ui.theme.VersyxRadius
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

@Composable
fun SessionScreen(
    viewModel: SessionViewModel,
    onExitSession: () -> Unit,
    onSuppressBackgroundLock: (Boolean) -> Unit = {},
    modifier: Modifier = Modifier,
) {
    val state by viewModel.uiState.collectAsState()
    val context = LocalContext.current
    val density = LocalDensity.current
    val coroutineScope = rememberCoroutineScope()
    val imeBottomPx = WindowInsets.ime.getBottom(density).toFloat()
    var keyboardBarHeightPx by remember { mutableFloatStateOf(0f) }
    var pendingUploadRemoteDir by remember { mutableStateOf<String?>(null) }

    // SAF picker for uploading a local file into the remote Windows session (<= 2 GiB streaming).
    val uploadFilePicker = rememberLauncherForActivityResult(
        ActivityResultContracts.OpenDocument(),
    ) { uri ->
        onSuppressBackgroundLock(false)
        val dir = pendingUploadRemoteDir
        pendingUploadRemoteDir = null
        if (uri != null) {
            viewModel.uploadUri(context.contentResolver, uri, dir)
        }
    }

    // SAF picker for sending a device photo to the remote Windows clipboard (`0x17`/`0x28`).
    val clipboardPhotoPicker = rememberLauncherForActivityResult(
        ActivityResultContracts.GetContent(),
    ) { uri ->
        onSuppressBackgroundLock(false)
        if (uri != null) {
            viewModel.sendClipboardPhotoUri(context.contentResolver, uri)
        }
    }

    // SAF picker for importing a portable Keymap JSON profile (bounded strictly to <= 256 KiB).
    val keymapImportPicker = rememberLauncherForActivityResult(
        ActivityResultContracts.OpenDocument(),
    ) { uri ->
        onSuppressBackgroundLock(false)
        if (uri != null) {
            coroutineScope.launch {
                val readResult = withContext(Dispatchers.IO) {
                    runCatching {
                        context.contentResolver.openInputStream(uri)?.use { stream ->
                            KeymapProfileStore.readBoundedUtf8(stream, KeymapProfileStore.MAX_KEYMAP_JSON_BYTES)
                        } ?: throw IllegalArgumentException("Unable to open selected keymap file.")
                    }
                }
                readResult
                    .onSuccess { raw -> viewModel.importKeymapJson(raw) }
                    .onFailure { err ->
                        viewModel.reportErrorToast(err.message ?: "Failed reading keymap JSON.")
                    }
            }
        }
    }

    // SAF document creator for exporting the active Keymap JSON profile.
    val keymapExportCreator = rememberLauncherForActivityResult(
        ActivityResultContracts.CreateDocument("application/json"),
    ) { uri ->
        onSuppressBackgroundLock(false)
        if (uri != null) {
            val exported = viewModel.exportActiveKeymapJson().getOrNull()
            if (exported != null) {
                coroutineScope.launch(Dispatchers.IO) {
                    runCatching {
                        context.contentResolver.openOutputStream(uri, "wt")?.use { out ->
                            out.write(exported.toByteArray(Charsets.UTF_8))
                            out.flush()
                        }
                    }
                }
            }
        }
    }

    LaunchedEffect(viewModel) {
        viewModel.startSession()
    }

    LaunchedEffect(imeBottomPx, keyboardBarHeightPx, state.keyboardVisible, state.cursorY) {
        if (state.keyboardVisible) {
            viewModel.onKeyboardInsetsChanged(imeBottomPx, keyboardBarHeightPx)
        } else {
            viewModel.onKeyboardInsetsChanged(0f, 0f)
        }
    }

    Box(
        modifier = modifier
            .fillMaxSize()
            .background(VersyxColors.Stage),
    ) {
        // Primary remote desktop canvas (Hardware SurfaceView + Transparent Overlay + Stylus + Pointer Capture + Gestures)
        RemoteViewportSurface(
            state = state,
            coreBridge = viewModel.coreBridge,
            inputController = viewModel.inputController,
            onSurfaceAvailable = viewModel::attachVideoSurface,
            onSurfaceDestroyedSync = viewModel::detachVideoSurfaceSync,
            onViewportSizeChanged = viewModel::onViewportSizeChanged,
            onPinchZoomPan = viewModel::onPinchZoomPan,
            pointerCaptureHost = viewModel.pointerCaptureHost,
            stylusHandler = viewModel.stylusHandler,
        )

        // Virtual Gaming Keymap Overlay (hidden in View-Only sessions or while Annotations active)
        val activeProfile = state.activeKeymapProfile
        if (state.keymapOverlayEnabled && state.inputAllowed && activeProfile != null && !state.annotationsActive) {
            VirtualKeymapOverlay(
                profile = activeProfile,
                editMode = state.keymapEditMode,
                selectedControlId = state.selectedKeymapControlId,
                inputAllowed = state.inputAllowed,
                runtimeController = viewModel.keymapRuntime,
                onSelectControl = viewModel::selectKeymapControlForInspector,
                onMoveControl = viewModel::moveKeymapControl,
            )
        }

        // Keymap Editor Top Toolbar when editing layout
        if (state.keymapEditMode && activeProfile != null) {
            KeymapEditorBar(
                activeProfile = activeProfile,
                allProfiles = state.allKeymapProfiles.ifEmpty { listOf(activeProfile) },
                onSelectProfile = viewModel::selectKeymapProfile,
                onAddControl = viewModel::addKeymapControl,
                onImportJson = {
                    onSuppressBackgroundLock(true)
                    runCatching { keymapImportPicker.launch(arrayOf("application/json", "*/*")) }
                        .onFailure { onSuppressBackgroundLock(false) }
                },
                onExportJson = {
                    onSuppressBackgroundLock(true)
                    val safeName = activeProfile.name.lowercase().replace(Regex("[^a-z0-9_-]"), "-")
                    runCatching { keymapExportCreator.launch("versyx-keymap-$safeName.json") }
                        .onFailure { onSuppressBackgroundLock(false) }
                },
                onDoneEditing = { viewModel.setKeymapEditMode(false) },
                modifier = Modifier.align(Alignment.TopCenter),
            )
        }

        // Laser Pointer & Freehand Support Annotations overlay (`0x39`)
        if (state.annotationsActive) {
            SupportToolsOverlay(
                layout = state.layout,
                coreBridge = viewModel.coreBridge,
                onLaserMove = viewModel::sendLaserMove,
                onLaserOff = viewModel::sendLaserOff,
                onSendStroke = viewModel::sendAnnotationStroke,
                onClearAll = viewModel::clearAnnotations,
                onClose = viewModel::toggleAnnotationsOverlay,
            )
        }

        // Compact live Telemetry HUD pill (top-start, hidden while Keymap Editor top bar is open)
        if (state.showTelemetryHud && !state.keymapEditMode) {
            SessionTelemetryHud(
                state = state,
                modifier = Modifier
                    .align(Alignment.TopStart)
                    .statusBarsPadding()
                    .padding(start = 12.dp, top = 8.dp),
            )
        }

        // Dynamic Display Resize 15s Keep/Revert floating confirmation banner
        if (state.displayModeResponse?.awaitingConfirm == true) {
            Surface(
                shape = RoundedCornerShape(VersyxRadius.Control),
                color = VersyxColors.Surface,
                border = BorderStroke(1.dp, VersyxColors.AccentWarning),
                modifier = Modifier
                    .align(Alignment.TopCenter)
                    .statusBarsPadding()
                    .padding(top = 46.dp, start = 16.dp, end = 16.dp),
            ) {
                Row(
                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Text(
                        text = L10n.stringFmt(
                            "mobile.session.display_keep_countdown",
                            mapOf("seconds" to state.displayKeepCountdownSecs.toString()),
                            "Keep display mode? Reverting in ${state.displayKeepCountdownSecs}s",
                        ),
                        style = MaterialTheme.typography.bodySmall,
                        color = VersyxColors.TextPrimary,
                        modifier = Modifier.weight(1f, fill = false),
                    )
                    TextButton(onClick = viewModel::confirmDisplayMode) {
                        Text("Keep", color = VersyxColors.AccentLive)
                    }
                    TextButton(onClick = viewModel::restoreDisplayMode) {
                        Text("Revert", color = VersyxColors.AccentWarning)
                    }
                }
            }
        }

        // Toggleable Repositionable Floating Virtual Mouse Overlay
        if (state.showFloatingMouse && !state.keymapEditMode) {
            FloatingVirtualMouseOverlay(
                dragLocked = state.floatingMouseDragLocked,
                containerWidthPx = state.viewportWidthPx,
                containerHeightPx = state.viewportHeightPx,
                initialXFraction = state.floatingMouseXFraction,
                initialYFraction = state.floatingMouseYFraction,
                onButtonStateChanged = { bit, pressed ->
                    viewModel.inputController.setMouseButton(bit, pressed)
                },
                onToggleDragLock = { viewModel.inputController.toggleDragLock() },
                onVerticalScroll = { dy -> viewModel.inputController.sendScroll(deltaY = dy) },
                onPositionChanged = viewModel::saveFloatingMousePosition,
            )
        }

        // Compact edge-docked session menu handle / quick panel
        if (!state.keymapEditMode) {
            SessionMenuHandle(
                state = state,
                containerWidthPx = state.viewportWidthPx,
                containerHeightPx = state.viewportHeightPx,
                onToggleExpanded = viewModel::toggleMenuExpanded,
                onSelectScaleMode = viewModel::setScaleMode,
                onSelectInputMode = viewModel::setInputMode,
                onToggleFloatingMouse = viewModel::toggleFloatingMouse,
                onToggleKeyboard = viewModel::toggleKeyboardVisible,
                onToggleAudioMute = viewModel::toggleAudioMute,
                onToggleHud = viewModel::toggleTelemetryHud,
                onSelectCodec = viewModel::setVideoCodecPreference,
                onToggleLowBandwidthAbr = viewModel::setLowBandwidthProfile,
                onRequestKeyframe = viewModel::requestKeyframe,
                onDisconnect = onExitSession,
                onPositionChanged = viewModel::saveMenuHandlePosition,
                onToggleKeymapOverlay = viewModel::toggleKeymapOverlay,
                onEditKeymapLayout = { viewModel.setKeymapEditMode(true) },
                onTogglePointerCapture = viewModel::togglePointerCapture,
                onToggleClipboardAutoSync = viewModel::toggleClipboardAutoSync,
                onPushClipboardNow = viewModel::pushLocalClipboardNow,
                onSendClipboardPhoto = {
                    onSuppressBackgroundLock(true)
                    runCatching { clipboardPhotoPicker.launch("image/*") }
                        .onFailure { onSuppressBackgroundLock(false) }
                },
                onOpenDisplaySheet = viewModel::openDisplaySheet,
                onOpenFileBrowserSheet = viewModel::openFileBrowserSheet,
                onOpenShellDrawer = viewModel::openShellDrawer,
                onToggleAnnotations = viewModel::toggleAnnotationsOverlay,
                onOpenSupportChat = viewModel::openSupportChatDrawer,
                onOpenPowerSheet = viewModel::openPowerSheet,
            )
        }

        // Transient error / status toast
        state.errorToast?.let { toast ->
            Surface(
                shape = RoundedCornerShape(VersyxRadius.Control),
                color = VersyxColors.Elevated,
                border = BorderStroke(1.dp, VersyxColors.AccentWarning),
                modifier = Modifier
                    .align(Alignment.TopCenter)
                    .statusBarsPadding()
                    .padding(top = 46.dp, start = 16.dp, end = 16.dp),
            ) {
                Row(
                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = toast,
                        style = MaterialTheme.typography.bodySmall,
                        color = VersyxColors.TextPrimary,
                        modifier = Modifier.weight(1f, fill = false),
                    )
                    IconButton(onClick = viewModel::clearErrorToast) {
                        Icon(Icons.Outlined.Close, contentDescription = "Dismiss", tint = VersyxColors.TextMuted)
                    }
                }
            }
        }

        // Unified 3-Mode Mobile Keyboard Bar anchored above WindowInsets.ime
        if (state.keyboardVisible) {
            Column(
                modifier = Modifier
                    .align(Alignment.BottomCenter)
                    .fillMaxWidth()
                    .imePadding()
                    .navigationBarsPadding()
                    .onSizeChanged { sz -> keyboardBarHeightPx = sz.height.toFloat() },
            ) {
                MobileKeyboardBar(
                    mode = state.keyboardMode,
                    stickyModifiers = state.stickyModifiers,
                    keyDeck = state.keyDeck,
                    onSelectMode = viewModel::setKeyboardMode,
                    onDismiss = viewModel::toggleKeyboardVisible,
                    onTypeUnicode = viewModel.inputController::typeUnicodeText,
                    onSendBackspace = { count ->
                        repeat(count.coerceAtMost(64)) {
                            viewModel.inputController.tapKeyName("backspace")
                        }
                    },
                    onSendEnter = { viewModel.inputController.tapKeyName("enter") },
                    onSendHotkey = viewModel.inputController::sendHotkey,
                    onModifierTapped = viewModel::onStickyModifierTapped,
                    onPcKeyTapped = viewModel::onPcKeyTapped,
                    onReleaseStickyModifiers = viewModel::releaseStickyModifiers,
                )
            }
        }

        // Modal Power-User & Keymap Inspector Sheets
        state.selectedKeymapControl?.takeIf { state.keymapEditMode }?.let { ctrl ->
            KeymapControlInspectorSheet(
                control = ctrl,
                onDismiss = viewModel::dismissKeymapControlInspector,
                onApply = viewModel::updateKeymapControl,
                onDelete = viewModel::deleteKeymapControl,
            )
        }

        if (state.showDisplaySheet) {
            DisplaySheet(
                monitors = state.capabilities?.monitors.orEmpty(),
                activeMonitorIndex = state.capabilities?.activeMonitor ?: 0,
                displayModeResponse = state.displayModeResponse,
                displayResizeAllowed = state.capabilities?.displayResizeAllowed == true,
                viewportWidthPx = state.viewportWidthPx.toInt(),
                viewportHeightPx = state.viewportHeightPx.toInt(),
                onSelectMonitor = viewModel::selectMonitor,
                onRefreshModes = viewModel::refreshDisplayModes,
                onApplyMode = viewModel::applyDisplayMode,
                onConfirmMode = viewModel::confirmDisplayMode,
                onRestoreMode = viewModel::restoreDisplayMode,
                onDismiss = viewModel::dismissDisplaySheet,
            )
        }

        if (state.showFileBrowserSheet) {
            FileBrowserSheet(
                browserState = state.fileBrowserState,
                transfers = state.transfers,
                fileBrowserAllowed = state.capabilities?.fileBrowserAllowed == true,
                filesAllowed = state.capabilities?.filesAllowed == true,
                pendingShareCount = state.pendingShareCount,
                onBrowseRoots = viewModel::browseRemoteRoots,
                onOpenDir = viewModel::browseRemoteDir,
                onCreateDir = viewModel::createRemoteDir,
                onRenameEntry = viewModel::renameRemoteEntry,
                onDeleteEntry = viewModel::deleteRemoteEntry,
                onDownloadFile = viewModel::downloadRemoteFile,
                onDownloadFolder = viewModel::downloadRemoteFolder,
                onRequestUploadFromDevice = { remoteDir ->
                    pendingUploadRemoteDir = remoteDir
                    onSuppressBackgroundLock(true)
                    runCatching { uploadFilePicker.launch(arrayOf("*/*")) }
                        .onFailure {
                            onSuppressBackgroundLock(false)
                            pendingUploadRemoteDir = null
                        }
                },
                onUploadPendingSharedFiles = { remoteDir ->
                    viewModel.uploadPendingSharedUris(context.contentResolver, remoteDir)
                },
                onCancelTransfer = viewModel::cancelFileTransfer,
                onDismiss = viewModel::dismissFileBrowserSheet,
            )
        }

        if (state.showShellDrawer) {
            RemoteShellDrawer(
                shellOpen = state.shellOpen,
                shellAllowed = state.capabilities?.remoteShellAllowed == true,
                activeKind = state.shellKind,
                shellLabel = state.shellLabel,
                statusMessage = state.shellStatusMessage,
                snapshot = state.terminalSnapshot,
                onOpenShell = viewModel::openRemoteShell,
                onCloseShell = viewModel::closeRemoteShell,
                onSendLine = viewModel::sendShellLine,
                onSendControlKey = viewModel::sendShellControlKey,
                onCopyPlainText = viewModel::copyRemoteTerminalPlainText,
                onClearTerminal = viewModel::clearRemoteTerminal,
                onDismiss = viewModel::dismissShellDrawer,
            )
        }

        if (state.showSupportChatDrawer) {
            SupportChatDrawer(
                messages = state.supportChatMessages,
                allowed = state.capabilities?.supportChatAllowed == true,
                onSendMessage = viewModel::sendSupportChatMessage,
                onDismiss = viewModel::dismissSupportChatDrawer,
            )
        }

        if (state.showPowerSheet) {
            PowerActionSheet(
                hostName = state.target.name,
                powerActionsAllowed = state.capabilities?.powerActionsAllowed == true,
                privacyCurtainSupported = state.capabilities?.privacyCurtainSupported == true,
                privacyCurtainAllowed = state.capabilities?.privacyCurtainAllowed == true,
                privacyCurtainActive = state.privacyCurtainActive,
                privacyCurtainLockLocalInput = state.privacyCurtainLocalInputLocked,
                onTogglePrivacyCurtain = viewModel::setPrivacyCurtain,
                onExecutePowerAction = viewModel::executeRemotePowerAction,
                onDismiss = viewModel::dismissPowerSheet,
            )
        }

        // Occluding lifecycle overlays (Connecting / Knock-to-Connect / Reconnecting / Disconnected)
        SessionStateOverlay(
            hostName = state.target.name,
            lifecycleState = state.lifecycleState,
            onRetryNow = viewModel::retryReconnectNow,
            onDisconnect = onExitSession,
        )
    }
}
