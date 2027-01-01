import Foundation

public enum CompanionApprovalKindModel: String, Codable, Equatable, Sendable {
    case agentStep = "agent_step"
    case mcpCall = "mcp_call"
}

public struct CompanionConnectionSpec: Equatable, Sendable, CustomStringConvertible, CustomDebugStringConvertible {
    public var companion: SavedCompanionMetadata
    public var secrets: SavedCompanionSecrets
    public var deviceName: String

    public init(companion: SavedCompanionMetadata, secrets: SavedCompanionSecrets, deviceName: String = "VersyxDesk iOS") {
        self.companion = companion
        self.secrets = secrets
        self.deviceName = deviceName
    }

    public var description: String { debugDescription }
    public var debugDescription: String {
        "CompanionConnectionSpec(companion: \(companion.name) [\(companion.endpointDisplay)], secrets: \(secrets.debugDescription))"
    }
}

public struct CompanionSessionMetaModel: Equatable, Sendable {
    public var deviceId: String
    public var deviceLabel: String
    public var desktopVersion: String
    public var desktopName: String
    public var expiresInSecs: UInt64
    public var certSha256Hex: String

    public init(
        deviceId: String,
        deviceLabel: String,
        desktopVersion: String,
        desktopName: String,
        expiresInSecs: UInt64,
        certSha256Hex: String
    ) {
        self.deviceId = deviceId
        self.deviceLabel = deviceLabel
        self.desktopVersion = desktopVersion
        self.desktopName = desktopName
        self.expiresInSecs = expiresInSecs
        self.certSha256Hex = certSha256Hex
    }
}

public struct CompanionSnapshotModel: Equatable, Sendable {
    public var bytes: Data
    public var contentType: String
    public var desktopWidth: UInt32
    public var desktopHeight: UInt32
    public var frameSeq: UInt64
    public var inputEpoch: UInt64

    public init(
        bytes: Data,
        contentType: String,
        desktopWidth: UInt32,
        desktopHeight: UInt32,
        frameSeq: UInt64,
        inputEpoch: UInt64
    ) {
        self.bytes = bytes
        self.contentType = contentType
        self.desktopWidth = desktopWidth
        self.desktopHeight = desktopHeight
        self.frameSeq = frameSeq
        self.inputEpoch = inputEpoch
    }
}

// MARK: - Canonical JSON Wire DTOs (100% aligned with `crates/versyxdesk-core/src/companion/proto.rs` & `types.rs`)

public struct CompanionHostDTO: Identifiable, Codable, Equatable, Sendable {
    public var id: String
    public var name: String
    public var `protocol`: String
    public var tags: [String]?
    public var activeSessionIds: [String]?
    public var connected: Bool

    public init(
        id: String,
        name: String,
        protocol: String = "native",
        tags: [String]? = nil,
        activeSessionIds: [String]? = nil,
        connected: Bool = false
    ) {
        self.id = id
        self.name = name
        self.`protocol` = `protocol`
        self.tags = tags
        self.activeSessionIds = activeSessionIds
        self.connected = connected
    }
}

public struct CompanionLeaseHolderDTO: Codable, Equatable, Sendable {
    public var holderId: String?
    public var agentLabel: String?
    public var agentColor: String?
    public var actionSummary: String?
    public var acquiredAtMs: Int64?

    public init(
        holderId: String? = nil,
        agentLabel: String? = nil,
        agentColor: String? = nil,
        actionSummary: String? = nil,
        acquiredAtMs: Int64? = nil
    ) {
        self.holderId = holderId
        self.agentLabel = agentLabel
        self.agentColor = agentColor
        self.actionSummary = actionSummary
        self.acquiredAtMs = acquiredAtMs
    }
}

public struct CompanionLeaseSnapshotDTO: Codable, Equatable, Sendable {
    public var inputEpoch: UInt64?
    public var active: CompanionLeaseHolderDTO?
    public var waiters: [CompanionLeaseHolderDTO]?

    public init(
        inputEpoch: UInt64? = nil,
        active: CompanionLeaseHolderDTO? = nil,
        waiters: [CompanionLeaseHolderDTO]? = nil
    ) {
        self.inputEpoch = inputEpoch
        self.active = active
        self.waiters = waiters
    }
}

