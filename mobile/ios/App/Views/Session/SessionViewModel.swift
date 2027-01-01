import CoreVideo
import Foundation
import SwiftUI
import UIKit
import VersyxDeskLogic

enum KeyboardBarMode: String, CaseIterable, Equatable {
    case input
    case shortcuts
    case pcKeyboard

    var label: String {
        switch self {
        case .input: return L10n.shared.tr(.inputModeInput, fallback: "Input")
        case .shortcuts: return L10n.shared.tr(.inputModeShortcuts, fallback: "Shortcuts")
        case .pcKeyboard: return L10n.shared.tr(.inputModePcKeys, fallback: "PC Keys")
        }
    }
}

enum SessionActiveSheet: String, Identifiable {
    case controls
    case displaySettings
    case fileTransfers
    case remoteFileBrowser
    case supportChat
    case remotePower

    var id: String { rawValue }
}

enum AnnotationToolMode: String, CaseIterable, Equatable {
    case off
    case laser
    case draw

    var label: String {
        switch self {
        case .off: return L10n.shared.common(.off, fallback: "Off")
        case .laser: return L10n.shared.tr(.sessionAnnotationLaser, fallback: "Laser")
        case .draw: return L10n.shared.tr(.sessionAnnotationDraw, fallback: "Draw")
        }
    }
}

struct ActiveTransferItem: Identifiable, Equatable {
    let id: UInt64
    let filename: String
    let isUpload: Bool
    var bytesTransferred: UInt64
    var totalBytes: UInt64
    var completed: Bool = false
    var failedMessage: String?
    var savedPath: String?
    var sha256Hex: String?

    var progress: Double {
        guard totalBytes > 0 else { return completed ? 1.0 : 0.0 }
        return min(1.0, Double(bytesTransferred) / Double(totalBytes))
    }
}

/// Coordinates a live remote desktop session: off-MainActor hardware video/tile/cursor/audio
/// routing, adaptive Metal viewport scaling, NWPathMonitor network transitions, ergonomic input,
/// Virtual Gaming Keymap & Physical Peripherals, and full Milestone 27 Power-User parity.
@MainActor
final class SessionViewModel: ObservableObject {
    @Published private(set) var state: SessionStateModel = .connecting
    @Published private(set) var capabilities: SessionCapabilitiesModel = SessionCapabilitiesModel()
    @Published private(set) var audioStatus: AudioStatusModel = AudioStatusModel(supported: false, allowed: false, active: false)
    @Published private(set) var activeMonitorIndex: UInt32 = 0
    @Published private(set) var desktopWidth: UInt32 = 1920
    @Published private(set) var desktopHeight: UInt32 = 1080
    @Published private(set) var lastErrorMessage: String?
    @Published private(set) var isTlsPinMismatch: Bool = false
    @Published var statusBanner: String?

    /// Dedicated observable store for 1–2 Hz telemetry and codec-status updates so HUD refreshes
    /// never invalidate `RemoteSessionView` or its gesture overlays.
    let telemetryStore = SessionTelemetryStore()

    // User controls & Ergonomic Input
    @Published var touchMode: TouchInputMode
    @Published var viewportPanZoomMode: Bool = false
    @Published var showVirtualMouse: Bool = false
    @Published var isDragLocked: Bool = false
    @Published var keyboardBarMode: KeyboardBarMode? = nil
    @Published private(set) var stickyModifiers: StickyModifierState = StickyModifierState()
    @Published var scaleMode: ViewportScaleModeModel = .fit
    @Published var audioMuted: Bool
    @Published var lowBandwidthAbr: Bool
    @Published var selectedCodecMode: VideoCodecModeModel = .auto
    @Published var isTelemetryExpanded: Bool = false

    // M27: Gaming Keymap & Physical Peripherals
    @Published var isKeymapOverlayEnabled: Bool = false
    @Published var isKeymapEditMode: Bool = false
    @Published var isPointerLocked: Bool = false
    @Published private(set) var hardwareMouseConnected: Bool = false
    @Published private(set) var connectedControllers: [String] = []
    @Published private(set) var stylusDetected: Bool = false
    @Published private(set) var pencilEraserActive: Bool = false
    @Published private(set) var gamepadStatus: GamepadStatusModel?

    // M27: Power-User Parity (Display, Clipboard, Files, Shell, Knock, Curtain, Annotations, Chat, Power)
    @Published var activeSheet: SessionActiveSheet? {
        didSet { syncHotInputGate() }
    }
    @Published var isShellDrawerPresented: Bool = false {
        didSet { syncHotInputGate() }
    }
    @Published var autoSyncClipboard: Bool
    @Published private(set) var knockRemainingSeconds: Int?
    @Published private(set) var displayModeResponse: DisplayModeResponseModel?
    @Published private(set) var displayRevertCountdownSeconds: Int?
    @Published private(set) var privacyCurtainActive: Bool = false
    @Published private(set) var privacyCurtainLocalLocked: Bool = false
    @Published var annotationMode: AnnotationToolMode = .off
    @Published var annotationColorRgb: UInt32 = 0x22C55E
    @Published var annotationThicknessPx: UInt8 = 4
    @Published private(set) var supportChatMessages: [SupportChatMessageModel] = []
    @Published private(set) var unreadSupportChatCount: Int = 0
    @Published private(set) var activeTransfers: [ActiveTransferItem] = []
    @Published private(set) var fileBrowserState: FileBrowserResponseModel?
    @Published private(set) var fileBrowserLoading: Bool = false
    @Published private(set) var terminalSnapshot: TerminalSnapshotModel?
    @Published private(set) var activeShellId: UInt32?
    @Published private(set) var activeShellKind: RemoteShellKindModel = .powerShell
    @Published private(set) var shellStatusText: String?

    var isKeyboardBarVisible: Bool { keyboardBarMode != nil }
    var isAnyModalSheetOpen: Bool { activeSheet != nil || isKeymapEditMode }

    let host: SavedHostMetadata
    let keyDeck: [ShortcutButtonModel]
    let renderer: MetalViewportRenderer?
    let coreBridge: VersyxCoreBridgeProtocol
    let keymapStore: KeymapProfileStore
    let shareInbox: ShareInboxService

    private let spec: HostConnectionSpec
    private var sessionDriver: DesktopSessionDriverProtocol?
    private var observerProxy: SessionObserverProxy?
    private var videoDecoder: VideoToolboxDecoder?
    private var audioPlayer: MobileAudioPlayer?
    private var pathWatcher: NetworkPathWatcher?

    private var viewportReducer: ViewportStateReducer
    private let trackpadEngine: TrackpadGestureEngine
    private let directTouchEngine: DirectTouchEngine
    private let keymapEngine = KeymapRuntimeEngine()
    private let hardwareKeyboardMapper = HardwareKeyboardMapper()
    private let hardwareMouseBridge = HardwarePeripheralBridge()
    private let physicalGamepadBridge = PhysicalGamepadBridge()
    private let clipboardService: ClipboardSyncService
    private var terminalEmulator: TerminalEmulatorDriverProtocol?
    private var nextShellId: UInt32 = 1
    private var nextStrokeId: UInt64 = 1

    private var knockTimerTask: Task<Void, Never>?
    private var displayRevertTask: Task<Void, Never>?
    private var mobileDataAbrDebounceTask: Task<Void, Never>?
    private let hotInputState = HotInputDispatchState()
    private var pendingShareBatchTransfers: [String: Set<UInt64>] = [:]
    private var tempCleanupUrlsByTransfer: [UInt64: URL] = [:]
    private var browserRefreshPathByTransfer: [UInt64: String] = [:]
    private var pendingNextSheet: SessionActiveSheet?
    private var currentKeyboardInsetH: Float = 0
    private var currentToolbarH: Float = 0
    private var lastViewportPointsSize: CGSize = CGSize(width: 390, height: 844)
    private var lastDisplayScale: CGFloat = 2.0
    private var cachedViewportLayout: ViewportLayoutModel
    private var userManuallyToggledAbr: Bool = false
    private var appliedLowBandwidthAbr: Bool? = false
    private var latestNetworkPath: NetworkPathWatcher.PathSnapshot?
    #if DEBUG
    var isScreenshotShowcaseMode: Bool = false
    #endif

