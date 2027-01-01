import Combine
import Foundation

public struct HostTagGroup: Identifiable, Equatable, Sendable {
    public var id: String { tag ?? "__untagged__" }
    public var title: String
    public var tag: String?
    public var hosts: [SavedHostMetadata]

    public init(title: String, tag: String?, hosts: [SavedHostMetadata]) {
        self.title = title
        self.tag = tag
        self.hosts = hosts
    }
}

public struct ToastMessage: Identifiable, Equatable, Sendable {
    public enum Tone: Equatable, Sendable {
        case info
        case success
        case warning
        case error
    }

    public let id: UUID
    public let text: String
    public let tone: Tone

    public init(id: UUID = UUID(), text: String, tone: Tone = .info) {
        self.id = id
        self.text = text
        self.tone = tone
    }
}

/// Primary state store for Mission Control: saved targets, search, tag filters/grouping,
/// reachability dots, Wake-on-LAN, custom Key Deck, pairing drafts, and `.vxdbackup` apply.
@MainActor
public final class MissionControlStore: ObservableObject {
    @Published public private(set) var hosts: [SavedHostMetadata] = []
    @Published public private(set) var companions: [SavedCompanionMetadata] = []
    @Published public private(set) var customKeyDeck: [ShortcutButtonModel] = []
    @Published public var uiLanguageBcp47: String? {
        didSet { persistCatalogQuietly() }
    }
    @Published public var searchQuery: String = ""
    @Published public var selectedTag: String? = nil
    @Published public var groupByTag: Bool = false {
        didSet { persistCatalogQuietly() }
    }
    @Published public var preferredTouchMode: TouchInputMode = .trackpad {
        didSet { persistCatalogQuietly() }
    }
    @Published public var naturalScrolling: Bool = true {
        didSet { persistCatalogQuietly() }
    }
    @Published public var autoSyncClipboard: Bool = false {
        didSet { persistCatalogQuietly() }
    }
    @Published public var controllerFallbackToKeymap: Bool = true {
        didSet { persistCatalogQuietly() }
    }
    @Published public private(set) var reachabilityByHostId: [String: HostReachabilityModel] = [:]
    @Published public private(set) var isProbingReachability: Bool = false
    @Published public var pendingHostPairing: ParsedHostPairing?
    @Published public var pendingCompanionNotice: ParsedCompanionPairing?
    @Published public var pendingShareBatchId: String?
    @Published public var toast: ToastMessage?

    public var onCompanionPairingReceived: ((ParsedCompanionPairing) -> Void)?
    public var onLanguageChanged: ((String?) -> Void)?

    private let catalogStorage: CatalogStorageProtocol
    private let coreBridge: VersyxCoreBridgeProtocol
    public let vault: VaultCoordinator
    private var suppressPersist = false

    public init(
        catalogStorage: CatalogStorageProtocol,
        coreBridge: VersyxCoreBridgeProtocol,
        vault: VaultCoordinator
    ) {
        self.catalogStorage = catalogStorage
        self.coreBridge = coreBridge
        self.vault = vault
        loadFromStorage()
    }

    public func loadFromStorage() {
        suppressPersist = true
        defer { suppressPersist = false }

        if let doc = try? catalogStorage.loadCatalog() {
            self.hosts = doc.hosts
            self.companions = doc.companions
            self.customKeyDeck = doc.customKeyDeck
            self.uiLanguageBcp47 = doc.uiLanguageBcp47
            self.groupByTag = doc.groupByTag
            self.preferredTouchMode = doc.preferredTouchMode
            self.naturalScrolling = doc.naturalScrolling
            self.autoSyncClipboard = doc.autoSyncClipboard
            self.controllerFallbackToKeymap = doc.controllerFallbackToKeymap
            vault.applyCatalogSettings(doc)
        } else {
            self.hosts = []
            self.companions = []
            self.customKeyDeck = []
        }
    }

    public func persistCatalog() throws {
        let doc = MobileCatalogDocument(
            schemaVersion: 2,
            hosts: hosts,
            companions: companions,
            customKeyDeck: customKeyDeck,
            uiLanguageBcp47: uiLanguageBcp47,
            groupByTag: groupByTag,
            vaultBiometricLockEnabled: vault.biometricLockEnabled,
            vaultIdleTimeoutSeconds: vault.idleTimeoutSeconds,
            disconnectOnVaultLock: vault.disconnectOnLock,
            preferredTouchMode: preferredTouchMode,
            naturalScrolling: naturalScrolling,
            autoSyncClipboard: autoSyncClipboard,
            controllerFallbackToKeymap: controllerFallbackToKeymap
        )
        try catalogStorage.saveCatalog(doc)
    }

