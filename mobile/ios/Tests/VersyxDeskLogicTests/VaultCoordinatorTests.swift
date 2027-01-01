import XCTest
@testable import VersyxDeskLogic

@MainActor
final class VaultCoordinatorTests: XCTestCase {
    func testSecretBearingStructsRedactInDescriptionAndDebugDescription() {
        let secrets = SavedHostSecrets(
            passwordOrToken: "VXD-DEMO-TOP-SECRET",
            sshPassword: "ssh-demo-password",
            sshPrivateKeyPem: "-----BEGIN OPENSSH PRIVATE KEY-----\nDEMO\n-----END OPENSSH PRIVATE KEY-----",
            sshKeyPassphrase: "pem-demo-passphrase"
        )
        let desc = "\(secrets) \(String(reflecting: secrets))"
        XCTAssertFalse(desc.contains("VXD-DEMO-TOP-SECRET"))
        XCTAssertFalse(desc.contains("ssh-demo-password"))
        XCTAssertFalse(desc.contains("BEGIN OPENSSH"))
        XCTAssertFalse(desc.contains("pem-demo-passphrase"))
        XCTAssertTrue(desc.contains("[REDACTED]"))

        let pairing = ParsedHostPairing(host: "192.0.2.15", port: 4685, token: "VXD-DEMO-PAIR-SECRET")
        XCTAssertFalse("\(pairing)".contains("VXD-DEMO-PAIR-SECRET"))
        XCTAssertTrue("\(pairing)".contains("[REDACTED]"))

        let companion = ParsedCompanionPairing(
            host: "192.0.2.16",
            port: 4686,
            fingerprintSha256: String(repeating: "b", count: 64),
            token: "VXD-DEMO-COMPANION-SECRET"
        )
        XCTAssertFalse("\(companion)".contains("VXD-DEMO-COMPANION-SECRET"))
        XCTAssertTrue("\(companion)".contains("[REDACTED]"))
    }

    func testBiometricLockPurgesSecretsBlocksAccessAndTriggersDisconnectHook() async throws {
        let keychain = InMemoryKeychainStore()
        let bio = StubBiometricAuth()
        let bridge = MockCoreBridge()
        let vault = VaultCoordinator(keychain: keychain, biometricAuth: bio, coreBridge: bridge)

        try vault.saveSecrets(SavedHostSecrets(passwordOrToken: "VXD-DEMO-1234"), forHostId: "h1")
        try await vault.setBiometricLockEnabled(true)
        vault.setDisconnectOnLock(true)

        var disconnectFired = false
        vault.onVaultLockedDisconnectRequested = { disconnectFired = true }

        vault.lockNow()
        XCTAssertTrue(vault.isLocked)
        XCTAssertTrue(disconnectFired)
        XCTAssertThrowsError(try vault.loadSecrets(forHostId: "h1")) { err in
            XCTAssertEqual(err as? VaultError, .vaultLocked)
        }

        await vault.unlock()
        XCTAssertFalse(vault.isLocked)
        XCTAssertEqual(try vault.loadSecrets(forHostId: "h1").passwordOrToken, "VXD-DEMO-1234")

        // Attempting to disable Vault Lock while locked must fail closed with `.vaultLocked`.
        vault.lockNow()
        do {
            try await vault.setBiometricLockEnabled(false)
            XCTFail("Expected vaultLocked error when disabling while locked")
        } catch let err as VaultError {
            XCTAssertEqual(err, .vaultLocked)
        }
        XCTAssertTrue(vault.biometricLockEnabled)

        // Disabling Vault Lock while unlocked requires biometric re-authentication.
        await vault.unlock()
        bio.shouldSucceed = false
        let callsBeforeFailedDisable = bio.authenticateCalls
        do {
            try await vault.setBiometricLockEnabled(false)
            XCTFail("Expected biometric failure when disabling Vault Lock")
        } catch {
            XCTAssertTrue(vault.biometricLockEnabled)
        }
        XCTAssertEqual(bio.authenticateCalls, callsBeforeFailedDisable + 1)

        bio.shouldSucceed = true
        try await vault.setBiometricLockEnabled(false)
        XCTAssertFalse(vault.biometricLockEnabled)
    }