public struct CompanionSessionDTO: Identifiable, Codable, Equatable, Sendable {
    public var id: String { sessionId }
    public var sessionId: String
    public var hostId: String
    public var hostName: String
    public var `protocol`: String
    public var connected: Bool
    public var width: UInt32
    public var height: UInt32
    public var controlMode: String?
    public var mcpApprovalMode: String?
    public var activeTransport: String?
    public var activeAgentRunCount: Int
    public var pendingApprovalCount: Int
    public var activeLeaseHolder: CompanionLeaseHolderDTO?
    public var watcherCount: Int?

    public init(
        sessionId: String,
        hostId: String,
        hostName: String,
        protocol: String = "native",
        connected: Bool = true,
        width: UInt32 = 1920,
        height: UInt32 = 1080,
        controlMode: String? = nil,
        mcpApprovalMode: String? = nil,
        activeTransport: String? = nil,
        activeAgentRunCount: Int = 0,
        pendingApprovalCount: Int = 0,
        activeLeaseHolder: CompanionLeaseHolderDTO? = nil,
        watcherCount: Int? = 0
    ) {
        self.sessionId = sessionId
        self.hostId = hostId
        self.hostName = hostName
        self.`protocol` = `protocol`
        self.connected = connected
        self.width = width
        self.height = height
        self.controlMode = controlMode
        self.mcpApprovalMode = mcpApprovalMode
        self.activeTransport = activeTransport
        self.activeAgentRunCount = activeAgentRunCount
        self.pendingApprovalCount = pendingApprovalCount
        self.activeLeaseHolder = activeLeaseHolder
        self.watcherCount = watcherCount
    }
}

public struct CompanionUiRectDTO: Codable, Equatable, Sendable {
    public var x: Int
    public var y: Int
    public var width: Int
    public var height: Int

    public init(x: Int, y: Int, width: Int, height: Int) {
        self.x = x
        self.y = y
        self.width = width
        self.height = height
    }
}

public struct CompanionActionPreviewMetaDTO: Codable, Equatable, Sendable {
    public var willSubmit: Bool?
    public var hasNewline: Bool?
    public var hotkeyHasUnrecognizedKey: Bool?
    public var truncatedTextChars: Int?
    public var truncatedHotkeyCount: Int?

    public init(
        willSubmit: Bool? = nil,
        hasNewline: Bool? = nil,
        hotkeyHasUnrecognizedKey: Bool? = nil,
        truncatedTextChars: Int? = nil,
        truncatedHotkeyCount: Int? = nil
    ) {
        self.willSubmit = willSubmit
        self.hasNewline = hasNewline
        self.hotkeyHasUnrecognizedKey = hotkeyHasUnrecognizedKey
        self.truncatedTextChars = truncatedTextChars
        self.truncatedHotkeyCount = truncatedHotkeyCount
    }
}

/// Decodes serialized Rust `DesktopAction` variants (`#[serde(tag = "type")]`).
public struct CompanionActionPreviewDTO: Codable, Equatable, Sendable {
    public var type: String?
    public var x: Int?
    public var y: Int?
    public var fromX: Int?
    public var fromY: Int?
    public var toX: Int?
    public var toY: Int?
    public var deltaY: Int?
    public var button: String?
    public var text: String?
    public var submit: Bool?
    public var key: String?
    public var keys: [String]?
    public var resolvedX: Int?
    public var resolvedY: Int?
    public var resolvedRect: CompanionUiRectDTO?
    public var resolvedLabel: String?

