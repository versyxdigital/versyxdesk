import Foundation

/// Foreign WebSocket observer abstraction matching UniFFI `MobileCompanionObserver`.
public protocol CompanionObserverProtocol: AnyObject, Sendable {
    func onEventJson(eventType: String, payloadJson: String)
    func onVaultLocked(reason: String)
    func onDisconnected(closeCode: UInt16?, reason: String)
}

/// Authenticated TLS 1.3 + mutual HMAC Mobile Companion client abstraction matching UniFFI `MobileCompanionClient`.
public protocol CompanionClientDriverProtocol: AnyObject, Sendable {
    func meta() -> CompanionSessionMetaModel
    func startEventsStream(observer: CompanionObserverProtocol) async throws
    func stopEventsStream()
    func logout() async throws
    func summaryJson() async throws -> String
    func listThreadsJson(hostId: String?, includeArchived: Bool) async throws -> String
    func createThreadJson(hostId: String, title: String?) async throws -> String
    func getThreadJson(threadId: String) async throws -> String
    func branchThreadJson(threadId: String, messageId: String, title: String?) async throws -> String
    func sendThreadMessageJson(threadId: String, requestJson: String) async throws -> String
    func listPlaybooksJson(hostId: String?) async throws -> String
    func runPlaybookJson(playbookId: String, requestJson: String) async throws -> String
    func listRunsJson(sessionId: String?, includeHistory: Bool) async throws -> String
    func getCoopJson(sessionId: String) async throws -> String
    func postCoopNoteJson(sessionId: String, text: String, author: String?) async throws -> String
    func listApprovalsJson() async throws -> String
    func getSnapshot(sessionId: String, maxWidth: UInt32?, format: String?, withGrid: Bool) async throws -> CompanionSnapshotModel
    func resolveApproval(kind: CompanionApprovalKindModel, sessionId: String?, itemId: String, approved: Bool) async throws
    func takeOverSessionJson(sessionId: String) async throws -> String
    func stopRunsJson(sessionId: String?, runId: String?, all: Bool) async throws -> String
}
