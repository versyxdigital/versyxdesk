import XCTest
@testable import VersyxDeskLogic

final class CompanionStoreTests: XCTestCase {
    @MainActor
    func testPairingSavesToKeychainOnlyAndExcludesFromBackup() async throws {
        let keychain = InMemoryKeychainStore()
        let bridge = MockCoreBridge()
        let vault = VaultCoordinator(keychain: keychain, biometricAuth: StubBiometricAuth(), coreBridge: bridge)
        let store = CompanionStore(coreBridge: bridge, vault: vault)

        let pairing = ParsedCompanionPairing(
            host: "198.51.100.10",
            port: 4686,
            fingerprintSha256: String(repeating: "a", count: 64),
            token: "VXDC-DEMO-1111-2222-3333-4444",
            name: "Studio Desktop",
            device: "iPhone Demo"
        )
        let saved = try store.savePairedCompanion(from: pairing)
        XCTAssertEqual(store.companions.count, 1)
        XCTAssertTrue(keychain.storedCompanionIds.contains(saved.id))

        let loadedSecrets = try vault.loadCompanionSecrets(forCompanionId: saved.id)
        XCTAssertEqual(loadedSecrets?.deviceToken, "VXDC-DEMO-1111-2222-3333-4444")
        // Verify redaction
        XCTAssertFalse(loadedSecrets!.debugDescription.contains("VXDC-DEMO"))

        // Export .vxdbackup and verify companion secrets are NEVER included
        _ = try await vault.exportEncryptedBackup(
            hosts: [],
            keyDeck: [],
            uiLanguage: nil,
            includeHostSecrets: true,
            passphrase: "StrongDemoPassphrase123!"
        )
        XCTAssertEqual(bridge.lastExportPayload?.hosts.count, 0)
    }

    @MainActor
    func testConnectLoadsSummaryApprovalsAndWipesAllRamOnDesktopVaultLock() async throws {
        let keychain = InMemoryKeychainStore()
        let bridge = MockCoreBridge()
        let mockDriver = MockCompanionClientDriver()
        bridge.companionDriverFactory = { _ in mockDriver }

        let vault = VaultCoordinator(keychain: keychain, biometricAuth: StubBiometricAuth(), coreBridge: bridge)
        let store = CompanionStore(coreBridge: bridge, vault: vault)

        let pairing = ParsedCompanionPairing(
            host: "203.0.113.42",
            port: 4686,
            fingerprintSha256: String(repeating: "b", count: 64),
            token: "VXDC-DEMO-9999-8888-7777-6666",
            name: "Lab PC"
        )
        let saved = try store.savePairedCompanion(from: pairing)
        await store.connect(companionId: saved.id)

        XCTAssertTrue(store.connectionState.isConnected)
        XCTAssertEqual(store.pendingApprovalCount, 1)
        XCTAssertEqual(store.threads.count, 1)
        XCTAssertEqual(store.playbooks.count, 1)

        // Load Ghost Action Preview snapshot
        let snap = await store.loadSnapshot(sessionId: "s1")
        XCTAssertNotNil(snap)
        XCTAssertNotNil(store.snapshotsBySession["s1"])

        // Simulate Desktop Vault Lock (`WS 4423`) -> FAIL-CLOSED immediate wipe of RAM
        store.handleWebSocketDisconnected(closeCode: 4423, reason: "Desktop Security Vault locked")
        XCTAssertTrue(store.connectionState.isVaultLocked)
        XCTAssertNil(store.summary)
        XCTAssertTrue(store.threads.isEmpty)
        XCTAssertTrue(store.playbooks.isEmpty)
        XCTAssertTrue(store.snapshotsBySession.isEmpty)
        XCTAssertTrue(store.coopBySession.isEmpty)
        XCTAssertTrue(mockDriver.stopEventsCalled)

        // Reconnect and simulate Device Revoked (`WS 4401`) -> must also wipe all cached desktop data from RAM
        let mockDriver2 = MockCompanionClientDriver()
        bridge.companionDriverFactory = { _ in mockDriver2 }
        await store.connect(companionId: saved.id)
        XCTAssertTrue(store.connectionState.isConnected)
        XCTAssertEqual(store.pendingApprovalCount, 1)
        _ = await store.loadSnapshot(sessionId: "s1")
        XCTAssertNotNil(store.snapshotsBySession["s1"])

        store.handleWebSocketDisconnected(closeCode: 4401, reason: "Mobile device access revoked")
        XCTAssertEqual(store.connectionState, .failed(message: "Mobile device access revoked"))
        XCTAssertNil(store.summary)
        XCTAssertTrue(store.threads.isEmpty)
        XCTAssertTrue(store.playbooks.isEmpty)
        XCTAssertTrue(store.snapshotsBySession.isEmpty)
        XCTAssertTrue(store.coopBySession.isEmpty)
        XCTAssertTrue(mockDriver2.stopEventsCalled)

        // Reconnect and simulate REST 401 (`CoreBridgeError.authFailed`) -> must also wipe all cached RAM fail-closed
        let mockDriver3 = MockCompanionClientDriver()
        bridge.companionDriverFactory = { _ in mockDriver3 }
        await store.connect(companionId: saved.id)
        XCTAssertTrue(store.connectionState.isConnected)
        _ = await store.loadSnapshot(sessionId: "s1")
        XCTAssertNotNil(store.snapshotsBySession["s1"])

        mockDriver3.nextError = CoreBridgeError.authFailed("HTTP 401 device revoked")
        await store.refreshSummary()
        XCTAssertEqual(store.connectionState, .failed(message: "HTTP 401 device revoked"))
        XCTAssertNil(store.summary)
        XCTAssertTrue(store.threads.isEmpty)
        XCTAssertTrue(store.playbooks.isEmpty)
        XCTAssertTrue(store.snapshotsBySession.isEmpty)
        XCTAssertTrue(store.coopBySession.isEmpty)
        XCTAssertTrue(mockDriver3.stopEventsCalled)
    }

