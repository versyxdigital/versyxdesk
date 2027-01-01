import Combine
import Foundation

public enum CompanionConnectionState: Equatable, Sendable {
    case disconnected
    case connecting
    case connected(desktopName: String, desktopVersion: String)
    case vaultLocked(reason: String)
    case failed(message: String)

    public var isConnected: Bool {
        if case .connected = self { return true }
        return false
    }

    public var isVaultLocked: Bool {
        if case .vaultLocked = self { return true }
        return false
    }
}

/// Manages paired VersyxDesk Desktop Mobile Companion Bridges, Keychain-backed `VXDC-...`
/// device secrets (never exported in `.vxdbackup`), live TLS 1.3 + mutual-HMAC WebSocket state,
/// fail-closed `423`/`4423` Desktop Vault Lock RAM wiping, per-host threads, Playbooks,
/// multi-agent Co-Pilot orchestration, Ghost Action Previews, and redacted notification hooks.
@MainActor
public final class CompanionStore: ObservableObject {
    @Published public private(set) var companions: [SavedCompanionMetadata] = []
    @Published public var selectedCompanionId: String?
    @Published public private(set) var connectionState: CompanionConnectionState = .disconnected
    @Published public private(set) var summary: CompanionSummaryDTO?
    @Published public private(set) var threads: [CompanionThreadSummaryDTO] = []
    @Published public private(set) var activeThread: CompanionThreadDetailDTO?
    @Published public private(set) var playbooks: [CompanionPlaybookDTO] = []
    @Published public private(set) var recentCompletedRuns: [CompanionAgentRunDTO] = []
    @Published public private(set) var coopBySession: [String: CompanionCoopSnapshotDTO] = [:]
    @Published public private(set) var snapshotsBySession: [String: CompanionSnapshotModel] = [:]
    @Published public private(set) var isLoading: Bool = false
    @Published public var errorMessage: String?
    @Published public var pendingPairingDraft: ParsedCompanionPairing?

    /// Notification callbacks invoked strictly on newly observed approval items / watcher alerts.
    public var onNewPendingApproval: ((CompanionApprovalDTO) -> Void)?
    public var onNewWatcherAlert: ((CompanionWatcherAlertDTO) -> Void)?
    public var onCompanionsChanged: (([SavedCompanionMetadata]) -> Void)?

    private let coreBridge: VersyxCoreBridgeProtocol
    private let vault: VaultCoordinator
    private var activeClient: CompanionClientDriverProtocol?
    private var wsObserver: CompanionWsBridgeObserver?
    private var seenApprovalIds: Set<String> = []
    private var seenAlertIds: Set<String> = []
    private let decoder: JSONDecoder = {
        let dec = JSONDecoder()
        return dec
    }()

    public init(
        coreBridge: VersyxCoreBridgeProtocol,
        vault: VaultCoordinator,
        initialCompanions: [SavedCompanionMetadata] = []
    ) {
        self.coreBridge = coreBridge
        self.vault = vault
        self.companions = initialCompanions
        self.selectedCompanionId = initialCompanions.first?.id
    }

    public var selectedCompanion: SavedCompanionMetadata? {
        guard let id = selectedCompanionId else { return companions.first }
        return companions.first(where: { $0.id == id }) ?? companions.first
    }

    public var pendingApprovals: [CompanionApprovalDTO] {
        summary?.pendingApprovals ?? []
    }

    public var pendingApprovalCount: Int {
        pendingApprovals.count
    }

    public var activeRuns: [CompanionAgentRunDTO] {
        summary?.activeRuns ?? []
    }

    public var recentAlerts: [CompanionWatcherAlertDTO] {
        summary?.recentAlerts ?? []
    }

    /// Prefers the host of a currently open remote desktop session so newly created threads
    /// can dispatch AI runs immediately without a host/session mismatch.
    public var preferredThreadHostId: String? {
        summary?.sessions.first?.hostId ?? summary?.hosts.first?.id
    }