    public init(
        type: String? = nil,
        x: Int? = nil,
        y: Int? = nil,
        fromX: Int? = nil,
        fromY: Int? = nil,
        toX: Int? = nil,
        toY: Int? = nil,
        deltaY: Int? = nil,
        button: String? = nil,
        text: String? = nil,
        submit: Bool? = nil,
        key: String? = nil,
        keys: [String]? = nil,
        resolvedX: Int? = nil,
        resolvedY: Int? = nil,
        resolvedRect: CompanionUiRectDTO? = nil,
        resolvedLabel: String? = nil
    ) {
        self.type = type
        self.x = x
        self.y = y
        self.fromX = fromX
        self.fromY = fromY
        self.toX = toX
        self.toY = toY
        self.deltaY = deltaY
        self.button = button
        self.text = text
        self.submit = submit
        self.key = key
        self.keys = keys
        self.resolvedX = resolvedX
        self.resolvedY = resolvedY
        self.resolvedRect = resolvedRect
        self.resolvedLabel = resolvedLabel
    }

    public var effectivePoint: (x: Int, y: Int)? {
        if let rx = resolvedX, let ry = resolvedY { return (rx, ry) }
        if let x, let y { return (x, y) }
        if let rect = resolvedRect { return (rect.x + rect.width / 2, rect.y + rect.height / 2) }
        return nil
    }

    public var dragSegment: (fromX: Int, fromY: Int, toX: Int, toY: Int)? {
        guard let fx = fromX, let fy = fromY, let tx = toX, let ty = toY else { return nil }
        return (fx, fy, tx, ty)
    }

    public var isSpatial: Bool {
        effectivePoint != nil || dragSegment != nil || resolvedRect != nil
    }

    public var isDrag: Bool {
        dragSegment != nil
    }
}

public struct CompanionApprovalDTO: Identifiable, Codable, Equatable, Sendable {
    public var id: String { "\(kind.rawValue):\(itemId)" }
    public var kind: CompanionApprovalKindModel
    public var sessionId: String
    public var hostId: String
    public var hostName: String
    public var itemId: String
    public var runId: String?
    public var agentLabel: String?
    public var agentColor: String?
    public var label: String
    public var actionSummary: String
    public var timestamp: String
    public var desktopWidth: UInt32
    public var desktopHeight: UInt32
    public var action: CompanionActionPreviewDTO?
    public var actionMeta: CompanionActionPreviewMetaDTO?
    public var guardrailViolation: String?
    public var snapshotPath: String

    public init(
        kind: CompanionApprovalKindModel,
        sessionId: String,
        hostId: String,
        hostName: String,
        itemId: String,
        runId: String? = nil,
        agentLabel: String? = nil,
        agentColor: String? = nil,
        label: String,
        actionSummary: String,
        timestamp: String = "",
        desktopWidth: UInt32 = 1920,
        desktopHeight: UInt32 = 1080,
        action: CompanionActionPreviewDTO? = nil,
        actionMeta: CompanionActionPreviewMetaDTO? = nil,
        guardrailViolation: String? = nil,
        snapshotPath: String = ""
    ) {
        self.kind = kind
        self.sessionId = sessionId
        self.hostId = hostId
        self.hostName = hostName
        self.itemId = itemId
        self.runId = runId
        self.agentLabel = agentLabel
        self.agentColor = agentColor
        self.label = label
        self.actionSummary = actionSummary
        self.timestamp = timestamp
        self.desktopWidth = desktopWidth
        self.desktopHeight = desktopHeight
        self.action = action
        self.actionMeta = actionMeta
        self.guardrailViolation = guardrailViolation
        self.snapshotPath = snapshotPath
    }
}

public struct CompanionAgentStepDTO: Identifiable, Codable, Equatable, Sendable {
    public var id: String
    public var stepNumber: UInt32?
    public var timestamp: String?
    public var status: String?
    public var actionSummary: String?
    public var error: String?

    public init(
        id: String = UUID().uuidString,
        stepNumber: UInt32? = nil,
        timestamp: String? = nil,
        status: String? = nil,
        actionSummary: String? = nil,
        error: String? = nil
    ) {
        self.id = id
        self.stepNumber = stepNumber
        self.timestamp = timestamp
        self.status = status
        self.actionSummary = actionSummary
        self.error = error
    }
}