    public func updateCompanions(_ updated: [SavedCompanionMetadata]) {
        companions = updated
        persistCatalogQuietly()
    }

    public func setUiLanguage(_ bcp47: String?) {
        let normalized = bcp47?.trimmingCharacters(in: .whitespacesAndNewlines)
        uiLanguageBcp47 = (normalized?.isEmpty == false) ? normalized : nil
        onLanguageChanged?(uiLanguageBcp47)
    }

    private func persistCatalogQuietly() {
        guard !suppressPersist else { return }
        try? persistCatalog()
    }

    // MARK: - Search, Tags & Grouping

    public var allTagsWithCounts: [(tag: String, count: Int)] {
        var counts: [String: Int] = [:]
        var canonicalName: [String: String] = [:]
        for host in hosts {
            for tag in host.tags {
                let key = tag.lowercased()
                counts[key, default: 0] += 1
                if canonicalName[key] == nil {
                    canonicalName[key] = tag
                }
            }
        }
        return counts
            .map { (tag: canonicalName[$0.key] ?? $0.key, count: $0.value) }
            .sorted { $0.tag.localizedCaseInsensitiveCompare($1.tag) == .orderedAscending }
    }

    public var filteredHosts: [SavedHostMetadata] {
        let query = searchQuery.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return hosts.filter { host in
            if let tag = selectedTag {
                let hasTag = host.tags.contains { $0.caseInsensitiveCompare(tag) == .orderedSame }
                if !hasTag { return false }
            }
            guard !query.isEmpty else { return true }
            let cleanQuery = query.hasPrefix("#") ? String(query.dropFirst()) : query
            if host.name.lowercased().contains(cleanQuery) { return true }
            if let desc = host.description, desc.lowercased().contains(cleanQuery) { return true }
            if host.hostname.lowercased().contains(cleanQuery) { return true }
            if String(host.port).contains(cleanQuery) { return true }
            if host.`protocol`.badgeLabel.lowercased().contains(cleanQuery) { return true }
            if host.`protocol`.displayName.lowercased().contains(cleanQuery) { return true }
            if host.tags.contains(where: { $0.lowercased().contains(cleanQuery) }) { return true }
            return false
        }
    }

    /// Groups filtered hosts alphabetically by primary tag, placing Untagged hosts last
    /// (matching VersyxDesk desktop Mission Control `launcher.rs`).
    public var groupedHosts: [HostTagGroup] {
        let list = filteredHosts
        guard groupByTag else {
            return list.isEmpty ? [] : [HostTagGroup(title: "Targets", tag: nil, hosts: list)]
        }

        var buckets: [String: [SavedHostMetadata]] = [:]
        var displayName: [String: String] = [:]
        var untagged: [SavedHostMetadata] = []

        for host in list {
            if let first = host.tags.first {
                let key = first.lowercased()
                buckets[key, default: []].append(host)
                if displayName[key] == nil { displayName[key] = first }
            } else {
                untagged.append(host)
            }
        }

        var groups = buckets.keys
            .sorted { (displayName[$0] ?? $0).localizedCaseInsensitiveCompare(displayName[$1] ?? $1) == .orderedAscending }
            .map { key in
                HostTagGroup(
                    title: displayName[key] ?? key,
                    tag: displayName[key] ?? key,
                    hosts: buckets[key] ?? []
                )
            }

        if !untagged.isEmpty {
            groups.append(
                HostTagGroup(
                    title: L10n.shared.common(.untagged, fallback: "Untagged"),
                    tag: nil,
                    hosts: untagged
                )
            )
        }
        return groups
    }

    /// Effective Key Deck surfaced in the Shortcuts tab: synced custom chords merged ahead of defaults.
    public var effectiveKeyDeck: [ShortcutButtonModel] {
        let defaults = coreBridge.defaultMobileKeyDeck()
        guard !customKeyDeck.isEmpty else { return defaults }
        var seen = Set(customKeyDeck.map { $0.id })
        var merged = customKeyDeck
        for item in defaults where seen.insert(item.id).inserted {
            merged.append(item)
        }
        return Array(merged.prefix(32))
    }

    // MARK: - Target CRUD

