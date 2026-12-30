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
    func onGamepadStatus(_ status: GamepadStatusModel)
    func onPrivacyCurtainStatus(_ status: PrivacyCurtainStatusModel)
    func onAnnotationStatus(_ status: AnnotationStatusModel)
    func onSupportChat(_ message: SupportChatMessageModel)
    func onShellEvent(_ event: ShellEventModel)
    func onFileTransferAck(_ ack: FileTransferAckModel)
    func onDisplayModeUpdate(_ response: DisplayModeResponseModel)
    func onError(_ message: String)
}

public extension DesktopSessionObserverProtocol {
    func onGamepadStatus(_ status: GamepadStatusModel) {}
    func onPrivacyCurtainStatus(_ status: PrivacyCurtainStatusModel) {}
    func onAnnotationStatus(_ status: AnnotationStatusModel) {}
    func onSupportChat(_ message: SupportChatMessageModel) {}
    func onShellEvent(_ event: ShellEventModel) {}
    func onFileTransferAck(_ ack: FileTransferAckModel) {}
    func onDisplayModeUpdate(_ response: DisplayModeResponseModel) {}
}

/// Streaming chunked file transfer progress observer matching UniFFI `MobileFileTransferObserver`.
public protocol FileTransferObserverProtocol: AnyObject, Sendable {
    func onProgress(transferId: UInt64, bytesTransferred: UInt64, totalBytes: UInt64)
    func onCompleted(transferId: UInt64, savedPath: String?, sha256Hex: String?)
    func onFailed(transferId: UInt64, cancelled: Bool, detail: String)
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
    func sendGamepadEvent(_ report: GamepadReportModel) throws
    @discardableResult
    func sendPenEvent(_ event: PenEventModel) -> Bool
    func sendKey(keysym: UInt32, pressed: Bool)
    func sendKeyName(_ keyName: String, pressed: Bool) throws
    func sendText(_ text: String)
    func sendHotkey(_ keys: [String]) throws
    func sendClipboardText(_ text: String)
    func sendClipboardImage(pngBytes: Data) throws
    func selectMonitor(_ monitorIndex: UInt32)
    func requestKeyframe()
    func setAudioEnabled(_ enabled: Bool)
    func setVideoCodecConfig(_ config: VideoCodecConfigModel) throws
    func reportVideoDecodeOk()
    @discardableResult
    func reportVideoDecodeError(monitorIndex: UInt32) throws -> VideoCodecModeModel
    func setPrivacyCurtain(enabled: Bool, lockLocalInput: Bool) throws
    @discardableResult
    func sendLaserMove(monitorIndex: UInt32, x: Int32, y: Int32, colorRgb: UInt32) -> Bool
    @discardableResult
    func sendLaserOff() -> Bool
    @discardableResult
    func sendAnnotationStroke(strokeId: UInt64, monitorIndex: UInt32, colorRgb: UInt32, thicknessPx: UInt8, points: [AnnotationPointModel], finished: Bool) -> Bool
    @discardableResult
    func sendAnnotationClear() -> Bool
    func sendSupportChat(text: String, clientMsgId: String?) throws
    func shellOpen(shellId: UInt32, kind: RemoteShellKindModel, cols: UInt16, rows: UInt16, initialCwd: String?) throws
    func shellResize(shellId: UInt32, cols: UInt16, rows: UInt16) throws
    func shellClose(shellId: UInt32) throws
    func shellSendInput(shellId: UInt32, data: Data) throws
    func requestPowerAction(_ action: PowerActionKindModel) async throws -> PowerActionResultModel
    func requestDisplayModes(monitorIndex: UInt32) async throws -> DisplayModeResponseModel
    func applyDisplayMode(monitorIndex: UInt32, width: UInt32, height: UInt32, refreshHz: UInt32?, dpiScalePct: UInt32?, autoRestoreOnDisconnect: Bool) async throws -> DisplayModeResponseModel
    func confirmDisplayMode(monitorIndex: UInt32) async throws -> DisplayModeResponseModel
    func restoreDisplayMode(monitorIndex: UInt32) async throws -> DisplayModeResponseModel
    func browseRemoteRoots() async throws -> FileBrowserResponseModel
    func browseRemoteDir(path: String) async throws -> FileBrowserResponseModel
    func createRemoteDir(parentPath: String, name: String) async throws -> FileBrowserResponseModel
    func renameRemoteEntry(path: String, newName: String) async throws -> FileBrowserResponseModel
    func deleteRemoteEntry(path: String) async throws -> FileBrowserResponseModel
    func walkRemoteFolder(baseDir: String?, folderName: String, cursor: UInt32, maxEntries: UInt16) async throws -> FileBrowserResponseModel
    func allocateTransferId() -> UInt64
    func uploadFileChunked(transferId: UInt64, localPath: String, filename: String, remoteDir: String?, relativePath: String?, observer: FileTransferObserverProtocol?) async throws -> ChunkedTransferResultModel
    func downloadFileChunked(transferId: UInt64, remoteFilename: String, remoteDir: String?, localDestPath: String, observer: FileTransferObserverProtocol?) async throws -> ChunkedTransferResultModel
    func cancelFileTransfer(transferId: UInt64) throws
}

/// Pure-Rust 48 kHz stereo Opus decoder boundary (`MobileOpusDecoder`).
public protocol OpusDecoderDriverProtocol: AnyObject, Sendable {
    func decodeFrame(opusPayload: Data) throws -> [Float]
    func decodePlc() throws -> [Float]
    func reset() throws
    var sampleRate: UInt32 { get }
    var channels: UInt8 { get }
}

/// Pure-Rust VT100/ANSI/UTF-8 terminal screen emulator boundary (`MobileTerminalEmulator`).
public protocol TerminalEmulatorDriverProtocol: AnyObject, Sendable {
    func feedBytes(_ bytes: Data)
    func resize(cols: UInt16, rows: UInt16)
    func clearAll()
    func snapshot(scrollOffsetFromBottom: UInt32) -> TerminalSnapshotModel
    func extractPlainText(maxLines: UInt32) -> String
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
    func defaultKeymapPresets() -> [KeymapProfileModel]
    func validateKeymapProfile(_ profile: KeymapProfileModel) throws -> KeymapProfileModel
    func importKeymapProfileJson(_ json: String) throws -> KeymapProfileModel
    func exportKeymapProfileJson(_ profile: KeymapProfileModel) throws -> String
    func hashClipboardImageRgbaSha256(pngBytes: Data) throws -> String
    func encodeTerminalKeystroke(key: String, keyChar: String?, ctrl: Bool, alt: Bool, shift: Bool) -> Data?
    func supportedLocales(uiLocaleBcp47: String) -> [LocaleInfoModel]
    func systemDefaultLabel(uiLocaleBcp47: String, detectedOsBcp47: String) -> String
    func resolveOsLocale(_ osTag: String) -> String
    func translate(localeBcp47: String, key: String) -> String?
    func translateFormatted(localeBcp47: String, key: String, args: [(String, String)]) -> String?
    func translatePlural(localeBcp47: String, key: String, count: UInt64, args: [(String, String)]) -> String?
    func connectSession(spec: HostConnectionSpec, observer: DesktopSessionObserverProtocol) throws -> DesktopSessionDriverProtocol
    func connectCompanion(spec: CompanionConnectionSpec) async throws -> CompanionClientDriverProtocol
    func makeOpusDecoder() throws -> OpusDecoderDriverProtocol
    func makeTerminalEmulator(cols: UInt16, rows: UInt16) -> TerminalEmulatorDriverProtocol
}
