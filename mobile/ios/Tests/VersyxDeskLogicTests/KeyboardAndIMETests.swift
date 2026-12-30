import XCTest
@testable import VersyxDeskLogic

final class KeyboardAndIMETests: XCTestCase {
    func testStickyModifierThreeStateCycleAndReleaseHygiene() {
        var sticky = StickyModifierState()

        // Tap 1: off -> oneShot (emits key down)
        XCTAssertEqual(sticky.toggle(.ctrl), [KeyPressEvent(keyName: "ctrl", pressed: true)])
        XCTAssertEqual(sticky.state(of: .ctrl), .oneShot)

        // Regular key press releases oneShot modifier automatically
        XCTAssertEqual(
            sticky.pressRegularKey("c"),
            [
                KeyPressEvent(keyName: "c", pressed: true),
                KeyPressEvent(keyName: "c", pressed: false),
                KeyPressEvent(keyName: "ctrl", pressed: false)
            ]
        )
        XCTAssertEqual(sticky.state(of: .ctrl), .off)

        // Tap 1 -> oneShot, Tap 2 -> locked (stays held across regular keys)
        _ = sticky.toggle(.shift)
        XCTAssertEqual(sticky.toggle(.shift), [])
        XCTAssertEqual(sticky.state(of: .shift), .locked)

        let rightEvents = sticky.pressRegularKey("right")
        XCTAssertEqual(rightEvents.count, 2) // shift stays held!
        XCTAssertEqual(sticky.state(of: .shift), .locked)

        // releaseAll emits clean key-up for all active modifiers
        _ = sticky.toggle(.alt)
        let cleanup = sticky.releaseAll()
        XCTAssertEqual(
            cleanup,
            [
                KeyPressEvent(keyName: "shift", pressed: false),
                KeyPressEvent(keyName: "alt", pressed: false)
            ]
        )
        XCTAssertFalse(sticky.hasActiveModifiers)
    }

    func testIMECommitParserHandlesComposingCjkEuropeanBackspaceAndStickyChords() {
        // Active CJK / dead-key composition must NEVER emit partial characters
        XCTAssertTrue(
            IMECommitParser.parseCommittedBuffer("\(IMECommitParser.sentinel)にほん", isComposing: true, hasActiveStickyModifiers: false).isEmpty
        )

        // Committed Japanese, Chinese, Korean, Polish, and Cyrillic text flushes cleanly
        let cjk = IMECommitParser.parseCommittedBuffer("\(IMECommitParser.sentinel)日本語テスト", isComposing: false, hasActiveStickyModifiers: false)
        XCTAssertEqual(cjk, [.unicodeText("日本語テスト")])

        let euro = IMECommitParser.parseCommittedBuffer("\(IMECommitParser.sentinel)Zażółć gęślą jaźń", isComposing: false, hasActiveStickyModifiers: false)
        XCTAssertEqual(euro, [.unicodeText("Zażółć gęślą jaźń")])

        // Deleting sentinel emits Backspace even on an empty field
        XCTAssertEqual(
            IMECommitParser.parseCommittedBuffer("", isComposing: false, hasActiveStickyModifiers: false),
            [.backspace(count: 1)]
        )

        // Embedded newline / tab splits cleanly
        let multiline = IMECommitParser.parseCommittedBuffer("\(IMECommitParser.sentinel)hello\nworld\t!", isComposing: false, hasActiveStickyModifiers: false)
        XCTAssertEqual(multiline, [.unicodeText("hello"), .keyName("enter"), .unicodeText("world"), .keyName("tab"), .unicodeText("!")])

        // Single ASCII character while Ctrl/Alt/Win sticky modifier is armed dispatches as modifiedKey
        let chord = IMECommitParser.parseCommittedBuffer("\(IMECommitParser.sentinel)v", isComposing: false, hasActiveStickyModifiers: true)
        XCTAssertEqual(chord, [.modifiedKey(keyName: "v")])
    }
}