    init(
        spec: HostConnectionSpec,
        coreBridge: VersyxCoreBridgeProtocol,
        keymapStore: KeymapProfileStore,
        shareInbox: ShareInboxService,
        keyDeck: [ShortcutButtonModel],
        initialTouchMode: TouchInputMode,
        naturalScrolling: Bool,
        autoSyncClipboard: Bool,
        controllerFallbackToKeymap: Bool
    ) {
        self.spec = spec
        self.host = spec.host
        self.coreBridge = coreBridge
        self.keymapStore = keymapStore
        self.shareInbox = shareInbox
        self.keyDeck = keyDeck
        self.touchMode = initialTouchMode
        self.audioMuted = !spec.host.enableAudio
        // Start at full desktop quality; NetworkPathWatcher enables low-bandwidth cellular ABR
        // automatically when on Cellular (if `host.enableMobileAbr` is enabled).
        self.lowBandwidthAbr = false
        self.autoSyncClipboard = autoSyncClipboard
        self.renderer = MetalViewportRenderer()
        self.clipboardService = ClipboardSyncService(coreBridge: coreBridge)
        let initialReducer = ViewportStateReducer(
            viewportW: 390,
            viewportH: 844,
            desktopW: spec.host.width ?? 1920,
            desktopH: spec.host.height ?? 1080,
            scaleMode: .fit
        )
        self.viewportReducer = initialReducer
        self.cachedViewportLayout = initialReducer.layout(using: nil)
        // Use exact absolute desktop coordinates (`0x04 MonitorMouse`) in Trackpad mode so the
        // remote Windows cursor tracks the Metal cursor overlay 1:1 without Windows pointer
        // acceleration drift (`0x36 RelativeMouse` remains dedicated to pointer-locked gaming).
        self.trackpadEngine = TrackpadGestureEngine(
            desktopWidth: Int32(spec.host.width ?? 1920),
            desktopHeight: Int32(spec.host.height ?? 1080),
            relativeMouseSupported: false,
            inputAllowed: true,
            naturalScrolling: naturalScrolling
        )
        self.directTouchEngine = DirectTouchEngine(
            touchInputSupported: spec.host.`protocol` == .native,
            inputAllowed: true
        )
        self.physicalGamepadBridge.fallbackToKeymapEnabled = controllerFallbackToKeymap
    }

    func start() {
        guard sessionDriver == nil else { return }
        state = .connecting
        lastErrorMessage = nil
        isTlsPinMismatch = false

        // Auto-select host-bound gaming keymap profile when configured.
        if let bound = keymapStore.preferredProfile(forHostId: host.id) {
            keymapStore.selectProfile(bound.id)
        }

        #if DEBUG
        let showcaseMode = isScreenshotShowcaseMode
        #else
        let showcaseMode = false
        #endif

        let player: MobileAudioPlayer
        if showcaseMode {
            // Avoid touching CoreAudio / AVAudioEngine in headless CI Simulator screenshot runs.
            player = MobileAudioPlayer(opusDecoder: nil)
        } else {
            let opus = try? coreBridge.makeOpusDecoder()
            player = MobileAudioPlayer(opusDecoder: opus)
            player.setMuted(audioMuted)
            if !audioMuted {
                player.start()
            }
        }
        self.audioPlayer = player

        let rendererRef = self.renderer
        let decoder = VideoToolboxDecoder(
            coreBridge: coreBridge,
            onFrameDecoded: { pixelBuffer, _, seq, width, height, gen in
                rendererRef?.submitVideoPixelBuffer(
                    pixelBuffer,
                    seq: seq,
                    width: width,
                    height: height,
                    expectedGeneration: gen == 0 ? nil : gen
                )
            },
            onDecodeStatus: { [weak self] monitorIndex, isOk, isBackgroundReset in
                guard let self else { return }
                Task { @MainActor [weak self] in
                    guard let self, let driver = self.sessionDriver else { return }
                    if isOk {
                        driver.reportVideoDecodeOk()
                    } else if isBackgroundReset {
                        driver.requestKeyframe()
                    } else {
                        _ = try? driver.reportVideoDecodeError(monitorIndex: monitorIndex)
                    }
                }
            }
        )
        self.videoDecoder = decoder

        let proxy = SessionObserverProxy(
            viewModel: self,
            decoder: decoder,
            renderer: rendererRef,
            audioPlayer: player
        )
        self.observerProxy = proxy

        if !showcaseMode {
            startPeripheralBridges()
        }

        do {
            let driver = try coreBridge.connectSession(spec: spec, observer: proxy)
            self.sessionDriver = driver
            self.hotInputState.setDriver(driver)
            self.syncHotInputGate()
            if !showcaseMode {
                startNetworkPathWatcher(driver: driver)
            }
            syncRendererViewport()
        } catch {
            let msg = error.localizedDescription
            lastErrorMessage = msg
            if case CoreBridgeError.tlsCertPinMismatch = error {
                isTlsPinMismatch = true
            }
            state = .disconnected(reason: msg, recoverable: !isTlsPinMismatch)
        }
    }

    func disconnect() {
        cancelTimers()
        releaseAllInputsForCleanup()
        cancelAllActiveTransfers()
        for batchId in Array(pendingShareBatchTransfers.keys) {
            shareInbox.cleanupBatch(batchId: batchId)
        }
        pendingShareBatchTransfers.removeAll()
        for (_, tempUrl) in tempCleanupUrlsByTransfer {
            try? FileManager.default.removeItem(at: tempUrl)
        }
        tempCleanupUrlsByTransfer.removeAll()
        browserRefreshPathByTransfer.removeAll()
        pendingNextSheet = nil
        closeRemoteShell()
        hardwareMouseBridge.stop()
        physicalGamepadBridge.stop()
        pathWatcher?.stop()
        pathWatcher = nil
        hotInputState.setDriver(nil)
        sessionDriver?.disconnect()
        sessionDriver = nil
        observerProxy = nil
        videoDecoder?.invalidate()
        videoDecoder = nil
        audioPlayer?.stop()
        audioPlayer = nil
        renderer?.advanceGeneration(clearDisplay: true)
        renderer?.flushTextureCache()
    }

    func reconnectNow() {
        if case .reconnecting = state {
            sessionDriver?.setNetworkChanged()
            return
        }
        disconnect()
        start()
    }

    func handleScenePhase(active: Bool, vaultLocked: Bool = false) {
        if !active {
            releaseAllInputsForCleanup()
            setPointerLocked(false)
            videoDecoder?.setBackgrounded(true)
            renderer?.setBackgrounded(true)
            audioPlayer?.pauseForBackground()
        } else {
            renderer?.setBackgrounded(false)
            videoDecoder?.setBackgrounded(false)
            audioPlayer?.resumeIfNeeded()
            sessionDriver?.requestKeyframe()
            if autoSyncClipboard && !vaultLocked && capabilities.clipboardAllowed && state.isConnected {
                syncLocalClipboardNow(onlyIfChanged: true)
            }
        }
    }

    // MARK: - Viewport & Session Controls

    func updateViewportSize(_ size: CGSize, displayScale: CGFloat = 2.0) {
        guard size.width > 1, size.height > 1 else { return }
        lastViewportPointsSize = size
        lastDisplayScale = max(1.0, displayScale)
        viewportReducer.updateViewportSize(
            width: Float(size.width),
            height: Float(size.height),
            using: coreBridge
        )
        if currentKeyboardInsetH + currentToolbarH > 1 {
            recomputeKeyboardSafePan()
        }
        syncRendererViewport()
    }

    func setScaleMode(_ mode: ViewportScaleModeModel) {
        scaleMode = mode
        viewportReducer.setScaleMode(mode, using: coreBridge)
        syncRendererViewport()
    }

    func resetZoom() {
        viewportReducer.resetZoomAndPan(using: coreBridge)
        syncRendererViewport()
    }

    func setTouchMode(_ mode: TouchInputMode) {
        releaseAllInputsForCleanup()
        touchMode = mode
        viewportPanZoomMode = false
        syncRendererCursor()
    }

    func toggleAudioMute() {
        audioMuted.toggle()
        audioPlayer?.setMuted(audioMuted)
        sessionDriver?.setAudioEnabled(!audioMuted)
        if !audioMuted {
            audioPlayer?.start()
        }
    }

    func requestKeyframe() {
        sessionDriver?.requestKeyframe()
    }

    func selectMonitor(_ index: UInt32) {
        if activeMonitorIndex != index {
            activeMonitorIndex = index
            renderer?.advanceGeneration()
            videoDecoder?.resetForForegroundOrReconnect()
        }
        sessionDriver?.selectMonitor(index)
    }

    func setVideoCodecMode(_ mode: VideoCodecModeModel) {
        selectedCodecMode = mode
        applyVideoCodecConfig()
    }

    func setLowBandwidthAbr(_ enabled: Bool) {
        userManuallyToggledAbr = true
        lowBandwidthAbr = enabled
        if applyVideoCodecConfig() {
            appliedLowBandwidthAbr = enabled
        } else {
            appliedLowBandwidthAbr = nil
        }
    }

    @discardableResult
    private func applyVideoCodecConfig() -> Bool {
        let cfg = VideoCodecConfigModel(
            mode: selectedCodecMode,
            maxBitrateKbps: lowBandwidthAbr ? 2500 : 0,
            losslessTextRefinement: true,
            hdrToneMap: .aces,
            minBitrateKbps: lowBandwidthAbr ? 300 : 0,
            maxFps: lowBandwidthAbr ? 30 : 0,
            keyframeIntervalSecs: 0,
            lowBandwidthProfile: lowBandwidthAbr
        )
        guard let driver = sessionDriver else { return false }
        do {
            try driver.setVideoCodecConfig(cfg)
            return true
        } catch {
            return false
        }
    }