    public func sessionId(forHostId hostId: String) -> String? {
        summary?.sessions.first(where: { $0.hostId == hostId })?.sessionId
    }

    public func hostName(forHostId hostId: String) -> String? {
        summary?.sessions.first(where: { $0.hostId == hostId })?.hostName
            ?? summary?.hosts.first(where: { $0.id == hostId })?.name
    }

    public func syncCompanionsFromCatalog(_ list: [SavedCompanionMetadata]) {
        self.companions = list
        if selectedCompanionId == nil || !list.contains(where: { $0.id == selectedCompanionId }) {
            selectedCompanionId = list.first?.id
        }
    }

    // MARK: - Pairing & Keychain Lifecycle

    public func receivePairingDraft(_ draft: ParsedCompanionPairing) {
        pendingPairingDraft = draft
    }

    @discardableResult
    public func savePairedCompanion(
        from pairing: ParsedCompanionPairing,
        customName: String? = nil,
        sshTunnel: SshTunnelMetadata? = nil,
        sshPassword: String? = nil,
        sshPrivateKeyPem: String? = nil,
        sshKeyPassphrase: String? = nil
    ) throws -> SavedCompanionMetadata {
        let normalizedFp = try coreBridge.normalizeCertFingerprint(pairing.fingerprintSha256)
        let trimmedToken = pairing.token.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmedToken.isEmpty else {
            throw CoreBridgeError.invalidArgument("Companion device token cannot be empty.")
        }
        let host = pairing.host.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !host.isEmpty else {
            throw CoreBridgeError.invalidArgument("Companion Bridge host cannot be empty.")
        }
        let chosenName = (customName?.trimmingCharacters(in: .whitespacesAndNewlines)).flatMap { $0.isEmpty ? nil : $0 }
            ?? pairing.name?.trimmingCharacters(in: .whitespacesAndNewlines)
            ?? host

        let isLoopback = host == "127.0.0.1"
            || host == "::1"
            || host.caseInsensitiveCompare("localhost") == .orderedSame
        let effectiveSsh: SshTunnelMetadata?
        if let provided = sshTunnel, provided.enabled {
            let trimmedJump = provided.jumpHost.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !trimmedJump.isEmpty else {
                throw CoreBridgeError.invalidArgument(
                    "Enter an SSH jump host address, or switch Mobile Companion to LAN & Tailscale on your PC and scan a new QR code."
                )
            }
            var sanitizedSsh = provided
            sanitizedSsh.jumpHost = trimmedJump
            effectiveSsh = sanitizedSsh
        } else if pairing.tunnelSsh || isLoopback {
            throw CoreBridgeError.invalidArgument(
                "Your PC is currently set to Loopback (127.0.0.1). Select LAN & Tailscale in VersyxDesk on your PC and scan a new QR code, or enter an SSH jump host."
            )
        } else {
            effectiveSsh = nil
        }

        // Reuse existing metadata entry when re-pairing the same desktop certificate (for example
        // after switching from Loopback 127.0.0.1 to LAN/Tailscale) or matching endpoint.
        let existing = companions.first {
            $0.pinnedCertSha256.caseInsensitiveCompare(normalizedFp) == .orderedSame
        } ?? companions.first {
            $0.host.caseInsensitiveCompare(host) == .orderedSame && $0.port == pairing.port
        }
        let meta = SavedCompanionMetadata(
            id: existing?.id ?? UUID().uuidString.lowercased(),
            name: chosenName,
            host: host,
            port: pairing.port,
            pinnedCertSha256: normalizedFp,
            deviceLabel: pairing.device,
            sshTunnel: effectiveSsh,
            createdAt: existing?.createdAt ?? ISO8601DateFormatter().string(from: Date())
        )
        let secrets = SavedCompanionSecrets(
            deviceToken: trimmedToken,
            sshPassword: sshPassword,
            sshPrivateKeyPem: sshPrivateKeyPem,
            sshKeyPassphrase: sshKeyPassphrase
        )
        try vault.saveCompanionSecrets(secrets, forCompanionId: meta.id)

        if let idx = companions.firstIndex(where: { $0.id == meta.id }) {
            companions[idx] = meta
        } else {
            companions.append(meta)
        }
        selectedCompanionId = meta.id
        pendingPairingDraft = nil
        onCompanionsChanged?(companions)
        return meta
    }