public struct CompanionAgentRunDTO: Identifiable, Codable, Equatable, Sendable {
    public var id: String { runId }
    public var runId: String
    public var sessionId: String
    public var goal: String?
    public var status: String
    public var agentLabel: String?
    public var agentColor: String?
    public var provider: String?
    public var model: String?
    public var maxSteps: UInt32?
    public var startedAt: String?
    public var endedAt: String?
    public var finalSummary: String?
    public var error: String?
    public var pendingApprovalStepId: String?
    public var parentRunId: String?
    public var threadId: String?
    public var steps: [CompanionAgentStepDTO]?

    public init(
        runId: String,
        sessionId: String,
        goal: String? = nil,
        status: String,
        agentLabel: String? = nil,
        agentColor: String? = nil,
        provider: String? = nil,
        model: String? = nil,
        maxSteps: UInt32? = nil,
        startedAt: String? = nil,
        endedAt: String? = nil,
        finalSummary: String? = nil,
        error: String? = nil,
        pendingApprovalStepId: String? = nil,
        parentRunId: String? = nil,
        threadId: String? = nil,
        steps: [CompanionAgentStepDTO]? = nil
    ) {
        self.runId = runId
        self.sessionId = sessionId
        self.goal = goal
        self.status = status
        self.agentLabel = agentLabel
        self.agentColor = agentColor
        self.provider = provider
        self.model = model
        self.maxSteps = maxSteps
        self.startedAt = startedAt
        self.endedAt = endedAt
        self.finalSummary = finalSummary
        self.error = error
        self.pendingApprovalStepId = pendingApprovalStepId
        self.parentRunId = parentRunId
        self.threadId = threadId
        self.steps = steps
    }

    public var isLive: Bool {
        status == "running" || status == "paused" || status == "awaiting_approval"
    }

    public var stepCount: Int {
        steps?.count ?? 0
    }
}

public struct CompanionWatcherAlertDTO: Identifiable, Codable, Equatable, Sendable {
    public var id: String { alertId ?? "\(watcherId):\(timestamp)" }
    public var alertId: String?
    public var watcherId: String
    public var watcherName: String?
    public var sessionId: String
    public var hostId: String?
    public var hostName: String?
    public var summary: String
    public var ocrSnippet: String?
    public var timestamp: String

    public init(
        alertId: String? = nil,
        watcherId: String,
        watcherName: String? = nil,
        sessionId: String,
        hostId: String? = nil,
        hostName: String? = nil,
        summary: String,
        ocrSnippet: String? = nil,
        timestamp: String
    ) {
        self.alertId = alertId
        self.watcherId = watcherId
        self.watcherName = watcherName
        self.sessionId = sessionId
        self.hostId = hostId
        self.hostName = hostName
        self.summary = summary
        self.ocrSnippet = ocrSnippet
        self.timestamp = timestamp
    }
}

public struct CompanionSummaryDTO: Codable, Equatable, Sendable {
    public var desktopVersion: String
    public var desktopName: String
    public var vaultLocked: Bool
    public var hosts: [CompanionHostDTO]
    public var sessions: [CompanionSessionDTO]
    public var activeRuns: [CompanionAgentRunDTO]
    public var pendingApprovals: [CompanionApprovalDTO]
    public var recentAlerts: [CompanionWatcherAlertDTO]?

    public init(
        desktopVersion: String,
        desktopName: String,
        vaultLocked: Bool,
        hosts: [CompanionHostDTO] = [],
        sessions: [CompanionSessionDTO] = [],
        activeRuns: [CompanionAgentRunDTO] = [],
        pendingApprovals: [CompanionApprovalDTO] = [],
        recentAlerts: [CompanionWatcherAlertDTO]? = nil
    ) {
        self.desktopVersion = desktopVersion
        self.desktopName = desktopName
        self.vaultLocked = vaultLocked
        self.hosts = hosts
        self.sessions = sessions
        self.activeRuns = activeRuns
        self.pendingApprovals = pendingApprovals
        self.recentAlerts = recentAlerts
    }
}

public struct CompanionThreadSummaryDTO: Identifiable, Codable, Equatable, Sendable {
    public var id: String
    public var hostId: String
    public var title: String
    public var archived: Bool?
    public var messageCount: Int?
    public var updatedAt: String?
    public var parentThreadId: String?
    public var parentThreadTitle: String?
    public var lastMessagePreview: String?