    func testScenePhasePrivacyVeilAndIdleTimeoutRelock() async throws {
        let vault = VaultCoordinator(
            keychain: InMemoryKeychainStore(),
            biometricAuth: StubBiometricAuth(),
            coreBridge: MockCoreBridge()
        )
        try await vault.setBiometricLockEnabled(true)
        vault.setIdleTimeoutSeconds(60)

        let t0 = Date(timeIntervalSince1970: 1_700_000_000)
        vault.handleScenePhase(active: false, background: true, now: t0)
        XCTAssertTrue(vault.isAppPrivacyVeilActive)
        XCTAssertFalse(vault.isLocked)

        // Return after 30s -> stays unlocked, privacy veil lifts
        vault.handleScenePhase(active: true, background: false, now: t0.addingTimeInterval(30))
        XCTAssertFalse(vault.isLocked)
        XCTAssertFalse(vault.isAppPrivacyVeilActive)

        // Background again and return after 120s -> automatically locks
        vault.handleScenePhase(active: false, background: true, now: t0.addingTimeInterval(40))
        vault.handleScenePhase(active: true, background: false, now: t0.addingTimeInterval(160))
        XCTAssertTrue(vault.isLocked)
        XCTAssertTrue(vault.isAppPrivacyVeilActive)
    }

    func testBackupRejectsOversizedArchiveAndSupportsMergeVsReplaceAndBiometricExport() async throws {
        let keychain = InMemoryKeychainStore()
        let bio = StubBiometricAuth()
        let storage = InMemoryCatalogStorage()
        let bridge = MockCoreBridge()
        let vault = VaultCoordinator(keychain: keychain, biometricAuth: bio, coreBridge: bridge)
        let store = MissionControlStore(catalogStorage: storage, coreBridge: bridge, vault: vault)

        // Oversized > 16 MiB archive must fail closed before FFI decryption
        let oversized = Data(count: VaultCoordinator.maxBackupFileBytes + 1)
        do {
            _ = try await vault.previewBackupArchive(rawBytes: oversized, passphrase: "demo-passphrase-123")
            XCTFail("Expected backupTooLarge error")
        } catch let err as VaultError {
            XCTAssertEqual(err, .backupTooLarge(maxBytes: VaultCoordinator.maxBackupFileBytes))
        }

        // Seed existing host
        try store.upsertHost(SavedHostMetadata(id: "local-1", name: "Local PC", hostname: "192.0.2.1"), secrets: nil)

        // Prepare imported bundle
        let importedHost = SavedHostMetadata(id: "desk-2", name: "Desktop PC", hostname: "198.51.100.2")
        let importedBundle = BackupImportBundle(
            createdAt: "2026-12-29T00:00:00Z",
            appVersion: "0.2.1",
            hostsCount: 1,
            hostsWithSecrets: 1,
            playbooksCount: 2,
            includesHostSecrets: true,
            skippedSandboxHosts: 1,
            hosts: [BackupHostEntryModel(metadata: importedHost, secrets: SavedHostSecrets(passwordOrToken: "VXD-DEMO-BACKUP"))],
            keyDeck: [ShortcutButtonModel(id: "custom-1", label: "Palette", keys: ["ctrl", "shift", "p"])],
            uiLanguage: "de"
        )
        bridge.decryptBackupResult = .success(importedBundle)

        let preview = try await vault.previewBackupArchive(rawBytes: Data("{}".utf8), passphrase: "demo-passphrase-123")
        XCTAssertEqual(preview.skippedSandboxHosts, 1)

        // Merge keeps local-1 + adds desk-2
        let mergedCount = try store.applyBackupImport(preview, mode: .merge)
        XCTAssertEqual(mergedCount, 1)
        XCTAssertEqual(Set(store.hosts.map(\.id)), ["local-1", "desk-2"])
        XCTAssertEqual(try keychain.loadSecrets(forHostId: "desk-2")?.passwordOrToken, "VXD-DEMO-BACKUP")
        XCTAssertEqual(store.uiLanguageBcp47, "de")

        // Replace clears local-1 and keeps only desk-2
        _ = try store.applyBackupImport(preview, mode: .replace)
        XCTAssertEqual(store.hosts.map(\.id), ["desk-2"])

        // Export with secrets requires biometric authentication
        let authBefore = bio.authenticateCalls
        let exported = try await vault.exportEncryptedBackup(
            hosts: store.hosts,
            keyDeck: store.customKeyDeck,
            uiLanguage: store.uiLanguageBcp47,
            includeHostSecrets: true,
            passphrase: "strong-demo-passphrase"
        )
        XCTAssertFalse(exported.isEmpty)
        XCTAssertEqual(bio.authenticateCalls, authBefore + 1)
        XCTAssertEqual(bridge.lastExportPayload?.hosts.first?.secrets.passwordOrToken, "VXD-DEMO-BACKUP")
    }
}