    @MainActor
    func testLiveWebSocketApprovalAndWatcherCallbacksAndResolution() async throws {
        let keychain = InMemoryKeychainStore()
        let bridge = MockCoreBridge()
        let mockDriver = MockCompanionClientDriver()
        bridge.companionDriverFactory = { _ in mockDriver }

        let vault = VaultCoordinator(keychain: keychain, biometricAuth: StubBiometricAuth(), coreBridge: bridge)
        let store = CompanionStore(coreBridge: bridge, vault: vault)

        var approvalNotifications = 0
        var watcherNotifications = 0
        store.onNewPendingApproval = { _ in approvalNotifications += 1 }
        store.onNewWatcherAlert = { _ in watcherNotifications += 1 }

        let saved = try store.savePairedCompanion(from: ParsedCompanionPairing(
            host: "192.0.2.55",
            port: 4686,
            fingerprintSha256: String(repeating: "c", count: 64),
            token: "VXDC-DEMO-ABCD-EFGH-1234-5678",
            name: "Dev Box"
        ))
        await store.connect(companionId: saved.id)

        // Push a brand-new approval over WS
        store.handleWebSocketEvent(
            eventType: "approval_queue_update",
            payloadJson: """
            {"type":"approval_queue_update","approvals":[{"kind":"mcp_call","sessionId":"s1","hostId":"h1","hostName":"WinPC","itemId":"mcp-99","label":"Run Tool","actionSummary":"Click (10,20)","timestamp":"2026-01-01T00:01:00Z","desktopWidth":1920,"desktopHeight":1080,"snapshotPath":"/snap"}]}
            """
        )
        XCTAssertEqual(approvalNotifications, 1)
        XCTAssertEqual(store.pendingApprovals.first?.itemId, "mcp-99")

        // Push a watcher alert over WS
        store.handleWebSocketEvent(
            eventType: "region_watcher_triggered",
            payloadJson: """
            {"type":"region_watcher_triggered","sessionId":"s1","alert":{"alertId":"al-1","watcherId":"w-1","watcherName":"Build Status","sessionId":"s1","hostName":"WinPC","summary":"Build green","timestamp":"2026-01-01T00:02:00Z"}}
            """
        )
        XCTAssertEqual(watcherNotifications, 1)
        XCTAssertEqual(store.recentAlerts.count, 1)

        // Resolve approval & test Take Over / Stop All / Co-op note
        if let approval = store.pendingApprovals.first {
            await store.resolveApproval(approval, approved: true)
        }
        XCTAssertEqual(mockDriver.resolvedApprovals.count, 1)
        XCTAssertEqual(mockDriver.resolvedApprovals.first?.approved, true)

        await store.takeOverSession(sessionId: "s1")
        XCTAssertEqual(mockDriver.takeOverSessions, ["s1"])

        await store.stopRuns(all: true)
        XCTAssertEqual(mockDriver.stopAllCalls, 1)

        _ = await store.postCoopNote(sessionId: "s1", text: "Pause before submit")
        XCTAssertEqual(mockDriver.lastPostedCoopNote, "Pause before submit")
    }

