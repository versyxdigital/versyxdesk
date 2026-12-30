import XCTest
@testable import VersyxDeskLogic

final class TrackpadAndDirectTouchTests: XCTestCase {
    func testMouseButtonBitmasksMatchRfbAndNativeV2Contract() {
        // Verified against crates/versyxdesk-host/src/input.rs: L=0x01, M=0x02, R=0x04, X1=0x08, X2=0x10
        XCTAssertEqual(MouseButtonMask.left.absoluteMask, 0x01)
        XCTAssertEqual(MouseButtonMask.middle.absoluteMask, 0x02)
        XCTAssertEqual(MouseButtonMask.right.absoluteMask, 0x04)
        XCTAssertEqual(MouseButtonMask.x1.relativeMask, 0x08)
        XCTAssertEqual(MouseButtonMask.x2.relativeMask, 0x10)
    }

    func testTrackpadTapsDragLockAndRelativeVsAbsoluteFallback() {
        let engine = TrackpadGestureEngine(desktopWidth: 1920, desktopHeight: 1080, relativeMouseSupported: true)

        // Single tap -> LMB down + up (0x01 -> 0x00)
        XCTAssertEqual(
            engine.handleSingleTap(),
            [.relativeMove(dx: 0, dy: 0, buttonMask: 0x01), .relativeMove(dx: 0, dy: 0, buttonMask: 0x00)]
        )

        // Two-finger tap -> RMB down + up (0x04 -> 0x00)
        XCTAssertEqual(
            engine.handleTwoFingerTap(),
            [.relativeMove(dx: 0, dy: 0, buttonMask: 0x04), .relativeMove(dx: 0, dy: 0, buttonMask: 0x00)]
        )

        // Drag-lock holds 0x01 across movement until tapped or released
        XCTAssertEqual(engine.setDragLock(true), [.relativeMove(dx: 0, dy: 0, buttonMask: 0x01)])
        let moveActions = engine.handlePan(deltaPointsX: 20, deltaPointsY: 10, dtSeconds: 0.016)
        guard case .relativeMove(let dx, let dy, let mask) = moveActions.first else {
            return XCTFail("Expected relativeMove")
        }
        XCTAssertGreaterThan(dx, 0)
        XCTAssertGreaterThan(dy, 0)
        XCTAssertEqual(mask, 0x01)

        // Tap releases drag-lock cleanly
        XCTAssertEqual(engine.handleSingleTap(), [.relativeMove(dx: 0, dy: 0, buttonMask: 0x00)])
        XCTAssertFalse(engine.isDragLocked)

        // RDP/VNC fallback emits absolute moves
        engine.relativeMouseSupported = false
        let absActions = engine.handlePan(deltaPointsX: 10, deltaPointsY: 0, dtSeconds: 0.016)
        guard case .absoluteMove(_, _, let absMask) = absActions.first else {
            return XCTFail("Expected absoluteMove for non-relative host")
        }
        XCTAssertEqual(absMask, 0x00)

        // View-Only blocks all input
        engine.inputAllowed = false
        XCTAssertTrue(engine.handleSingleTap().isEmpty)
        XCTAssertTrue(engine.handleScroll(deltaPointsX: 0, deltaPointsY: 30).isEmpty)
    }

    func testDirectTouchSupportsTenContactsAndFallbackMouseMode() {
        let engine = DirectTouchEngine(touchInputSupported: true, inputAllowed: true)

        // 12 simultaneous touches must cap at 10 (`MAX_TOUCH_CONTACTS_PER_EVENT`)
        let twelveTouches = (1...12).map { i in
            RawTouchSample(
                touchKey: i,
                phase: .down,
                desktopX: Int32(i * 100),
                desktopY: 400,
                contactRadiusPx: 10,
                normalizedPressure: 1.5 // over-range must clamp to 1024
            )
        }
        let actions = engine.processTouches(twelveTouches)
        guard case .nativeTouch(let contacts) = actions.first else {
            return XCTFail("Expected nativeTouch")
        }
        XCTAssertEqual(contacts.count, 10)
        XCTAssertEqual(contacts[0].flags, TouchContactFlag.primary.rawValue | TouchContactFlag.confidence.rawValue)
        XCTAssertEqual(contacts[1].flags, TouchContactFlag.confidence.rawValue)
        XCTAssertEqual(contacts[0].pressure, TouchContactModel.maxPressure)

        // Lifting primary finger promotes next active finger cleanly
        _ = engine.processTouches([RawTouchSample(touchKey: 1, phase: .up, desktopX: 100, desktopY: 400)])
        XCTAssertEqual(engine.activeContactCount, 9)

        // Cancel cleans up remaining contacts
        let cancel = engine.cancelAllTouches()
        guard case .nativeTouch(let cancelled) = cancel.first else {
            return XCTFail("Expected cancel batch")
        }
        XCTAssertEqual(cancelled.count, 9)
        XCTAssertEqual(engine.activeContactCount, 0)

        // Fallback mode for RDP / VNC
        let rdpEngine = DirectTouchEngine(touchInputSupported: false, inputAllowed: true)
        XCTAssertEqual(
            rdpEngine.processTouches([RawTouchSample(touchKey: 7, phase: .down, desktopX: 300, desktopY: 200)]),
            [.fallbackMouse(x: 300, y: 200, buttonMask: 0x01)]
        )
        XCTAssertEqual(
            rdpEngine.emitFallbackRightClick(desktopX: 300, desktopY: 200),
            [.fallbackMouse(x: 300, y: 200, buttonMask: 0x04), .fallbackMouse(x: 300, y: 200, buttonMask: 0x00)]
        )
    }
}