    func currentViewportLayout() -> ViewportLayoutModel {
        cachedViewportLayout
    }

    /// Pure-Swift zero-FFI coordinate mapping using the cached viewport layout (avoids synchronous
    /// UniFFI round-trips on the main thread during 120 Hz touch & stylus input).
    func mapViewPointToDesktop(_ point: CGPoint) -> DesktopPointModel {
        ViewportStateReducer.fallbackViewportPointToDesktop(
            viewX: Float(point.x),
            viewY: Float(point.y),
            layout: cachedViewportLayout
        )
    }

    // MARK: - Pinch, Pan & Keyboard-Safe Panning

    func handlePinchZoom(scaleFactor: CGFloat, centroid: CGPoint) {
        let targetZoom = viewportReducer.zoom * Float(scaleFactor)
        viewportReducer.applyPinch(
            targetZoom: targetZoom,
            focusX: Float(centroid.x),
            focusY: Float(centroid.y),
            using: nil
        )
        syncRendererViewport(useCoreBridge: false)
    }

    func handleViewportPan(delta: CGPoint) {
        viewportReducer.applyPanDelta(dx: Float(delta.x), dy: Float(delta.y), using: nil)
        syncRendererViewport(useCoreBridge: false)
    }

    func updateKeyboardOcclusion(keyboardHeight: CGFloat, toolbarHeight: CGFloat) {
        currentKeyboardInsetH = Float(max(0, keyboardHeight))
        currentToolbarH = Float(max(0, toolbarHeight))
        recomputeKeyboardSafePan()
        syncRendererViewport()
    }

    private func recomputeKeyboardSafePan() {
        let cursorX = touchMode == .trackpad ? trackpadEngine.cursorDesktopX : directTouchEngine.lastDesktopX
        let cursorY = touchMode == .trackpad ? trackpadEngine.cursorDesktopY : directTouchEngine.lastDesktopY
        viewportReducer.updateKeyboardOcclusion(
            keyboardInsetH: currentKeyboardInsetH,
            toolbarH: currentToolbarH,
            cursorDesktopX: cursorX,
            cursorDesktopY: cursorY,
            using: coreBridge
        )
    }

    // MARK: - Trackpad, Direct Touch, Virtual Mouse & Pointer Hover

    func handleTrackpadPan(deltaPoints: CGPoint, dt: TimeInterval) {
        let actions = trackpadEngine.handlePan(
            deltaPointsX: Double(deltaPoints.x),
            deltaPointsY: Double(deltaPoints.y),
            dtSeconds: dt
        )
        dispatchTrackpadActions(actions)
        syncRendererCursor()
    }

    func handleTrackpadSingleTap() {
        let actions = trackpadEngine.handleSingleTap()
        isDragLocked = trackpadEngine.isDragLocked
        dispatchTrackpadActions(actions)
    }

    func handleTrackpadTwoFingerTap() {
        let actions = trackpadEngine.handleTwoFingerTap()
        dispatchTrackpadActions(actions)
    }

    func handleTrackpadScroll(deltaPoints: CGPoint) {
        let actions = trackpadEngine.handleScroll(
            deltaPointsX: Double(deltaPoints.x),
            deltaPointsY: Double(deltaPoints.y)
        )
        dispatchTrackpadActions(actions)
    }

    func setVirtualMouseButton(_ button: MouseButtonMask, pressed: Bool) {
        let actions = trackpadEngine.setButton(button, pressed: pressed)
        isDragLocked = trackpadEngine.isDragLocked
        dispatchTrackpadActions(actions)
    }

    func toggleDragLock() {
        let actions = trackpadEngine.setDragLock(!trackpadEngine.isDragLocked)
        isDragLocked = trackpadEngine.isDragLocked
        dispatchTrackpadActions(actions)
    }

    func handleDirectTouches(_ samples: [RawTouchSample]) {
        let actions = directTouchEngine.processTouches(samples)
        dispatchDirectTouchActions(actions)
        if let first = samples.first {
            trackpadEngine.setCursorPosition(x: first.desktopX, y: first.desktopY)
            syncRendererCursor()
        }
    }

    func handleDirectTouchLongPress(at viewPoint: CGPoint) {
        guard !directTouchEngine.touchInputSupported else { return }
        let pt = mapViewPointToDesktop(viewPoint)
        let actions = directTouchEngine.emitFallbackRightClick(desktopX: pt.x, desktopY: pt.y)
        dispatchDirectTouchActions(actions)
    }

    func handlePointerHoverMove(desktopX: Int32, desktopY: Int32) {
        guard !capabilities.isViewOnly else { return }
        trackpadEngine.setCursorPosition(x: desktopX, y: desktopY)
        sessionDriver?.sendMonitorMouse(monitorIndex: activeMonitorIndex, x: desktopX, y: desktopY, buttonMask: 0, deltaY: 0, deltaX: 0)
        syncRendererCursor()
    }

    // MARK: - M27: Hardware Keyboard, Hardware Mouse, Physical Gamepad & Apple Pencil

    @discardableResult
    func handleHardwareKey(hidUsage: Int, pressed: Bool) -> Bool {
        guard !capabilities.isViewOnly else { return false }
        let res = hardwareKeyboardMapper.handleKey(
            hidUsage: hidUsage,
            pressed: pressed,
            pointerLocked: isPointerLocked
        )
        if res.triggeredPointerUnlock {
            setPointerLocked(false)
            return true
        }
        guard let name = res.keyName else { return false }
        try? sessionDriver?.sendKeyName(name, pressed: pressed)
        return true
    }

    func togglePointerLock() {
        guard !capabilities.isViewOnly else { return }
        setPointerLocked(!isPointerLocked)
    }

    func setPointerLocked(_ locked: Bool) {
        if isPointerLocked && !locked {
            hardwareMouseBridge.releaseHeldButtons()
        }
        isPointerLocked = locked
        syncHotInputGate()
        syncRendererCursor()
    }

    func requestSheetTransition(to next: SessionActiveSheet) {
        pendingNextSheet = next
        activeSheet = nil
    }

    func consumePendingNextSheet() {
        guard let next = pendingNextSheet else { return }
        pendingNextSheet = nil
        activeSheet = next
    }

    func setPencilEraserActive(_ active: Bool) {
        pencilEraserActive = active
    }

    func handlePenEvent(_ event: PenEventModel) {
        guard !capabilities.isViewOnly else { return }
        if !stylusDetected {
            stylusDetected = true
        }
        if capabilities.penInputSupported {
            _ = sessionDriver?.sendPenEvent(event)
        } else {
            // Graceful fallback to absolute mouse for hosts/protocols without Windows Ink.
            let mask: UInt32 = (event.phase == .down || event.phase == .move) ? 0x01 : 0x00
            sessionDriver?.sendMonitorMouse(
                monitorIndex: activeMonitorIndex,
                x: event.x,
                y: event.y,
                buttonMask: mask,
                deltaY: 0,
                deltaX: 0
            )
        }
    }

    // MARK: - M27: Gaming Keymap Controls & Editor

    func toggleKeymapOverlay() {
        if !isKeymapOverlayEnabled {
            if keymapStore.activeProfile == nil {
                keymapStore.selectProfile(keymapStore.profiles.first?.id)
            }
            isKeymapOverlayEnabled = true
        } else {
            dispatchKeymapActions(keymapEngine.releaseAll())
            isKeymapOverlayEnabled = false
            isKeymapEditMode = false
        }
    }

    func setKeymapEditMode(_ editing: Bool) {
        dispatchKeymapActions(keymapEngine.releaseAll())
        isKeymapEditMode = editing
        syncHotInputGate()
        if editing {
            isKeymapOverlayEnabled = true
            if activeSheet == .controls {
                activeSheet = nil
            }
            if keymapStore.activeProfile == nil {
                keymapStore.selectProfile(keymapStore.profiles.first?.id)
            }
        }
    }

    func isKeymapToggleLatched(_ controlId: String) -> Bool {
        keymapEngine.latchedToggleButtons.contains(controlId)
    }

    func handleKeymapWasdStick(
        controlId: String,
        normX: Float,
        normY: Float,
        upKey: String,
        downKey: String,
        leftKey: String,
        rightKey: String,
        sprintKey: String?,
        deadzone: Float
    ) {
        let actions = keymapEngine.updateWasdStick(
            controlId: controlId,
            normX: normX,
            normY: normY,
            upKey: upKey,
            downKey: downKey,
            leftKey: leftKey,
            rightKey: rightKey,
            sprintKey: sprintKey,
            deadzone: deadzone
        )
        dispatchKeymapActions(actions)
    }

    func releaseKeymapWasdStick(controlId: String) {
        dispatchKeymapActions(keymapEngine.releaseWasdStick(controlId: controlId))
    }

