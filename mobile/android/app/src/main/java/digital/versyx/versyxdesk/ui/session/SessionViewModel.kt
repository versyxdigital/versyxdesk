package digital.versyx.versyxdesk.ui.session

import android.content.ClipData
import android.content.ClipboardManager
import android.content.ContentResolver
import android.content.Context
import android.graphics.Bitmap
import android.net.Uri
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.Surface
import digital.versyx.versyxdesk.audio.AudioFocusController
import digital.versyx.versyxdesk.audio.MobileAudioPlayer
import digital.versyx.versyxdesk.clipboard.MobileClipboardSync
import digital.versyx.versyxdesk.core.ActiveTransport
import digital.versyx.versyxdesk.core.ActiveVideoCodec
import digital.versyx.versyxdesk.core.AnnotationPointInfo
import digital.versyx.versyxdesk.core.AnnotationStatusInfo
import digital.versyx.versyxdesk.core.AppPreferencesStore
import digital.versyx.versyxdesk.core.AudioStatusInfo
import digital.versyx.versyxdesk.core.CustomShortcutButton
import digital.versyx.versyxdesk.core.DesktopSessionCallbacks
import digital.versyx.versyxdesk.core.DesktopSessionHandle
import digital.versyx.versyxdesk.core.DisplayModeResponseInfo
import digital.versyx.versyxdesk.core.EncodedVideoFrame
import digital.versyx.versyxdesk.core.FileBrowserResponseInfo
import digital.versyx.versyxdesk.core.FileTransferAckInfo
import digital.versyx.versyxdesk.core.GamepadStatusInfo
import digital.versyx.versyxdesk.core.IncomingAudioPacket
import digital.versyx.versyxdesk.core.MobileCoreBridge
import digital.versyx.versyxdesk.core.MobileInputMode
import digital.versyx.versyxdesk.core.MonitorDescriptor
import digital.versyx.versyxdesk.core.PrivacyCurtainStatusInfo
import digital.versyx.versyxdesk.core.RemoteCursorInfo
import digital.versyx.versyxdesk.core.RemotePowerActionKind
import digital.versyx.versyxdesk.core.RemoteShellEvent
import digital.versyx.versyxdesk.core.RemoteShellKind
import digital.versyx.versyxdesk.core.RgbaDesktopFrame
import digital.versyx.versyxdesk.core.SavedTarget
import digital.versyx.versyxdesk.core.SessionCapabilitiesInfo
import digital.versyx.versyxdesk.core.SessionConnectOptions
import digital.versyx.versyxdesk.core.SessionLifecycleState
import digital.versyx.versyxdesk.core.SessionTelemetryInfo
import digital.versyx.versyxdesk.core.SupportChatMessageInfo
import digital.versyx.versyxdesk.core.TargetProtocol
import digital.versyx.versyxdesk.core.TerminalEmulatorHandle
import digital.versyx.versyxdesk.core.TerminalSnapshotInfo
import digital.versyx.versyxdesk.core.TileOverlayFrame
import digital.versyx.versyxdesk.core.VideoCodecPreference
import digital.versyx.versyxdesk.core.VideoCodecSettings
import digital.versyx.versyxdesk.core.VideoCodecStatusInfo
import digital.versyx.versyxdesk.core.ViewportLayoutRect
import digital.versyx.versyxdesk.core.ViewportScaleMode
import digital.versyx.versyxdesk.core.ViewportTransformState
import digital.versyx.versyxdesk.files.ActiveTransferItem
import digital.versyx.versyxdesk.files.FileTransferManager
import digital.versyx.versyxdesk.input.PcModifierKey
import digital.versyx.versyxdesk.input.RemoteInputController
import digital.versyx.versyxdesk.input.StickyModifierState
import digital.versyx.versyxdesk.input.StickyModifierStateMachine
import digital.versyx.versyxdesk.input.peripherals.ConnectedControllerInfo
import digital.versyx.versyxdesk.input.peripherals.HardwareKeyboardMapper
import digital.versyx.versyxdesk.input.peripherals.HardwarePointerCaptureHost
import digital.versyx.versyxdesk.input.peripherals.PhysicalGamepadManager
import digital.versyx.versyxdesk.input.peripherals.StylusInputHandler
import digital.versyx.versyxdesk.keymap.KeymapAction
import digital.versyx.versyxdesk.keymap.KeymapButtonShape
import digital.versyx.versyxdesk.keymap.KeymapControl
import digital.versyx.versyxdesk.keymap.KeymapControlKind
import digital.versyx.versyxdesk.keymap.KeymapProfile
import digital.versyx.versyxdesk.keymap.KeymapProfileStore
import digital.versyx.versyxdesk.keymap.KeymapRadialSlice
import digital.versyx.versyxdesk.keymap.KeymapRuntimeController
import digital.versyx.versyxdesk.keymap.KeymapStickSide
import digital.versyx.versyxdesk.media.HardwareVideoDecoder
import digital.versyx.versyxdesk.media.OverlayCompositor
import digital.versyx.versyxdesk.media.OverlayCursorState
import digital.versyx.versyxdesk.network.NetworkMonitor
import digital.versyx.versyxdesk.ui.keymap.NewKeymapControlType
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.util.UUID

enum class KeyboardBarMode {
    INPUT,
    SHORTCUTS,
    PC_KEYBOARD,
}

data class SessionUiState(
    val target: SavedTarget,
    val lifecycleState: SessionLifecycleState = SessionLifecycleState.Connecting,
    val capabilities: SessionCapabilitiesInfo? = null,
    val telemetry: SessionTelemetryInfo = SessionTelemetryInfo(),
    val videoStatus: VideoCodecStatusInfo = VideoCodecStatusInfo(),
    val selectedCodecPreference: VideoCodecPreference = VideoCodecPreference.AUTO,
    val lowBandwidthProfile: Boolean = false,
    val desktopWidth: Int = 1920,
    val desktopHeight: Int = 1080,
    val viewportWidthPx: Float = 1080f,
    val viewportHeightPx: Float = 1920f,
    val scaleMode: ViewportScaleMode = ViewportScaleMode.FIT,
    val transform: ViewportTransformState = ViewportTransformState(),
    val layout: ViewportLayoutRect? = null,
    val inputMode: MobileInputMode = MobileInputMode.TRACKPAD,
    val showTelemetryHud: Boolean = true,
    val showFloatingMouse: Boolean = false,
    val floatingMouseDragLocked: Boolean = false,
    val floatingMouseXFraction: Float = 0.06f,
    val floatingMouseYFraction: Float = 0.68f,
    val menuHandleRightEdge: Boolean = true,
    val menuHandleYFraction: Float = 0.35f,
    val keyboardVisible: Boolean = false,
    val keyboardMode: KeyboardBarMode = KeyboardBarMode.INPUT,
    val stickyModifiers: Map<PcModifierKey, StickyModifierState> = emptyMap(),
    val audioMuted: Boolean = false,
    val audioSupported: Boolean = false,
    val audioBackendName: String = "Oboe",
    val isHardwareVideoActive: Boolean = false,
    val overlayBitmap: Bitmap? = null,
    val overlayGeneration: Long = 0L,
    val cursorState: OverlayCursorState? = null,
    val cursorX: Int = 960,
    val cursorY: Int = 540,
    val keyDeck: List<CustomShortcutButton> = emptyList(),
    val menuExpanded: Boolean = false,
    val errorToast: String? = null,
    // Milestone 27: Virtual Gaming Keymap & Physical Peripherals
    val keymapOverlayEnabled: Boolean = false,
    val keymapEditMode: Boolean = false,
    val activeKeymapProfile: KeymapProfile? = null,
    val allKeymapProfiles: List<KeymapProfile> = emptyList(),
    val selectedKeymapControlId: String? = null,
    val pointerCaptured: Boolean = false,
    val connectedControllers: List<ConnectedControllerInfo> = emptyList(),
    val stylusActive: Boolean = false,
    // Milestone 27: Power-User Parity Sheets
    val clipboardAutoSync: Boolean = true,
    val showDisplaySheet: Boolean = false,
    val displayModeResponse: DisplayModeResponseInfo? = null,
    val displayKeepCountdownSecs: Int = 0,
    val showFileBrowserSheet: Boolean = false,
    val fileBrowserState: FileBrowserResponseInfo? = null,
    val transfers: List<ActiveTransferItem> = emptyList(),
    val pendingShareCount: Int = 0,
    val showShellDrawer: Boolean = false,
    val shellOpen: Boolean = false,
    val shellKind: RemoteShellKind = RemoteShellKind.POWER_SHELL,
    val shellLabel: String? = null,
    val shellStatusMessage: String? = null,
    val terminalSnapshot: TerminalSnapshotInfo? = null,
    val annotationsActive: Boolean = false,
    val showSupportChatDrawer: Boolean = false,
    val supportChatMessages: List<SupportChatMessageInfo> = emptyList(),
    val unreadChatCount: Int = 0,
    val showPowerSheet: Boolean = false,
    val privacyCurtainActive: Boolean = false,
    val privacyCurtainLocalInputLocked: Boolean = false,
) {
    val activeTransport: ActiveTransport
        get() = capabilities?.activeTransport ?: ActiveTransport.TCP

    val inputAllowed: Boolean
        get() = capabilities?.inputAllowed ?: true

    val selectedKeymapControl: KeymapControl?
        get() = activeKeymapProfile?.controls?.firstOrNull { it.id == selectedKeymapControlId }
}

