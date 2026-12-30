import Foundation
@testable import VersyxDeskLogic

final class InMemoryKeychainStore: KeychainStoreProtocol, @unchecked Sendable {
    private let lock = NSLock()
    private var storage: [String: SavedHostSecrets] = [:]
    private var companionStorage: [String: SavedCompanionSecrets] = [:]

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

    func saveCompanionSecrets(_ secrets: SavedCompanionSecrets, forCompanionId companionId: String) throws {
        lock.lock()
        defer { lock.unlock() }
        companionStorage[companionId] = secrets
    }

    func loadCompanionSecrets(forCompanionId companionId: String) throws -> SavedCompanionSecrets? {
        lock.lock()
        defer { lock.unlock() }
        return companionStorage[companionId]
    }

    func deleteCompanionSecrets(forCompanionId companionId: String) throws {
        lock.lock()
        defer { lock.unlock() }
        companionStorage.removeValue(forKey: companionId)
    }

    func deleteAllSecrets() throws {
        lock.lock()
        defer { lock.unlock() }
        storage.removeAll()
        companionStorage.removeAll()
    }

    var storedHostIds: Set<String> {
        lock.lock()
        defer { lock.unlock() }
        return Set(storage.keys)
    }

    var storedCompanionIds: Set<String> {
        lock.lock()
        defer { lock.unlock() }
        return Set(companionStorage.keys)
    }
}

final class InMemoryKeymapStorage: KeymapStorageProtocol, @unchecked Sendable {
    private let lock = NSLock()
    var savedProfiles: [KeymapProfileModel]?
    private(set) var saveCount: Int = 0

    func loadProfiles() throws -> [KeymapProfileModel]? {
        lock.lock()
        defer { lock.unlock() }
        return savedProfiles
    }

