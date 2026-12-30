import Foundation
@testable import VersyxDeskLogic

final class InMemoryKeychainStore: KeychainStoreProtocol, @unchecked Sendable {
    private let lock = NSLock()
    private var storage: [String: SavedHostSecrets] = [:]

    func saveSecrets(_ secrets: SavedHostSecrets, forHostId hostId: String) throws {
        lock.lock()
        defer { lock.unlock() }
        storage[hostId] = secrets
    }

    func loadSecrets(forHostId hostId: String) throws -> SavedHostSecrets? {
        lock.lock()
        defer { lock.unlock() }
        return storage[hostId]
    }

    func deleteSecrets(forHostId hostId: String) throws {
        lock.lock()
        defer { lock.unlock() }
        storage.removeValue(forKey: hostId)
    }

    func deleteAllSecrets() throws {
        lock.lock()
        defer { lock.unlock() }
        storage.removeAll()
    }

    var storedHostIds: Set<String> {
        lock.lock()
        defer { lock.unlock() }
        return Set(storage.keys)
    }
}

final class StubBiometricAuth: BiometricAuthProtocol, @unchecked Sendable {
    private let lock = NSLock()
    var biometry: BiometryKind = .faceID
    var shouldSucceed: Bool = true
    var failureError: Error = VaultError.biometricCancelled
    private(set) var authenticateCalls: Int = 0

    func availableBiometry() -> BiometryKind {
        lock.lock()
        defer { lock.unlock() }
        return biometry
    }

    func authenticate(reason: String, allowPasscodeFallback: Bool) async throws {
        lock.lock()
        authenticateCalls += 1
        let ok = shouldSucceed
        let err = failureError
        lock.unlock()
        if !ok {
            throw err
        }
    }
}

final class InMemoryCatalogStorage: CatalogStorageProtocol, @unchecked Sendable {
    private let lock = NSLock()
    var savedDocument: MobileCatalogDocument?
    private(set) var saveCount: Int = 0

    func loadCatalog() throws -> MobileCatalogDocument? {
        lock.lock()
        defer { lock.unlock() }
        return savedDocument
    }

    func saveCatalog(_ catalog: MobileCatalogDocument) throws {
        lock.lock()
        defer { lock.unlock() }
        savedDocument = catalog
        saveCount += 1
    }
}

final class MockCoreBridge: VersyxCoreBridgeProtocol, @unchecked Sendable {
    var reachabilityResults: [HostReachabilityModel] = []
    var lastProbedTargets: [ReachabilityTargetModel] = []
    var lastWolMac: String?
    var lastWolBroadcast: String?
    var parsedUriResult: Result<ParsedVersyxUri, Error>?
    var decryptBackupResult: Result<BackupImportBundle, Error>?
    var encryptedBackupBytes: Data = Data("{\"format\":\"versyxdesk-backup\",\"version\":1}".utf8)
    var lastExportPayload: BackupExportPayload?
    var keyDeckDefaults: [ShortcutButtonModel] = [
        ShortcutButtonModel(id: "copy", label: "Copy", keys: ["ctrl", "c"]),
        ShortcutButtonModel(id: "paste", label: "Paste", keys: ["ctrl", "v"]),
        ShortcutButtonModel(id: "cad", label: "Ctrl+Alt+Del", keys: ["ctrl", "alt", "delete"])
    ]

    func initializeCore() -> String { "0.2.1" }
    func coreVersion() -> String { "0.2.1" }

    func parseVersyxUri(_ raw: String) throws -> ParsedVersyxUri {
        if let res = parsedUriResult {
            return try res.get()
        }
        throw CoreBridgeError.invalidArgument("Unsupported URI in MockCoreBridge")
    }

    func normalizeCertFingerprint(_ raw: String) throws -> String {
        guard let norm = TailscaleClassifier.normalizeSha256Hex(raw) else {
            throw CoreBridgeError.invalidArgument("Invalid SHA-256 fingerprint")
        }
        return norm
    }

    func discoverNearbyHosts(timeoutMs: UInt64) async -> [DiscoveredHostModel] { [] }

    func probeHostsReachability(targets: [ReachabilityTargetModel], timeoutMs: UInt64?) async -> [HostReachabilityModel] {
        lastProbedTargets = targets
        return reachabilityResults
    }

    func probeSshHostKey(jumpHost: String, jumpPort: UInt16, timeoutMs: UInt64) async throws -> SshHostKeyProbeModel {
        SshHostKeyProbeModel(
            jumpHost: jumpHost,
            jumpPort: jumpPort,
            algorithm: "ssh-ed25519",
            fingerprintSha256: "SHA256:DemoHostKeyFingerprint000000000000000000000"
        )
    }