    func handleKeymapAnalogStick(side: KeymapStickSideModel, normX: Float, normY: Float, deadzone: Float) {
        dispatchKeymapActions(keymapEngine.updateAnalogStick(side: side, normX: normX, normY: normY, deadzone: deadzone))
    }

    func releaseKeymapAnalogStick(side: KeymapStickSideModel) {
        dispatchKeymapActions(keymapEngine.releaseAnalogStick(side: side))
    }

    func handleKeymapActionButton(controlId: String, action: KeymapActionModel, pressed: Bool, toggleHold: Bool) {
        dispatchKeymapActions(
            keymapEngine.handleActionControl(controlId: controlId, action: action, pressed: pressed, toggleHold: toggleHold)
        )
    }

    func beginKeymapRadialMenu(controlId: String) {
        keymapEngine.beginRadialMenu(controlId: controlId)
    }

    func updateKeymapRadialMenu(controlId: String, dx: Float, dy: Float, sliceCount: Int) -> Int? {
        keymapEngine.updateRadialSelection(controlId: controlId, dx: dx, dy: dy, sliceCount: sliceCount)
    }

    func endKeymapRadialMenu(controlId: String, slices: [KeymapRadialSliceModel]) {
        dispatchKeymapActions(keymapEngine.endRadialMenu(controlId: controlId, slices: slices))
    }

    func cancelKeymapRadialMenu(controlId: String) {
        keymapEngine.cancelRadialMenu(controlId: controlId)
    }

    func handleKeymapTouchLook(dx: Float, dy: Float, sensitivity: Float, invertY: Bool) {
        dispatchKeymapActions(
            keymapEngine.handleTouchLookDrag(deltaPointsX: dx, deltaPointsY: dy, sensitivity: sensitivity, invertY: invertY)
        )
    }

    func resetKeymapTouchLookResiduals() {
        keymapEngine.resetTouchLookResiduals()
    }

    private func dispatchKeymapActions(_ actions: [KeymapRuntimeAction]) {
        guard !capabilities.isViewOnly, let driver = sessionDriver else { return }
        for action in actions {
            switch action {
            case .keyName(let name, let pressed):
                try? driver.sendKeyName(name, pressed: pressed)
            case .hotkey(let keys):
                try? driver.sendHotkey(keys)
            case .mouseButton(let mask):
                _ = driver.sendRelativeMouse(dx: 0, dy: 0, buttonMask: mask, deltaY: 0, deltaX: 0)
            case .mouseWheel(let dy, let dx):
                driver.sendWheel(
                    x: trackpadEngine.cursorDesktopX,
                    y: trackpadEngine.cursorDesktopY,
                    buttonMask: UInt32(keymapEngine.currentMouseButtonMask),
                    deltaY: dy,
                    deltaX: dx
                )
            case .relativeMouse(let dx, let dy, let mask):
                _ = driver.sendRelativeMouse(dx: dx, dy: dy, buttonMask: mask, deltaY: 0, deltaX: 0)
            case .gamepadReport(let report):
                if capabilities.gamepadAllowed {
                    try? driver.sendGamepadEvent(report)
                }
            }
        }
    }

    // MARK: - 3-Mode Keyboard Bar Input

    func setKeyboardBarMode(_ mode: KeyboardBarMode?) {
        if keyboardBarMode != mode {
            releaseAllStickyModifiers()
            keyboardBarMode = mode
        }
    }

    func toggleStickyModifier(_ modifier: StickyModifierKey) {
        guard !capabilities.isViewOnly else { return }
        let events = stickyModifiers.toggle(modifier)
        dispatchKeyPressEvents(events)
    }

    func pressPcKey(_ keyName: String) {
        guard !capabilities.isViewOnly else { return }
        let events = stickyModifiers.pressRegularKey(keyName)
        dispatchKeyPressEvents(events)
    }

    func sendShortcut(_ button: ShortcutButtonModel) {
        guard !capabilities.isViewOnly else { return }
        releaseAllStickyModifiers()
        try? sessionDriver?.sendHotkey(button.keys)
    }

    func handleIMEActions(_ actions: [IMECommitAction]) {
        guard !capabilities.isViewOnly, let driver = sessionDriver else { return }
        for action in actions {
            switch action {
            case .backspace(let count):
                for _ in 0..<max(1, count) {
                    let events = stickyModifiers.pressRegularKey("backspace")
                    dispatchKeyPressEvents(events)
                }
            case .keyName(let name):
                let events = stickyModifiers.pressRegularKey(name)
                dispatchKeyPressEvents(events)
            case .modifiedKey(let name):
                let events = stickyModifiers.pressRegularKey(name)
                dispatchKeyPressEvents(events)
            case .unicodeText(let text):
                driver.sendText(text)
            }
        }
    }

    func releaseAllStickyModifiers() {
        let events = stickyModifiers.releaseAll()
        dispatchKeyPressEvents(events)
    }

    // MARK: - M27: Display Resize, Clipboard, Files, Remote Shell, Curtain, Annotations, Chat, Power

    func fetchDisplayModes() async {
        guard let driver = sessionDriver, capabilities.displayResizeAllowed else { return }
        if let res = try? await driver.requestDisplayModes(monitorIndex: activeMonitorIndex) {
            applyDisplayModeUpdate(res)
        }
    }

    func applyDisplayResolution(width: UInt32, height: UInt32, refreshHz: UInt32?, dpiScalePct: UInt32?, autoRestore: Bool = true) async {
        guard let driver = sessionDriver, capabilities.displayResizeAllowed else { return }
        do {
            let res = try await driver.applyDisplayMode(
                monitorIndex: activeMonitorIndex,
                width: width,
                height: height,
                refreshHz: refreshHz,
                dpiScalePct: dpiScalePct,
                autoRestoreOnDisconnect: autoRestore
            )
            applyDisplayModeUpdate(res)
        } catch {
            statusBanner = error.localizedDescription
        }
    }

    func matchMobileDisplay() async {
        let match = DisplayMatchCalculator.computeMatch(
            viewportPointsWidth: Double(lastViewportPointsSize.width),
            viewportPointsHeight: Double(lastViewportPointsSize.height),
            screenScale: Double(lastDisplayScale)
        )
        await applyDisplayResolution(
            width: match.width,
            height: match.height,
            refreshHz: nil,
            dpiScalePct: match.dpiScalePct,
            autoRestore: true
        )
    }

    func confirmDisplayModeChange() async {
        guard let driver = sessionDriver else { return }
        stopDisplayRevertCountdown()
        if let res = try? await driver.confirmDisplayMode(monitorIndex: activeMonitorIndex) {
            applyDisplayModeUpdate(res)
        }
    }

    func restoreDisplayMode() async {
        guard let driver = sessionDriver else { return }
        stopDisplayRevertCountdown()
        if let res = try? await driver.restoreDisplayMode(monitorIndex: activeMonitorIndex) {
            applyDisplayModeUpdate(res)
        }
    }

    func syncLocalClipboardNow(onlyIfChanged: Bool = false) {
        guard capabilities.clipboardAllowed, let driver = sessionDriver else { return }
        let allowImg = capabilities.clipboardImageSupported
        if onlyIfChanged {
            clipboardService.syncLocalPasteboardIfChanged(
                allowImages: allowImg,
                sendText: { driver.sendClipboardText($0) },
                sendImagePng: { try driver.sendClipboardImage(pngBytes: $0) }
            )
        } else {
            let sent = clipboardService.pushCurrentPasteboard(
                allowImages: allowImg,
                sendText: { driver.sendClipboardText($0) },
                sendImagePng: { try driver.sendClipboardImage(pngBytes: $0) }
            )
            statusBanner = sent
                ? L10n.shared.tr(.sessionClipboardSent, fallback: "Clipboard sent to remote PC")
                : L10n.shared.tr(.sessionClipboardSynced, fallback: "Clipboard already in sync")
        }
    }

    func sendClipboardPhotoData(_ rawData: Data) {
        guard capabilities.clipboardAllowed && capabilities.clipboardImageSupported,
              let driver = sessionDriver else { return }
        guard let png = clipboardService.preparePngForUpload(from: rawData) else {
            statusBanner = L10n.shared.tr(.sessionClipboardImageLimit, fallback: "Image could not be encoded within 16 MiB limit.")
            return
        }
        do {
            try driver.sendClipboardImage(pngBytes: png)
            statusBanner = L10n.shared.tr(.sessionClipboardPhotoCopied, fallback: "Photo copied to remote clipboard.")
        } catch {
            statusBanner = error.localizedDescription
        }
    }

    func togglePrivacyCurtain(lockLocalInput: Bool = true) {
        guard capabilities.privacyCurtainAllowed, let driver = sessionDriver else { return }
        do {
            try driver.setPrivacyCurtain(enabled: !privacyCurtainActive, lockLocalInput: lockLocalInput)
        } catch {
            statusBanner = error.localizedDescription
        }
    }

