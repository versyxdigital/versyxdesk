import Foundation
import VersyxDeskLogic

private final class UniFfiCompanionObserverAdapter: MobileCompanionObserver, @unchecked Sendable {
    private let target: CompanionObserverProtocol

    init(target: CompanionObserverProtocol) {
        self.target = target
    }

    func onEventJson(eventType: String, payloadJson: String) {
        target.onEventJson(eventType: eventType, payloadJson: payloadJson)
    }

    func onVaultLocked(reason: String) {
        target.onVaultLocked(reason: reason)
    }

    func onDisconnected(closeCode: UInt16?, reason: String) {
        target.onDisconnected(closeCode: closeCode, reason: reason)
    }
}

/// Live `CompanionClientDriverProtocol` wrapping UniFFI `MobileCompanionClient`.
final class UniFfiCompanionDriver: CompanionClientDriverProtocol, @unchecked Sendable {
    private let client: MobileCompanionClient

    private init(client: MobileCompanionClient) {
        self.client = client
    }

    static func connect(spec: CompanionConnectionSpec) async throws -> UniFfiCompanionDriver {
        let c = spec.companion
        let s = spec.secrets
        let sshCfg: MobileSshTunnelConfig? = c.sshTunnel.map { ssh in
            MobileSshTunnelConfig(
                enabled: ssh.enabled,
                jumpHost: ssh.jumpHost,
                jumpPort: ssh.jumpPort,
                username: ssh.username,
                authMethod: ssh.authMethod == .password ? .password : .privateKey,
                privateKeyPem: s.sshPrivateKeyPem,
                keyPassphrase: s.sshKeyPassphrase,
                password: s.sshPassword,
                pinnedHostKeySha256: ssh.pinnedHostKeySha256,
                useKnownHosts: ssh.useKnownHosts
            )
        }
        let cfg = MobileCompanionConfig(
            host: c.host,
            port: c.port,
            pinnedCertSha256: c.pinnedCertSha256,
            deviceToken: s.deviceToken,
            deviceName: spec.deviceName,
            sshTunnel: sshCfg
        )
        do {
            let native = try await MobileCompanionClient.connect(config: cfg)
            return UniFfiCompanionDriver(client: native)
        } catch {
            throw mapMobileError(error)
        }
    }

    func meta() -> CompanionSessionMetaModel {
        let m = client.meta()
        return CompanionSessionMetaModel(
            deviceId: m.deviceId,
            deviceLabel: m.deviceLabel,
            desktopVersion: m.desktopVersion,
            desktopName: m.desktopName,
            expiresInSecs: m.expiresInSecs,
            certSha256Hex: m.certSha256Hex
        )
    }

    func startEventsStream(observer: CompanionObserverProtocol) async throws {
        do {
            try await client.startEventsStream(observer: UniFfiCompanionObserverAdapter(target: observer))
        } catch {
            throw mapMobileError(error)
        }
    }

    func stopEventsStream() {
        client.stopEventsStream()
    }

    func logout() async throws {
        do {
            try await client.logout()
        } catch {
            throw mapMobileError(error)
        }
    }

    func summaryJson() async throws -> String {
        do {
            return try await client.summaryJson()
        } catch {
            throw mapMobileError(error)
        }
    }

    func listThreadsJson(hostId: String?, includeArchived: Bool) async throws -> String {
        do {
            return try await client.listThreadsJson(hostId: hostId, includeArchived: includeArchived)
        } catch {
            throw mapMobileError(error)
        }
    }

    func createThreadJson(hostId: String, title: String?) async throws -> String {
        do {
            return try await client.createThreadJson(hostId: hostId, title: title)
        } catch {
            throw mapMobileError(error)
        }
    }

    func getThreadJson(threadId: String) async throws -> String {
        do {
            return try await client.getThreadJson(threadId: threadId)
        } catch {
            throw mapMobileError(error)
        }
    }

    func branchThreadJson(threadId: String, messageId: String, title: String?) async throws -> String {
        do {
            return try await client.branchThreadJson(threadId: threadId, messageId: messageId, title: title)
        } catch {
            throw mapMobileError(error)
        }
    }

    func sendThreadMessageJson(threadId: String, requestJson: String) async throws -> String {
        do {
            return try await client.sendThreadMessageJson(threadId: threadId, requestJson: requestJson)
        } catch {
            throw mapMobileError(error)
        }
    }

    func listPlaybooksJson(hostId: String?) async throws -> String {
        do {
            return try await client.listPlaybooksJson(hostId: hostId)
        } catch {
            throw mapMobileError(error)
        }
    }

    func runPlaybookJson(playbookId: String, requestJson: String) async throws -> String {
        do {
            return try await client.runPlaybookJson(playbookId: playbookId, requestJson: requestJson)
        } catch {
            throw mapMobileError(error)
        }
    }

    func listRunsJson(sessionId: String?, includeHistory: Bool) async throws -> String {
        do {
            return try await client.listRunsJson(sessionId: sessionId, includeHistory: includeHistory)
        } catch {
            throw mapMobileError(error)
        }
    }

    func getCoopJson(sessionId: String) async throws -> String {
        do {
            return try await client.getCoopJson(sessionId: sessionId)
        } catch {
            throw mapMobileError(error)
        }
    }

    func postCoopNoteJson(sessionId: String, text: String, author: String?) async throws -> String {
        do {
            return try await client.postCoopNoteJson(sessionId: sessionId, text: text, author: author)
        } catch {
            throw mapMobileError(error)
        }
    }

    func listApprovalsJson() async throws -> String {
        do {
            return try await client.listApprovalsJson()
        } catch {
            throw mapMobileError(error)
        }
    }

    func getSnapshot(sessionId: String, maxWidth: UInt32?, format: String?, withGrid: Bool) async throws -> CompanionSnapshotModel {
        do {
            let snap = try await client.getSnapshot(sessionId: sessionId, maxWidth: maxWidth, format: format, withGrid: withGrid)
            return CompanionSnapshotModel(
                bytes: snap.bytes,
                contentType: snap.contentType,
                desktopWidth: snap.desktopWidth,
                desktopHeight: snap.desktopHeight,
                frameSeq: snap.frameSeq,
                inputEpoch: snap.inputEpoch
            )
        } catch {
            throw mapMobileError(error)
        }
    }

    func resolveApproval(kind: CompanionApprovalKindModel, sessionId: String?, itemId: String, approved: Bool) async throws {
        let ffiKind: MobileApprovalKind = (kind == .mcpCall) ? .mcpCall : .agentStep
        do {
            try await client.resolveApproval(kind: ffiKind, sessionId: sessionId, itemId: itemId, approved: approved)
        } catch {
            throw mapMobileError(error)
        }
    }

    func takeOverSessionJson(sessionId: String) async throws -> String {
        do {
            return try await client.takeOverSessionJson(sessionId: sessionId)
        } catch {
            throw mapMobileError(error)
        }
    }

    func stopRunsJson(sessionId: String?, runId: String?, all: Bool) async throws -> String {
        do {
            return try await client.stopRunsJson(sessionId: sessionId, runId: runId, all: all)
        } catch {
            throw mapMobileError(error)
        }
    }
}
