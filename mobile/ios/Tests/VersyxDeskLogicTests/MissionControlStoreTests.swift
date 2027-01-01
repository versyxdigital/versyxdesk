import XCTest
@testable import VersyxDeskLogic

@MainActor
final class MissionControlStoreTests: XCTestCase {
    private func makeStore() -> (MissionControlStore, InMemoryKeychainStore, InMemoryCatalogStorage, MockCoreBridge) {
        let keychain = InMemoryKeychainStore()
        let bio = StubBiometricAuth()
        let storage = InMemoryCatalogStorage()
        let bridge = MockCoreBridge()
        let vault = VaultCoordinator(keychain: keychain, biometricAuth: bio, coreBridge: bridge)
        let store = MissionControlStore(catalogStorage: storage, coreBridge: bridge, vault: vault)
        return (store, keychain, storage, bridge)
    }

    func testUpsertSplitsSecretsIntoKeychainAndNormalizesFingerprintAndMac() throws {
        let (store, keychain, storage, _) = makeStore()
        let host = SavedHostMetadata(
            id: "workstation-1",
            name: "Studio PC",
            protocol: .native,
            hostname: "192.0.2.10",
            port: 4685,
            pinnedCertSha256: "AA:BB:CC:DD:EE:FF:00:11:22:33:44:55:66:77:88:99:AA:BB:CC:DD:EE:FF:00:11:22:33:44:55:66:77:88:99",
            macAddress: "aa-bb-cc-dd-ee-ff",
            tags: ["#work", "studio", "WORK"]
        )
        let secrets = SavedHostSecrets(passwordOrToken: "VXD-DEMO-SECRET-TOKEN")

        try store.upsertHost(host, secrets: secrets)

        XCTAssertEqual(store.hosts.count, 1)
        XCTAssertEqual(store.hosts[0].macAddress, "AA:BB:CC:DD:EE:FF")
        XCTAssertEqual(store.hosts[0].pinnedCertSha256?.count, 64)
        XCTAssertEqual(store.hosts[0].tags, ["work", "studio"])

        // Secrets live exclusively in Keychain, never in catalog JSON
        XCTAssertEqual(try keychain.loadSecrets(forHostId: "workstation-1")?.passwordOrToken, "VXD-DEMO-SECRET-TOKEN")
        let catalogJson = try JSONEncoder().encode(storage.savedDocument)
        let jsonString = String(data: catalogJson, encoding: .utf8) ?? ""
        XCTAssertFalse(jsonString.contains("VXD-DEMO-SECRET-TOKEN"))
    }

    func testSearchTagFilteringAndAlphabeticalGroupingWithUntaggedLast() throws {
        let (store, _, _, _) = makeStore()
        try store.upsertHost(
            SavedHostMetadata(id: "h1", name: "Build Node", protocol: .native, hostname: "192.0.2.11", tags: ["ci", "windows"]),
            secrets: nil
        )
        try store.upsertHost(
            SavedHostMetadata(id: "h2", name: "Render Box", protocol: .rdp, hostname: "198.51.100.20", tags: ["alpha"]),
            secrets: nil
        )
        try store.upsertHost(
            SavedHostMetadata(id: "h3", name: "Lab Host", protocol: .vnc, hostname: "203.0.113.30", tags: []),
            secrets: nil
        )

        store.groupByTag = true
        XCTAssertEqual(store.groupedHosts.map(\.title), ["alpha", "ci", "Untagged"])

        store.selectedTag = "ci"
        XCTAssertEqual(store.filteredHosts.map(\.id), ["h1"])

        store.selectedTag = nil
        store.searchQuery = "#alpha"
        XCTAssertEqual(store.filteredHosts.map(\.id), ["h2"])

        store.searchQuery = "203.0.113"
        XCTAssertEqual(store.filteredHosts.map(\.id), ["h3"])

        store.searchQuery = "rdp"
        XCTAssertEqual(store.filteredHosts.map(\.id), ["h2"])
    }

