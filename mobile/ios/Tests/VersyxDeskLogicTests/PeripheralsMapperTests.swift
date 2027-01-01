import XCTest
@testable import VersyxDeskLogic

final class PeripheralsMapperTests: XCTestCase {
    func testHardwareKeyboardHidMappingAndPointerUnlockChord() {
        XCTAssertEqual(HardwareKeyboardMapper.keyName(forHidUsage: 0x04), "a")
        XCTAssertEqual(HardwareKeyboardMapper.keyName(forHidUsage: 0x1D), "z")
        XCTAssertEqual(HardwareKeyboardMapper.keyName(forHidUsage: 0x28), "enter")
        XCTAssertEqual(HardwareKeyboardMapper.keyName(forHidUsage: 0x3A), "f1")
        XCTAssertEqual(HardwareKeyboardMapper.keyName(forHidUsage: 0x45), "f12")
        XCTAssertEqual(HardwareKeyboardMapper.keyName(forHidUsage: 0xE0), "ctrl")
        XCTAssertEqual(HardwareKeyboardMapper.keyName(forHidUsage: 0xE2), "alt")

        let mapper = HardwareKeyboardMapper()
        let c1 = mapper.handleKey(hidUsage: 0xE0, pressed: true, pointerLocked: true)
        XCTAssertEqual(c1.keyName, "ctrl")
        XCTAssertFalse(c1.triggeredPointerUnlock)

        let c2 = mapper.handleKey(hidUsage: 0xE2, pressed: true, pointerLocked: true)
        XCTAssertEqual(c2.keyName, "alt")
        XCTAssertFalse(c2.triggeredPointerUnlock)

        // Pressing G while Ctrl+Alt held and pointerLocked -> local pointer unlock escape!
        let escape = mapper.handleKey(hidUsage: 0x0A, pressed: true, pointerLocked: true)
        XCTAssertNil(escape.keyName)
        XCTAssertTrue(escape.triggeredPointerUnlock)

        let released = mapper.releaseAll()
        XCTAssertEqual(released.count, 3) // alt, ctrl, g
        XCTAssertTrue(released.allSatisfy { !$0.pressed })
    }

    func testGamepadSlotsBitmaskAndFallbackKeymap() {
        let mapper = GamepadInputMapper(stickDeadzone: 0.1)
        XCTAssertEqual(mapper.assignSlot(forDeviceId: "pad-a"), 0)
        XCTAssertEqual(mapper.assignSlot(forDeviceId: "pad-b"), 1)
        XCTAssertEqual(mapper.assignSlot(forDeviceId: "pad-c"), 2)
        XCTAssertEqual(mapper.assignSlot(forDeviceId: "pad-d"), 3)
        XCTAssertNil(mapper.assignSlot(forDeviceId: "pad-overflow"))

        let snap = PhysicalGamepadSnapshot(
            dpadUp: true,
            buttonA: true,
            buttonY: true,
            leftShoulder: true,
            rightTrigger: 1.0,
            leftStickX: 0.8,
            leftStickY: -0.5
        )
        let report = mapper.buildReport(slot: 0, snapshot: snap)
        XCTAssertEqual(report.buttons & 0x0800, 0, "Reserved bit 11 must always be masked out")
        XCTAssertEqual(report.buttons & GamepadInputMapper.btnA, GamepadInputMapper.btnA)
        XCTAssertEqual(report.buttons & GamepadInputMapper.btnY, GamepadInputMapper.btnY)
        XCTAssertEqual(report.rightTrigger, 255)
        XCTAssertGreaterThan(report.thumbLx, 20_000)

        // Fallback maps physical controller into WASD/Space/LMB cleanly
        let fallback = mapper.mapFallbackKeymapActions(snapshot: snap)
        XCTAssertTrue(fallback.contains(.keyName(name: "w", pressed: true)))
        XCTAssertTrue(fallback.contains(.keyName(name: "space", pressed: true)))
        XCTAssertTrue(fallback.contains(.mouseButton(mask: 0x01)))

        let unplug = mapper.removeDevice("pad-a")
        XCTAssertEqual(unplug?.slot, 0)
        XCTAssertEqual(unplug?.connected, false)
    }

    func testApplePencilSphericalTiltPressureAndEraserFlags() {
        // Perpendicular stylus (altitude = pi/2) -> tilt (0, 0)
        let perp = ApplePencilMapper.computeTiltDegrees(altitudeRadians: .pi / 2.0, azimuthRadians: 0)
        XCTAssertEqual(perp.tiltX, 0)
        XCTAssertEqual(perp.tiltY, 0)

        // 45° tilt along +X (azimuth = 0) -> tiltX ~ +45°, tiltY ~ 0°
        let tilted = ApplePencilMapper.computeTiltDegrees(altitudeRadians: .pi / 4.0, azimuthRadians: 0)
        XCTAssertEqual(tilted.tiltX, 45)
        XCTAssertEqual(tilted.tiltY, 0)

        let ev = ApplePencilMapper.makePenEvent(
            monitorIndex: 0,
            desktopX: 640,
            desktopY: 360,
            phase: .move,
            force: 2.0,
            maximumPossibleForce: 4.0,
            altitudeAngleRadians: .pi / 4.0,
            azimuthAngleRadians: .pi / 2.0,
            rollAngleRadians: .pi,
            barrelPressed: true,
            eraserActive: true
        )
        XCTAssertEqual(ev.pressure, 512)
        XCTAssertEqual(ev.rotation, 180)
        XCTAssertEqual(ev.penFlags & PenEventModel.flagBarrel, PenEventModel.flagBarrel)
        XCTAssertEqual(ev.penFlags & PenEventModel.flagEraser, PenEventModel.flagEraser)
        XCTAssertEqual(ev.penFlags & PenEventModel.flagInverted, PenEventModel.flagInverted)
    }
}