    public init(
        id: String,
        hostId: String,
        title: String,
        archived: Bool? = false,
        messageCount: Int? = 0,
        updatedAt: String? = nil,
        parentThreadId: String? = nil,
        parentThreadTitle: String? = nil,
        lastMessagePreview: String? = nil
    ) {
        self.id = id
        self.hostId = hostId
        self.title = title
        self.archived = archived
        self.messageCount = messageCount
        self.updatedAt = updatedAt
        self.parentThreadId = parentThreadId
        self.parentThreadTitle = parentThreadTitle
        self.lastMessagePreview = lastMessagePreview
    }
}

public struct CompanionExecutionSummaryDTO: Codable, Equatable, Sendable {
    public var runId: String
    public var status: String
    public var stepCount: UInt32?
    public var toolCallCount: UInt32?
    public var durationMs: UInt64?
    public var error: String?

    public init(
        runId: String,
        status: String,
        stepCount: UInt32? = nil,
        toolCallCount: UInt32? = nil,
        durationMs: UInt64? = nil,
        error: String? = nil
    ) {
        self.runId = runId
        self.status = status
        self.stepCount = stepCount
        self.toolCallCount = toolCallCount
        self.durationMs = durationMs
        self.error = error
    }

    public var isLive: Bool {
        status == "running" || status == "paused" || status == "awaiting_approval"
    }
}

public struct CompanionMessageDTO: Identifiable, Codable, Equatable, Sendable {
    public var id: String
    public var threadId: String?
    public var role: String
    public var content: String
    public var createdAt: String?
    public var replyToMessageId: String?
    public var replyQuotePreview: String?
    public var targetAgentLabel: String?
    public var runId: String?
    public var agentLabel: String?
    public var agentColor: String?
    public var model: String?
    public var executionSummary: CompanionExecutionSummaryDTO?

    public init(
        id: String,
        threadId: String? = nil,
        role: String,
        content: String,
        createdAt: String? = nil,
        replyToMessageId: String? = nil,
        replyQuotePreview: String? = nil,
        targetAgentLabel: String? = nil,
        runId: String? = nil,
        agentLabel: String? = nil,
        agentColor: String? = nil,
        model: String? = nil,
        executionSummary: CompanionExecutionSummaryDTO? = nil
    ) {
        self.id = id
        self.threadId = threadId
        self.role = role
        self.content = content
        self.createdAt = createdAt
        self.replyToMessageId = replyToMessageId
        self.replyQuotePreview = replyQuotePreview
        self.targetAgentLabel = targetAgentLabel
        self.runId = runId
        self.agentLabel = agentLabel
        self.agentColor = agentColor
        self.model = model
        self.executionSummary = executionSummary
    }
}

public struct CompanionPlaybookRunResult: Codable, Equatable, Sendable {
    public var ok: Bool
    public var kind: String?
    public var threadId: String?
    public var run: CompanionAgentRunDTO?
    public var status: String?
    public var pausedBeforeSubmit: Bool?
    public var completedSteps: Int?
    public var totalSteps: Int?

    public init(
        ok: Bool = true,
        kind: String? = nil,
        threadId: String? = nil,
        run: CompanionAgentRunDTO? = nil,
        status: String? = nil,
        pausedBeforeSubmit: Bool? = nil,
        completedSteps: Int? = nil,
        totalSteps: Int? = nil
    ) {
        self.ok = ok
        self.kind = kind
        self.threadId = threadId
        self.run = run
        self.status = status
        self.pausedBeforeSubmit = pausedBeforeSubmit
        self.completedSteps = completedSteps
        self.totalSteps = totalSteps
    }

    public var resolvedThreadId: String? {
        if let tid = threadId, !tid.isEmpty { return tid }
        if let tid = run?.threadId, !tid.isEmpty { return tid }
        return nil
    }
}

public struct CompanionThreadDetailDTO: Identifiable, Codable, Equatable, Sendable {
    public var id: String
    public var hostId: String
    public var title: String
    public var parentThreadId: String?
    public var parentThreadTitle: String?
    public var messages: [CompanionMessageDTO]