class SessionViewModel(
    private val context: Context,
    val coreBridge: MobileCoreBridge,
    private val preferencesStore: AppPreferencesStore,
    target: SavedTarget,
    keyDeck: List<CustomShortcutButton>,
    initialScaleMode: ViewportScaleMode = ViewportScaleMode.FIT,
    initialInputMode: MobileInputMode = MobileInputMode.TRACKPAD,
    initialShowHud: Boolean = true,
    initialShowFloatingMouse: Boolean = false,
    initialLowBandwidthAbr: Boolean = true,
    initialFloatingMouseXFraction: Float = 0.06f,
    initialFloatingMouseYFraction: Float = 0.68f,
    initialMenuHandleRightEdge: Boolean = true,
    initialMenuHandleYFraction: Float = 0.35f,
    private val keymapProfileStore: KeymapProfileStore? = null,
    initialKeymapOverlayEnabled: Boolean = false,
    initialActiveKeymapProfileId: String? = null,
    initialClipboardAutoSync: Boolean = true,
    initialControllerRumble: Boolean = true,
    initialPendingShareUris: List<Uri> = emptyList(),
    private val onConsumePendingShareUris: () -> List<Uri> = { emptyList() },
) {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)

    @Volatile
    private var sessionHandle: DesktopSessionHandle? = null

    @Volatile
    private var closed = false

    @Volatile
    private var controllerRumbleEnabled = initialControllerRumble

    private val overlayCompositor = OverlayCompositor()
    private val stickyModifierMachine = StickyModifierStateMachine()
    private val audioPlayer = MobileAudioPlayer(coreBridge)

    /** User preference for automatic cellular ABR; network transitions modulate live profile without overwriting this. */
    @Volatile
    private var autoCellularAbrEnabled: Boolean = initialLowBandwidthAbr

    @Volatile
    private var manualLowBandwidthOverride: Boolean? = null

    private var activeShellId: Int = 1
    private var terminalEmulator: TerminalEmulatorHandle? = null
    private var displayRevertCountdownJob: Job? = null

    val inputController = RemoteInputController(
        sessionProvider = { sessionHandle },
        onCursorMoved = { cx, cy ->
            _uiState.update { it.copy(cursorX = cx, cursorY = cy) }
        },
        onDragLockChanged = { locked ->
            _uiState.update { it.copy(floatingMouseDragLocked = locked) }
        },
    )

    val keymapRuntime = KeymapRuntimeController(
        inputController = inputController,
        sendGamepadReport = { report -> runCatching { sessionHandle?.sendGamepadEvent(report) } },
        isGamepadAllowed = { _uiState.value.capabilities?.gamepadAllowed == true },
    )

    val pointerCaptureHost = HardwarePointerCaptureHost(
        inputController = inputController,
        onCaptureStateChanged = { captured ->
            _uiState.update { it.copy(pointerCaptured = captured) }
        },
    )

    val gamepadManager = PhysicalGamepadManager(
        context = context,
        inputController = inputController,
        onSendGamepadReport = { report -> runCatching { sessionHandle?.sendGamepadEvent(report) } },
        onControllersChanged = { controllers ->
            _uiState.update { it.copy(connectedControllers = controllers) }
        },
        isNativeGamepadAvailable = {
            val caps = _uiState.value.capabilities
            caps != null && caps.gamepadAllowed && caps.gamepadDriverAvailable
        },
        isRumbleEnabled = { controllerRumbleEnabled },
    )

    val stylusHandler = StylusInputHandler(
        coreBridge = coreBridge,
        inputController = inputController,
        sendPenEvent = { ev -> runCatching { sessionHandle?.sendPenEvent(ev) ?: false }.getOrDefault(false) },
        isPenSupported = { _uiState.value.capabilities?.penInputSupported == true },
        onStylusDetected = { _uiState.update { it.copy(stylusActive = true) } },
    )

    val clipboardSync = MobileClipboardSync(
        context = context,
        coreBridge = coreBridge,
        onSendTextToRemote = { text -> runCatching { sessionHandle?.sendClipboardText(text) } },
        onSendImagePngToRemote = { png -> runCatching { sessionHandle?.sendClipboardImage(png) } },
        isClipboardAllowed = { _uiState.value.capabilities?.clipboardAllowed == true },
        isClipboardImageSupported = { _uiState.value.capabilities?.clipboardImageSupported == true },
        isAutoSyncEnabled = { _uiState.value.clipboardAutoSync },
    )

    val fileTransferManager = FileTransferManager(
        stagingRootDir = FileTransferManager.defaultRoot(context),
        sessionProvider = { sessionHandle },
        scope = scope,
        maxChunkedBytesProvider = {
            val cap = _uiState.value.capabilities?.maxChunkedFileBytes ?: 0L
            if (cap > 0L) cap else FileTransferManager.MAX_CHUNKED_FILE_BYTES
        },
        ownPackageName = context.packageName,
    )

    private val videoDecoder = HardwareVideoDecoder(
        coreBridge = coreBridge,
        onRequestKeyframe = { sessionHandle?.requestKeyframe() },
        onDecodeOk = { sessionHandle?.reportVideoDecodeOk() },
        onDecodeError = { monitorIdx ->
            runCatching { sessionHandle?.reportVideoDecodeError(monitorIdx) }.getOrNull()
        },
        onVideoKeyframeRendered = {
            val cleared = overlayCompositor.clearOverlay()
            _uiState.update {
                it.copy(
                    overlayBitmap = cleared,
                    overlayGeneration = it.overlayGeneration + 1L,
                )
            }
        },
    )

    private var audioFocusController: AudioFocusController? = null
    private var networkMonitor: NetworkMonitor? = null

    private var currentImeBottomPx: Float = 0f
    private var currentKeyboardBarHeightPx: Float = 0f

    private val initialHwDecodeAvailable: Boolean =
        target.protocol == TargetProtocol.NATIVE &&
            HardwareVideoDecoder.probeDeviceCapabilities().let { it.hardwareH264 || it.hardwareHevc }

    private val initialProfile: KeymapProfile? =
        keymapProfileStore?.profileForHost(target.id, initialActiveKeymapProfileId)
            ?: runCatching { coreBridge.defaultKeymapPresets().firstOrNull() }.getOrNull()

    private val _uiState = MutableStateFlow(
        SessionUiState(
            target = target,
            scaleMode = initialScaleMode,
            inputMode = initialInputMode,
            showTelemetryHud = initialShowHud,
            showFloatingMouse = initialShowFloatingMouse,
            lowBandwidthProfile = false,
            floatingMouseXFraction = initialFloatingMouseXFraction,
            floatingMouseYFraction = initialFloatingMouseYFraction,
            menuHandleRightEdge = initialMenuHandleRightEdge,
            menuHandleYFraction = initialMenuHandleYFraction,
            isHardwareVideoActive = initialHwDecodeAvailable,
            keyDeck = keyDeck,
            stickyModifiers = stickyModifierMachine.snapshot(),
            keymapOverlayEnabled = initialKeymapOverlayEnabled,
            activeKeymapProfile = initialProfile,
            allKeymapProfiles = keymapProfileStore?.profiles?.value.orEmpty(),
            clipboardAutoSync = initialClipboardAutoSync,
            pendingShareCount = initialPendingShareUris.size,
        ),
    )
    val uiState: StateFlow<SessionUiState> = _uiState.asStateFlow()

    init {
        scope.launch {
            fileTransferManager.transfers.collect { list ->
                _uiState.update { it.copy(transfers = list) }
            }
        }
        keymapProfileStore?.let { store ->
            scope.launch {
                store.profiles.collect { list ->
                    _uiState.update { prev ->
                        val updatedActive = prev.activeKeymapProfile?.let { cur ->
                            list.firstOrNull { it.id == cur.id } ?: cur
                        } ?: list.firstOrNull()
                        prev.copy(allKeymapProfiles = list, activeKeymapProfile = updatedActive)
                    }
                }
            }
        }
    }

    fun startSession() {
        if (closed || sessionHandle != null) return
        val target = _uiState.value.target
        val decodeCaps = HardwareVideoDecoder.probeDeviceCapabilities()

        gamepadManager.startMonitoring()
        clipboardSync.startObserving()

        audioFocusController = AudioFocusController(
            context = context,
            onFocusChanged = { focus -> audioPlayer.onFocusStateChanged(focus) },
            onBecomingNoisy = {
                audioPlayer.onBecomingNoisy()
                _uiState.update {
                    it.copy(
                        audioMuted = true,
                        errorToast = "Audio output disconnected — muted automatically.",
                    )
                }
            },
        )

        networkMonitor = NetworkMonitor(context = context) { snap ->
            if (closed) return@NetworkMonitor
            sessionHandle?.setNetworkChanged()
            if (_uiState.value.capabilities?.mobileAbrSupported == true && manualLowBandwidthOverride == null) {
                val targetLowBw = autoCellularAbrEnabled && snap.onCellular
                applyLiveLowBandwidthProfile(targetLowBw)
            }
        }.also { it.start() }

        val onCellularNow = networkMonitor?.currentSnapshot()?.onCellular == true
        val useLowBw = autoCellularAbrEnabled && onCellularNow
        _uiState.update { it.copy(lowBandwidthProfile = useLowBw) }

        val connectOptions = SessionConnectOptions(
            target = target,
            clientName = "VersyxDesk Android",
            hardwareVideoH264 = decodeCaps.hardwareH264,
            hardwareVideoHevc = decodeCaps.hardwareHevc,
            multiMonitorVideo = false,
            initialVideoConfig = buildVideoCodecSettings(
                mode = if (decodeCaps.hardwareH264 || decodeCaps.hardwareHevc) {
                    VideoCodecPreference.AUTO
                } else {
                    VideoCodecPreference.TILES
                },
                lowBandwidth = useLowBw,
            ),
            autoReconnect = true,
            enableTouchInput = true,
            enableGamepad = true,
            enableMobileAbr = true,
        )

        val callbacks = object : DesktopSessionCallbacks {
            override fun onStateChanged(state: SessionLifecycleState) {
                if (closed) return
                when (state) {
                    is SessionLifecycleState.Connecting,
                    is SessionLifecycleState.Reconnecting,
                    is SessionLifecycleState.Disconnected,
                    -> videoDecoder.reset()
                    else -> Unit
                }
                _uiState.update { it.copy(lifecycleState = state) }
                if (state is SessionLifecycleState.Disconnected) {
                    releaseAllHeldInput()
                }
            }

            override fun onReady(capabilities: SessionCapabilitiesInfo) {
                if (closed) return
                // Do not reset videoDecoder here: `onStateChanged(Connecting/Reconnecting)` already
                // reset before any new connection can emit frames, whereas `vxd-mob-media` can
                // deliver initial IDR #1 concurrently with `onReady`.
                inputController.inputAllowed = capabilities.inputAllowed
                inputController.relativeMouseSupported = capabilities.relativeMouseSupported
                inputController.trackpadUseAbsoluteCoordinates = true
                inputController.touchInputSupported = capabilities.touchInputSupported
                inputController.activeMonitor = capabilities.activeMonitor
                inputController.updateDesktopGeometry(capabilities.width, capabilities.height)

                if (capabilities.audioSupported && capabilities.audioAllowed && target.enableAudio) {
                    audioFocusController?.requestFocus()
                    audioPlayer.start()
                }

                _uiState.update { prev ->
                    val next = prev.copy(
                        lifecycleState = SessionLifecycleState.Connected,
                        capabilities = capabilities,
                        desktopWidth = capabilities.width.coerceAtLeast(1),
                        desktopHeight = capabilities.height.coerceAtLeast(1),
                        audioSupported = capabilities.audioSupported && capabilities.audioAllowed,
                        audioBackendName = audioPlayer.activeBackendName,
                        privacyCurtainActive = capabilities.privacyCurtainActive,
                        privacyCurtainLocalInputLocked = capabilities.privacyCurtainLocalInputLocked,
                        // Enforce View-Only: disable keymap overlay if token disallows input.
                        keymapOverlayEnabled = prev.keymapOverlayEnabled && capabilities.inputAllowed,
                    )
                    recomputeLayout(next)
                }

                if (capabilities.mobileAbrSupported && manualLowBandwidthOverride == null) {
                    val onCell = networkMonitor?.currentSnapshot()?.onCellular == true
                    val targetLowBw = autoCellularAbrEnabled && onCell
                    if (_uiState.value.lowBandwidthProfile != targetLowBw) {
                        applyLiveLowBandwidthProfile(targetLowBw)
                    }
                }
            }

            override fun onVideoFrame(frame: EncodedVideoFrame) {
                if (closed) return
                val isHw = frame.codec != ActiveVideoCodec.TILES
                if (isHw) {
                    videoDecoder.submitFrame(frame)
                }
                if (_uiState.value.isHardwareVideoActive != isHw ||
                    _uiState.value.desktopWidth != frame.width ||
                    _uiState.value.desktopHeight != frame.height
                ) {
                    inputController.updateDesktopGeometry(frame.width, frame.height)
                    _uiState.update { prev ->
                        recomputeLayout(
                            prev.copy(
                                isHardwareVideoActive = isHw,
                                desktopWidth = frame.width.coerceAtLeast(1),
                                desktopHeight = frame.height.coerceAtLeast(1),
                            ),
                        )
                    }
                }
            }

            override fun onTileOverlay(overlay: TileOverlayFrame) {
                if (closed) return
                val bmp = overlayCompositor.applyTileOverlay(overlay)
                _uiState.update {
                    it.copy(
                        overlayBitmap = bmp,
                        overlayGeneration = it.overlayGeneration + 1L,
                    )
                }
            }

            override fun onRgbaFrame(frame: RgbaDesktopFrame) {
                if (closed) return
                val bmp = overlayCompositor.applyRgbaFrame(frame)
                inputController.updateDesktopGeometry(frame.width, frame.height)
                _uiState.update { prev ->
                    recomputeLayout(
                        prev.copy(
                            isHardwareVideoActive = false,
                            desktopWidth = frame.width.coerceAtLeast(1),
                            desktopHeight = frame.height.coerceAtLeast(1),
                            overlayBitmap = bmp,
                            overlayGeneration = prev.overlayGeneration + 1L,
                        ),
                    )
                }
            }

            override fun onCursorShape(cursor: RemoteCursorInfo) {
                if (closed) return
                val updated = overlayCompositor.updateCursor(cursor)
                _uiState.update { it.copy(cursorState = updated) }
            }

            override fun onAudioPacket(packet: IncomingAudioPacket) {
                if (closed) return
                audioPlayer.enqueuePacket(packet)
            }

            override fun onAudioStatus(status: AudioStatusInfo) {
                if (closed) return
                _uiState.update { it.copy(audioSupported = status.supported && status.allowed) }
            }

            override fun onMonitorsChanged(
                monitors: List<MonitorDescriptor>,
                activeMonitor: Int,
                width: Int,
                height: Int,
            ) {
                if (closed) return
                if (inputController.activeMonitor != activeMonitor) {
                    videoDecoder.reset()
                }
                inputController.activeMonitor = activeMonitor
                inputController.updateDesktopGeometry(width, height)
                _uiState.update { prev ->
                    recomputeLayout(
                        prev.copy(
                            capabilities = prev.capabilities?.copy(
                                monitors = monitors.ifEmpty { prev.capabilities.monitors },
                                activeMonitor = activeMonitor,
                                width = width,
                                height = height,
                            ),
                            desktopWidth = width.coerceAtLeast(1),
                            desktopHeight = height.coerceAtLeast(1),
                        ),
                    )
                }
            }

            override fun onClipboardText(text: String) {
                if (closed) return
                scope.launch { clipboardSync.onRemoteClipboardText(text) }
            }

            override fun onClipboardImage(pngBytes: ByteArray, width: Int, height: Int) {
                if (closed) return
                scope.launch(Dispatchers.IO) { clipboardSync.onRemoteClipboardImage(pngBytes) }
            }

            override fun onTelemetry(telemetry: SessionTelemetryInfo) {
                if (closed) return
                _uiState.update { it.copy(telemetry = telemetry) }
            }

            override fun onVideoCodecStatus(status: VideoCodecStatusInfo) {
                if (closed) return
                val isHw = status.activeCodec != ActiveVideoCodec.TILES
                _uiState.update {
                    it.copy(
                        videoStatus = status,
                        isHardwareVideoActive = isHw,
                        lowBandwidthProfile = status.lowBandwidthProfile,
                    )
                }
            }

            override fun onGamepadStatus(status: GamepadStatusInfo) {
                if (closed) return
                gamepadManager.onGamepadStatus(status)
                if (!status.message.isNullOrBlank() && status.errorCode != null) {
                    _uiState.update { it.copy(errorToast = status.message) }
                }
            }

            override fun onPrivacyCurtainStatus(status: PrivacyCurtainStatusInfo) {
                if (closed) return
                _uiState.update {
                    it.copy(
                        privacyCurtainActive = status.active,
                        privacyCurtainLocalInputLocked = status.localInputLocked,
                        errorToast = status.error ?: it.errorToast,
                    )
                }
            }

            override fun onAnnotationStatus(status: AnnotationStatusInfo) {
                if (closed) return
                if (!status.allowed && _uiState.value.annotationsActive) {
                    _uiState.update {
                        it.copy(
                            annotationsActive = false,
                            errorToast = status.error ?: status.message ?: "Annotations disabled by host.",
                        )
                    }
                }
            }

            override fun onSupportChat(message: SupportChatMessageInfo) {
                if (closed) return
                _uiState.update { prev ->
                    val hasClientId = !message.clientMsgId.isNullOrBlank()
                    val isSelfEcho = hasClientId &&
                        prev.supportChatMessages.any { it.clientMsgId == message.clientMsgId }
                    val dedup = prev.supportChatMessages.filterNot { existing ->
                        (message.id != 0L && existing.id == message.id) ||
                            (hasClientId && existing.clientMsgId == message.clientMsgId)
                    }
                    val unreadInc = if (prev.showSupportChatDrawer || isSelfEcho) 0 else 1
                    prev.copy(
                        supportChatMessages = (dedup + message).takeLast(120),
                        unreadChatCount = prev.unreadChatCount + unreadInc,
                    )
                }
            }

            override fun onShellEvent(event: RemoteShellEvent) {
                if (closed) return
                scope.launch {
                    if (!closed) handleShellEvent(event)
                }
            }

            override fun onFileTransferAck(ack: FileTransferAckInfo) {
                if (closed) return
                if (!ack.ok && !ack.error.isNullOrBlank()) {
                    _uiState.update { it.copy(errorToast = "Transfer failed (${ack.filename}): ${ack.error}") }
                }
            }

            override fun onDisplayModeUpdate(response: DisplayModeResponseInfo) {
                if (closed) return
                applyDisplayModeResponse(response)
            }

            override fun onError(message: String) {
                if (closed) return
                _uiState.update { it.copy(errorToast = message) }
            }
        }

        runCatching { coreBridge.connectSession(connectOptions, callbacks) }
            .onSuccess { handle -> sessionHandle = handle }
            .onFailure { err ->
                _uiState.update {
                    it.copy(
                        lifecycleState = SessionLifecycleState.Disconnected(
                            reason = err.message ?: "Unable to start remote session.",
                            recoverable = false,
                        ),
                    )
                }
            }
    }

    // -------------------------------------------------------------------------
    // Hardware Keyboard & Physical Gamepad Activity Interception
    // -------------------------------------------------------------------------

    fun handleHardwareKeyEvent(event: KeyEvent): Boolean {
        if (!_uiState.value.inputAllowed) return false
        if (gamepadManager.handleKeyEvent(event)) return true

        // Local Ctrl+Alt+G releases hardware pointer capture cleanly without forwarding.
        if (event.action == KeyEvent.ACTION_DOWN && HardwareKeyboardMapper.isPointerReleaseChord(event)) {
            if (pointerCaptureHost.isCaptured) {
                pointerCaptureHost.releaseCapture()
                _uiState.update { it.copy(errorToast = "Hardware pointer released.") }
                return true
            }
        }

        // Do not intercept typing when local modal editors, input sheets, or native IME bar are focused.
        val s = _uiState.value
        if (s.showShellDrawer ||
            s.showSupportChatDrawer ||
            s.showFileBrowserSheet ||
            s.showDisplaySheet ||
            s.showPowerSheet ||
            s.selectedKeymapControlId != null ||
            (s.keyboardVisible && s.keyboardMode == KeyboardBarMode.INPUT)
        ) {
            return false
        }

        val mapped = HardwareKeyboardMapper.mapKeyCode(event.keyCode) ?: return false
        return when (event.action) {
            KeyEvent.ACTION_DOWN -> {
                inputController.sendKeyName(mapped, true)
                true
            }
            KeyEvent.ACTION_UP -> {
                inputController.sendKeyName(mapped, false)
                true
            }
            else -> false
        }
    }

    fun handleHardwareGenericMotionEvent(event: MotionEvent): Boolean {
        if (!_uiState.value.inputAllowed) return false
        return gamepadManager.handleGenericMotionEvent(event)
    }

    fun togglePointerCapture() {
        if (!_uiState.value.inputAllowed) return
        if (pointerCaptureHost.isCaptured) {
            pointerCaptureHost.releaseCapture()
        } else {
            val captured = pointerCaptureHost.requestCapture()
            if (!captured) {
                _uiState.update { it.copy(errorToast = "Tap viewport with a hardware mouse to capture pointer.") }
            }
        }
    }

    // -------------------------------------------------------------------------
    // Virtual Gaming Keymap Overlay & Editor Controls
    // -------------------------------------------------------------------------

    fun toggleKeymapOverlay() {
        if (!_uiState.value.inputAllowed) return
        val next = !_uiState.value.keymapOverlayEnabled
        if (!next) {
            keymapRuntime.releaseAllControls()
        }
        scope.launch { preferencesStore.setKeymapOverlayEnabled(next) }
        _uiState.update {
            it.copy(
                keymapOverlayEnabled = next,
                keymapEditMode = if (!next) false else it.keymapEditMode,
                selectedKeymapControlId = if (!next) null else it.selectedKeymapControlId,
                menuExpanded = false,
            )
        }
    }

    fun setKeymapEditMode(enabled: Boolean) {
        if (enabled && !_uiState.value.inputAllowed) return
        keymapRuntime.releaseAllControls()
        _uiState.update {
            it.copy(
                keymapOverlayEnabled = if (enabled) true else it.keymapOverlayEnabled,
                keymapEditMode = enabled,
                selectedKeymapControlId = if (!enabled) null else it.selectedKeymapControlId,
                menuExpanded = false,
            )
        }
    }

    fun selectKeymapProfile(profile: KeymapProfile) {
        keymapRuntime.releaseAllControls()
        scope.launch { preferencesStore.setActiveKeymapProfileId(profile.id) }
        _uiState.update {
            it.copy(
                activeKeymapProfile = profile,
                selectedKeymapControlId = null,
            )
        }
    }

    fun selectKeymapControlForInspector(control: KeymapControl) {
        _uiState.update { it.copy(selectedKeymapControlId = control.id) }
    }

    fun dismissKeymapControlInspector() {
        _uiState.update { it.copy(selectedKeymapControlId = null) }
    }

    fun moveKeymapControl(controlId: String, newX: Float, newY: Float) {
        val current = _uiState.value.activeKeymapProfile ?: return
        val updated = current.copy(
            controls = current.controls.map { c ->
                if (c.id == controlId) c.copy(x = newX.coerceIn(0f, 1f), y = newY.coerceIn(0f, 1f)) else c
            },
        )
        persistKeymapProfileUpdate(updated)
    }

    fun updateKeymapControl(control: KeymapControl) {
        val current = _uiState.value.activeKeymapProfile ?: return
        val updated = current.copy(
            controls = current.controls.map { c -> if (c.id == control.id) control else c },
        )
        persistKeymapProfileUpdate(updated)
        _uiState.update { it.copy(selectedKeymapControlId = null) }
    }

    fun deleteKeymapControl(controlId: String) {
        val current = _uiState.value.activeKeymapProfile ?: return
        val updated = current.copy(controls = current.controls.filterNot { it.id == controlId })
        persistKeymapProfileUpdate(updated)
        _uiState.update { it.copy(selectedKeymapControlId = null) }
    }

    fun addKeymapControl(type: NewKeymapControlType) {
        val current = _uiState.value.activeKeymapProfile ?: return
        val id = "ctrl-${UUID.randomUUID().toString().take(6)}"
        val control = when (type) {
            NewKeymapControlType.WASD_PAD -> KeymapControl(id, 0.2f, 0.72f, 0.24f, 0.65f, KeymapControlKind.WasdPad())
            NewKeymapControlType.ANALOG_STICK -> KeymapControl(id, 0.22f, 0.72f, 0.22f, 0.65f, KeymapControlKind.AnalogStick(KeymapStickSide.LEFT))
            NewKeymapControlType.D_PAD -> KeymapControl(
                id,
                0.24f,
                0.42f,
                0.20f,
                0.65f,
                KeymapControlKind.DPad(
                    up = KeymapAction.KeyChord(listOf("up")),
                    down = KeymapAction.KeyChord(listOf("down")),
                    left = KeymapAction.KeyChord(listOf("left")),
                    right = KeymapAction.KeyChord(listOf("right")),
                ),
            )
            NewKeymapControlType.KEY_BUTTON -> KeymapControl(
                id,
                0.78f,
                0.62f,
                0.11f,
                0.70f,
                KeymapControlKind.KeyButton("SPACE", KeymapButtonShape.CIRCLE, KeymapAction.KeyChord(listOf("space"))),
            )
            NewKeymapControlType.RADIAL_MENU -> KeymapControl(
                id,
                0.5f,
                0.5f,
                0.12f,
                0.72f,
                KeymapControlKind.RadialMenu(
                    label = "WHEEL",
                    slices = listOf(
                        KeymapRadialSlice("1", KeymapAction.KeyChord(listOf("1"))),
                        KeymapRadialSlice("2", KeymapAction.KeyChord(listOf("2"))),
                        KeymapRadialSlice("3", KeymapAction.KeyChord(listOf("3"))),
                        KeymapRadialSlice("4", KeymapAction.KeyChord(listOf("4"))),
                    ),
                ),
            )
            NewKeymapControlType.TOUCH_LOOK_PAD -> KeymapControl(id, 0.72f, 0.5f, 0.20f, 0.40f, KeymapControlKind.TouchLookPad())
        }
        val updated = current.copy(controls = current.controls + control)
        persistKeymapProfileUpdate(updated)
        _uiState.update { it.copy(selectedKeymapControlId = id) }
    }

    fun importKeymapJson(rawJson: String) {
        val res = keymapProfileStore?.importProfileJson(rawJson)
            ?: runCatching { coreBridge.importKeymapProfileJson(rawJson) }
        res.onSuccess { prof ->
            selectKeymapProfile(prof)
            _uiState.update { it.copy(errorToast = "Imported keymap: ${prof.name}") }
        }.onFailure { err ->
            _uiState.update { it.copy(errorToast = err.message ?: "Invalid keymap JSON.") }
        }
    }

    fun exportActiveKeymapJson(): Result<String> {
        val prof = _uiState.value.activeKeymapProfile
            ?: return Result.failure(IllegalStateException("No active keymap profile."))
        return keymapProfileStore?.exportProfileJson(prof)
            ?: runCatching { coreBridge.exportKeymapProfileJson(prof) }
    }

    private fun persistKeymapProfileUpdate(profile: KeymapProfile) {
        val store = keymapProfileStore
        if (store != null) {
            store.saveProfile(profile)
                .onSuccess { validated -> _uiState.update { it.copy(activeKeymapProfile = validated) } }
                .onFailure { err -> _uiState.update { it.copy(errorToast = err.message ?: "Keymap validation error.") } }
        } else {
            _uiState.update { it.copy(activeKeymapProfile = profile) }
        }
    }

    // -------------------------------------------------------------------------
    // Power-User Sheets: Display, Clipboard, Files, ConPTY Shell, Annotations, Chat, Power
    // -------------------------------------------------------------------------

    fun toggleClipboardAutoSync(enabled: Boolean) {
        scope.launch { preferencesStore.setClipboardAutoSync(enabled) }
        _uiState.update { it.copy(clipboardAutoSync = enabled) }
    }

    fun pushLocalClipboardNow() {
        val ok = clipboardSync.syncLocalClipboardToRemote()
        if (ok) {
            _uiState.update { it.copy(errorToast = "Pushed local clipboard to host.") }
        }
    }

    fun sendClipboardPhotoUri(contentResolver: ContentResolver, uri: Uri) {
        scope.launch {
            val res = withContext(Dispatchers.IO) { clipboardSync.sendPhotoUriToRemote(contentResolver, uri) }
            res.onSuccess { bytes ->
                _uiState.update { it.copy(errorToast = "Sent photo to remote clipboard (${bytes / 1024} KiB PNG).") }
            }.onFailure { err ->
                _uiState.update { it.copy(errorToast = err.message ?: "Failed to send clipboard photo.") }
            }
        }
    }

    fun openDisplaySheet() {
        _uiState.update { it.copy(showDisplaySheet = true, menuExpanded = false) }
        refreshDisplayModes(_uiState.value.capabilities?.activeMonitor ?: 0)
    }

    fun dismissDisplaySheet() {
        _uiState.update { it.copy(showDisplaySheet = false) }
    }

    fun selectMonitor(monitorIndex: Int) {
        if (inputController.activeMonitor != monitorIndex) {
            videoDecoder.reset()
        }
        sessionHandle?.selectMonitor(monitorIndex)
    }

    fun refreshDisplayModes(monitorIndex: Int) {
        val handle = sessionHandle ?: return
        scope.launch {
            runCatching { withContext(Dispatchers.IO) { handle.requestDisplayModes(monitorIndex) } }
                .onSuccess { resp -> applyDisplayModeResponse(resp) }
        }
    }

    fun applyDisplayMode(
        width: Int,
        height: Int,
        refreshHz: Int?,
        dpiScalePct: Int?,
        autoRestoreOnDisconnect: Boolean,
    ) {
        val handle = sessionHandle ?: return
        val monitorIdx = _uiState.value.capabilities?.activeMonitor ?: 0
        scope.launch {
            runCatching {
                withContext(Dispatchers.IO) {
                    handle.applyDisplayMode(monitorIdx, width, height, refreshHz, dpiScalePct, autoRestoreOnDisconnect)
                }
            }.onSuccess { resp ->
                applyDisplayModeResponse(resp)
                if (!resp.ok && !resp.error.isNullOrBlank()) {
                    _uiState.update { it.copy(errorToast = resp.error) }
                }
            }.onFailure { err ->
                _uiState.update { it.copy(errorToast = err.message ?: "Display resize failed.") }
            }
        }
    }

    fun confirmDisplayMode() {
        val handle = sessionHandle ?: return
        val monitorIdx = _uiState.value.displayModeResponse?.monitorIndex
            ?: _uiState.value.capabilities?.activeMonitor ?: 0
        scope.launch {
            runCatching { withContext(Dispatchers.IO) { handle.confirmDisplayMode(monitorIdx) } }
                .onSuccess { resp -> applyDisplayModeResponse(resp) }
        }
    }

    fun restoreDisplayMode() {
        val handle = sessionHandle ?: return
        val monitorIdx = _uiState.value.displayModeResponse?.monitorIndex
            ?: _uiState.value.capabilities?.activeMonitor ?: 0
        scope.launch {
            runCatching { withContext(Dispatchers.IO) { handle.restoreDisplayMode(monitorIdx) } }
                .onSuccess { resp -> applyDisplayModeResponse(resp) }
        }
    }

    private fun applyDisplayModeResponse(resp: DisplayModeResponseInfo) {
        displayRevertCountdownJob?.cancel()
        if (resp.awaitingConfirm) {
            _uiState.update { it.copy(displayModeResponse = resp, displayKeepCountdownSecs = 15) }
            displayRevertCountdownJob = scope.launch {
                for (sec in 14 downTo 0) {
                    delay(1_000L)
                    _uiState.update { it.copy(displayKeepCountdownSecs = sec) }
                }
            }
        } else {
            _uiState.update { it.copy(displayModeResponse = resp, displayKeepCountdownSecs = 0) }
        }
    }

    fun openFileBrowserSheet() {
        _uiState.update { it.copy(showFileBrowserSheet = true, menuExpanded = false) }
        if (_uiState.value.capabilities?.fileBrowserAllowed == true) {
            browseRemoteRoots()
        }
    }

    fun dismissFileBrowserSheet() {
        _uiState.update { it.copy(showFileBrowserSheet = false) }
    }

    fun browseRemoteRoots() {
        val handle = sessionHandle ?: return
        scope.launch {
            runCatching { withContext(Dispatchers.IO) { handle.browseRemoteRoots() } }
                .onSuccess { resp -> _uiState.update { it.copy(fileBrowserState = resp) } }
                .onFailure { err -> _uiState.update { it.copy(errorToast = err.message ?: "Browse failed.") } }
        }
    }

    fun browseRemoteDir(path: String) {
        val handle = sessionHandle ?: return
        scope.launch {
            runCatching { withContext(Dispatchers.IO) { handle.browseRemoteDir(path) } }
                .onSuccess { resp -> _uiState.update { it.copy(fileBrowserState = resp) } }
                .onFailure { err -> _uiState.update { it.copy(errorToast = err.message ?: "Browse failed.") } }
        }
    }

    fun createRemoteDir(parentPath: String, name: String) {
        val handle = sessionHandle ?: return
        scope.launch {
            runCatching { withContext(Dispatchers.IO) { handle.createRemoteDir(parentPath, name) } }
                .onSuccess { resp -> _uiState.update { it.copy(fileBrowserState = resp) } }
                .onFailure { err -> _uiState.update { it.copy(errorToast = err.message ?: "Create folder failed.") } }
        }
    }

    fun renameRemoteEntry(fullPath: String, newName: String) {
        val handle = sessionHandle ?: return
        scope.launch {
            runCatching { withContext(Dispatchers.IO) { handle.renameRemoteEntry(fullPath, newName) } }
                .onSuccess { resp -> _uiState.update { it.copy(fileBrowserState = resp) } }
                .onFailure { err -> _uiState.update { it.copy(errorToast = err.message ?: "Rename failed.") } }
        }
    }

    fun deleteRemoteEntry(fullPath: String) {
        val handle = sessionHandle ?: return
        scope.launch {
            runCatching { withContext(Dispatchers.IO) { handle.deleteRemoteEntry(fullPath) } }
                .onSuccess { resp -> _uiState.update { it.copy(fileBrowserState = resp) } }
                .onFailure { err -> _uiState.update { it.copy(errorToast = err.message ?: "Delete failed.") } }
        }
    }

    fun uploadUri(contentResolver: ContentResolver, uri: Uri, remoteDir: String?) {
        fileTransferManager.enqueueUriUpload(contentResolver, uri, remoteDir)
    }

    fun uploadPendingSharedUris(contentResolver: ContentResolver, remoteDir: String?) {
        val uris = onConsumePendingShareUris()
        _uiState.update { it.copy(pendingShareCount = 0) }
        uris.forEach { uri -> fileTransferManager.enqueueUriUpload(contentResolver, uri, remoteDir) }
    }

    fun updatePendingShareCount(count: Int, notifyUser: Boolean = false) {
        _uiState.update {
            it.copy(
                pendingShareCount = count.coerceAtLeast(0),
                errorToast = if (notifyUser && count > 0) {
                    "$count shared file(s) ready — open Files to review and send."
                } else {
                    it.errorToast
                },
            )
        }
    }

    /** Dismisses all modal session sheets/drawers so Vault Lock always occludes session UI. */
    fun dismissAllSessionSheets() {
        _uiState.update {
            it.copy(
                menuExpanded = false,
                keymapEditMode = false,
                selectedKeymapControlId = null,
                showDisplaySheet = false,
                showFileBrowserSheet = false,
                showShellDrawer = false,
                showSupportChatDrawer = false,
                showPowerSheet = false,
            )
        }
    }

    fun downloadRemoteFile(filename: String, remoteDir: String?) {
        fileTransferManager.enqueueDownload(remoteFilename = filename, remoteDir = remoteDir)
    }

    fun downloadRemoteFolder(baseDir: String?, folderName: String) {
        scope.launch {
            fileTransferManager.enqueueFolderDownload(baseDir, folderName)
                .onSuccess { count -> _uiState.update { it.copy(errorToast = "Queued $count file(s) from $folderName.") } }
                .onFailure { err -> _uiState.update { it.copy(errorToast = err.message ?: "Folder download failed.") } }
        }
    }

    fun cancelFileTransfer(transferId: Long) {
        fileTransferManager.cancelTransfer(transferId)
    }

    fun openShellDrawer() {
        _uiState.update { it.copy(showShellDrawer = true, menuExpanded = false) }
        if (!_uiState.value.shellOpen && _uiState.value.capabilities?.remoteShellAllowed == true) {
            openRemoteShell(_uiState.value.shellKind)
        }
    }

    fun dismissShellDrawer() {
        _uiState.update { it.copy(showShellDrawer = false) }
    }

    fun openRemoteShell(kind: RemoteShellKind) {
        val handle = sessionHandle ?: return
        if (_uiState.value.shellOpen) {
            runCatching { handle.shellClose(activeShellId) }
        }
        activeShellId += 1
        if (terminalEmulator == null) {
            terminalEmulator = runCatching { coreBridge.createTerminalEmulator(96, 28) }.getOrNull()
        } else {
            terminalEmulator?.clearAll()
        }
        runCatching { handle.shellOpen(activeShellId, kind, 96, 28, null) }
        _uiState.update {
            it.copy(
                shellKind = kind,
                shellStatusMessage = "Opening ${kind.label()}…",
                terminalSnapshot = terminalEmulator?.snapshot(0),
            )
        }
    }

    fun closeRemoteShell() {
        runCatching { sessionHandle?.shellClose(activeShellId) }
        _uiState.update { it.copy(shellOpen = false, shellStatusMessage = "Shell closed.") }
    }

    fun sendShellLine(line: String) {
        val bytes = (line + "\r").toByteArray(Charsets.UTF_8)
        runCatching { sessionHandle?.shellSendInput(activeShellId, bytes) }
    }

    fun sendShellControlKey(key: String, ctrl: Boolean) {
        val encoded = coreBridge.encodeTerminalKeystroke(key = key, keyChar = null, ctrl = ctrl, alt = false, shift = false)
            ?: return
        runCatching { sessionHandle?.shellSendInput(activeShellId, encoded) }
    }

    fun clearRemoteTerminal() {
        terminalEmulator?.clearAll()
        _uiState.update { it.copy(terminalSnapshot = terminalEmulator?.snapshot(0)) }
    }

    fun copyRemoteTerminalPlainText() {
        val text = terminalEmulator?.extractPlainText(500)?.takeIf { it.isNotBlank() } ?: return
        val mgr = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager ?: return
        runCatching { mgr.setPrimaryClip(ClipData.newPlainText("VersyxDesk Shell", text)) }
        _uiState.update { it.copy(errorToast = "Copied terminal output.") }
    }

    private fun handleShellEvent(event: RemoteShellEvent) {
        when (event) {
            is RemoteShellEvent.Opened -> {
                activeShellId = event.shellId
                _uiState.update {
                    it.copy(
                        shellOpen = true,
                        shellKind = event.shellKind,
                        shellLabel = event.shellLabel,
                        shellStatusMessage = null,
                    )
                }
            }
            is RemoteShellEvent.Output -> {
                terminalEmulator?.feedBytes(event.data)
                _uiState.update { it.copy(terminalSnapshot = terminalEmulator?.snapshot(0)) }
            }
            is RemoteShellEvent.Exited -> {
                _uiState.update {
                    it.copy(
                        shellOpen = false,
                        shellStatusMessage = event.reason ?: "Exited (code ${event.exitCode ?: 0})",
                    )
                }
            }
            is RemoteShellEvent.PolicyChanged -> {
                _uiState.update {
                    it.copy(
                        shellOpen = if (!event.allowed) false else it.shellOpen,
                        shellStatusMessage = event.message,
                    )
                }
            }
            is RemoteShellEvent.Error -> {
                _uiState.update { it.copy(shellStatusMessage = event.message, errorToast = event.message) }
            }
            is RemoteShellEvent.SessionDisconnected -> {
                _uiState.update { it.copy(shellOpen = false, shellStatusMessage = event.reason) }
            }
        }
    }

    fun toggleAnnotationsOverlay() {
        if (_uiState.value.capabilities?.annotationsAllowed != true) return
        val next = !_uiState.value.annotationsActive
        if (!next) {
            runCatching { sessionHandle?.sendLaserOff() }
        }
        _uiState.update { it.copy(annotationsActive = next, menuExpanded = false) }
    }

    fun sendLaserMove(desktopX: Int, desktopY: Int, colorRgb: Int) {
        val mon = _uiState.value.capabilities?.activeMonitor ?: 0
        sessionHandle?.sendLaserMove(mon, desktopX, desktopY, colorRgb)
    }

    fun sendLaserOff() {
        sessionHandle?.sendLaserOff()
    }

    fun sendAnnotationStroke(
        strokeId: Long,
        colorRgb: Int,
        thicknessPx: Int,
        points: List<AnnotationPointInfo>,
        finished: Boolean,
    ) {
        val mon = _uiState.value.capabilities?.activeMonitor ?: 0
        sessionHandle?.sendAnnotationStroke(strokeId, mon, colorRgb, thicknessPx, points, finished)
    }

    fun clearAnnotations() {
        sessionHandle?.sendAnnotationClear()
    }

    fun openSupportChatDrawer() {
        _uiState.update { it.copy(showSupportChatDrawer = true, unreadChatCount = 0, menuExpanded = false) }
    }

    fun dismissSupportChatDrawer() {
        _uiState.update { it.copy(showSupportChatDrawer = false) }
    }

    fun sendSupportChatMessage(text: String) {
        val trimmed = text.trim()
        if (trimmed.isEmpty()) return
        val msgId = UUID.randomUUID().toString()
        runCatching { sessionHandle?.sendSupportChat(trimmed, msgId) }
        _uiState.update { prev ->
            prev.copy(
                supportChatMessages = (
                    prev.supportChatMessages + SupportChatMessageInfo(
                        id = System.currentTimeMillis(),
                        sender = "client",
                        senderName = "You",
                        text = trimmed,
                        timestampMs = System.currentTimeMillis(),
                        clientMsgId = msgId,
                    )
                    ).takeLast(120),
            )
        }
    }

    fun openPowerSheet() {
        _uiState.update { it.copy(showPowerSheet = true, menuExpanded = false) }
    }

    fun dismissPowerSheet() {
        _uiState.update { it.copy(showPowerSheet = false) }
    }

    fun setPrivacyCurtain(enabled: Boolean, lockLocalInput: Boolean) {
        runCatching { sessionHandle?.setPrivacyCurtain(enabled, lockLocalInput) }
            .onFailure { err -> _uiState.update { it.copy(errorToast = err.message ?: "Privacy Curtain failed.") } }
    }

    fun executeRemotePowerAction(action: RemotePowerActionKind) {
        val handle = sessionHandle ?: return
        scope.launch {
            runCatching { withContext(Dispatchers.IO) { handle.requestPowerAction(action) } }
                .onSuccess { res ->
                    _uiState.update {
                        it.copy(
                            showPowerSheet = false,
                            errorToast = if (res.ok) res.message else (res.error ?: "Power action rejected."),
                        )
                    }
                }
                .onFailure { err ->
                    _uiState.update { it.copy(errorToast = err.message ?: "Power action failed.") }
                }
        }
    }

    // -------------------------------------------------------------------------
    // Video, Viewport, Keyboard, Audio & Lifecycle Controls (Milestone 26+)
    // -------------------------------------------------------------------------

    fun attachVideoSurface(surface: Surface?) {
        videoDecoder.attachSurface(surface)
    }

    fun detachVideoSurfaceSync() {
        videoDecoder.detachSurfaceSync()
    }

    fun onViewportSizeChanged(widthPx: Float, heightPx: Float) {
        if (widthPx <= 0f || heightPx <= 0f) return
        _uiState.update { prev ->
            recomputeLayout(prev.copy(viewportWidthPx = widthPx, viewportHeightPx = heightPx))
        }
    }

    fun onPinchZoomPan(scaleFactor: Float, focusX: Float, focusY: Float, panDx: Float, panDy: Float) {
        _uiState.update { prev ->
            val currentLayout = prev.layout ?: computeLayoutFor(prev)
            val targetZoom = (prev.transform.zoom * scaleFactor).coerceIn(1f, 8f)
            val zoomed = coreBridge.applyPinchZoom(currentLayout, targetZoom, focusX, focusY)
            val panned = zoomed.copy(
                panX = zoomed.panX + panDx,
                panY = zoomed.panY + panDy,
            )
            recomputeLayout(prev.copy(transform = panned))
        }
    }

    fun setScaleMode(mode: ViewportScaleMode) {
        scope.launch { preferencesStore.setDefaultScaleMode(mode) }
        _uiState.update { prev ->
            recomputeLayout(
                prev.copy(
                    scaleMode = mode,
                    transform = ViewportTransformState(zoom = 1f, panX = 0f, panY = 0f),
                ),
            )
        }
    }

    fun setInputMode(mode: MobileInputMode) {
        releaseAllHeldInput()
        scope.launch { preferencesStore.setDefaultInputMode(mode) }
        _uiState.update { it.copy(inputMode = mode) }
    }

    fun toggleFloatingMouse() {
        val next = !_uiState.value.showFloatingMouse
        if (!next) {
            inputController.releaseAllHeldMouseButtons()
        }
        scope.launch { preferencesStore.setShowFloatingMouse(next) }
        _uiState.update { it.copy(showFloatingMouse = next) }
    }

    fun saveFloatingMousePosition(xFraction: Float, yFraction: Float) {
        val cx = xFraction.coerceIn(0f, 0.9f)
        val cy = yFraction.coerceIn(0.05f, 0.9f)
        _uiState.update { it.copy(floatingMouseXFraction = cx, floatingMouseYFraction = cy) }
        scope.launch { preferencesStore.setFloatingMousePosition(cx, cy) }
    }

    fun saveMenuHandlePosition(rightEdge: Boolean, yFraction: Float) {
        val cy = yFraction.coerceIn(0.10f, 0.85f)
        _uiState.update { it.copy(menuHandleRightEdge = rightEdge, menuHandleYFraction = cy) }
        scope.launch { preferencesStore.setMenuHandlePosition(rightEdge, cy) }
    }

    fun toggleTelemetryHud() {
        val next = !_uiState.value.showTelemetryHud
        scope.launch { preferencesStore.setShowTelemetryHud(next) }
        _uiState.update { it.copy(showTelemetryHud = next) }
    }

    fun toggleMenuExpanded() {
        _uiState.update { it.copy(menuExpanded = !it.menuExpanded) }
    }

    fun collapseMenu() {
        _uiState.update { it.copy(menuExpanded = false) }
    }

    fun toggleKeyboardVisible() {
        val next = !_uiState.value.keyboardVisible
        if (!next) {
            releaseStickyModifiers()
            currentImeBottomPx = 0f
            currentKeyboardBarHeightPx = 0f
        }
        _uiState.update { prev ->
            recomputeLayout(
                prev.copy(
                    keyboardVisible = next,
                    transform = if (!next) prev.transform.copy(panY = 0f) else prev.transform,
                ),
            )
        }
    }

    fun setKeyboardMode(mode: KeyboardBarMode) {
        releaseStickyModifiers()
        _uiState.update { it.copy(keyboardMode = mode, keyboardVisible = true) }
    }

    fun onKeyboardInsetsChanged(imeBottomPx: Float, barHeightPx: Float) {
        currentImeBottomPx = imeBottomPx.coerceAtLeast(0f)
        currentKeyboardBarHeightPx = barHeightPx.coerceAtLeast(0f)
        _uiState.update { prev ->
            val withInset = recomputeLayout(prev)
            if (currentImeBottomPx + currentKeyboardBarHeightPx > 0f && withInset.layout != null) {
                val safePan = coreBridge.computeKeyboardSafePan(
                    viewportW = withInset.viewportWidthPx,
                    viewportH = withInset.viewportHeightPx,
                    keyboardInsetH = currentImeBottomPx,
                    toolbarH = currentKeyboardBarHeightPx,
                    cursorDesktopX = withInset.cursorX,
                    cursorDesktopY = withInset.cursorY,
                    layout = withInset.layout,
                )
                recomputeLayout(withInset.copy(transform = safePan))
            } else {
                withInset
            }
        }
    }

    fun onStickyModifierTapped(modifier: PcModifierKey) {
        val steps = stickyModifierMachine.onModifierTapped(modifier)
        steps.forEach { step -> inputController.sendKeyName(step.keyName, step.pressed) }
        _uiState.update { it.copy(stickyModifiers = stickyModifierMachine.snapshot()) }
    }

    fun onPcKeyTapped(keyName: String) {
        val steps = stickyModifierMachine.onRegularKeyTapped(keyName)
        steps.forEach { step -> inputController.sendKeyName(step.keyName, step.pressed) }
        _uiState.update { it.copy(stickyModifiers = stickyModifierMachine.snapshot()) }
    }

    fun releaseStickyModifiers() {
        val steps = stickyModifierMachine.releaseAll()
        steps.forEach { step -> inputController.sendKeyName(step.keyName, step.pressed) }
        _uiState.update { it.copy(stickyModifiers = stickyModifierMachine.snapshot()) }
    }

    fun toggleAudioMute() {
        val nextMuted = !audioPlayer.isMuted()
        audioPlayer.setMuted(nextMuted)
        if (nextMuted) {
            audioFocusController?.abandonFocus()
        } else {
            audioFocusController?.requestFocus()
            audioPlayer.start()
        }
        sessionHandle?.setAudioEnabled(!nextMuted)
        _uiState.update { it.copy(audioMuted = nextMuted) }
    }

    fun setVideoCodecPreference(mode: VideoCodecPreference) {
        val lowBw = _uiState.value.lowBandwidthProfile
        runCatching {
            sessionHandle?.setVideoCodecConfig(buildVideoCodecSettings(mode = mode, lowBandwidth = lowBw))
            sessionHandle?.requestKeyframe()
        }
        _uiState.update { it.copy(selectedCodecPreference = mode) }
    }

    fun setLowBandwidthProfile(enabled: Boolean) {
        // Per-session manual override does not overwrite the global auto-on-mobile-data preference.
        manualLowBandwidthOverride = enabled
        applyLiveLowBandwidthProfile(enabled)
    }

    private fun applyLiveLowBandwidthProfile(enabled: Boolean) {
        val mode = _uiState.value.selectedCodecPreference
        runCatching {
            sessionHandle?.setVideoCodecConfig(buildVideoCodecSettings(mode = mode, lowBandwidth = enabled))
        }
        _uiState.update { it.copy(lowBandwidthProfile = enabled) }
    }

    private fun buildVideoCodecSettings(
        mode: VideoCodecPreference,
        lowBandwidth: Boolean,
    ): VideoCodecSettings = VideoCodecSettings(
        mode = mode,
        maxBitrateKbps = if (lowBandwidth) 2_500 else 0,
        losslessTextRefinement = true,
        minBitrateKbps = if (lowBandwidth) 300 else 0,
        maxFps = if (lowBandwidth) 30 else 0,
        keyframeIntervalSecs = 0,
        lowBandwidthProfile = lowBandwidth,
    )

    fun requestKeyframe() {
        sessionHandle?.requestKeyframe()
    }

    fun retryReconnectNow() {
        sessionHandle?.setNetworkChanged()
    }

    fun clearErrorToast() {
        _uiState.update { it.copy(errorToast = null) }
    }

    fun reportErrorToast(message: String) {
        _uiState.update { it.copy(errorToast = message) }
    }

    fun releaseAllHeldInput() {
        releaseStickyModifiers()
        keymapRuntime.releaseAllControls()
        pointerCaptureHost.releaseCapture()
        gamepadManager.releaseAllAndUnplug()
        inputController.releaseAllHeldMouseButtons()
    }

    fun disconnectAndClose() {
        if (closed) return
        closed = true
        displayRevertCountdownJob?.cancel()
        releaseAllHeldInput()
        // Close the Rust session FIRST so no further UniFFI callbacks fire into torn-down decoders/emulators.
        val handle = sessionHandle
        sessionHandle = null
        runCatching { handle?.close() }
        runCatching { terminalEmulator?.close() }
        terminalEmulator = null
        runCatching { fileTransferManager.close() }
        runCatching { clipboardSync.close() }
        runCatching { gamepadManager.close() }
        runCatching { pointerCaptureHost.detach() }
        networkMonitor?.close()
        networkMonitor = null
        audioFocusController?.close()
        audioFocusController = null
        audioPlayer.close()
        videoDecoder.close()
        overlayCompositor.close()
        scope.cancel()
    }

    private fun computeLayoutFor(state: SessionUiState): ViewportLayoutRect {
        val bottomInset = if (state.keyboardVisible) {
            currentImeBottomPx + currentKeyboardBarHeightPx
        } else {
            0f
        }
        return coreBridge.computeViewportLayout(
            viewportW = state.viewportWidthPx.coerceAtLeast(1f),
            viewportH = state.viewportHeightPx.coerceAtLeast(1f),
            desktopW = state.desktopWidth.coerceAtLeast(1),
            desktopH = state.desktopHeight.coerceAtLeast(1),
            scaleMode = state.scaleMode,
            zoom = state.transform.zoom,
            panX = state.transform.panX,
            panY = state.transform.panY,
            bottomInsetH = bottomInset,
        )
    }

    private fun recomputeLayout(state: SessionUiState): SessionUiState {
        val nextLayout = computeLayoutFor(state)
        return state.copy(
            layout = nextLayout,
            transform = ViewportTransformState(
                zoom = nextLayout.zoom,
                panX = nextLayout.panX,
                panY = nextLayout.panY,
            ),
        )
    }
}