    func sendLaserPoint(viewPoint: CGPoint) {
        guard capabilities.annotationsAllowed, let driver = sessionDriver else { return }
        let pt = mapViewPointToDesktop(viewPoint)
        _ = driver.sendLaserMove(monitorIndex: activeMonitorIndex, x: pt.x, y: pt.y, colorRgb: annotationColorRgb)
    }

    func endLaser() {
        _ = sessionDriver?.sendLaserOff()
    }

    func allocateStrokeId() -> UInt64 {
        let id = nextStrokeId
        nextStrokeId &+= 1
        return id
    }

    func sendAnnotationPoints(strokeId: UInt64, viewPoints: [CGPoint], finished: Bool) {
        guard capabilities.annotationsAllowed, let driver = sessionDriver, !viewPoints.isEmpty else { return }
        let pts = viewPoints.map { vp -> AnnotationPointModel in
            let d = mapViewPointToDesktop(vp)
            return AnnotationPointModel(x: d.x, y: d.y)
        }
        _ = driver.sendAnnotationStroke(
            strokeId: strokeId,
            monitorIndex: activeMonitorIndex,
            colorRgb: annotationColorRgb,
            thicknessPx: annotationThicknessPx,
            points: pts,
            finished: finished
        )
    }

    func clearAnnotations() {
        _ = sessionDriver?.sendAnnotationClear()
    }

    func sendSupportChatMessage(_ text: String) {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, capabilities.supportChatAllowed, let driver = sessionDriver else { return }
        do {
            try driver.sendSupportChat(text: trimmed, clientMsgId: UUID().uuidString.lowercased())
        } catch {
            statusBanner = error.localizedDescription
        }
    }

    func markSupportChatRead() {
        unreadSupportChatCount = 0
    }

    func executeRemotePowerAction(_ action: PowerActionKindModel) async -> PowerActionResultModel? {
        guard capabilities.powerActionsAllowed && capabilities.isOwnerScope, let driver = sessionDriver else {
            return nil
        }
        do {
            let res = try await driver.requestPowerAction(action)
            statusBanner = res.message
            return res
        } catch {
            statusBanner = error.localizedDescription
            return nil
        }
    }

    // MARK: - M27: Remote Shell (ConPTY Drawer)

    func openRemoteShell(kind: RemoteShellKindModel? = nil, cols: UInt16 = 80, rows: UInt16 = 24) {
        guard capabilities.remoteShellAllowed && capabilities.isOwnerScope, let driver = sessionDriver else { return }
        let chosen = kind ?? activeShellKind
        activeShellKind = chosen
        let emu = coreBridge.makeTerminalEmulator(cols: cols, rows: rows)
        terminalEmulator = emu
        let shellId = nextShellId
        nextShellId &+= 1
        activeShellId = shellId
        shellStatusText = L10n.shared.trFmt(.sessionShellOpening, fallback: "Opening {shell}…", args: [("shell", chosen.label)])
        do {
            try driver.shellOpen(shellId: shellId, kind: chosen, cols: cols, rows: rows, initialCwd: nil)
            terminalSnapshot = emu.snapshot(scrollOffsetFromBottom: 0)
        } catch {
            shellStatusText = error.localizedDescription
        }
    }

    func resizeRemoteShell(cols: UInt16, rows: UInt16) {
        guard let shellId = activeShellId, let driver = sessionDriver else { return }
        terminalEmulator?.resize(cols: cols, rows: rows)
        try? driver.shellResize(shellId: shellId, cols: cols, rows: rows)
        if let snap = terminalEmulator?.snapshot(scrollOffsetFromBottom: 0) {
            terminalSnapshot = snap
        }
    }

    func sendShellText(_ text: String) {
        guard let shellId = activeShellId, let driver = sessionDriver, let data = text.data(using: .utf8) else { return }
        try? driver.shellSendInput(shellId: shellId, data: data)
    }

    func sendShellKeystroke(key: String, keyChar: String? = nil, ctrl: Bool = false, alt: Bool = false, shift: Bool = false) {
        guard let shellId = activeShellId,
              let driver = sessionDriver,
              let bytes = coreBridge.encodeTerminalKeystroke(key: key, keyChar: keyChar, ctrl: ctrl, alt: alt, shift: shift) else {
            return
        }
        try? driver.shellSendInput(shellId: shellId, data: bytes)
    }

    func copyShellOutputToClipboard() {
        if let plain = terminalEmulator?.extractPlainText(maxLines: 400), !plain.isEmpty {
            UIPasteboard.general.string = plain
            statusBanner = L10n.shared.tr(.sessionShellCopied, fallback: "Copied terminal output.")
        }
    }

    func closeRemoteShell() {
        if let shellId = activeShellId {
            try? sessionDriver?.shellClose(shellId: shellId)
        }
        activeShellId = nil
        terminalEmulator = nil
        terminalSnapshot = nil
        shellStatusText = nil
        isShellDrawerPresented = false
    }

    // MARK: - M27: Chunked File Transfers & Remote File Browser

    @discardableResult
    func uploadLocalFile(
        url: URL,
        remoteDir: String? = nil,
        deleteTempAfterTransfer: Bool = false,
        refreshBrowserOnComplete: Bool = false
    ) -> UInt64? {
        guard capabilities.filesAllowed, let driver = sessionDriver else { return nil }
        let transferId = driver.allocateTransferId()
        let filename = url.lastPathComponent
        let scopedForAttr = url.startAccessingSecurityScopedResource()
        let size = (try? FileManager.default.attributesOfItem(atPath: url.path)[.size] as? NSNumber)?.uint64Value ?? 0
        if scopedForAttr { url.stopAccessingSecurityScopedResource() }
        let item = ActiveTransferItem(id: transferId, filename: filename, isUpload: true, bytesTransferred: 0, totalBytes: size)
        activeTransfers.insert(item, at: 0)
        if deleteTempAfterTransfer {
            tempCleanupUrlsByTransfer[transferId] = url
        }
        if refreshBrowserOnComplete, let remoteDir {
            browserRefreshPathByTransfer[transferId] = remoteDir
        }

        let obs = SessionTransferObserver(viewModel: self)
        Task { [weak self] in
            let scoped = url.startAccessingSecurityScopedResource()
            defer { if scoped { url.stopAccessingSecurityScopedResource() } }
            do {
                let res = try await driver.uploadFileChunked(
                    transferId: transferId,
                    localPath: url.path,
                    filename: filename,
                    remoteDir: remoteDir,
                    relativePath: nil,
                    observer: obs
                )
                self?.markTransferCompleted(transferId: res.transferId, savedPath: res.savedPath, sha256Hex: res.sha256Hex)
            } catch {
                self?.markTransferFailed(transferId: transferId, cancelled: false, detail: error.localizedDescription)
            }
        }
        return transferId
    }

    func uploadShareInboxBatch(batchId: String) {
        let files = shareInbox.loadBatch(batchId: batchId)
        guard !files.isEmpty else {
            shareInbox.cleanupBatch(batchId: batchId)
            return
        }
        activeSheet = .fileTransfers
        var trackedIds: Set<UInt64> = []
        for file in files {
            if let tid = uploadLocalFile(url: file.url, remoteDir: nil) {
                trackedIds.insert(tid)
            }
        }
        if trackedIds.isEmpty {
            shareInbox.cleanupBatch(batchId: batchId)
        } else {
            pendingShareBatchTransfers[batchId] = trackedIds
        }
    }

    func downloadRemoteFile(remoteFilename: String, remoteDir: String?) {
        guard capabilities.filesAllowed, let driver = sessionDriver else { return }
        let transferId = driver.allocateTransferId()
        let destDir = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask).first
            ?? FileManager.default.temporaryDirectory
        let safeName = (remoteFilename as NSString).lastPathComponent
        let destPath = destDir.appendingPathComponent(safeName).path
        let item = ActiveTransferItem(id: transferId, filename: safeName, isUpload: false, bytesTransferred: 0, totalBytes: 0)
        activeTransfers.insert(item, at: 0)

