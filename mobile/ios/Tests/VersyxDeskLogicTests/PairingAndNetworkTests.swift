import XCTest
@testable import VersyxDeskLogic

final class PairingAndNetworkTests: XCTestCase {
    func testTailscaleAndLanClassification() {
        XCTAssertTrue(TailscaleClassifier.isTailscaleAddress("100.64.0.1"))
        XCTAssertTrue(TailscaleClassifier.isTailscaleAddress("100.127.255.254"))
        XCTAssertTrue(TailscaleClassifier.isTailscaleAddress("workstation.tail1234.ts.net"))
        XCTAssertTrue(TailscaleClassifier.isTailscaleAddress("[fd7a:115c:a1e0::1]"))

        XCTAssertFalse(TailscaleClassifier.isTailscaleAddress("100.63.255.255"))
        XCTAssertFalse(TailscaleClassifier.isTailscaleAddress("100.128.0.1"))
        XCTAssertFalse(TailscaleClassifier.isTailscaleAddress("192.0.2.10"))

        XCTAssertTrue(TailscaleClassifier.isPrivateLanAddress("studio.local"))
        XCTAssertFalse(TailscaleClassifier.isPrivateLanAddress("203.0.113.10"))
    }

    func testMacAndSha256Normalization() {
        XCTAssertEqual(TailscaleClassifier.normalizeMacAddress("aa-bb-cc-dd-ee-ff"), "AA:BB:CC:DD:EE:FF")
        XCTAssertEqual(TailscaleClassifier.normalizeMacAddress("001122334455"), "00:11:22:33:44:55")
        XCTAssertNil(TailscaleClassifier.normalizeMacAddress("ZZ:BB:CC:DD:EE:FF"))

        let hex64 = String(repeating: "ab", count: 32)
        XCTAssertEqual(TailscaleClassifier.normalizeSha256Hex("SHA256:\(hex64.uppercased())"), hex64)
        XCTAssertNil(TailscaleClassifier.normalizeSha256Hex("abcd"))
    }

    func testPairingExpiryBadgeFormatting() {
        let now = Date(timeIntervalSince1970: 1_700_000_000)
        let expired = ParsedHostPairing(host: "192.0.2.10", port: 4685, expiresAtUnix: 1_699_999_900)
        XCTAssertTrue(expired.isExpired(now: now))
        XCTAssertEqual(expired.expiryBadgeText(now: now), "Expired link")

        let soon = ParsedHostPairing(host: "192.0.2.10", port: 4685, expiresAtUnix: 1_700_002_520)
        XCTAssertFalse(soon.isExpired(now: now))
        XCTAssertEqual(soon.expiryBadgeText(now: now), "Expires in 42m")
    }

    func testL10nSinglePassInterpolationDoesNotReExpandValues() {
        let result = L10n.interpolate(
            template: "Host {name} ({count})",
            args: [("name", "{count}"), ("count", "4")]
        )
        XCTAssertEqual(result, "Host {count} (4)")
    }
}
