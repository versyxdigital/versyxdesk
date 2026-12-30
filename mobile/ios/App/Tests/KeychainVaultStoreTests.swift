import XCTest
@testable import VersyxDesk
@testable import VersyxDeskLogic

final class KeychainVaultStoreTests: XCTestCase {
    func testKeychainSaveUpdateLoadAndDeleteRoundTrip() throws {
        let store = KeychainVaultStore(service: "digital.versyx.versyxdesk.tests.\(UUID().uuidString)")
        defer { try? store.deleteAllSecrets() }

        let initial = SavedHostSecrets(
            passwordOrToken: "VXD-DEMO-KEYCHAIN-1",
            sshPassword: nil,
            sshPrivateKeyPem: "-----BEGIN OPENSSH PRIVATE KEY-----\nDEMO\n-----END OPENSSH PRIVATE KEY-----",
            sshKeyPassphrase: "demo-passphrase"
        )
        try store.saveSecrets(initial, forHostId: "host-a")

        let loaded = try store.loadSecrets(forHostId: "host-a")
        XCTAssertEqual(loaded, initial)

        let updated = SavedHostSecrets(passwordOrToken: "VXD-DEMO-KEYCHAIN-2")
        try store.saveSecrets(updated, forHostId: "host-a")
        XCTAssertEqual(try store.loadSecrets(forHostId: "host-a"), updated)

        try store.deleteSecrets(forHostId: "host-a")
        XCTAssertNil(try store.loadSecrets(forHostId: "host-a"))
    }
}