        let obs = SessionTransferObserver(viewModel: self)
        Task { [weak self] in
            do {
                let res = try await driver.downloadFileChunked(
                    transferId: transferId,
                    remoteFilename: safeName,
                    remoteDir: remoteDir,
                    localDestPath: destPath,
                    observer: obs
                )
                self?.markTransferCompleted(transferId: res.transferId, savedPath: res.savedPath ?? destPath, sha256Hex: res.sha256Hex)
            } catch {
                self?.markTransferFailed(transferId: transferId, cancelled: false, detail: error.localizedDescription)
            }
        }
    }

    func cancelTransfer(id: UInt64) {
        try? sessionDriver?.cancelFileTransfer(transferId: id)
        markTransferFailed(transferId: id, cancelled: true, detail: L10n.shared.tr(.companionStatusStopped, fallback: "Stopped"))
    }

    func cancelAllActiveTransfers() {
        for item in activeTransfers where !item.completed && item.failedMessage == nil {
            try? sessionDriver?.cancelFileTransfer(transferId: item.id)
        }
    }

    func browseRemoteRoots() async {
        guard capabilities.fileBrowserAllowed && capabilities.isOwnerScope, let driver = sessionDriver else { return }
        fileBrowserLoading = true
        defer { fileBrowserLoading = false }
        if let res = try? await driver.browseRemoteRoots() {
            fileBrowserState = res
        }
    }

    func browseRemoteDir(path: String) async {
        guard let driver = sessionDriver else { return }
        fileBrowserLoading = true
        defer { fileBrowserLoading = false }
        if let res = try? await driver.browseRemoteDir(path: path) {
            fileBrowserState = res
        }
    }

    func createRemoteFolder(name: String) async {
        guard let parent = fileBrowserState?.currentPath, let driver = sessionDriver else { return }
        let trimmed = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        if let res = try? await driver.createRemoteDir(parentPath: parent, name: trimmed) {
            fileBrowserState = res
        }
    }

    func renameRemoteEntry(fullPath: String, newName: String) async {
        guard let driver = sessionDriver else { return }
        let trimmed = newName.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        if let res = try? await driver.renameRemoteEntry(path: fullPath, newName: trimmed) {
            fileBrowserState = res
        }
    }

    func deleteRemoteEntry(fullPath: String) async {
        guard let driver = sessionDriver else { return }
        if let res = try? await driver.deleteRemoteEntry(path: fullPath) {
            fileBrowserState = res
        }
    }

    // MARK: - Observer UI State Updates (Called on @MainActor)

    fileprivate func applyStateChanged(_ next: SessionStateModel) {
        state = next
        if case .approvalPending(let timeoutSecs) = next {
            startKnockCountdown(seconds: Int(timeoutSecs))
        } else {
            stopKnockCountdown()
        }
        if case .disconnected(let reason, _) = next, let reason {
            lastErrorMessage = reason
            let lower = reason.lowercased()
            isTlsPinMismatch = lower.contains("fingerprint") || lower.contains("pin mismatch") || lower.contains("certificate")
        }
        if case .connected = next {
            lastErrorMessage = nil
            isTlsPinMismatch = false
        }
    }

    fileprivate func applyReady(_ caps: SessionCapabilitiesModel) {
        capabilities = caps
        activeMonitorIndex = caps.activeMonitor
        desktopWidth = max(1, caps.width)
        desktopHeight = max(1, caps.height)
        privacyCurtainActive = caps.privacyCurtainActive
        privacyCurtainLocalLocked = caps.privacyCurtainLocalInputLocked

        viewportReducer.updateDesktopSize(width: desktopWidth, height: desktopHeight, using: coreBridge)
        trackpadEngine.updateDesktopSize(width: Int32(desktopWidth), height: Int32(desktopHeight))
        // Keep Trackpad in exact 1:1 absolute coordinate mode (zero Windows acceleration drift);
        // pointer-locked hardware mice and gaming touch-look use `0x36 RelativeMouse` directly.
        trackpadEngine.relativeMouseSupported = false
        trackpadEngine.inputAllowed = !caps.isViewOnly
        directTouchEngine.touchInputSupported = caps.touchInputSupported
        directTouchEngine.inputAllowed = !caps.isViewOnly
        keymapEngine.inputAllowed = !caps.isViewOnly
        physicalGamepadBridge.hostSupportsNativeGamepad = caps.gamepadAllowed && caps.gamepadDriverAvailable
        syncHotInputGate()

        syncRendererViewport()
        syncRendererCursor()
        reconcileCellularAbrIfNeeded()
    }

    fileprivate func applyMonitorsChanged(monitors: [MonitorInfoModel], activeMonitor: UInt32, width: UInt32, height: UInt32) {
        let monitorChanged = (activeMonitorIndex != activeMonitor)
        if !monitors.isEmpty {
            capabilities.monitors = monitors
        }
        activeMonitorIndex = activeMonitor
        desktopWidth = max(1, width)
        desktopHeight = max(1, height)
        if monitorChanged {
            renderer?.advanceGeneration()
            videoDecoder?.resetForForegroundOrReconnect()
        }
        viewportReducer.updateDesktopSize(width: desktopWidth, height: desktopHeight, using: coreBridge)
        trackpadEngine.updateDesktopSize(width: Int32(desktopWidth), height: Int32(desktopHeight))
        syncRendererViewport()
        syncRendererCursor()
        reconcileCellularAbrIfNeeded()
    }

    fileprivate func applyTelemetry(_ next: SessionTelemetryModel) {
        telemetryStore.telemetry = next
    }

    fileprivate func applyVideoCodecStatus(_ status: VideoCodecStatusModel) {
        telemetryStore.codecStatus = status
    }

    fileprivate func applyAudioStatus(_ status: AudioStatusModel) {
        audioStatus = status
    }

    fileprivate func applyClipboardText(_ text: String) {
        clipboardService.applyRemoteText(text)
    }

    fileprivate func applyClipboardImage(pngBytes: Data) {
        clipboardService.applyRemoteImage(pngBytes: pngBytes)
    }

    fileprivate func applyGamepadStatus(_ status: GamepadStatusModel) {
        gamepadStatus = status
        physicalGamepadBridge.hostSupportsNativeGamepad = status.allowed && status.driverState == .ready
        if status.kind == .rumble, let slot = status.slot {
            physicalGamepadBridge.applyRumble(slot: slot, largeMotor: status.largeMotor, smallMotor: status.smallMotor)
        }
    }

    fileprivate func applyPrivacyCurtainStatus(_ status: PrivacyCurtainStatusModel) {
        privacyCurtainActive = status.active
        privacyCurtainLocalLocked = status.localInputLocked
        if let err = status.error, !err.isEmpty {
            statusBanner = err
        }
    }

    fileprivate func applyAnnotationStatus(_ status: AnnotationStatusModel) {
        if !status.allowed {
            annotationMode = .off
        }
        if let err = status.error, !err.isEmpty {
            statusBanner = err
        }
    }

    fileprivate func applySupportChat(_ message: SupportChatMessageModel) {
        if !supportChatMessages.contains(where: { $0.id == message.id }) {
            supportChatMessages.append(message)
            if activeSheet != .supportChat {
                unreadSupportChatCount += 1
            }
        }
    }

    fileprivate func applyShellEvent(_ event: ShellEventModel) {
        switch event {
        case .opened(let shellId, let kind, let label, let cwd):
            activeShellId = shellId
            activeShellKind = kind
            shellStatusText = cwd.map { "\(label) · \($0)" } ?? label
        case .output(let shellId, let data):
            guard shellId == activeShellId else { return }
            terminalEmulator?.feedBytes(data)
            if let snap = terminalEmulator?.snapshot(scrollOffsetFromBottom: 0) {
                terminalSnapshot = snap
            }
        case .exited(let shellId, let code, let reason):
            guard shellId == activeShellId else { return }
            let exited = L10n.shared.trFmt(.sessionShellExited, fallback: "Exited ({code})", args: [("code", code.map(String.init) ?? "?")])
            shellStatusText = exited + (reason.map { " · \($0)" } ?? "")
            activeShellId = nil
        case .policyChanged(let allowed, let message):
            capabilities.remoteShellAllowed = allowed
            if !allowed {
                closeRemoteShell()
                statusBanner = message ?? L10n.shared.tr(.sessionShellDisabled, fallback: "Remote Shell disabled by host.")
            }
        case .error(_, let message):
            shellStatusText = message
        case .sessionDisconnected(let reason):
            shellStatusText = reason
            activeShellId = nil
        }
    }

    fileprivate func applyFileTransferAck(_ ack: FileTransferAckModel) {
        if !ack.ok, let err = ack.error {
            statusBanner = L10n.shared.trFmt(
                .sessionFilesTransferFailed,
                fallback: "Transfer failed ({file}): {error}",
                args: [("file", ack.filename), ("error", err)]
            )
        }
    }

    fileprivate func applyDisplayModeUpdate(_ response: DisplayModeResponseModel) {
        displayModeResponse = response
        if response.awaitingConfirm {
            startDisplayRevertCountdown(seconds: 15)
        } else {
            stopDisplayRevertCountdown()
        }
        if let err = response.error, !err.isEmpty {
            statusBanner = err
        }
    }

    fileprivate func updateTransferProgress(transferId: UInt64, bytes: UInt64, total: UInt64) {
        guard let idx = activeTransfers.firstIndex(where: { $0.id == transferId }) else { return }
        activeTransfers[idx].bytesTransferred = bytes
        if total > 0 { activeTransfers[idx].totalBytes = total }
    }

    fileprivate func markTransferCompleted(transferId: UInt64, savedPath: String?, sha256Hex: String?) {
        guard let idx = activeTransfers.firstIndex(where: { $0.id == transferId }) else { return }
        activeTransfers[idx].completed = true
        activeTransfers[idx].bytesTransferred = activeTransfers[idx].totalBytes
        activeTransfers[idx].savedPath = savedPath
        activeTransfers[idx].sha256Hex = sha256Hex
        cleanupTransferResources(transferId: transferId, succeeded: true)
    }

    fileprivate func markTransferFailed(transferId: UInt64, cancelled: Bool, detail: String) {
        guard let idx = activeTransfers.firstIndex(where: { $0.id == transferId }) else { return }
        activeTransfers[idx].failedMessage = cancelled ? L10n.shared.tr(.companionStatusStopped, fallback: "Stopped") : detail
        cleanupTransferResources(transferId: transferId, succeeded: false)
    }

    private func cleanupTransferResources(transferId: UInt64, succeeded: Bool) {
        if let tempUrl = tempCleanupUrlsByTransfer.removeValue(forKey: transferId) {
            try? FileManager.default.removeItem(at: tempUrl)
        }
        if let refreshPath = browserRefreshPathByTransfer.removeValue(forKey: transferId),
           succeeded,
           fileBrowserState?.currentPath == refreshPath {
            Task { [weak self] in
                await self?.browseRemoteDir(path: refreshPath)
            }
        }
        finishShareBatchIfSettled(transferId: transferId)
    }

    private func finishShareBatchIfSettled(transferId: UInt64) {
        for batchId in Array(pendingShareBatchTransfers.keys) {
            guard var remaining = pendingShareBatchTransfers[batchId], remaining.contains(transferId) else { continue }
            remaining.remove(transferId)
            if remaining.isEmpty {
                pendingShareBatchTransfers.removeValue(forKey: batchId)
                shareInbox.cleanupBatch(batchId: batchId)
            } else {
                pendingShareBatchTransfers[batchId] = remaining
            }
        }
    }

    fileprivate func applyError(_ message: String) {
        lastErrorMessage = message
        let lower = message.lowercased()
        if lower.contains("fingerprint") || lower.contains("pin mismatch") {
            isTlsPinMismatch = true
        }
    }

    // MARK: - Internal Helpers

    private func syncHotInputGate() {
        hotInputState.updateGate(
            pointerLocked: isPointerLocked,
            blockedByModalOrShell: isAnyModalSheetOpen || isShellDrawerPresented,
            isViewOnly: capabilities.isViewOnly,
            gamepadAllowed: capabilities.gamepadAllowed
        )
    }

    private func startPeripheralBridges() {
        let hotState = self.hotInputState
        hardwareMouseBridge.onMouseConnectionChanged = { [weak self] connected in
            Task { @MainActor [weak self] in
                self?.hardwareMouseConnected = connected
            }
        }
        hardwareMouseBridge.onRelativeDelta = { dx, dy, mask, wheelY, wheelX in
            hotState.sendRelativeMouseIfAllowed(dx: dx, dy: dy, mask: mask, wheelY: wheelY, wheelX: wheelX)
        }
        hardwareMouseBridge.start()

        physicalGamepadBridge.onControllersChanged = { [weak self] names in
            Task { @MainActor [weak self] in
                self?.connectedControllers = names
            }
        }
        physicalGamepadBridge.onGamepadReport = { report in
            hotState.sendGamepadIfAllowed(report)
        }
        physicalGamepadBridge.onFallbackActions = { [weak self] actions in
            Task { @MainActor [weak self] in
                self?.dispatchKeymapActions(actions)
            }
        }
        physicalGamepadBridge.start()
    }

    private func startNetworkPathWatcher(driver: DesktopSessionDriverProtocol) {
        let watcher = NetworkPathWatcher { [weak self] snapshot, isInitial, shouldRebindTransport in
            if !isInitial && shouldRebindTransport {
                driver.setNetworkChanged()
            }
            Task { @MainActor [weak self] in
                guard let self else { return }
                self.latestNetworkPath = snapshot
                self.scheduleCellularAbrReconcile(immediate: isInitial)
            }
        }
        watcher.start()
        self.pathWatcher = watcher
    }

    private func scheduleCellularAbrReconcile(immediate: Bool) {
        mobileDataAbrDebounceTask?.cancel()
        if immediate {
            mobileDataAbrDebounceTask = nil
            reconcileCellularAbrIfNeeded()
            return
        }
        mobileDataAbrDebounceTask = Task { @MainActor [weak self] in
            try? await Task.sleep(nanoseconds: 1_500_000_000)
            guard !Task.isCancelled else { return }
            self?.reconcileCellularAbrIfNeeded()
        }
    }

    private func reconcileCellularAbrIfNeeded() {
        guard state.isConnected,
              !userManuallyToggledAbr,
              host.enableMobileAbr,
              capabilities.mobileAbrSupported,
              let snapshot = latestNetworkPath else {
            return
        }
        let wantsMobileDataAbr = snapshot.wantsMobileDataAbr
        guard appliedLowBandwidthAbr != wantsMobileDataAbr || lowBandwidthAbr != wantsMobileDataAbr else {
            return
        }
        let previous = lowBandwidthAbr
        lowBandwidthAbr = wantsMobileDataAbr
        if applyVideoCodecConfig() {
            appliedLowBandwidthAbr = wantsMobileDataAbr
        } else {
            lowBandwidthAbr = previous
            appliedLowBandwidthAbr = nil
        }
    }

    private func startKnockCountdown(seconds: Int) {
        stopKnockCountdown()
        knockRemainingSeconds = max(0, seconds)
        knockTimerTask = Task { @MainActor [weak self] in
            var remaining = max(0, seconds)
            while remaining > 0 && !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 1_000_000_000)
                if Task.isCancelled { break }
                remaining -= 1
                self?.knockRemainingSeconds = remaining
            }
        }
    }

    private func stopKnockCountdown() {
        knockTimerTask?.cancel()
        knockTimerTask = nil
        knockRemainingSeconds = nil
    }

    private func startDisplayRevertCountdown(seconds: Int) {
        stopDisplayRevertCountdown()
        displayRevertCountdownSeconds = max(1, seconds)
        displayRevertTask = Task { @MainActor [weak self] in
            var remaining = max(1, seconds)
            while remaining > 0 && !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 1_000_000_000)
                if Task.isCancelled { break }
                remaining -= 1
                self?.displayRevertCountdownSeconds = remaining > 0 ? remaining : nil
            }
        }
    }

    private func stopDisplayRevertCountdown() {
        displayRevertTask?.cancel()
        displayRevertTask = nil
        displayRevertCountdownSeconds = nil
    }

    private func cancelTimers() {
        stopKnockCountdown()
        stopDisplayRevertCountdown()
        mobileDataAbrDebounceTask?.cancel()
        mobileDataAbrDebounceTask = nil
    }

    private func dispatchTrackpadActions(_ actions: [TrackpadOutputAction]) {
        guard let driver = sessionDriver else { return }
        for action in actions {
            switch action {
            case .relativeMove(let dx, let dy, let mask):
                _ = driver.sendRelativeMouse(dx: dx, dy: dy, buttonMask: mask, deltaY: 0, deltaX: 0)
            case .absoluteMove(let x, let y, let mask):
                driver.sendMonitorMouse(monitorIndex: activeMonitorIndex, x: x, y: y, buttonMask: mask, deltaY: 0, deltaX: 0)
            case .wheel(let x, let y, let mask, let deltaY, let deltaX):
                driver.sendWheel(x: x, y: y, buttonMask: mask, deltaY: deltaY, deltaX: deltaX)
            }
        }
    }

    private func dispatchDirectTouchActions(_ actions: [DirectTouchAction]) {
        guard let driver = sessionDriver else { return }
        for action in actions {
            switch action {
            case .nativeTouch(let contacts):
                try? driver.sendTouchEvent(monitorIndex: activeMonitorIndex, contacts: contacts)
            case .fallbackMouse(let x, let y, let mask):
                driver.sendMonitorMouse(monitorIndex: activeMonitorIndex, x: x, y: y, buttonMask: mask, deltaY: 0, deltaX: 0)
            }
        }
    }

    private func dispatchKeyPressEvents(_ events: [KeyPressEvent]) {
        guard let driver = sessionDriver else { return }
        for ev in events {
            try? driver.sendKeyName(ev.keyName, pressed: ev.pressed)
        }
    }

    private func releaseAllInputsForCleanup() {
        releaseAllStickyModifiers()
        dispatchKeyPressEvents(hardwareKeyboardMapper.releaseAll())
        dispatchKeymapActions(keymapEngine.releaseAll())
        let btnRelease = trackpadEngine.releaseAllButtons()
        isDragLocked = false
        dispatchTrackpadActions(btnRelease)
        let touchCancel = directTouchEngine.cancelAllTouches()
        dispatchDirectTouchActions(touchCancel)
        endLaser()
    }

    private func syncRendererViewport(useCoreBridge: Bool = true) {
        let layout = viewportReducer.layout(using: useCoreBridge ? coreBridge : nil)
        cachedViewportLayout = layout
        let nearest = viewportReducer.prefersNearestFiltering(using: useCoreBridge ? coreBridge : nil)
        renderer?.updateViewport(layout: layout, preferNearest: nearest)
    }

    private func syncRendererCursor() {
        let showCursor = (touchMode == .trackpad) && !isPointerLocked
        renderer?.updateCursorPosition(
            desktopX: trackpadEngine.cursorDesktopX,
            desktopY: trackpadEngine.cursorDesktopY,
            visible: showCursor
        )
    }

    #if DEBUG
    /// Seeds deterministic UI state (expanded telemetry HUD, keyboard bar, sheets, and sanitized
    /// file transfer rows) exclusively during `--versyx-screenshot-mode` Simulator captures.
    func applyScreenshotShowcaseState(
        expandedTelemetry: Bool = false,
        keyboardBar: KeyboardBarMode? = nil,
        activeSheet: SessionActiveSheet? = nil,
        transfers: [ActiveTransferItem] = []
    ) {
        self.isTelemetryExpanded = expandedTelemetry
        self.keyboardBarMode = keyboardBar
        self.activeTransfers = transfers
        self.activeSheet = activeSheet
    }
    #endif
}