    func saveProfiles(_ profiles: [KeymapProfileModel]) throws {
        lock.lock()
        defer { lock.unlock() }
        savedProfiles = profiles
        saveCount += 1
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

final class MockTerminalEmulatorDriver: TerminalEmulatorDriverProtocol, @unchecked Sendable {
    private let lock = NSLock()
    private var cols: UInt16
    private var rows: UInt16
    private var buffer: String = ""

    init(cols: UInt16, rows: UInt16) {
        self.cols = cols
        self.rows = rows
    }

    func feedBytes(_ bytes: Data) {
        lock.lock()
        defer { lock.unlock() }
        buffer.append(String(decoding: bytes, as: UTF8.self))
    }

    func resize(cols: UInt16, rows: UInt16) {
        lock.lock()
        defer { lock.unlock() }
        self.cols = cols
        self.rows = rows
    }

    func clearAll() {
        lock.lock()
        defer { lock.unlock() }
        buffer = ""
    }

    func snapshot(scrollOffsetFromBottom: UInt32) -> TerminalSnapshotModel {
        lock.lock()
        defer { lock.unlock() }
        let lines = buffer.components(separatedBy: "\n").map { TerminalRowModel(text: $0) }
        return TerminalSnapshotModel(
            cols: cols,
            rows: rows,
            title: "MockShell",
            cursorVisible: true,
            cursorRow: 0,
            cursorCol: 0,
            altScreenActive: false,
            scrollbackLen: 0,
            totalLines: UInt32(lines.count),
            visibleRows: lines
        )
    }

    func extractPlainText(maxLines: UInt32) -> String {
        lock.lock()
        defer { lock.unlock() }
        return buffer
    }
}

final class MockCompanionClientDriver: CompanionClientDriverProtocol, @unchecked Sendable {
    var sessionMeta = CompanionSessionMetaModel(
        deviceId: "cdev-demo01",
        deviceLabel: "iPhone Demo",
        desktopVersion: "0.2.2",
        desktopName: "DEMO-WORKSTATION",
        expiresInSecs: 3600,
        certSha256Hex: String(repeating: "a", count: 64)
    )
    var summaryResponseJson: String = """
    {"desktopVersion":"0.2.2","desktopName":"DEMO-WORKSTATION","vaultLocked":false,"hosts":[{"id":"h1","name":"WinPC","protocol":"native","connected":true}],"sessions":[{"sessionId":"s1","hostId":"h1","hostName":"WinPC","protocol":"native","connected":true,"width":1920,"height":1080,"controlMode":"copilot","activeAgentRunCount":1,"pendingApprovalCount":1}],"activeRuns":[{"runId":"r1","sessionId":"s1","goal":"Check logs","status":"awaiting_approval","agentLabel":"Agent 1"}],"pendingApprovals":[{"kind":"agent_step","sessionId":"s1","hostId":"h1","hostName":"WinPC","itemId":"step-1","label":"Click Submit","actionSummary":"Click (400, 300)","timestamp":"2026-01-01T00:00:00Z","desktopWidth":1920,"desktopHeight":1080,"action":{"type":"click","x":400,"y":300},"actionMeta":{"willSubmit":true},"snapshotPath":"/companion/v1/sessions/s1/snapshot"}],"recentAlerts":[]}
    """
    var threadsResponseJson: String = """
    [{"id":"t1","hostId":"h1","title":"Build Check","archived":false,"messageCount":2,"updatedAt":"2026-01-01T00:00:00Z"}]
    """
    var threadDetailResponseJson: String = """
    {"id":"t1","hostId":"h1","title":"Build Check","messages":[{"id":"m1","threadId":"t1","role":"user","content":"Check build","createdAt":"2026-01-01T00:00:00Z"}]}
    """
    var playbooksResponseJson: String = """
    [{"id":"pb1","name":"Deploy","description":"Deploy build","params":[{"name":"token","label":"API Token","required":true,"secret":true}]}]
    """
    var coopResponseJson: String = """
    {"inputEpoch":3,"revision":2,"lease":{"inputEpoch":3,"active":{"holderId":"r1","agentLabel":"Agent 1","agentColor":"#22c55e","actionSummary":"Clicking","acquiredAtMs":1000},"waiters":[]},"board":{"notes":[{"id":"n1","authorLabel":"Agent 1","authorColor":"#22c55e","kind":"note","message":"Checking logs","timestamp":"2026-01-01T00:00:00Z"}],"claims":[],"recentPeerActions":[]}}
    """
    var snapshotResponse = CompanionSnapshotModel(
        bytes: Data([0xFF, 0xD8, 0xFF, 0xD9]),
        contentType: "image/jpeg",
        desktopWidth: 1920,
        desktopHeight: 1080,
        frameSeq: 42,
        inputEpoch: 3
    )

    var nextError: Error?
    weak var attachedObserver: CompanionObserverProtocol?
    private(set) var logoutCalled = false
    private(set) var stopEventsCalled = false
    private(set) var resolvedApprovals: [(kind: CompanionApprovalKindModel, itemId: String, approved: Bool)] = []
    private(set) var lastRunPlaybookRequestJson: String?
    private(set) var lastPostedCoopNote: String?
    private(set) var stopAllCalls = 0
    private(set) var takeOverSessions: [String] = []

    func meta() -> CompanionSessionMetaModel { sessionMeta }

    func startEventsStream(observer: CompanionObserverProtocol) async throws {
        if let err = nextError { throw err }
        attachedObserver = observer
    }

    func stopEventsStream() { stopEventsCalled = true }

    func logout() async throws {
        logoutCalled = true
        if let err = nextError { throw err }
    }

    func summaryJson() async throws -> String {
        if let err = nextError { throw err }
        return summaryResponseJson
    }

    func listThreadsJson(hostId: String?, includeArchived: Bool) async throws -> String {
        if let err = nextError { throw err }
        return threadsResponseJson
    }

    func createThreadJson(hostId: String, title: String?) async throws -> String {
        if let err = nextError { throw err }
        return threadDetailResponseJson
    }

    func getThreadJson(threadId: String) async throws -> String {
        if let err = nextError { throw err }
        return threadDetailResponseJson
    }

    func branchThreadJson(threadId: String, messageId: String, title: String?) async throws -> String {
        if let err = nextError { throw err }
        return threadDetailResponseJson
    }

    func sendThreadMessageJson(threadId: String, requestJson: String) async throws -> String {
        if let err = nextError { throw err }
        return "{\"runId\":\"r2\",\"sessionId\":\"s1\",\"status\":\"running\"}"
    }

    func listPlaybooksJson(hostId: String?) async throws -> String {
        if let err = nextError { throw err }
        return playbooksResponseJson
    }

    func runPlaybookJson(playbookId: String, requestJson: String) async throws -> String {
        if let err = nextError { throw err }
        lastRunPlaybookRequestJson = requestJson
        return "{\"ok\":true}"
    }

    func listRunsJson(sessionId: String?, includeHistory: Bool) async throws -> String { "[]" }

    func getCoopJson(sessionId: String) async throws -> String {
        if let err = nextError { throw err }
        return coopResponseJson
    }

    func postCoopNoteJson(sessionId: String, text: String, author: String?) async throws -> String {
        if let err = nextError { throw err }
        lastPostedCoopNote = text
        return "{\"ok\":true}"
    }

    func listApprovalsJson() async throws -> String { "[]" }

    func getSnapshot(sessionId: String, maxWidth: UInt32?, format: String?, withGrid: Bool) async throws -> CompanionSnapshotModel {
        if let err = nextError { throw err }
        return snapshotResponse
    }

    func resolveApproval(kind: CompanionApprovalKindModel, sessionId: String?, itemId: String, approved: Bool) async throws {
        if let err = nextError { throw err }
        resolvedApprovals.append((kind, itemId, approved))
    }

    func takeOverSessionJson(sessionId: String) async throws -> String {
        if let err = nextError { throw err }
        takeOverSessions.append(sessionId)
        return "{\"ok\":true}"
    }

    func stopRunsJson(sessionId: String?, runId: String?, all: Bool) async throws -> String {
        if let err = nextError { throw err }
        if all { stopAllCalls += 1 }
        return "{\"ok\":true}"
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
    var companionDriverFactory: ((CompanionConnectionSpec) async throws -> CompanionClientDriverProtocol)?
    var translationsByLocale: [String: [String: String]] = [:]
    var pluralTranslationsByLocale: [String: [String: (String, String)]] = [:]
    var keyDeckDefaults: [ShortcutButtonModel] = [
        ShortcutButtonModel(id: "copy", label: "Copy", keys: ["ctrl", "c"]),
        ShortcutButtonModel(id: "paste", label: "Paste", keys: ["ctrl", "v"]),
        ShortcutButtonModel(id: "cad", label: "Ctrl+Alt+Del", keys: ["ctrl", "alt", "delete"])
    ]
    var keymapPresets: [KeymapProfileModel] = [
        KeymapProfileModel(
            id: "builtin-fps",
            name: "FPS (WASD + Look)",
            description: "WASD + Touch Look + Jump",
            controls: [
                KeymapControlModel(
                    id: "wasd-1",
                    x: 0.16,
                    y: 0.72,
                    size: 0.22,
                    opacity: 0.7,
                    kind: .wasdStick(upKey: "w", downKey: "s", leftKey: "a", rightKey: "d", sprintKey: "shift", deadzone: 0.2)
                )
            ]
        )
    ]

    func initializeCore() -> String { "0.2.2" }
    func coreVersion() -> String { "0.2.2" }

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
    func defaultKeymapPresets() -> [KeymapProfileModel] { keymapPresets }

    func validateKeymapProfile(_ profile: KeymapProfileModel) throws -> KeymapProfileModel {
        guard !profile.name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            throw CoreBridgeError.invalidArgument("Keymap profile name cannot be empty")
        }
        return profile
    }

    func importKeymapProfileJson(_ json: String) throws -> KeymapProfileModel {
        let data = Data(json.utf8)
        let decoded = try JSONDecoder().decode(KeymapProfileModel.self, from: data)
        return try validateKeymapProfile(decoded)
    }

    func exportKeymapProfileJson(_ profile: KeymapProfileModel) throws -> String {
        let data = try JSONEncoder().encode(profile)
        return String(decoding: data, as: UTF8.self)
    }

    func hashClipboardImageRgbaSha256(pngBytes: Data) throws -> String {
        String(format: "%064x", pngBytes.count)
    }

    func encodeTerminalKeystroke(key: String, keyChar: String?, ctrl: Bool, alt: Bool, shift: Bool) -> Data? {
        if ctrl && key.lowercased() == "c" { return Data([0x03]) }
        if key.lowercased() == "enter" { return Data([0x0D]) }
        if key.lowercased() == "tab" { return Data([0x09]) }
        return keyChar?.data(using: .utf8)
    }

    func supportedLocales(uiLocaleBcp47: String) -> [LocaleInfoModel] {
        let specs: [(String, String, String)] = [
            ("en", "English", "English"),
            ("fr", "Français", "French"),
            ("it", "Italiano", "Italian"),
            ("de", "Deutsch", "German"),
            ("pl", "Polski", "Polish"),
            ("es", "Español", "Spanish"),
            ("pt-BR", "Português (Brasil)", "Portuguese (Brazil)"),
            ("ru", "Русский", "Russian"),
            ("uk", "Українська", "Ukrainian"),
            ("ja", "日本語", "Japanese"),
            ("zh-CN", "简体中文", "Chinese (Simplified)"),
            ("ko", "한국어", "Korean")
        ]
        return specs.map { bcp47, native, eng in
            LocaleInfoModel(
                bcp47: bcp47,
                nativeName: native,
                englishName: eng,
                localizedName: eng,
                pickerLabel: bcp47 == "en" ? native : "\(native) (\(eng))"
            )
        }
    }

    func systemDefaultLabel(uiLocaleBcp47: String, detectedOsBcp47: String) -> String {
        let resolved = resolveOsLocale(detectedOsBcp47)
        let match = supportedLocales(uiLocaleBcp47: uiLocaleBcp47).first { $0.bcp47 == resolved }
        return "System Default (\(match?.localizedName ?? "English"))"
    }

    func resolveOsLocale(_ osTag: String) -> String {
        let lower = osTag.lowercased()
        if lower.hasPrefix("ja") { return "ja" }
        if lower.hasPrefix("fr") { return "fr" }
        if lower.hasPrefix("de") { return "de" }
        if lower.hasPrefix("es") { return "es" }
        if lower.hasPrefix("it") { return "it" }
        if lower.hasPrefix("pl") { return "pl" }
        if lower.hasPrefix("pt") { return "pt-BR" }
        if lower.hasPrefix("ru") { return "ru" }
        if lower.hasPrefix("uk") { return "uk" }
        if lower.hasPrefix("zh") { return "zh-CN" }
        if lower.hasPrefix("ko") { return "ko" }
        return "en"
    }

    func translate(localeBcp47: String, key: String) -> String? {
        translationsByLocale[localeBcp47]?[key]
    }

    func translateFormatted(localeBcp47: String, key: String, args: [(String, String)]) -> String? {
        guard let template = translationsByLocale[localeBcp47]?[key] else { return nil }
        return L10n.interpolate(template: template, args: args)
    }

    func translatePlural(localeBcp47: String, key: String, count: UInt64, args: [(String, String)]) -> String? {
        guard let pair = pluralTranslationsByLocale[localeBcp47]?[key] else { return nil }
        let tmpl = count == 1 ? pair.0 : pair.1
        return L10n.interpolate(template: tmpl, args: args)
    }

    func connectSession(spec: HostConnectionSpec, observer: DesktopSessionObserverProtocol) throws -> DesktopSessionDriverProtocol {
        throw CoreBridgeError.unsupportedByHost("MockCoreBridge does not open live sessions")
    }

    func connectCompanion(spec: CompanionConnectionSpec) async throws -> CompanionClientDriverProtocol {
        if let factory = companionDriverFactory {
            return try await factory(spec)
        }
        return MockCompanionClientDriver()
    }

    func makeOpusDecoder() throws -> OpusDecoderDriverProtocol {
        throw CoreBridgeError.codec("No mock Opus decoder")
    }

    func makeTerminalEmulator(cols: UInt16, rows: UInt16) -> TerminalEmulatorDriverProtocol {
        MockTerminalEmulatorDriver(cols: cols, rows: rows)
    }
}