    func sendWakeOnLan(macAddress: String, broadcastOverride: String?) throws -> WolDispatchResult {
        guard let normalized = TailscaleClassifier.normalizeMacAddress(macAddress) else {
            throw CoreBridgeError.invalidArgument("Invalid MAC address")
        }
        lastWolMac = normalized
        lastWolBroadcast = broadcastOverride
        return WolDispatchResult(macAddress: normalized, broadcastTargets: [broadcastOverride ?? "255.255.255.255"])
    }

    func decryptBackupArchive(rawBytes: Data, passphrase: String) throws -> BackupImportBundle {
        if let res = decryptBackupResult {
            return try res.get()
        }
        throw CoreBridgeError.backup("No mock backup configured")
    }

    func createEncryptedBackupArchive(payload: BackupExportPayload, passphrase: String) throws -> Data {
        guard passphrase.count >= 10 else {
            throw CoreBridgeError.backup("Passphrase too short")
        }
        lastExportPayload = payload
        return encryptedBackupBytes
    }

    func parseAnnexBAccessUnit(codec: ActiveVideoCodecModel, annexB: Data) throws -> ParsedAccessUnitModel {
        ParsedAccessUnitModel(
            codec: codec,
            vps: [],
            sps: [Data([0x67, 0x42, 0x00, 0x1E])],
            pps: [Data([0x68, 0xCE, 0x38, 0x80])],
            avccSampleData: Data([0x00, 0x00, 0x00, 0x02, 0x65, 0x88]),
            isIdr: true,
            hasParameterSets: true,
            vclNalCount: 1,
            totalNalCount: 3
        )
    }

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
    ) -> ViewportLayoutModel {
        ViewportStateReducer.fallbackComputeLayout(
            viewportW: viewportW,
            viewportH: viewportH,
            desktopW: desktopW,
            desktopH: desktopH,
            scaleMode: scaleMode,
            zoom: zoom,
            panX: panX,
            panY: panY,
            bottomInsetH: bottomInsetH
        )
    }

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
    ) -> ViewportTransformModel {
        ViewportStateReducer.fallbackComputePinchZoomPan(
            viewportW: viewportW,
            viewportH: viewportH,
            desktopW: desktopW,
            desktopH: desktopH,
            scaleMode: scaleMode,
            currentZoom: currentZoom,
            currentPanX: currentPanX,
            currentPanY: currentPanY,
            targetZoom: targetZoom,
            focusX: focusX,
            focusY: focusY,
            bottomInsetH: bottomInsetH
        )
    }

    func viewportPointToDesktop(viewX: Float, viewY: Float, layout: ViewportLayoutModel) -> DesktopPointModel {
        ViewportStateReducer.fallbackViewportPointToDesktop(viewX: viewX, viewY: viewY, layout: layout)
    }

    func computeKeyboardSafePan(
        viewportW: Float,
        viewportH: Float,
        keyboardInsetH: Float,
        toolbarH: Float,
        cursorDesktopX: Int32,
        cursorDesktopY: Int32,
        layout: ViewportLayoutModel
    ) -> ViewportTransformModel {
        ViewportStateReducer.fallbackComputeKeyboardSafePan(
            viewportW: viewportW,
            viewportH: viewportH,
            keyboardInsetH: keyboardInsetH,
            toolbarH: toolbarH,
            cursorDesktopX: cursorDesktopX,
            cursorDesktopY: cursorDesktopY,
            layout: layout
        )
    }

    func defaultMobileKeyDeck() -> [ShortcutButtonModel] { keyDeckDefaults }
    func validateKeyDeckEntry(_ entry: ShortcutButtonModel) throws -> ShortcutButtonModel { entry }
    func resolveOsLocale(_ osTag: String) -> String { "en" }
    func translate(localeBcp47: String, key: String) -> String? { nil }
    func translateFormatted(localeBcp47: String, key: String, args: [(String, String)]) -> String? { nil }

    func connectSession(spec: HostConnectionSpec, observer: DesktopSessionObserverProtocol) throws -> DesktopSessionDriverProtocol {
        throw CoreBridgeError.unsupportedByHost("MockCoreBridge does not open live sessions")
    }

    func makeOpusDecoder() throws -> OpusDecoderDriverProtocol {
        throw CoreBridgeError.codec("No mock Opus decoder")
    }
}