/// Lock-guarded hot input dispatch state allowing 120–250 Hz `GCMouse` and `GCController`
/// callbacks to send wire events straight to Rust on their `.userInteractive` serial queues
/// without bouncing through `@MainActor`.
private final class HotInputDispatchState: @unchecked Sendable {
    private let lock = NSLock()
    private var driver: DesktopSessionDriverProtocol?
    private var pointerLocked: Bool = false
    private var blockedByModalOrShell: Bool = false
    private var isViewOnly: Bool = false
    private var gamepadAllowed: Bool = false

    func setDriver(_ next: DesktopSessionDriverProtocol?) {
        lock.lock()
        driver = next
        lock.unlock()
    }

    func updateGate(pointerLocked: Bool, blockedByModalOrShell: Bool, isViewOnly: Bool, gamepadAllowed: Bool) {
        lock.lock()
        self.pointerLocked = pointerLocked
        self.blockedByModalOrShell = blockedByModalOrShell
        self.isViewOnly = isViewOnly
        self.gamepadAllowed = gamepadAllowed
        lock.unlock()
    }

    func sendRelativeMouseIfAllowed(dx: Int32, dy: Int32, mask: UInt8, wheelY: Int16, wheelX: Int16) {
        lock.lock()
        let allowed = pointerLocked && !blockedByModalOrShell && !isViewOnly
        let activeDriver = allowed ? driver : nil
        lock.unlock()
        _ = activeDriver?.sendRelativeMouse(dx: dx, dy: dy, buttonMask: mask, deltaY: wheelY, deltaX: wheelX)
    }