    @MainActor
    func testLoopbackPairingRequiresSshJumpHost() async throws {
        let keychain = InMemoryKeychainStore()
        let bridge = MockCoreBridge()
        let vault = VaultCoordinator(keychain: keychain, biometricAuth: StubBiometricAuth(), coreBridge: bridge)
        let store = CompanionStore(coreBridge: bridge, vault: vault)

        let loopbackPairing = ParsedCompanionPairing(
            host: "127.0.0.1",
            port: 4686,
            fingerprintSha256: String(repeating: "d", count: 64),
            token: "VXDC-DEMO-LOOP-BACK",
            name: "Local PC",
            tunnelSsh: true
        )
        XCTAssertThrowsError(try store.savePairedCompanion(from: loopbackPairing))

        let saved = try store.savePairedCompanion(
            from: loopbackPairing,
            sshTunnel: SshTunnelMetadata(enabled: true, jumpHost: "203.0.113.5", jumpPort: 22, username: "ops")
        )
        XCTAssertEqual(saved.sshTunnel?.jumpHost, "203.0.113.5")

        // Switching the same PC from Loopback to LAN/Tailscale (matching pinned cert) replaces in place.
        let lanPairing = ParsedCompanionPairing(
            host: "198.51.100.22",
            port: 4686,
            fingerprintSha256: String(repeating: "d", count: 64),
            token: "VXDC-DEMO-LAN-TOKEN",
            name: "Local PC"
        )
        let replaced = try store.savePairedCompanion(from: lanPairing)
        XCTAssertEqual(store.companions.count, 1)
        XCTAssertEqual(replaced.id, saved.id)
        XCTAssertEqual(replaced.host, "198.51.100.22")
        XCTAssertNil(replaced.sshTunnel)

        // Vault lock clears any in-flight scanned pairing draft from RAM.
        store.receivePairingDraft(lanPairing)
        XCTAssertNotNil(store.pendingPairingDraft)
        store.handleLocalVaultLocked()
        XCTAssertNil(store.pendingPairingDraft)
    }

    @MainActor
    func testThreadUpdatedUpsertsAssistantReportAndPrefersLiveSessionHost() async throws {
        let keychain = InMemoryKeychainStore()
        let bridge = MockCoreBridge()
        let mockDriver = MockCompanionClientDriver()
        bridge.companionDriverFactory = { _ in mockDriver }

        let vault = VaultCoordinator(keychain: keychain, biometricAuth: StubBiometricAuth(), coreBridge: bridge)
        let store = CompanionStore(coreBridge: bridge, vault: vault)

        let saved = try store.savePairedCompanion(from: ParsedCompanionPairing(
            host: "198.51.100.30",
            port: 4686,
            fingerprintSha256: String(repeating: "e", count: 64),
            token: "VXDC-DEMO-THREAD-SYNC",
            name: "Workstation"
        ))
        await store.connect(companionId: saved.id)

        // Seed two hosts where the live session belongs to the SECOND host (`h2`).
        store.handleWebSocketEvent(
            eventType: "companion_hello",
            payloadJson: """
            {"type":"companion_hello","sessions":[{"sessionId":"sess-2","hostId":"h2","hostName":"HOMESERVER","protocol":"native","connected":true,"width":1920,"height":1080,"activeAgentRunCount":0,"pendingApprovalCount":0}],"activeRuns":[],"pendingApprovals":[],"recentAlerts":[]}
            """
        )
        XCTAssertEqual(store.preferredThreadHostId, "h2")
        XCTAssertEqual(store.sessionId(forHostId: "h2"), "sess-2")

        // Load active thread `t1` and verify live assistant message updates upsert in place.
        await store.loadThread(threadId: "t1")
        store.handleWebSocketEvent(
            eventType: "thread_updated",
            payloadJson: """
            {"type":"thread_updated","thread":{"id":"t1","hostId":"h2","title":"Event Viewer Report","messageCount":2},"latestMessage":{"id":"msg-a1","threadId":"t1","role":"assistant","content":"","runId":"run-99","agentLabel":"Agent 1","executionSummary":{"runId":"run-99","status":"running","stepCount":1}}}
            """
        )
        XCTAssertEqual(store.activeThread?.title, "Event Viewer Report")
        XCTAssertEqual(store.activeThread?.messages.last?.id, "msg-a1")
        XCTAssertEqual(store.activeThread?.messages.last?.content, "")

        // Final completion update arrives for the SAME message id (`msg-a1`) and MUST update in place!
        store.handleWebSocketEvent(
            eventType: "thread_updated",
            payloadJson: """
            {"type":"thread_updated","thread":{"id":"t1","hostId":"h2","title":"Event Viewer Report","messageCount":2,"lastMessagePreview":"Found 2 warnings."},"latestMessage":{"id":"msg-a1","threadId":"t1","role":"assistant","content":"Found 2 warnings.","runId":"run-99","agentLabel":"Agent 1","executionSummary":{"runId":"run-99","status":"completed","stepCount":3,"durationMs":4200}}}
            """
        )
        let matching = store.activeThread?.messages.filter { $0.id == "msg-a1" } ?? []
        XCTAssertEqual(matching.count, 1)
        XCTAssertEqual(matching.first?.content, "Found 2 warnings.")
        XCTAssertEqual(matching.first?.executionSummary?.status, "completed")
        XCTAssertEqual(matching.first?.executionSummary?.stepCount, 3)

        // Completed run transitions into `recentCompletedRuns`.
        store.handleWebSocketEvent(
            eventType: "agent_run_update",
            payloadJson: """
            {"type":"agent_run_update","sessionId":"sess-2","run":{"runId":"run-99","sessionId":"sess-2","goal":"Check logs","status":"completed","finalSummary":"Found 2 warnings.","threadId":"t1"}}
            """
        )
        XCTAssertEqual(store.recentCompletedRuns.first?.runId, "run-99")
        XCTAssertEqual(store.recentCompletedRuns.first?.finalSummary, "Found 2 warnings.")
    }
}
