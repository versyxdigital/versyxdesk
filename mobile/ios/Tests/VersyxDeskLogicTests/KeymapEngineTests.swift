import XCTest
@testable import VersyxDeskLogic

final class KeymapEngineTests: XCTestCase {
    func testWasdStickEightWayAndOuterRingSprintAndReleaseAll() {
        let engine = KeymapRuntimeEngine()

        // Diagonal up-right inside outer ring (< 0.88) -> W + D, no Sprint
        let diag = engine.updateWasdStick(
            controlId: "wasd-1",
            normX: 0.55,
            normY: 0.55,
            upKey: "w",
            downKey: "s",
            leftKey: "a",
            rightKey: "d",
            sprintKey: "shift",
            deadzone: 0.2
        )
        XCTAssertTrue(diag.contains(.keyName(name: "w", pressed: true)))
        XCTAssertTrue(diag.contains(.keyName(name: "d", pressed: true)))
        XCTAssertFalse(diag.contains(.keyName(name: "shift", pressed: true)))

        // Push past 0.88 magnitude -> engages Shift sprint while keeping W+D held
        let sprint = engine.updateWasdStick(
            controlId: "wasd-1",
            normX: 0.0,
            normY: 0.96,
            upKey: "w",
            downKey: "s",
            leftKey: "a",
            rightKey: "d",
            sprintKey: "shift",
            deadzone: 0.2
        )
        XCTAssertTrue(sprint.contains(.keyName(name: "d", pressed: false)))
        XCTAssertTrue(sprint.contains(.keyName(name: "shift", pressed: true)))

        // ReleaseAll guarantees every held key receives key-up cleanly
        let cleanup = engine.releaseAll()
        XCTAssertTrue(cleanup.contains(.keyName(name: "w", pressed: false)))
        XCTAssertTrue(cleanup.contains(.keyName(name: "shift", pressed: false)))
        XCTAssertTrue(engine.releaseAll().isEmpty)
    }

    func testAnalogStickScalesAxesAndSendsNeutralUnplugOnReleaseAll() {
        let engine = KeymapRuntimeEngine()
        let moved = engine.updateAnalogStick(side: .left, normX: 1.0, normY: -1.0, deadzone: 0.1)
        guard case .gamepadReport(let report)? = moved.first else {
            return XCTFail("Expected gamepadReport")
        }
        XCTAssertTrue(report.connected)
        XCTAssertGreaterThan(report.thumbLx, 20_000)
        XCTAssertLessThan(report.thumbLy, -20_000)

        let cleanup = engine.releaseAll()
        guard case .gamepadReport(let unplug)? = cleanup.first else {
            return XCTFail("Expected neutral unplug report")
        }
        XCTAssertFalse(unplug.connected)
        XCTAssertEqual(unplug.thumbLx, 0)
        XCTAssertEqual(unplug.thumbLy, 0)
        XCTAssertEqual(unplug.buttons, 0)
    }

    func testRadialMenuSelectionDeadzoneAndReleaseTrigger() {
        let engine = KeymapRuntimeEngine()
        let slices = [
            KeymapRadialSliceModel(label: "Top", action: .keyChord(keys: ["1"])),
            KeymapRadialSliceModel(label: "Right", action: .keyChord(keys: ["2"])),
            KeymapRadialSliceModel(label: "Bottom", action: .keyChord(keys: ["3"])),
            KeymapRadialSliceModel(label: "Left", action: .keyChord(keys: ["4"]))
        ]

        engine.beginRadialMenu(controlId: "rad-1")
        XCTAssertNil(engine.updateRadialSelection(controlId: "rad-1", dx: 5, dy: 5, sliceCount: 4))
        XCTAssertEqual(engine.updateRadialSelection(controlId: "rad-1", dx: 0, dy: 60, sliceCount: 4), 0)
        XCTAssertEqual(engine.updateRadialSelection(controlId: "rad-1", dx: 60, dy: 0, sliceCount: 4), 1)
        XCTAssertEqual(engine.updateRadialSelection(controlId: "rad-1", dx: 0, dy: -60, sliceCount: 4), 2)
        XCTAssertEqual(engine.updateRadialSelection(controlId: "rad-1", dx: -60, dy: 0, sliceCount: 4), 3)

        let fired = engine.endRadialMenu(controlId: "rad-1", slices: slices)
        XCTAssertEqual(fired, [.hotkey(keys: ["4"])])

        // Cancelled radial gesture clears selection without firing
        engine.beginRadialMenu(controlId: "rad-2")
        XCTAssertEqual(engine.updateRadialSelection(controlId: "rad-2", dx: 60, dy: 0, sliceCount: 4), 1)
        engine.cancelRadialMenu(controlId: "rad-2")
        XCTAssertTrue(engine.endRadialMenu(controlId: "rad-2", slices: slices).isEmpty)
    }

