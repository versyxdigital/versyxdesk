import XCTest
@testable import VersyxDeskLogic

final class PowerUserLogicTests: XCTestCase {
    func testClipboardHashTrackerSuppressesRemoteEchoes() {
        var tracker = ClipboardHashTracker()

        tracker.recordRemoteText("hello remote")
        XCTAssertFalse(tracker.shouldSendLocalText("hello remote"), "Remote text echo must be suppressed")
        XCTAssertTrue(tracker.shouldSendLocalText("edited locally"))
        XCTAssertFalse(tracker.shouldSendLocalText("edited locally"), "Duplicate local send must be suppressed")

        let digest = String(repeating: "f", count: 64)
        tracker.recordRemoteImageHash(digest)
        XCTAssertFalse(tracker.shouldSendLocalImageHash(digest))
        XCTAssertTrue(tracker.shouldSendLocalImageHash(String(repeating: "e", count: 64)))
    }

    func testTerminalGridLayoutClampingAndCalculation() {
        let normal = TerminalGridLayout.compute(
            availableWidth: 576,
            availableHeight: 372,
            cellWidth: 7.0,
            cellHeight: 15.0
        )
        XCTAssertEqual(normal.cols, 80)
        XCTAssertEqual(normal.rows, 24)

        let tiny = TerminalGridLayout.compute(
            availableWidth: 20,
            availableHeight: 20,
            cellWidth: 7.0,
            cellHeight: 15.0
        )
        XCTAssertEqual(tiny.cols, TerminalGridLayout.minCols)
        XCTAssertEqual(tiny.rows, TerminalGridLayout.minRows)

        let huge = TerminalGridLayout.compute(
            availableWidth: 50_000,
            availableHeight: 50_000,
            cellWidth: 7.0,
            cellHeight: 15.0
        )
        XCTAssertEqual(huge.cols, TerminalGridLayout.maxCols)
        XCTAssertEqual(huge.rows, TerminalGridLayout.maxRows)
    }

    func testDisplayMatchCalculatorProducesEvenClampedResolutionAndDpi() {
        let iphoneLandscape = DisplayMatchCalculator.computeMatch(
            viewportPointsWidth: 844,
            viewportPointsHeight: 390,
            screenScale: 3.0
        )
        XCTAssertEqual(iphoneLandscape.width % 2, 0)
        XCTAssertEqual(iphoneLandscape.height % 2, 0)
        XCTAssertGreaterThanOrEqual(iphoneLandscape.width, DisplayMatchCalculator.minWidth)
        XCTAssertGreaterThanOrEqual(iphoneLandscape.height, DisplayMatchCalculator.minHeight)
        XCTAssertLessThanOrEqual(iphoneLandscape.width, DisplayMatchCalculator.maxWidth)
        XCTAssertLessThanOrEqual(iphoneLandscape.height, DisplayMatchCalculator.maxHeight)
        XCTAssertEqual(iphoneLandscape.dpiScalePct, 175)

        let ipad = DisplayMatchCalculator.computeMatch(
            viewportPointsWidth: 1194,
            viewportPointsHeight: 834,
            screenScale: 2.0
        )
        XCTAssertEqual(ipad.width % 2, 0)
        XCTAssertEqual(ipad.height % 2, 0)
        XCTAssertEqual(ipad.dpiScalePct, 150)
    }

    func testScopedTokenOwnerGatingAndShareUploadUrlParsing() async throws {
        var guestCaps = SessionCapabilitiesModel(tokenRole: .supportGuest, inputAllowed: true)
        XCTAssertFalse(guestCaps.isOwnerScope)
        XCTAssertFalse(guestCaps.isViewOnly)

        guestCaps.tokenRole = .viewOnly
        XCTAssertTrue(guestCaps.isViewOnly)

        let ownerCaps = SessionCapabilitiesModel(tokenRole: .owner, inputAllowed: true)
        XCTAssertTrue(ownerCaps.isOwnerScope)

        let bridge = MockCoreBridge()
        let vault = await MainActor.run {
            VaultCoordinator(keychain: InMemoryKeychainStore(), biometricAuth: StubBiometricAuth(), coreBridge: bridge)
        }
        let store = await MainActor.run {
            MissionControlStore(catalogStorage: InMemoryCatalogStorage(), coreBridge: bridge, vault: vault)
        }

        let validOk = await MainActor.run {
            store.handleIncomingUrl(URL(string: "versyxdesk://share-upload?batch=batch_2026_01")!)
        }
        XCTAssertTrue(validOk)
        let pending = await MainActor.run { store.pendingShareBatchId }
        XCTAssertEqual(pending, "batch_2026_01")

        // Path traversal in batch ID must be rejected
        let badOk = await MainActor.run {
            store.handleIncomingUrl(URL(string: "versyxdesk://share-upload?batch=../../etc/passwd")!)
        }
        XCTAssertFalse(badOk)
    }
}