    public func upsertHost(_ host: SavedHostMetadata, secrets: SavedHostSecrets?) throws {
        var sanitized = host
        sanitized.hostname = sanitized.hostname.trimmingCharacters(in: .whitespacesAndNewlines)
        sanitized.name = sanitized.name.trimmingCharacters(in: .whitespacesAndNewlines)
        if sanitized.name.isEmpty {
            sanitized.name = sanitized.hostname
        }
        if let fp = sanitized.pinnedCertSha256, !fp.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            sanitized.pinnedCertSha256 = try coreBridge.normalizeCertFingerprint(fp)
        } else {
            sanitized.pinnedCertSha256 = nil
        }
        if let mac = sanitized.macAddress, !mac.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            sanitized.macAddress = TailscaleClassifier.normalizeMacAddress(mac) ?? mac.trimmingCharacters(in: .whitespacesAndNewlines)
        } else {
            sanitized.macAddress = nil
        }
        sanitized.tags = TailscaleClassifier.sanitizeTags(sanitized.tags)
        sanitized.updatedAt = ISO8601DateFormatter().string(from: Date())

        if let secrets {
            try vault.saveSecrets(secrets, forHostId: sanitized.id)
        }

        if let idx = hosts.firstIndex(where: { $0.id == sanitized.id }) {
            hosts[idx] = sanitized
        } else {
            hosts.append(sanitized)
        }
        try persistCatalog()
    }

    /// Finds an existing saved target matching an incoming `versyxdesk://pair` draft (first by
    /// normalized pinned TLS SHA-256 fingerprint, then by protocol + case-insensitive host + port)
    /// so repeat QR scans update the existing target instead of creating duplicate cards.
    public func matchingExistingHost(for draft: ParsedHostPairing) -> SavedHostMetadata? {
        if let rawFp = draft.fingerprintSha256?.trimmingCharacters(in: .whitespacesAndNewlines),
           !rawFp.isEmpty,
           let normalizedFp = try? coreBridge.normalizeCertFingerprint(rawFp) {
            if let byFp = hosts.first(where: {
                $0.`protocol` == .native && $0.pinnedCertSha256?.caseInsensitiveCompare(normalizedFp) == .orderedSame
            }) {
                return byFp
            }
        }
        let cleanHost = draft.host.trimmingCharacters(in: .whitespacesAndNewlines)
        return hosts.first(where: {
            $0.`protocol` == .native
                && $0.port == draft.port
                && $0.hostname.caseInsensitiveCompare(cleanHost) == .orderedSame
        })
    }

    public func deleteHost(id: String) throws {
        hosts.removeAll { $0.id == id }
        reachabilityByHostId.removeValue(forKey: id)
        try? vault.deleteSecrets(forHostId: id)
        try persistCatalog()
    }

    public func buildConnectionSpec(for host: SavedHostMetadata) throws -> HostConnectionSpec {
        let secrets = try vault.loadSecrets(forHostId: host.id)
        return HostConnectionSpec(
            host: host,
            secrets: secrets,
            clientName: "VersyxDesk iOS",
            hardwareVideoH264: true,
            hardwareVideoHevc: true,
            autoReconnect: true,
            enableTouchInput: true,
            enableGamepad: true
        )
    }

    // MARK: - Reachability & Wake-on-LAN

    /// On-demand bounded TCP reachability probe using secret-free target descriptors (zero idle polling).
    public func refreshReachability(timeoutMs: UInt64 = 900) async {
        guard !hosts.isEmpty else {
            reachabilityByHostId.removeAll()
            return
        }
        isProbingReachability = true
        defer { isProbingReachability = false }

        let targets = hosts.prefix(64).map { host in
            ReachabilityTargetModel(
                hostId: host.id,
                hostname: host.hostname,
                port: host.port,
                hasWolMac: host.hasValidWolMac,
                sshJumpHost: host.sshTunnel?.enabled == true ? host.sshTunnel?.jumpHost : nil,
                sshJumpPort: host.sshTunnel?.enabled == true ? host.sshTunnel?.jumpPort : nil
            )
        }
        let results = await coreBridge.probeHostsReachability(targets: targets, timeoutMs: timeoutMs)
        var next = reachabilityByHostId
        for result in results {
            next[result.hostId] = result
        }
        reachabilityByHostId = next
    }

    public func reachability(for hostId: String) -> HostReachabilityModel? {
        reachabilityByHostId[hostId]
    }

    public func wakeHost(_ host: SavedHostMetadata) {
        guard let mac = host.macAddress, !mac.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            showToast(
                L10n.shared.tr(.hostsWolMissingMac, fallback: "Add a MAC address in this PC's settings to use Wake-on-LAN."),
                tone: .warning
            )
            return
        }
        do {
            _ = try coreBridge.sendWakeOnLan(macAddress: mac, broadcastOverride: host.wolBroadcast)
            showToast(
                L10n.shared.trFmt(.hostsWolSent, fallback: "Sent wake signal to {name}.", args: [("name", host.name)]),
                tone: .success
            )
        } catch {
            showToast(
                L10n.shared.trFmt(
                    .hostsWolFailed,
                    fallback: "Couldn't wake {name}: {error}",
                    args: [("name", host.name), ("error", error.localizedDescription)]
                ),
                tone: .error
            )
        }
    }

    // MARK: - Pairing QR & Deep Links (`versyxdesk://pair`, `versyxdesk://companion`, `versyxdesk://share-upload`)

    @discardableResult
    public func handleIncomingUrl(_ url: URL) -> Bool {
        if url.scheme?.lowercased() == "versyxdesk", url.host?.lowercased() == "share-upload" {
            let comps = URLComponents(url: url, resolvingAgainstBaseURL: false)
            if let batch = comps?.queryItems?.first(where: { $0.name == "batch" })?.value,
               !batch.isEmpty,
               batch.range(of: "^[A-Za-z0-9_-]{1,64}$", options: .regularExpression) != nil {
                pendingShareBatchId = batch
                return true
            }
            return false
        }
        return handleIncomingPairingString(url.absoluteString)
    }

    @discardableResult
    public func handleIncomingCompanionUri(_ raw: String) throws -> ParsedCompanionPairing? {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }
        let parsed = try coreBridge.parseVersyxUri(trimmed)
        if case .companion(let companionUri) = parsed {
            return companionUri
        }
        return nil
    }

    @discardableResult
    public func handleIncomingPairingString(_ raw: String) -> Bool {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return false }
        do {
            let parsed = try coreBridge.parseVersyxUri(trimmed)
            switch parsed {
            case .host(let hostUri):
                pendingHostPairing = hostUri
                if hostUri.isExpired() {
                    showToast(
                        L10n.shared.tr(.hostsPairingExpiredToast, fallback: "Warning: pairing link has expired."),
                        tone: .warning
                    )
                }
                return true
            case .companion(let companionUri):
                pendingCompanionNotice = companionUri
                onCompanionPairingReceived?(companionUri)
                return true
            }
        } catch {
            showToast(
                L10n.shared.trFmt(
                    .hostsPairingInvalidToast,
                    fallback: "Invalid pairing link: {error}",
                    args: [("error", error.localizedDescription)]
                ),
                tone: .error
            )
            return false
        }
    }

    /// Clears any unconsumed pairing link drafts from RAM whenever the local Vault locks.
    public func clearPendingPairingsOnLock() {
        pendingHostPairing = nil
        pendingCompanionNotice = nil
    }

    // MARK: - .vxdbackup Apply (Merge / Replace)

    public func applyBackupImport(_ bundle: BackupImportBundle, mode: BackupImportModeChoice) throws -> Int {
        guard !vault.isLocked else { throw VaultError.vaultLocked }

        if mode == .replace {
            let existingIds = hosts.map(\.id)
            for id in existingIds {
                try? vault.deleteSecrets(forHostId: id)
            }
            hosts.removeAll()
            reachabilityByHostId.removeAll()
        }

        var importedCount = 0
        for entry in bundle.hosts {
            if bundle.includesHostSecrets && !entry.secrets.isEmpty {
                try vault.saveSecrets(entry.secrets, forHostId: entry.metadata.id)
            }
            if let idx = hosts.firstIndex(where: { $0.id == entry.metadata.id }) {
                hosts[idx] = entry.metadata
            } else {
                hosts.append(entry.metadata)
            }
            importedCount += 1
        }

        if !bundle.keyDeck.isEmpty {
            if mode == .replace {
                customKeyDeck = bundle.keyDeck
            } else {
                var byId = Dictionary(uniqueKeysWithValues: customKeyDeck.map { ($0.id, $0) })
                for item in bundle.keyDeck {
                    byId[item.id] = item
                }
                customKeyDeck = Array(byId.values.prefix(32))
            }
        }

        if let lang = bundle.uiLanguage, !lang.isEmpty {
            uiLanguageBcp47 = lang
            onLanguageChanged?(lang)
            L10n.shared.setLocale(lang)
        }

        try persistCatalog()
        showToast(
            L10n.shared.trPlural(
                .hostsBackupImportedCount,
                count: UInt64(max(0, importedCount)),
                fallbackSingular: "Imported {count} PC from backup.",
                fallbackPlural: "Imported {count} PCs from backup."
            ),
            tone: .success
        )
        return importedCount
    }

    public func showToast(_ text: String, tone: ToastMessage.Tone = .info) {
        toast = ToastMessage(text: text, tone: tone)
    }

    public func dismissToast() {
        toast = nil
    }
}