    public init(
        id: String,
        hostId: String,
        title: String,
        parentThreadId: String? = nil,
        parentThreadTitle: String? = nil,
        messages: [CompanionMessageDTO] = []
    ) {
        self.id = id
        self.hostId = hostId
        self.title = title
        self.parentThreadId = parentThreadId
        self.parentThreadTitle = parentThreadTitle
        self.messages = messages
    }
}

public struct CompanionPlaybookParamDTO: Identifiable, Codable, Equatable, Sendable {
    public var id: String { name }
    public var name: String
    public var label: String?
    public var description: String?
    public var defaultValue: String?
    public var required: Bool?
    public var secret: Bool?

    public init(
        name: String,
        label: String? = nil,
        description: String? = nil,
        defaultValue: String? = nil,
        required: Bool? = false,
        secret: Bool? = false
    ) {
        self.name = name
        self.label = label
        self.description = description
        self.defaultValue = defaultValue
        self.required = required
        self.secret = secret
    }
}

public struct CompanionPlaybookDTO: Identifiable, Codable, Equatable, Sendable {
    public var id: String
    public var name: String
    public var description: String?
    public var hostId: String?
    public var tags: [String]?
    public var params: [CompanionPlaybookParamDTO]?
    public var builtin: Bool?

    public init(
        id: String,
        name: String,
        description: String? = nil,
        hostId: String? = nil,
        tags: [String]? = nil,
        params: [CompanionPlaybookParamDTO]? = nil,
        builtin: Bool? = nil
    ) {
        self.id = id
        self.name = name
        self.description = description
        self.hostId = hostId
        self.tags = tags
        self.params = params
        self.builtin = builtin
    }
}

public struct CompanionCoopNoteDTO: Identifiable, Codable, Equatable, Sendable {
    public var id: String
    public var runId: String?
    public var authorLabel: String
    public var authorColor: String?
    public var kind: String?
    public var target: String?
    public var message: String
    public var timestamp: String?

    public init(
        id: String,
        runId: String? = nil,
        authorLabel: String,
        authorColor: String? = nil,
        kind: String? = nil,
        target: String? = nil,
        message: String,
        timestamp: String? = nil
    ) {
        self.id = id
        self.runId = runId
        self.authorLabel = authorLabel
        self.authorColor = authorColor
        self.kind = kind
        self.target = target
        self.message = message
        self.timestamp = timestamp
    }
}

public struct CompanionCoopClaimDTO: Identifiable, Codable, Equatable, Sendable {
    public var id: String { "\(targetKey):\(runId)" }
    public var targetKey: String
    public var runId: String
    public var agentLabel: String
    public var agentColor: String?
    public var claimedAt: String?

    public init(
        targetKey: String,
        runId: String,
        agentLabel: String,
        agentColor: String? = nil,
        claimedAt: String? = nil
    ) {
        self.targetKey = targetKey
        self.runId = runId
        self.agentLabel = agentLabel
        self.agentColor = agentColor
        self.claimedAt = claimedAt
    }
}

public struct CompanionCoopBoardDTO: Codable, Equatable, Sendable {
    public var notes: [CompanionCoopNoteDTO]?
    public var claims: [CompanionCoopClaimDTO]?
    public var recentPeerActions: [String]?

    public init(
        notes: [CompanionCoopNoteDTO]? = nil,
        claims: [CompanionCoopClaimDTO]? = nil,
        recentPeerActions: [String]? = nil
    ) {
        self.notes = notes
        self.claims = claims
        self.recentPeerActions = recentPeerActions
    }
}

public struct CompanionCoopSnapshotDTO: Codable, Equatable, Sendable {
    public var inputEpoch: UInt64?
    public var revision: UInt64?
    public var lease: CompanionLeaseSnapshotDTO?
    public var board: CompanionCoopBoardDTO?

    public init(
        inputEpoch: UInt64? = nil,
        revision: UInt64? = nil,
        lease: CompanionLeaseSnapshotDTO? = nil,
        board: CompanionCoopBoardDTO? = nil
    ) {
        self.inputEpoch = inputEpoch
        self.revision = revision
        self.lease = lease
        self.board = board
    }
}
