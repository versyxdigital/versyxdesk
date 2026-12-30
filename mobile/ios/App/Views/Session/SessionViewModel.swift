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
        case .input: return "Input"
        case .shortcuts: return "Shortcuts"
        case .pcKeyboard: return "PC Keys"
        }
    }
}

/// Coordinates a live remote desktop session: off-MainActor hardware video/tile/cursor/audio
/// routing, adaptive Metal viewport scaling, NWPathMonitor network transitions, and ergonomic input.
@MainActor
final class SessionViewModel: ObservableObject {
    @Published private(set) var state: SessionStateModel = .connecting
    @Published private(set) var capabilities: SessionCapabilitiesModel = SessionCapabilitiesModel()
    @Published private(set) var telemetry: SessionTelemetryModel = SessionTelemetryModel()
    @Published private(set) var codecStatus: VideoCodecStatusModel = VideoCodecStatusModel()
    @Published private(set) var audioStatus: AudioStatusModel = AudioStatusModel(supported: false, allowed: false, active: false)
    @Published private(set) var activeMonitorIndex: UInt32 = 0
    @Published private(set) var desktopWidth: UInt32 = 1920
    @Published private(set) var desktopHeight: UInt32 = 1080
    @Published private(set) var lastErrorMessage: String?
    @Published private(set) var isTlsPinMismatch: Bool = false

    // User controls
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
    @Published var isMenuDockExpanded: Bool = false
    @Published var isTelemetryExpanded: Bool = false

    let host: SavedHostMetadata
    let keyDeck: [ShortcutButtonModel]
    let renderer: MetalViewportRenderer?

    private let spec: HostConnectionSpec
    private let coreBridge: VersyxCoreBridgeProtocol
    private var sessionDriver: DesktopSessionDriverProtocol?
    private var observerProxy: SessionObserverProxy?
    private var videoDecoder: VideoToolboxDecoder?
    private var audioPlayer: MobileAudioPlayer?
    private var pathWatcher: NetworkPathWatcher?

    private var viewportReducer: ViewportStateReducer
    private let trackpadEngine: TrackpadGestureEngine
    private let directTouchEngine: DirectTouchEngine
    private var currentKeyboardInsetH: Float = 0
    private var currentToolbarH: Float = 0

    init(
        spec: HostConnectionSpec,
        coreBridge: VersyxCoreBridgeProtocol,
        keyDeck: [ShortcutButtonModel],
        initialTouchMode: TouchInputMode,
        naturalScrolling: Bool
    ) {
        self.spec = spec
        self.host = spec.host
        self.coreBridge = coreBridge
        self.keyDeck = keyDeck
        self.touchMode = initialTouchMode
        self.audioMuted = !spec.host.enableAudio
        self.lowBandwidthAbr = spec.host.enableMobileAbr
        self.renderer = MetalViewportRenderer()
        self.viewportReducer = ViewportStateReducer(
            viewportW: 390,
            viewportH: 844,
            desktopW: spec.host.width ?? 1920,
            desktopH: spec.host.height ?? 1080,
            scaleMode: .fit
        )
        self.trackpadEngine = TrackpadGestureEngine(
            desktopWidth: Int32(spec.host.width ?? 1920),
            desktopHeight: Int32(spec.host.height ?? 1080),
            relativeMouseSupported: spec.host.`protocol` == .native,
            inputAllowed: true,
            naturalScrolling: naturalScrolling
        )
        self.directTouchEngine = DirectTouchEngine(
            touchInputSupported: spec.host.`protocol` == .native,
            inputAllowed: true
        )
    }

