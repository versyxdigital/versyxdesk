package digital.versyx.versyxdesk.ui.session

import android.content.Context
import android.graphics.Bitmap
import android.view.Surface
import digital.versyx.versyxdesk.audio.AudioFocusController
import digital.versyx.versyxdesk.audio.MobileAudioPlayer
import digital.versyx.versyxdesk.core.ActiveTransport
import digital.versyx.versyxdesk.core.ActiveVideoCodec
import digital.versyx.versyxdesk.core.AppPreferencesStore
import digital.versyx.versyxdesk.core.AudioStatusInfo
import digital.versyx.versyxdesk.core.CustomShortcutButton
import digital.versyx.versyxdesk.core.DesktopSessionCallbacks
import digital.versyx.versyxdesk.core.DesktopSessionHandle
import digital.versyx.versyxdesk.core.EncodedVideoFrame
import digital.versyx.versyxdesk.core.IncomingAudioPacket
import digital.versyx.versyxdesk.core.MobileCoreBridge
import digital.versyx.versyxdesk.core.MobileInputMode
import digital.versyx.versyxdesk.core.MonitorDescriptor
import digital.versyx.versyxdesk.core.RemoteCursorInfo
import digital.versyx.versyxdesk.core.RgbaDesktopFrame
import digital.versyx.versyxdesk.core.SavedTarget
import digital.versyx.versyxdesk.core.SessionCapabilitiesInfo
import digital.versyx.versyxdesk.core.SessionConnectOptions
import digital.versyx.versyxdesk.core.SessionLifecycleState
import digital.versyx.versyxdesk.core.SessionTelemetryInfo
import digital.versyx.versyxdesk.core.TargetProtocol
import digital.versyx.versyxdesk.core.TileOverlayFrame
import digital.versyx.versyxdesk.core.VideoCodecPreference
import digital.versyx.versyxdesk.core.VideoCodecSettings
import digital.versyx.versyxdesk.core.VideoCodecStatusInfo
import digital.versyx.versyxdesk.core.ViewportLayoutRect
import digital.versyx.versyxdesk.core.ViewportScaleMode
import digital.versyx.versyxdesk.core.ViewportTransformState
import digital.versyx.versyxdesk.input.PcModifierKey
import digital.versyx.versyxdesk.input.RemoteInputController
import digital.versyx.versyxdesk.input.StickyModifierState
import digital.versyx.versyxdesk.input.StickyModifierStateMachine
import digital.versyx.versyxdesk.media.HardwareVideoDecoder
import digital.versyx.versyxdesk.media.OverlayCompositor
import digital.versyx.versyxdesk.media.OverlayCursorState
import digital.versyx.versyxdesk.network.NetworkMonitor
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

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
) {
    val activeTransport: ActiveTransport
        get() = capabilities?.activeTransport ?: ActiveTransport.TCP

    val inputAllowed: Boolean
        get() = capabilities?.inputAllowed ?: true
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
) {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)

    @Volatile
    private var sessionHandle: DesktopSessionHandle? = null

    @Volatile
    private var closed = false

    private val overlayCompositor = OverlayCompositor()
    private val stickyModifierMachine = StickyModifierStateMachine()
    private val audioPlayer = MobileAudioPlayer(coreBridge)

    /** User preference for automatic cellular ABR; network transitions modulate live profile without overwriting this. */
    @Volatile
    private var autoCellularAbrEnabled: Boolean = initialLowBandwidthAbr

    @Volatile
    private var manualLowBandwidthOverride: Boolean? = null

    val inputController = RemoteInputController(
        sessionProvider = { sessionHandle },
        onCursorMoved = { cx, cy ->
            _uiState.update { it.copy(cursorX = cx, cursorY = cy) }
        },
        onDragLockChanged = { locked ->
            _uiState.update { it.copy(floatingMouseDragLocked = locked) }
        },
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

    private val _uiState = MutableStateFlow(
        SessionUiState(
            target = target,
            scaleMode = initialScaleMode,
            inputMode = initialInputMode,
            showTelemetryHud = initialShowHud,
            showFloatingMouse = initialShowFloatingMouse,
            lowBandwidthProfile = initialLowBandwidthAbr,
            floatingMouseXFraction = initialFloatingMouseXFraction,
            floatingMouseYFraction = initialFloatingMouseYFraction,
            menuHandleRightEdge = initialMenuHandleRightEdge,
            menuHandleYFraction = initialMenuHandleYFraction,
            isHardwareVideoActive = initialHwDecodeAvailable,
            keyDeck = keyDeck,
            stickyModifiers = stickyModifierMachine.snapshot(),
        ),
    )
    val uiState: StateFlow<SessionUiState> = _uiState.asStateFlow()

    fun startSession() {
        if (closed || sessionHandle != null) return
        val target = _uiState.value.target
        val decodeCaps = HardwareVideoDecoder.probeDeviceCapabilities()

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

        val connectOptions = SessionConnectOptions(
            target = target,
            clientName = "VersyxDesk Android",
            hardwareVideoH264 = decodeCaps.hardwareH264,
            hardwareVideoHevc = decodeCaps.hardwareHevc,
            multiMonitorVideo = false,
            initialVideoConfig = VideoCodecSettings(
                mode = if (decodeCaps.hardwareH264 || decodeCaps.hardwareHevc) {
                    VideoCodecPreference.AUTO
                } else {
                    VideoCodecPreference.TILES
                },
                losslessTextRefinement = true,
                lowBandwidthProfile = useLowBw,
            ),
            autoReconnect = true,
            enableTouchInput = true,
            enableGamepad = false,
            enableMobileAbr = true,
        )

        val callbacks = object : DesktopSessionCallbacks {
            override fun onStateChanged(state: SessionLifecycleState) {
                if (closed) return
                _uiState.update { it.copy(lifecycleState = state) }
                if (state is SessionLifecycleState.Disconnected) {
                    releaseAllHeldInput()
                }
            }

            override fun onReady(capabilities: SessionCapabilitiesInfo) {
                if (closed) return
                inputController.inputAllowed = capabilities.inputAllowed
                inputController.relativeMouseSupported = capabilities.relativeMouseSupported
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
                    )
                    recomputeLayout(next)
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
                // Handled by OS clipboard sync sheet in Milestone 27.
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
            sessionHandle?.setVideoCodecConfig(
                VideoCodecSettings(
                    mode = mode,
                    losslessTextRefinement = true,
                    lowBandwidthProfile = lowBw,
                ),
            )
            sessionHandle?.requestKeyframe()
        }
        _uiState.update { it.copy(selectedCodecPreference = mode) }
    }

    fun setLowBandwidthProfile(enabled: Boolean) {
        autoCellularAbrEnabled = enabled
        manualLowBandwidthOverride = enabled
        scope.launch { preferencesStore.setLowBandwidthAbr(enabled) }
        applyLiveLowBandwidthProfile(enabled)
    }

    private fun applyLiveLowBandwidthProfile(enabled: Boolean) {
        val mode = _uiState.value.selectedCodecPreference
        runCatching {
            sessionHandle?.setVideoCodecConfig(
                VideoCodecSettings(
                    mode = mode,
                    losslessTextRefinement = true,
                    lowBandwidthProfile = enabled,
                ),
            )
        }
        _uiState.update { it.copy(lowBandwidthProfile = enabled) }
    }

    fun requestKeyframe() {
        sessionHandle?.requestKeyframe()
    }

    fun retryReconnectNow() {
        sessionHandle?.setNetworkChanged()
    }

    fun clearErrorToast() {
        _uiState.update { it.copy(errorToast = null) }
    }

    fun releaseAllHeldInput() {
        releaseStickyModifiers()
        inputController.releaseAllHeldMouseButtons()
    }

    fun disconnectAndClose() {
        if (closed) return
        closed = true
        releaseAllHeldInput()
        // Close the Rust session FIRST so no further UniFFI callbacks fire into torn-down decoders.
        val handle = sessionHandle
        sessionHandle = null
        runCatching { handle?.close() }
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
