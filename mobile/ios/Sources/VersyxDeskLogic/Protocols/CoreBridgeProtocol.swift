import Foundation

/// Normalized error boundary matching Rust `MobileError` variants across UniFFI.
public enum CoreBridgeError: Error, Equatable, LocalizedError, Sendable {
    case invalidArgument(String)
    case network(String)
    case tlsCertPinMismatch(String)
    case authFailed(String)
    case vaultLocked(String)
    case rateLimited(retryAfterSecs: UInt64, message: String)
    case unsupportedByHost(String)
    case permissionDenied(String)
    case notFound(String)
    case conflict(String)
    case timeout(String)
    case disconnected(String)
    case codec(String)
    case backup(String)
    case internalError(String)

    public var errorDescription: String? {
        switch self {
        case .invalidArgument(let msg),
             .network(let msg),
             .tlsCertPinMismatch(let msg),
             .authFailed(let msg),
             .vaultLocked(let msg),
             .unsupportedByHost(let msg),
             .permissionDenied(let msg),
             .notFound(let msg),
             .conflict(let msg),
             .timeout(let msg),
             .disconnected(let msg),
             .codec(let msg),
             .backup(let msg),
             .internalError(let msg):
            return msg
        case .rateLimited(let secs, let msg):
            return "\(msg) (retry after \(secs)s)"
        }
    }
}

/// Foreign callback observer abstraction matching `MobileSessionObserver` from UniFFI.
/// Media callbacks run directly on background Rust Tokio threads (never `@MainActor`).
public protocol DesktopSessionObserverProtocol: AnyObject, Sendable {
    func onStateChanged(_ state: SessionStateModel)
    func onReady(_ caps: SessionCapabilitiesModel)
    func onVideoFrame(_ frame: VideoFrameModel)
    func onTileOverlay(_ overlay: TileOverlayModel)
    func onRgbaFrame(_ frame: RgbaFrameModel)
    func onCursorShape(_ cursor: CursorShapeModel)
    func onAudioPacket(_ packet: AudioPacketModel)
    func onAudioStatus(_ status: AudioStatusModel)
    func onMonitorsChanged(monitors: [MonitorInfoModel], activeMonitor: UInt32, width: UInt32, height: UInt32)
    func onClipboardText(_ text: String)
    func onClipboardImage(pngBytes: Data, width: UInt32, height: UInt32)
    func onTelemetry(_ telemetry: SessionTelemetryModel)
    func onVideoCodecStatus(_ status: VideoCodecStatusModel)
    func onError(_ message: String)
}

/// Active remote desktop session command driver (implemented by `UniFfiSessionDriver` in `App`
/// and mocked in `VersyxDeskLogicTests`).
public protocol DesktopSessionDriverProtocol: AnyObject, Sendable {
    func disconnect()
    func setNetworkChanged()
    func sendMouse(x: Int32, y: Int32, buttonMask: UInt32)
    func sendWheel(x: Int32, y: Int32, buttonMask: UInt32, deltaY: Int16, deltaX: Int16)
    func sendMonitorMouse(monitorIndex: UInt32, x: Int32, y: Int32, buttonMask: UInt32, deltaY: Int16, deltaX: Int16)
    @discardableResult
    func sendRelativeMouse(dx: Int32, dy: Int32, buttonMask: UInt8, deltaY: Int16, deltaX: Int16) -> Bool
    func sendTouchEvent(monitorIndex: UInt32, contacts: [TouchContactModel]) throws
    func sendKey(keysym: UInt32, pressed: Bool)
    func sendKeyName(_ keyName: String, pressed: Bool) throws
    func sendText(_ text: String)
    func sendHotkey(_ keys: [String]) throws
    func sendClipboardText(_ text: String)
    func selectMonitor(_ monitorIndex: UInt32)
    func requestKeyframe()
    func setAudioEnabled(_ enabled: Bool)
    func setVideoCodecConfig(_ config: VideoCodecConfigModel) throws
    func reportVideoDecodeOk()
    @discardableResult
    func reportVideoDecodeError(monitorIndex: UInt32) throws -> VideoCodecModeModel
}

/// Pure-Rust 48 kHz stereo Opus decoder boundary (`MobileOpusDecoder`).
public protocol OpusDecoderDriverProtocol: AnyObject, Sendable {
    func decodeFrame(opusPayload: Data) throws -> [Float]
    func decodePlc() throws -> [Float]
    func reset() throws
    var sampleRate: UInt32 { get }
    var channels: UInt8 { get }
}

/// Unified boundary for all top-level UniFFI `versyxdesk-mobile-core` functions.
public protocol VersyxCoreBridgeProtocol: Sendable {
    func initializeCore() -> String
    func coreVersion() -> String
    func parseVersyxUri(_ raw: String) throws -> ParsedVersyxUri
    func normalizeCertFingerprint(_ raw: String) throws -> String
    func discoverNearbyHosts(timeoutMs: UInt64) async -> [DiscoveredHostModel]
    func probeHostsReachability(targets: [ReachabilityTargetModel], timeoutMs: UInt64?) async -> [HostReachabilityModel]
    func probeSshHostKey(jumpHost: String, jumpPort: UInt16, timeoutMs: UInt64) async throws -> SshHostKeyProbeModel
    func sendWakeOnLan(macAddress: String, broadcastOverride: String?) throws -> WolDispatchResult
    func decryptBackupArchive(rawBytes: Data, passphrase: String) throws -> BackupImportBundle
    func createEncryptedBackupArchive(payload: BackupExportPayload, passphrase: String) throws -> Data
    func parseAnnexBAccessUnit(codec: ActiveVideoCodecModel, annexB: Data) throws -> ParsedAccessUnitModel
    func computeViewportLayout(
        viewportW: Float,
        viewportH: Float,
        desktopW: UInt32,
        desktopH: UInt32,
        scaleMode: ViewportScaleModeModel,
        zoom: Float,
        panX: Float,
        panY: Float,
        bottomInsetH: Float
    ) -> ViewportLayoutModel
    func computePinchZoomPan(
        viewportW: Float,
        viewportH: Float,
        desktopW: UInt32,
        desktopH: UInt32,
        scaleMode: ViewportScaleModeModel,
        currentZoom: Float,
        currentPanX: Float,
        currentPanY: Float,
        targetZoom: Float,
        focusX: Float,
        focusY: Float,
        bottomInsetH: Float
    ) -> ViewportTransformModel
    func viewportPointToDesktop(viewX: Float, viewY: Float, layout: ViewportLayoutModel) -> DesktopPointModel
    func computeKeyboardSafePan(
        viewportW: Float,
        viewportH: Float,
        keyboardInsetH: Float,
        toolbarH: Float,
        cursorDesktopX: Int32,
        cursorDesktopY: Int32,
        layout: ViewportLayoutModel
    ) -> ViewportTransformModel
    func defaultMobileKeyDeck() -> [ShortcutButtonModel]
    func validateKeyDeckEntry(_ entry: ShortcutButtonModel) throws -> ShortcutButtonModel
    func resolveOsLocale(_ osTag: String) -> String
    func translate(localeBcp47: String, key: String) -> String?
    func translateFormatted(localeBcp47: String, key: String, args: [(String, String)]) -> String?
    func connectSession(spec: HostConnectionSpec, observer: DesktopSessionObserverProtocol) throws -> DesktopSessionDriverProtocol
    func makeOpusDecoder() throws -> OpusDecoderDriverProtocol
}