    func start() {
        guard sessionDriver == nil else { return }
        state = .connecting
        lastErrorMessage = nil
        isTlsPinMismatch = false

        let opus = try? coreBridge.makeOpusDecoder()
        let player = MobileAudioPlayer(opusDecoder: opus)
        player.setMuted(audioMuted)
        if !audioMuted {
            player.start()
        }
        self.audioPlayer = player

        let rendererRef = self.renderer
        let decoder = VideoToolboxDecoder(
            coreBridge: coreBridge,
            onFrameDecoded: { pixelBuffer, _, seq, width, height in
                rendererRef?.submitVideoPixelBuffer(pixelBuffer, seq: seq, width: width, height: height)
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

        do {
            let driver = try coreBridge.connectSession(spec: spec, observer: proxy)
            self.sessionDriver = driver
            startNetworkPathWatcher(driver: driver)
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
        releaseAllInputsForCleanup()
        pathWatcher?.stop()
        pathWatcher = nil
        sessionDriver?.disconnect()
        sessionDriver = nil
        observerProxy = nil
        videoDecoder?.invalidate()
        videoDecoder = nil
        audioPlayer?.stop()
        audioPlayer = nil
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

    func handleScenePhase(active: Bool) {
        if !active {
            releaseAllInputsForCleanup()
            renderer?.flushTextureCache()
        } else {
            videoDecoder?.resetForForegroundOrReconnect()
            sessionDriver?.requestKeyframe()
        }
    }

    // MARK: - Viewport & Session Controls

    func updateViewportSize(_ size: CGSize) {
        guard size.width > 1, size.height > 1 else { return }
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
        activeMonitorIndex = index
        sessionDriver?.selectMonitor(index)
    }

    func setVideoCodecMode(_ mode: VideoCodecModeModel) {
        selectedCodecMode = mode
        applyVideoCodecConfig()
    }

    func setLowBandwidthAbr(_ enabled: Bool) {
        lowBandwidthAbr = enabled
        applyVideoCodecConfig()
    }

    private func applyVideoCodecConfig() {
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
        try? sessionDriver?.setVideoCodecConfig(cfg)
    }

    func currentViewportLayout() -> ViewportLayoutModel {
        viewportReducer.layout(using: coreBridge)
    }

    func mapViewPointToDesktop(_ point: CGPoint) -> DesktopPointModel {
        viewportReducer.desktopPoint(viewX: Float(point.x), viewY: Float(point.y), using: coreBridge)
    }

    // MARK: - Pinch, Pan & Keyboard-Safe Panning

    func handlePinchZoom(scaleFactor: CGFloat, centroid: CGPoint) {
        let targetZoom = viewportReducer.zoom * Float(scaleFactor)
        viewportReducer.applyPinch(
            targetZoom: targetZoom,
            focusX: Float(centroid.x),
            focusY: Float(centroid.y),
            using: coreBridge
        )
        syncRendererViewport()
    }

    func handleViewportPan(delta: CGPoint) {
        viewportReducer.applyPanDelta(dx: Float(delta.x), dy: Float(delta.y), using: coreBridge)
        syncRendererViewport()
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

    // MARK: - Trackpad, Direct Touch & Virtual Mouse Input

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

    // MARK: - Observer UI State Updates (Called on @MainActor)

    fileprivate func applyStateChanged(_ next: SessionStateModel) {
        state = next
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

        viewportReducer.updateDesktopSize(width: desktopWidth, height: desktopHeight, using: coreBridge)
        trackpadEngine.updateDesktopSize(width: Int32(desktopWidth), height: Int32(desktopHeight))
        trackpadEngine.relativeMouseSupported = caps.relativeMouseSupported
        trackpadEngine.inputAllowed = !caps.isViewOnly
        directTouchEngine.touchInputSupported = caps.touchInputSupported
        directTouchEngine.inputAllowed = !caps.isViewOnly

        syncRendererViewport()
        syncRendererCursor()
    }

    fileprivate func applyMonitorsChanged(monitors: [MonitorInfoModel], activeMonitor: UInt32, width: UInt32, height: UInt32) {
        if !monitors.isEmpty {
            capabilities.monitors = monitors
        }
        activeMonitorIndex = activeMonitor
        desktopWidth = max(1, width)
        desktopHeight = max(1, height)
        viewportReducer.updateDesktopSize(width: desktopWidth, height: desktopHeight, using: coreBridge)
        trackpadEngine.updateDesktopSize(width: Int32(desktopWidth), height: Int32(desktopHeight))
        syncRendererViewport()
        syncRendererCursor()
    }

    fileprivate func applyTelemetry(_ next: SessionTelemetryModel) {
        telemetry = next
    }

    fileprivate func applyVideoCodecStatus(_ status: VideoCodecStatusModel) {
        codecStatus = status
    }

    fileprivate func applyAudioStatus(_ status: AudioStatusModel) {
        audioStatus = status
    }

    fileprivate func applyClipboardText(_ text: String) {
        UIPasteboard.general.string = text
    }

    fileprivate func applyError(_ message: String) {
        lastErrorMessage = message
        let lower = message.lowercased()
        if lower.contains("fingerprint") || lower.contains("pin mismatch") {
            isTlsPinMismatch = true
        }
    }

    // MARK: - Internal Helpers

    private func startNetworkPathWatcher(driver: DesktopSessionDriverProtocol) {
        let watcher = NetworkPathWatcher { [weak self] snapshot in
            driver.setNetworkChanged()
            Task { @MainActor [weak self] in
                guard let self else { return }
                if snapshot.isCellular && snapshot.isConstrained && self.capabilities.mobileAbrSupported && !self.lowBandwidthAbr {
                    self.setLowBandwidthAbr(true)
                }
            }
        }
        watcher.start()
        self.pathWatcher = watcher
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
        let btnRelease = trackpadEngine.releaseAllButtons()
        isDragLocked = false
        dispatchTrackpadActions(btnRelease)
        let touchCancel = directTouchEngine.cancelAllTouches()
        dispatchDirectTouchActions(touchCancel)
    }

    private func syncRendererViewport() {
        let layout = viewportReducer.layout(using: coreBridge)
        let nearest = viewportReducer.prefersNearestFiltering(using: coreBridge)
        renderer?.updateViewport(layout: layout, preferNearest: nearest)
    }

    private func syncRendererCursor() {
        let showCursor = (touchMode == .trackpad)
        renderer?.updateCursorPosition(
            desktopX: trackpadEngine.cursorDesktopX,
            desktopY: trackpadEngine.cursorDesktopY,
            visible: showCursor
        )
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
        Task { @MainActor [weak self] in self?.viewModel?.applyStateChanged(state) }
    }

    func onReady(_ caps: SessionCapabilitiesModel) {
        Task { @MainActor [weak self] in self?.viewModel?.applyReady(caps) }
    }

    func onVideoFrame(_ frame: VideoFrameModel) {
        decoder.decode(frame)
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
        guard let img = UIImage(data: pngBytes) else { return }
        Task { @MainActor in
            UIPasteboard.general.image = img
        }
    }

    func onTelemetry(_ telemetry: SessionTelemetryModel) {
        Task { @MainActor [weak self] in self?.viewModel?.applyTelemetry(telemetry) }
    }

    func onVideoCodecStatus(_ status: VideoCodecStatusModel) {
        Task { @MainActor [weak self] in self?.viewModel?.applyVideoCodecStatus(status) }
    }

    func onError(_ message: String) {
        Task { @MainActor [weak self] in self?.viewModel?.applyError(message) }
    }
}