    public func deleteCompanion(id: String) async {
        if selectedCompanionId == id {
            await disconnect(logoutRemote: true)
        }
        companions.removeAll { $0.id == id }
        try? vault.deleteCompanionSecrets(forCompanionId: id)
        if selectedCompanionId == id {
            selectedCompanionId = companions.first?.id
        }
        onCompanionsChanged?(companions)
    }

    // MARK: - Connection & Fail-Closed Vault Lock Handling

    public func connect(companionId: String? = nil) async {
        guard !vault.isLocked else {
            connectionState = .failed(message: "Unlock VersyxDesk Security Vault first.")
            return
        }
        let targetId = companionId ?? selectedCompanionId ?? companions.first?.id
        guard let targetId, let meta = companions.first(where: { $0.id == targetId }) else {
            connectionState = .disconnected
            return
        }
        selectedCompanionId = targetId
        await disconnect(logoutRemote: false)

        connectionState = .connecting
        errorMessage = nil
        isLoading = true
        defer { isLoading = false }

        do {
            let isLoopback = meta.host == "127.0.0.1"
                || meta.host == "::1"
                || meta.host.caseInsensitiveCompare("localhost") == .orderedSame
            let sshJump = meta.sshTunnel?.jumpHost.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            if (meta.sshTunnel?.enabled == true || isLoopback) && sshJump.isEmpty {
                connectionState = .failed(
                    message: "This desktop was paired in Loopback (127.0.0.1) mode without an SSH jump host. On your PC, open VersyxDesk → Security Vault → Mobile Companion, select LAN & Tailscale, and scan a new QR code."
                )
                return
            }

            guard let secrets = try vault.loadCompanionSecrets(forCompanionId: meta.id), !secrets.deviceToken.isEmpty else {
                connectionState = .failed(message: "Missing saved credentials for this desktop. Please pair it again.")
                return
            }
            let spec = CompanionConnectionSpec(
                companion: meta,
                secrets: secrets,
                deviceName: meta.deviceLabel ?? "VersyxDesk iOS"
            )
            let client = try await coreBridge.connectCompanion(spec: spec)
            let sessionMeta = client.meta()
            self.activeClient = client

            let observer = CompanionWsBridgeObserver(store: self)
            self.wsObserver = observer
            try await client.startEventsStream(observer: observer)

            self.connectionState = .connected(
                desktopName: sessionMeta.desktopName,
                desktopVersion: sessionMeta.desktopVersion
            )
            await refreshAll()
        } catch let err as CoreBridgeError {
            handleBridgeError(err)
        } catch {
            connectionState = .failed(message: error.localizedDescription)
            errorMessage = error.localizedDescription
        }
    }

    public func disconnect(logoutRemote: Bool = false) async {
        let client = activeClient
        activeClient = nil
        wsObserver = nil
        client?.stopEventsStream()
        if logoutRemote, let client {
            try? await client.logout()
        }
        wipeCachedDesktopData()
        if !connectionState.isVaultLocked {
            connectionState = .disconnected
        }
    }

    /// Fail-closed immediate wipe when the remote Desktop Security Vault locks (`HTTP 423` / `WS 4423`)
    /// OR when the local iOS Biometric Vault locks.
    public func handleDesktopVaultLocked(reason: String) {
        let client = activeClient
        activeClient = nil
        wsObserver = nil
        client?.stopEventsStream()
        wipeCachedDesktopData()
        let msg = reason.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            ? "Desktop Security Vault locked"
            : reason
        connectionState = .vaultLocked(reason: msg)
    }