    func testReachabilityProbeUsesSecretFreeDtoAndWakeOnLanDispatches() async throws {
        let (store, _, _, bridge) = makeStore()
        let host = SavedHostMetadata(
            id: "wol-pc",
            name: "Sleeping PC",
            protocol: .native,
            hostname: "192.0.2.40",
            macAddress: "AA:BB:CC:DD:EE:FF",
            wolBroadcast: "192.0.2.255"
        )
        try store.upsertHost(host, secrets: SavedHostSecrets(passwordOrToken: "VXD-DEMO-TOKEN"))

        bridge.reachabilityResults = [
            HostReachabilityModel(hostId: "wol-pc", state: .sleeping, latencyMs: nil, checkedAtMs: 1_700_000_000_000)
        ]
        await store.refreshReachability()

        XCTAssertEqual(bridge.lastProbedTargets.count, 1)
        XCTAssertEqual(bridge.lastProbedTargets[0].hostId, "wol-pc")
        XCTAssertTrue(bridge.lastProbedTargets[0].hasWolMac)
        XCTAssertEqual(store.reachability(for: "wol-pc")?.state, .sleeping)

        store.wakeHost(host)
        XCTAssertEqual(bridge.lastWolMac, "AA:BB:CC:DD:EE:FF")
        XCTAssertEqual(bridge.lastWolBroadcast, "192.0.2.255")
        XCTAssertEqual(store.toast?.tone, .success)
    }

    func testIncomingPairingUriPopulatesDraftAndWarnsOnExpiredLink() {
        let (store, _, _, bridge) = makeStore()
        let expiredDraft = ParsedHostPairing(
            host: "198.51.100.5",
            port: 4685,
            name: "Guest PC",
            token: "VXD-DEMO-GUEST",
            fingerprintSha256: String(repeating: "a", count: 64),
            role: .supportGuest,
            expiresAtUnix: 1_000 // long expired
        )
        bridge.parsedUriResult = .success(.host(expiredDraft))

        let handled = store.handleIncomingPairingString("versyxdesk://pair?host=198.51.100.5&port=4685")
        XCTAssertTrue(handled)
        XCTAssertEqual(store.pendingHostPairing, expiredDraft)
        XCTAssertEqual(store.toast?.tone, .warning)
    }

    func testDeleteHostRemovesKeychainSecrets() throws {
        let (store, keychain, _, _) = makeStore()
        let host = SavedHostMetadata(id: "temp-host", name: "Temp", hostname: "192.0.2.99")
        try store.upsertHost(host, secrets: SavedHostSecrets(passwordOrToken: "VXD-DEMO-DEL"))
        XCTAssertTrue(keychain.storedHostIds.contains("temp-host"))

        try store.deleteHost(id: "temp-host")
        XCTAssertTrue(store.hosts.isEmpty)
        XCTAssertFalse(keychain.storedHostIds.contains("temp-host"))
    }

    func testMatchingExistingHostDeduplicatesByFingerprintOrEndpoint() throws {
        let (store, _, _, _) = makeStore()
        let fp = String(repeating: "a", count: 64)
        let existing = SavedHostMetadata(
            id: "homeserver-1",
            name: "HOMESERVER",
            protocol: .native,
            hostname: "192.0.2.50",
            port: 4685,
            pinnedCertSha256: fp
        )
        try store.upsertHost(existing, secrets: nil)

        // Same fingerprint on a different IP (e.g. Tailscale vs LAN) matches the existing target.
        let sameFpDraft = ParsedHostPairing(
            host: "198.51.100.80",
            port: 4685,
            name: "HOMESERVER",
            token: "VXD-DEMO-UPDATED",
            fingerprintSha256: fp
        )
        XCTAssertEqual(store.matchingExistingHost(for: sameFpDraft)?.id, "homeserver-1")

        // Same endpoint without fingerprint also matches.
        let sameEndpointDraft = ParsedHostPairing(
            host: "192.0.2.50",
            port: 4685,
            name: "HOMESERVER"
        )
        XCTAssertEqual(store.matchingExistingHost(for: sameEndpointDraft)?.id, "homeserver-1")

        // Unrelated host returns nil.
        let otherDraft = ParsedHostPairing(
            host: "203.0.113.10",
            port: 4685,
            name: "OTHER",
            fingerprintSha256: String(repeating: "b", count: 64)
        )
        XCTAssertNil(store.matchingExistingHost(for: otherDraft))
    }
}