    func testTouchLookResidualAccumulationPreservesSubPixelMicroAim() {
        let engine = KeymapRuntimeEngine()
        // 0.2 pt * 1.0 * 2.2 = 0.44 px per tick -> first two ticks accumulate 0.88 -> third emits 1 px!
        XCTAssertTrue(engine.handleTouchLookDrag(deltaPointsX: 0.2, deltaPointsY: 0, sensitivity: 1.0, invertY: false).isEmpty)
        XCTAssertTrue(engine.handleTouchLookDrag(deltaPointsX: 0.2, deltaPointsY: 0, sensitivity: 1.0, invertY: false).isEmpty)
        let third = engine.handleTouchLookDrag(deltaPointsX: 0.2, deltaPointsY: 0, sensitivity: 1.0, invertY: false)
        XCTAssertEqual(third, [.relativeMouse(dx: 1, dy: 0, buttonMask: 0)])
        engine.resetTouchLookResiduals()
    }

    func testTouchLookInvertYAndToggleHoldButton() {
        let engine = KeymapRuntimeEngine()
        let look = engine.handleTouchLookDrag(deltaPointsX: 10, deltaPointsY: 10, sensitivity: 1.0, invertY: true)
        XCTAssertEqual(look, [.relativeMouse(dx: 22, dy: -22, buttonMask: 0)])

        // Toggle-hold latches on first press and releases on second press
        let latch = engine.handleActionControl(
            controlId: "btn-crouch",
            action: .keyChord(keys: ["c"]),
            pressed: true,
            toggleHold: true
        )
        XCTAssertEqual(latch, [.keyName(name: "c", pressed: true)])
        XCTAssertTrue(engine.latchedToggleButtons.contains("btn-crouch"))

        // Key-up does NOT release a toggle-hold button
        let ignoreUp = engine.handleActionControl(
            controlId: "btn-crouch",
            action: .keyChord(keys: ["c"]),
            pressed: false,
            toggleHold: true
        )
        XCTAssertTrue(ignoreUp.isEmpty)

        // Second tap unlatches cleanly
        let unlatch = engine.handleActionControl(
            controlId: "btn-crouch",
            action: .keyChord(keys: ["c"]),
            pressed: true,
            toggleHold: true
        )
        XCTAssertEqual(unlatch, [.keyName(name: "c", pressed: false)])
        XCTAssertFalse(engine.latchedToggleButtons.contains("btn-crouch"))
    }

    @MainActor
    func testKeymapProfileStoreHostBindingAndJsonRoundTrip() throws {
        let storage = InMemoryKeymapStorage()
        let bridge = MockCoreBridge()
        let store = KeymapProfileStore(storage: storage, coreBridge: bridge)

        XCTAssertEqual(store.profiles.count, 1)
        let custom = try store.createBlankProfile(name: "RPG Profile", hostId: "host-01")
        XCTAssertEqual(store.preferredProfile(forHostId: "host-01")?.id, custom.id)

        let json = try store.exportProfileJson(id: custom.id)
        let reimported = try store.importProfileJson(json)
        XCTAssertEqual(reimported.name, "RPG Profile")
        XCTAssertGreaterThanOrEqual(storage.saveCount, 2)
    }
}