    public func handleLocalVaultLocked() {
        let client = activeClient
        activeClient = nil
        wsObserver = nil
        client?.stopEventsStream()
        pendingPairingDraft = nil
        wipeCachedDesktopData()
        connectionState = .disconnected
    }

    public func wipeCachedDesktopData() {
        summary = nil
        threads = []
        activeThread = nil
        playbooks = []
        recentCompletedRuns = []
        coopBySession.removeAll(keepingCapacity: false)
        snapshotsBySession.removeAll(keepingCapacity: false)
        seenApprovalIds.removeAll(keepingCapacity: false)
        seenAlertIds.removeAll(keepingCapacity: false)
    }

    // MARK: - Refresh, Threads, Playbooks, Approvals, Board & Snapshots

    public func refreshAll() async {
        guard let client = activeClient else { return }
        isLoading = true
        defer { isLoading = false }
        do {
            let summaryJson = try await client.summaryJson()
            if let data = summaryJson.data(using: .utf8) {
                let decoded = try decoder.decode(CompanionSummaryDTO.self, from: data)
                applySummary(decoded, emitNotifications: false)
            }
            let threadsJson = try await client.listThreadsJson(hostId: nil, includeArchived: false)
            if let data = threadsJson.data(using: .utf8) {
                self.threads = (try? decoder.decode([CompanionThreadSummaryDTO].self, from: data)) ?? []
            }
            let playbooksJson = try await client.listPlaybooksJson(hostId: nil)
            if let data = playbooksJson.data(using: .utf8) {
                self.playbooks = (try? decoder.decode([CompanionPlaybookDTO].self, from: data)) ?? []
            }
            if let runsJson = try? await client.listRunsJson(sessionId: nil, includeHistory: true),
               let data = runsJson.data(using: .utf8) {
                struct RunsResponse: Decodable {
                    var history: [CompanionAgentRunDTO]?
                }
                if let decoded = try? decoder.decode(RunsResponse.self, from: data),
                   let history = decoded.history {
                    self.recentCompletedRuns = Array(history.filter { !$0.isLive }.prefix(10))
                }
            }
        } catch let err as CoreBridgeError {
            handleBridgeError(err)
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    public func loadThread(threadId: String) async {
        guard let client = activeClient else { return }
        do {
            let json = try await client.getThreadJson(threadId: threadId)
            if let data = json.data(using: .utf8) {
                activeThread = try decoder.decode(CompanionThreadDetailDTO.self, from: data)
            }
        } catch let err as CoreBridgeError {
            handleBridgeError(err)
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    public func createThread(hostId: String, title: String? = nil) async -> CompanionThreadDetailDTO? {
        guard let client = activeClient else { return nil }
        do {
            let json = try await client.createThreadJson(hostId: hostId, title: title)
            if let data = json.data(using: .utf8) {
                let detail = try decoder.decode(CompanionThreadDetailDTO.self, from: data)
                activeThread = detail
                await refreshThreadsOnly()
                return detail
            }
        } catch let err as CoreBridgeError {
            handleBridgeError(err)
        } catch {
            errorMessage = error.localizedDescription
        }
        return nil
    }

    public func branchThread(threadId: String, messageId: String, title: String? = nil) async -> CompanionThreadDetailDTO? {
        guard let client = activeClient else { return nil }
        do {
            let json = try await client.branchThreadJson(threadId: threadId, messageId: messageId, title: title)
            if let data = json.data(using: .utf8) {
                let detail = try decoder.decode(CompanionThreadDetailDTO.self, from: data)
                activeThread = detail
                await refreshThreadsOnly()
                return detail
            }
        } catch let err as CoreBridgeError {
            handleBridgeError(err)
        } catch {
            errorMessage = error.localizedDescription
        }
        return nil
    }

    public func sendThreadMessage(
        threadId: String,
        goal: String,
        sessionId: String? = nil,
        replyToMessageId: String? = nil,
        targetAgentLabel: String? = nil,
        autonomyMode: String? = nil
    ) async -> Bool {
        guard let client = activeClient else {
            errorMessage = L10n.shared.tr(.companionErrNotConnected, fallback: "Not connected to your VersyxDesk desktop.")
            return false
        }
        let trimmed = goal.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return false }
        errorMessage = nil
        var body: [String: Any] = ["goal": trimmed]
        if let sessionId, !sessionId.isEmpty { body["sessionId"] = sessionId }
        if let replyToMessageId, !replyToMessageId.isEmpty { body["replyToMessageId"] = replyToMessageId }
        if let targetAgentLabel, !targetAgentLabel.isEmpty { body["targetAgentLabel"] = targetAgentLabel }
        if let autonomyMode, !autonomyMode.isEmpty { body["autonomyMode"] = autonomyMode }
        do {
            let reqData = try JSONSerialization.data(withJSONObject: body)
            guard let reqJson = String(data: reqData, encoding: .utf8) else { return false }
            let runJson = try await client.sendThreadMessageJson(threadId: threadId, requestJson: reqJson)
            if let data = runJson.data(using: .utf8),
               let run = try? decoder.decode(CompanionAgentRunDTO.self, from: data) {
                recordRunUpdate(run)
            }
            await loadThread(threadId: threadId)
            await refreshThreadsOnly()
            return true
        } catch let err as CoreBridgeError {
            handleBridgeError(err)
            return false
        } catch {
            errorMessage = error.localizedDescription
            return false
        }
    }

    /// Runs a Playbook with parameterized values. Secret params are NEVER logged or persisted in
    /// `CompanionStore`, and the local copy is wiped immediately in a `defer` block.
    @discardableResult
    public func runPlaybook(
        playbookId: String,
        sessionId: String? = nil,
        threadId: String? = nil,
        params: [String: String]
    ) async -> CompanionPlaybookRunResult? {
        guard let client = activeClient else {
            errorMessage = L10n.shared.tr(.companionErrNotConnected, fallback: "Not connected to your VersyxDesk desktop.")
            return nil
        }
        errorMessage = nil
        var transientParams = params
        defer {
            for key in Array(transientParams.keys) {
                transientParams[key] = ""
            }
            transientParams.removeAll(keepingCapacity: false)
        }
        var payload: [String: Any] = ["params": transientParams]
        if let sessionId, !sessionId.isEmpty { payload["sessionId"] = sessionId }
        if let threadId, !threadId.isEmpty { payload["threadId"] = threadId }
        do {
            let data = try JSONSerialization.data(withJSONObject: payload)
            guard let json = String(data: data, encoding: .utf8) else { return nil }
            let respJson = try await client.runPlaybookJson(playbookId: playbookId, requestJson: json)
            let result: CompanionPlaybookRunResult
            if let respData = respJson.data(using: .utf8),
               let decoded = try? decoder.decode(CompanionPlaybookRunResult.self, from: respData) {
                result = decoded
            } else {
                result = CompanionPlaybookRunResult(ok: true)
            }
            if let run = result.run {
                recordRunUpdate(run)
            }
            if let tid = result.resolvedThreadId {
                await loadThread(threadId: tid)
                await refreshThreadsOnly()
            }
            return result
        } catch let err as CoreBridgeError {
            handleBridgeError(err)
            return nil
        } catch {
            errorMessage = error.localizedDescription
            return nil
        }
    }

    public func loadSnapshot(sessionId: String, maxWidth: UInt32 = 1280) async -> CompanionSnapshotModel? {
        guard let client = activeClient else { return nil }
        do {
            let snap = try await client.getSnapshot(sessionId: sessionId, maxWidth: maxWidth, format: "jpeg", withGrid: false)
            snapshotsBySession[sessionId] = snap
            return snap
        } catch let err as CoreBridgeError {
            handleBridgeError(err)
            return nil
        } catch {
            errorMessage = error.localizedDescription
            return nil
        }
    }

    public func resolveApproval(_ approval: CompanionApprovalDTO, approved: Bool) async {
        guard let client = activeClient else { return }
        do {
            try await client.resolveApproval(
                kind: approval.kind,
                sessionId: approval.sessionId,
                itemId: approval.itemId,
                approved: approved
            )
            if var current = summary {
                current.pendingApprovals.removeAll { $0.id == approval.id }
                summary = current
            }
        } catch let err as CoreBridgeError {
            handleBridgeError(err)
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    public func takeOverSession(sessionId: String) async {
        guard let client = activeClient else { return }
        do {
            _ = try await client.takeOverSessionJson(sessionId: sessionId)
            await refreshAll()
        } catch let err as CoreBridgeError {
            handleBridgeError(err)
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    public func stopRuns(sessionId: String? = nil, runId: String? = nil, all: Bool = false) async {
        guard let client = activeClient else { return }
        do {
            _ = try await client.stopRunsJson(sessionId: sessionId, runId: runId, all: all)
            await refreshAll()
        } catch let err as CoreBridgeError {
            handleBridgeError(err)
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    public func loadCoop(sessionId: String) async {
        guard let client = activeClient else { return }
        do {
            let json = try await client.getCoopJson(sessionId: sessionId)
            if let data = json.data(using: .utf8) {
                let snap = try decoder.decode(CompanionCoopSnapshotDTO.self, from: data)
                coopBySession[sessionId] = snap
            }
        } catch let err as CoreBridgeError {
            handleBridgeError(err)
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    public func postCoopNote(sessionId: String, text: String, author: String? = nil) async -> Bool {
        guard let client = activeClient else { return false }
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return false }
        do {
            _ = try await client.postCoopNoteJson(sessionId: sessionId, text: trimmed, author: author)
            await loadCoop(sessionId: sessionId)
            return true
        } catch let err as CoreBridgeError {
            handleBridgeError(err)
            return false
        } catch {
            errorMessage = error.localizedDescription
            return false
        }
    }

    // MARK: - Live WebSocket Event Dispatch

    public func handleWebSocketEvent(eventType: String, payloadJson: String) {
        guard let data = payloadJson.data(using: .utf8) else { return }
        switch eventType {
        case "companion_hello":
            struct HelloPayload: Decodable {
                var sessions: [CompanionSessionDTO]?
                var activeRuns: [CompanionAgentRunDTO]?
                var pendingApprovals: [CompanionApprovalDTO]?
                var recentAlerts: [CompanionWatcherAlertDTO]?
            }
            if let hello = try? decoder.decode(HelloPayload.self, from: data) {
                var current = summary ?? CompanionSummaryDTO(desktopVersion: "", desktopName: selectedCompanion?.name ?? "", vaultLocked: false)
                if let s = hello.sessions { current.sessions = s }
                if let r = hello.activeRuns { current.activeRuns = r }
                if let a = hello.pendingApprovals { current.pendingApprovals = a }
                if let al = hello.recentAlerts { current.recentAlerts = al }
                applySummary(current, emitNotifications: false)
            }
        case "session_list_changed":
            struct Payload: Decodable { var sessions: [CompanionSessionDTO] }
            if let p = try? decoder.decode(Payload.self, from: data), var current = summary {
                current.sessions = p.sessions
                summary = current
            }
        case "session_update":
            struct Payload: Decodable { var sessionId: String; var session: CompanionSessionDTO }
            if let p = try? decoder.decode(Payload.self, from: data), var current = summary {
                if let idx = current.sessions.firstIndex(where: { $0.sessionId == p.sessionId }) {
                    current.sessions[idx] = p.session
                } else {
                    current.sessions.append(p.session)
                }
                summary = current
            }
        case "approval_queue_update":
            struct Payload: Decodable { var approvals: [CompanionApprovalDTO] }
            if let p = try? decoder.decode(Payload.self, from: data) {
                var current = summary ?? CompanionSummaryDTO(desktopVersion: "", desktopName: selectedCompanion?.name ?? "", vaultLocked: false)
                let newlyAdded = p.approvals.filter { seenApprovalIds.insert($0.id).inserted }
                current.pendingApprovals = p.approvals
                summary = current
                for approval in newlyAdded {
                    onNewPendingApproval?(approval)
                }
            }
        case "agent_run_update":
            struct Payload: Decodable { var sessionId: String; var run: CompanionAgentRunDTO }
            if let p = try? decoder.decode(Payload.self, from: data) {
                recordRunUpdate(p.run)
                if !p.run.isLive, let tid = p.run.threadId, activeThread?.id == tid {
                    Task { @MainActor [weak self] in
                        await self?.loadThread(threadId: tid)
                    }
                }
            }
        case "agent_step_update":
            struct Payload: Decodable { var sessionId: String; var runId: String; var step: CompanionAgentStepDTO }
            if let p = try? decoder.decode(Payload.self, from: data), var current = summary {
                if let idx = current.activeRuns.firstIndex(where: { $0.runId == p.runId }) {
                    var steps = current.activeRuns[idx].steps ?? []
                    if let sIdx = steps.firstIndex(where: { $0.id == p.step.id }) {
                        steps[sIdx] = p.step
                    } else {
                        steps.append(p.step)
                    }
                    current.activeRuns[idx].steps = steps
                    summary = current
                }
            }
        case "thread_updated":
            struct Payload: Decodable {
                var thread: CompanionThreadSummaryDTO
                var latestMessage: CompanionMessageDTO?
            }
            if let p = try? decoder.decode(Payload.self, from: data) {
                if let idx = threads.firstIndex(where: { $0.id == p.thread.id }) {
                    threads.remove(at: idx)
                }
                threads.insert(p.thread, at: 0)
                if var active = activeThread, active.id == p.thread.id {
                    active.title = p.thread.title
                    if let msg = p.latestMessage {
                        if let mIdx = active.messages.firstIndex(where: { $0.id == msg.id }) {
                            active.messages[mIdx] = msg
                        } else {
                            active.messages.append(msg)
                        }
                    }
                    activeThread = active
                }
            }
        case "thread_deleted":
            struct Payload: Decodable { var threadId: String }
            if let p = try? decoder.decode(Payload.self, from: data) {
                threads.removeAll { $0.id == p.threadId }
                if activeThread?.id == p.threadId {
                    activeThread = nil
                }
            }
        case "agent_lease_update":
            struct Payload: Decodable { var sessionId: String; var lease: CompanionLeaseSnapshotDTO }
            if let p = try? decoder.decode(Payload.self, from: data) {
                var snap = coopBySession[p.sessionId] ?? CompanionCoopSnapshotDTO()
                snap.lease = p.lease
                coopBySession[p.sessionId] = snap
            }
        case "coop_board_update":
            struct Payload: Decodable { var sessionId: String; var board: CompanionCoopBoardDTO }
            if let p = try? decoder.decode(Payload.self, from: data) {
                var snap = coopBySession[p.sessionId] ?? CompanionCoopSnapshotDTO()
                snap.board = p.board
                coopBySession[p.sessionId] = snap
            }
        case "region_watcher_triggered":
            struct Payload: Decodable { var sessionId: String; var alert: CompanionWatcherAlertDTO }
            if let p = try? decoder.decode(Payload.self, from: data) {
                var current = summary ?? CompanionSummaryDTO(desktopVersion: "", desktopName: selectedCompanion?.name ?? "", vaultLocked: false)
                var list = current.recentAlerts ?? []
                list.insert(p.alert, at: 0)
                current.recentAlerts = Array(list.prefix(40))
                summary = current
                if seenAlertIds.insert(p.alert.id).inserted {
                    onNewWatcherAlert?(p.alert)
                }
            }
        case "bridge_disconnect":
            struct Payload: Decodable { var reason: String }
            if let p = try? decoder.decode(Payload.self, from: data), p.reason == "vault_locked" {
                handleDesktopVaultLocked(reason: "Desktop Security Vault locked")
            }
        default:
            break
        }
    }

    public func handleWebSocketDisconnected(closeCode: UInt16?, reason: String) {
        if closeCode == 4423 {
            handleDesktopVaultLocked(reason: reason)
            return
        }
        guard !connectionState.isVaultLocked else { return }
        let client = activeClient
        activeClient = nil
        wsObserver = nil
        client?.stopEventsStream()
        wipeCachedDesktopData()
        if reason.isEmpty {
            connectionState = .disconnected
        } else {
            connectionState = .failed(message: reason)
        }
    }

    // MARK: - Helpers

    private func recordRunUpdate(_ run: CompanionAgentRunDTO) {
        var current = summary ?? CompanionSummaryDTO(desktopVersion: "", desktopName: selectedCompanion?.name ?? "", vaultLocked: false)
        if let idx = current.activeRuns.firstIndex(where: { $0.runId == run.runId }) {
            if run.isLive {
                current.activeRuns[idx] = run
            } else {
                current.activeRuns.remove(at: idx)
            }
        } else if run.isLive {
            current.activeRuns.append(run)
        }
        summary = current

        if !run.isLive {
            recentCompletedRuns.removeAll { $0.runId == run.runId }
            recentCompletedRuns.insert(run, at: 0)
            if recentCompletedRuns.count > 10 {
                recentCompletedRuns = Array(recentCompletedRuns.prefix(10))
            }
        }
    }

    private func applySummary(_ next: CompanionSummaryDTO, emitNotifications: Bool) {
        if next.vaultLocked {
            handleDesktopVaultLocked(reason: "Desktop Security Vault locked")
            return
        }
        for approval in next.pendingApprovals {
            let isNew = seenApprovalIds.insert(approval.id).inserted
            if emitNotifications && isNew {
                onNewPendingApproval?(approval)
            }
        }
        for alert in next.recentAlerts ?? [] {
            let isNew = seenAlertIds.insert(alert.id).inserted
            if emitNotifications && isNew {
                onNewWatcherAlert?(alert)
            }
        }
        summary = next
    }

    private func refreshThreadsOnly() async {
        guard let client = activeClient else { return }
        if let json = try? await client.listThreadsJson(hostId: nil, includeArchived: false),
           let data = json.data(using: .utf8),
           let decoded = try? decoder.decode([CompanionThreadSummaryDTO].self, from: data) {
            self.threads = decoded
        }
    }

    private func handleBridgeError(_ err: CoreBridgeError) {
        if case .vaultLocked(let reason) = err {
            handleDesktopVaultLocked(reason: reason)
            return
        }
        if case .authFailed(let detail) = err {
            let client = activeClient
            activeClient = nil
            wsObserver = nil
            client?.stopEventsStream()
            wipeCachedDesktopData()
            let msg = detail.isEmpty ? err.localizedDescription : detail
            errorMessage = msg
            connectionState = .failed(message: msg)
            return
        }
        errorMessage = err.localizedDescription
        if !connectionState.isConnected {
            connectionState = .failed(message: err.localizedDescription)
        }
    }
}

private final class CompanionWsBridgeObserver: CompanionObserverProtocol, @unchecked Sendable {
    private weak var store: CompanionStore?

    init(store: CompanionStore) {
        self.store = store
    }

    func onEventJson(eventType: String, payloadJson: String) {
        Task { @MainActor [weak store] in
            store?.handleWebSocketEvent(eventType: eventType, payloadJson: payloadJson)
        }
    }

    func onVaultLocked(reason: String) {
        Task { @MainActor [weak store] in
            store?.handleDesktopVaultLocked(reason: reason)
        }
    }

    func onDisconnected(closeCode: UInt16?, reason: String) {
        Task { @MainActor [weak store] in
            store?.handleWebSocketDisconnected(closeCode: closeCode, reason: reason)
        }
    }
}
