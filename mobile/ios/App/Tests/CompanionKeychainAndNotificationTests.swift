import XCTest
@testable import VersyxDesk
import VersyxDeskLogic

final class CompanionKeychainAndNotificationTests: XCTestCase {
    private var store: KeychainVaultStore!

    override func setUp() {
        super.setUp()
        store = KeychainVaultStore(service: "digital.versyx.versyxdesk.tests.companion.\(UUID().uuidString)")
    }

    override func tearDown() {
        try? store.deleteAllSecrets()
        super.tearDown()
    }

    func testCompanionSecretsRoundTripIsolatedFromHostSecrets() throws {
        let companionId = "comp-demo-01"
        let secrets = SavedCompanionSecrets(
            deviceToken: "VXDC-DEMO-1234-5678-ABCD-EFGH",
            sshPassword: "demo-ssh-pass"
        )

        try store.saveCompanionSecrets(secrets, forCompanionId: companionId)
        let loaded = try store.loadCompanionSecrets(forCompanionId: companionId)
        XCTAssertEqual(loaded, secrets)

        // Host namespace must NOT see companion secrets
        XCTAssertNil(try store.loadSecrets(forHostId: companionId))

        // Update in place
        let rotated = SavedCompanionSecrets(deviceToken: "VXDC-DEMO-9999-8888-7777-6666")
        try store.saveCompanionSecrets(rotated, forCompanionId: companionId)
        XCTAssertEqual(try store.loadCompanionSecrets(forCompanionId: companionId), rotated)

        try store.deleteCompanionSecrets(forCompanionId: companionId)
        XCTAssertNil(try store.loadCompanionSecrets(forCompanionId: companionId))
    }

    func testRedactedNotificationBodiesNeverLeakHostnamesWatchersOrSecrets() {
        let approval = CompanionNotificationService.redactedApprovalContent(
            title: "AI Approval Required",
            hostName: "Workstation-01\nSECRET=DO_NOT_SHOW"
        )
        XCTAssertEqual(approval.title, "AI Approval Required")
        XCTAssertFalse(approval.body.contains("Workstation-01"))
        XCTAssertFalse(approval.body.contains("SECRET"))
        XCTAssertFalse(approval.body.contains("\n"))
        XCTAssertTrue(approval.body.contains("Open VersyxDesk"))

        let watcher = CompanionNotificationService.redactedWatcherContent(
            title: "Region Watcher Alert",
            watcherName: "Deploy Banner",
            hostName: "Build-PC"
        )
        XCTAssertEqual(watcher.title, "Region Watcher Alert")
        XCTAssertFalse(watcher.body.contains("Deploy Banner"))
        XCTAssertFalse(watcher.body.contains("Build-PC"))
        XCTAssertTrue(watcher.body.contains("Open VersyxDesk"))
    }
}