    func sendGamepadIfAllowed(_ report: GamepadReportModel) {
        lock.lock()
        let allowed = !isViewOnly && gamepadAllowed
        let activeDriver = allowed ? driver : nil
        lock.unlock()
        try? activeDriver?.sendGamepadEvent(report)
    }
}

private final class SessionTransferObserver: FileTransferObserverProtocol, @unchecked Sendable {
    private weak var viewModel: SessionViewModel?

    init(viewModel: SessionViewModel) {
        self.viewModel = viewModel
    }

    func onProgress(transferId: UInt64, bytesTransferred: UInt64, totalBytes: UInt64) {
        Task { @MainActor [weak viewModel] in
            viewModel?.updateTransferProgress(transferId: transferId, bytes: bytesTransferred, total: totalBytes)
        }
    }

    func onCompleted(transferId: UInt64, savedPath: String?, sha256Hex: String?) {
        Task { @MainActor [weak viewModel] in
            viewModel?.markTransferCompleted(transferId: transferId, savedPath: savedPath, sha256Hex: sha256Hex)
        }
    }

    func onFailed(transferId: UInt64, cancelled: Bool, detail: String) {
        Task { @MainActor [weak viewModel] in
            viewModel?.markTransferFailed(transferId: transferId, cancelled: cancelled, detail: detail)
        }
    }
}

/// Off-MainActor observer proxy keeping 60/120 FPS media packets off `@MainActor`.
private final class SessionObserverProxy: DesktopSessionObserverProtocol, @unchecked Sendable {
    private weak var viewModel: SessionViewModel?
    private let decoder: VideoToolboxDecoder
    private let renderer: MetalViewportRenderer?
    private let audioPlayer: MobileAudioPlayer

    init(
        viewModel: SessionViewModel,
        decoder: VideoToolboxDecoder,
        renderer: MetalViewportRenderer?,
        audioPlayer: MobileAudioPlayer
    ) {
        self.viewModel = viewModel
        self.decoder = decoder
        self.renderer = renderer
        self.audioPlayer = audioPlayer
    }

    func onStateChanged(_ state: SessionStateModel) {
        // Reset monotonic render generation synchronously off MainActor whenever a connection
        // starts or reconnects, so stale frames never overwrite the new stream.
        switch state {
        case .connecting, .reconnecting, .disconnected:
            renderer?.advanceGeneration()
            decoder.resetForForegroundOrReconnect()
        case .approvalPending, .connected:
            break
        }
        Task { @MainActor [weak self] in self?.viewModel?.applyStateChanged(state) }
    }

    func onReady(_ caps: SessionCapabilitiesModel) {
        // Do not reset renderer/decoder here: `onStateChanged(.connecting/.reconnecting)` already
        // reset synchronously before any new stream can emit frames, whereas `vxd-mob-media` may
        // deliver initial IDR #1 concurrently with `onReady`.
        Task { @MainActor [weak self] in self?.viewModel?.applyReady(caps) }
    }

    func onVideoFrame(_ frame: VideoFrameModel) {
        let gen = renderer?.currentGeneration ?? 0
        decoder.decode(frame, renderGeneration: gen)
    }

    func onTileOverlay(_ overlay: TileOverlayModel) {
        renderer?.submitTileOverlay(overlay)
    }

    func onRgbaFrame(_ frame: RgbaFrameModel) {
        renderer?.submitRgbaFrame(frame)
    }

    func onCursorShape(_ cursor: CursorShapeModel) {
        renderer?.updateCursorShape(cursor)
    }

    func onAudioPacket(_ packet: AudioPacketModel) {
        audioPlayer.enqueue(packet)
    }

    func onAudioStatus(_ status: AudioStatusModel) {
        Task { @MainActor [weak self] in self?.viewModel?.applyAudioStatus(status) }
    }

    func onMonitorsChanged(monitors: [MonitorInfoModel], activeMonitor: UInt32, width: UInt32, height: UInt32) {
        Task { @MainActor [weak self] in
            self?.viewModel?.applyMonitorsChanged(monitors: monitors, activeMonitor: activeMonitor, width: width, height: height)
        }
    }

    func onClipboardText(_ text: String) {
        Task { @MainActor [weak self] in self?.viewModel?.applyClipboardText(text) }
    }

    func onClipboardImage(pngBytes: Data, width: UInt32, height: UInt32) {
        Task { @MainActor [weak self] in self?.viewModel?.applyClipboardImage(pngBytes: pngBytes) }
    }

    func onTelemetry(_ telemetry: SessionTelemetryModel) {
        Task { @MainActor [weak self] in self?.viewModel?.applyTelemetry(telemetry) }
    }

    func onVideoCodecStatus(_ status: VideoCodecStatusModel) {
        Task { @MainActor [weak self] in self?.viewModel?.applyVideoCodecStatus(status) }
    }

    func onGamepadStatus(_ status: GamepadStatusModel) {
        Task { @MainActor [weak self] in self?.viewModel?.applyGamepadStatus(status) }
    }

    func onPrivacyCurtainStatus(_ status: PrivacyCurtainStatusModel) {
        Task { @MainActor [weak self] in self?.viewModel?.applyPrivacyCurtainStatus(status) }
    }

    func onAnnotationStatus(_ status: AnnotationStatusModel) {
        Task { @MainActor [weak self] in self?.viewModel?.applyAnnotationStatus(status) }
    }

    func onSupportChat(_ message: SupportChatMessageModel) {
        Task { @MainActor [weak self] in self?.viewModel?.applySupportChat(message) }
    }

    func onShellEvent(_ event: ShellEventModel) {
        Task { @MainActor [weak self] in self?.viewModel?.applyShellEvent(event) }
    }

    func onFileTransferAck(_ ack: FileTransferAckModel) {
        Task { @MainActor [weak self] in self?.viewModel?.applyFileTransferAck(ack) }
    }

    func onDisplayModeUpdate(_ response: DisplayModeResponseModel) {
        Task { @MainActor [weak self] in self?.viewModel?.applyDisplayModeUpdate(response) }
    }

    func onError(_ message: String) {
        Task { @MainActor [weak self] in self?.viewModel?.applyError(message) }
    }
}
