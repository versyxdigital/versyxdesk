import Foundation

public enum KeymapRuntimeAction: Equatable, Sendable {
    case keyName(name: String, pressed: Bool)
    case hotkey(keys: [String])
    case mouseButton(mask: UInt8)
    case mouseWheel(deltaY: Int16, deltaX: Int16)
    case relativeMouse(dx: Int32, dy: Int32, buttonMask: UInt8)
    case gamepadReport(GamepadReportModel)
}

/// Pure-Swift runtime engine translating simultaneous multi-touch gaming overlay controls
/// (WASD stick, Analog stick, D-Pad, Key buttons, Radial menus, Touch-Look pads) into clean
/// Versyx Native v2 keyboard, relative mouse, and XUSB `0x3E` gamepad actions.
/// Guarantees deterministic key-up / neutral-gamepad hygiene on `releaseAll()`.
public final class KeymapRuntimeEngine {
    public var inputAllowed: Bool = true
    public private(set) var latchedToggleButtons: Set<String> = []

    private var activeWasdKeys: [String: Set<String>] = [:] // controlId -> held key names
    private var activeButtonKeys: [String: [String]] = [:] // controlId -> held key chord
    private var activeMouseButtons: [String: UInt8] = [:] // controlId -> button mask
    private var activeGamepadButtons: [String: UInt16] = [:] // controlId -> XUSB bits
    private var activeLeftTriggerSources: Set<String> = []
    private var activeRightTriggerSources: Set<String> = []
    private var leftStickX: Int16 = 0
    private var leftStickY: Int16 = 0
    private var rightStickX: Int16 = 0
    private var rightStickY: Int16 = 0
    private var gamepadConnected: Bool = false
    private var gamepadSeq: UInt16 = 0
    private var activeRadialControlId: String?
    private var activeRadialSliceIndex: Int?
    private var touchLookResidualX: Float = 0
    private var touchLookResidualY: Float = 0

    public init(inputAllowed: Bool = true) {
        self.inputAllowed = inputAllowed
    }

    public var currentMouseButtonMask: UInt8 {
        activeMouseButtons.values.reduce(0) { $0 | $1 }
    }

    public var currentGamepadButtons: UInt16 {
        activeGamepadButtons.values.reduce(0) { $0 | $1 } & GamepadReportModel.validButtonsMask
    }

    // MARK: - 1. WASD 8-Way Virtual Stick (with outer-ring Sprint hysteresis)

    public func updateWasdStick(
        controlId: String,
        normX: Float, // -1...1 (+right)
        normY: Float, // -1...1 (+up)
        upKey: String,
        downKey: String,
        leftKey: String,
        rightKey: String,
        sprintKey: String?,
        deadzone: Float
    ) -> [KeymapRuntimeAction] {
        guard inputAllowed else { return [] }
        let dz = max(0.05, min(deadzone, 0.85))
        let mag = hypot(normX, normY)
        var desired: Set<String> = []

        if mag >= dz {
            let axisThreshold = dz * 0.72
            if normY > axisThreshold { desired.insert(upKey) }
            if normY < -axisThreshold { desired.insert(downKey) }
            if normX < -axisThreshold { desired.insert(leftKey) }
            if normX > axisThreshold { desired.insert(rightKey) }
            if let sprintKey, !sprintKey.isEmpty, mag >= 0.88 {
                desired.insert(sprintKey)
            }
        }

        return applyKeySetDelta(controlId: controlId, desired: desired)
    }

    public func releaseWasdStick(controlId: String) -> [KeymapRuntimeAction] {
        applyKeySetDelta(controlId: controlId, desired: [])
    }

    // MARK: - 2. Analog Thumbstick (`0x3E GamepadEvent` Left / Right Stick)

    public func updateAnalogStick(
        side: KeymapStickSideModel,
        normX: Float, // -1...1 (+right)
        normY: Float, // -1...1 (+up)
        deadzone: Float
    ) -> [KeymapRuntimeAction] {
        guard inputAllowed else { return [] }
        let dz = max(0.0, min(deadzone, 0.8))
        let mag = hypot(normX, normY)
        let scaledX: Float
        let scaledY: Float
        if mag < dz || mag < 0.0001 {
            scaledX = 0
            scaledY = 0
        } else {
            let rescaled = min(1.0, (mag - dz) / max(0.001, 1.0 - dz))
            scaledX = (normX / mag) * rescaled
            scaledY = (normY / mag) * rescaled
        }

        let ix = Self.floatToThumbAxis(scaledX)
        let iy = Self.floatToThumbAxis(scaledY)
        switch side {
        case .left:
            if ix == leftStickX && iy == leftStickY && gamepadConnected { return [] }
            leftStickX = ix
            leftStickY = iy
        case .right:
            if ix == rightStickX && iy == rightStickY && gamepadConnected { return [] }
            rightStickX = ix
            rightStickY = iy
        }
        gamepadConnected = true
        return [.gamepadReport(buildGamepadReport())]
    }

    public func releaseAnalogStick(side: KeymapStickSideModel) -> [KeymapRuntimeAction] {
        switch side {
        case .left:
            if leftStickX == 0 && leftStickY == 0 { return [] }
            leftStickX = 0
            leftStickY = 0
        case .right:
            if rightStickX == 0 && rightStickY == 0 { return [] }
            rightStickX = 0
            rightStickY = 0
        }
        guard gamepadConnected else { return [] }
        return [.gamepadReport(buildGamepadReport())]
    }

    // MARK: - 3. Key / Action Button (Press / Release / Toggle-Hold)

    public func handleActionControl(
        controlId: String,
        action: KeymapActionModel,
        pressed: Bool,
        toggleHold: Bool = false
    ) -> [KeymapRuntimeAction] {
        guard inputAllowed else { return [] }
        if toggleHold {
            guard pressed else { return [] }
            let nowLatched: Bool
            if latchedToggleButtons.contains(controlId) {
                latchedToggleButtons.remove(controlId)
                nowLatched = false
            } else {
                latchedToggleButtons.insert(controlId)
                nowLatched = true
            }
            return applyAction(controlId: controlId, action: action, active: nowLatched)
        }
        return applyAction(controlId: controlId, action: action, active: pressed)
    }

    // MARK: - 4. Radial Menu (`4..=8` Slices Hold-Drag-Release)

    public func beginRadialMenu(controlId: String) {
        activeRadialControlId = controlId
        activeRadialSliceIndex = nil
    }

    /// Updates selected radial slice based on finger offset `(dx, dy)` (+Y up) in points.
    /// Returns the currently highlighted slice index, or `nil` when inside the cancel deadzone.
    @discardableResult
    public func updateRadialSelection(
        controlId: String,
        dx: Float,
        dy: Float, // +up
        sliceCount: Int,
        deadzonePts: Float = 22.0
    ) -> Int? {
        guard activeRadialControlId == controlId, sliceCount >= 4 else { return nil }
        let dist = hypot(dx, dy)
        guard dist >= deadzonePts else {
            activeRadialSliceIndex = nil
            return nil
        }
        // 0 radians at 12 o'clock (top), progressing clockwise
        var angle = atan2(dx, dy) // [-pi, pi]
        if angle < 0 { angle += Float.pi * 2.0 }
        let sliceArc = (Float.pi * 2.0) / Float(sliceCount)
        let shifted = (angle + sliceArc * 0.5).truncatingRemainder(dividingBy: Float.pi * 2.0)
        let idx = Int(floor(shifted / sliceArc)) % sliceCount
        activeRadialSliceIndex = idx
        return idx
    }

    public func cancelRadialMenu(controlId: String) {
        guard activeRadialControlId == controlId else { return }
        activeRadialControlId = nil
        activeRadialSliceIndex = nil
    }

    public func endRadialMenu(controlId: String, slices: [KeymapRadialSliceModel]) -> [KeymapRuntimeAction] {
        guard activeRadialControlId == controlId else { return [] }
        defer {
            activeRadialControlId = nil
            activeRadialSliceIndex = nil
        }
        guard inputAllowed, let idx = activeRadialSliceIndex, slices.indices.contains(idx) else {
            return []
        }
        let action = slices[idx].action
        switch action {
        case .keyChord(let keys):
            return keys.isEmpty ? [] : [.hotkey(keys: keys)]
        case .mouseButton(let mask):
            let base = currentMouseButtonMask
            return [.mouseButton(mask: base | mask), .mouseButton(mask: base)]
        case .mouseWheel(let dy, let dx):
            return [.mouseWheel(deltaY: dy, deltaX: dx)]
        case .gamepadButton(let mask):
            let down = applyAction(controlId: "\(controlId)-radial", action: .gamepadButton(buttonMask: mask), active: true)
            let up = applyAction(controlId: "\(controlId)-radial", action: .gamepadButton(buttonMask: mask), active: false)
            return down + up
        case .gamepadTrigger(let isRight):
            let down = applyAction(controlId: "\(controlId)-radial", action: .gamepadTrigger(isRight: isRight), active: true)
            let up = applyAction(controlId: "\(controlId)-radial", action: .gamepadTrigger(isRight: isRight), active: false)
            return down + up
        }
    }

    // MARK: - 5. Touch-Look Camera Region (`0x36 RelativeMouseEvent`)

    public func handleTouchLookDrag(
        deltaPointsX: Float,
        deltaPointsY: Float,
        sensitivity: Float,
        invertY: Bool
    ) -> [KeymapRuntimeAction] {
        guard inputAllowed else { return [] }
        let sens = max(0.1, min(sensitivity, 5.0))
        let scaledX = deltaPointsX * sens * 2.2 + touchLookResidualX
        let rawY = invertY ? -deltaPointsY : deltaPointsY
        let scaledY = rawY * sens * 2.2 + touchLookResidualY
        let dx = Int32(scaledX.rounded(.towardZero))
        let dy = Int32(scaledY.rounded(.towardZero))
        touchLookResidualX = scaledX - Float(dx)
        touchLookResidualY = scaledY - Float(dy)
        guard dx != 0 || dy != 0 else { return [] }
        return [.relativeMouse(dx: dx, dy: dy, buttonMask: currentMouseButtonMask)]
    }

    public func resetTouchLookResiduals() {
        touchLookResidualX = 0
        touchLookResidualY = 0
    }

    // MARK: - Deterministic Cleanup

    /// Releases every held keyboard key, mouse button, radial selection, and sends a neutral
    /// gamepad unplug report so nothing ever remains stuck on editor entry, disconnect, or backgrounding.
    public func releaseAll() -> [KeymapRuntimeAction] {
        var out: [KeymapRuntimeAction] = []

        for (_, keySet) in activeWasdKeys {
            for key in keySet.sorted() {
                out.append(.keyName(name: key, pressed: false))
            }
        }
        activeWasdKeys.removeAll()

        for (_, keys) in activeButtonKeys {
            for key in keys.reversed() {
                out.append(.keyName(name: key, pressed: false))
            }
        }
        activeButtonKeys.removeAll()
        latchedToggleButtons.removeAll()

        if currentMouseButtonMask != 0 {
            activeMouseButtons.removeAll()
            out.append(.mouseButton(mask: 0))
        } else {
            activeMouseButtons.removeAll()
        }

        let hadGamepad = gamepadConnected
            || !activeGamepadButtons.isEmpty
            || !activeLeftTriggerSources.isEmpty
            || !activeRightTriggerSources.isEmpty
            || leftStickX != 0 || leftStickY != 0 || rightStickX != 0 || rightStickY != 0
        activeGamepadButtons.removeAll()
        activeLeftTriggerSources.removeAll()
        activeRightTriggerSources.removeAll()
        leftStickX = 0; leftStickY = 0; rightStickX = 0; rightStickY = 0
        if hadGamepad {
            gamepadConnected = false
            gamepadSeq &+= 1
            out.append(.gamepadReport(.neutral(slot: 0, connected: false, seq: gamepadSeq)))
        }

        activeRadialControlId = nil
        activeRadialSliceIndex = nil
        touchLookResidualX = 0
        touchLookResidualY = 0
        return out
    }

    // MARK: - Private Helpers

    private func applyKeySetDelta(controlId: String, desired: Set<String>) -> [KeymapRuntimeAction] {
        let previous = activeWasdKeys[controlId] ?? []
        var actions: [KeymapRuntimeAction] = []
        for released in previous.subtracting(desired).sorted() {
            actions.append(.keyName(name: released, pressed: false))
        }
        for pressed in desired.subtracting(previous).sorted() {
            actions.append(.keyName(name: pressed, pressed: true))
        }
        if desired.isEmpty {
            activeWasdKeys.removeValue(forKey: controlId)
        } else {
            activeWasdKeys[controlId] = desired
        }
        return actions
    }

    private func applyAction(controlId: String, action: KeymapActionModel, active: Bool) -> [KeymapRuntimeAction] {
        switch action {
        case .keyChord(let keys):
            guard !keys.isEmpty else { return [] }
            if active {
                activeButtonKeys[controlId] = keys
                return keys.map { .keyName(name: $0, pressed: true) }
            } else {
                let held = activeButtonKeys.removeValue(forKey: controlId) ?? keys
                return held.reversed().map { .keyName(name: $0, pressed: false) }
            }
        case .mouseButton(let mask):
            if active {
                activeMouseButtons[controlId] = mask & 0x1F
            } else {
                activeMouseButtons.removeValue(forKey: controlId)
            }
            return [.mouseButton(mask: currentMouseButtonMask)]
        case .mouseWheel(let dy, let dx):
            return active ? [.mouseWheel(deltaY: dy, deltaX: dx)] : []
        case .gamepadButton(let mask):
            if active {
                activeGamepadButtons[controlId] = mask & GamepadReportModel.validButtonsMask
                gamepadConnected = true
            } else {
                activeGamepadButtons.removeValue(forKey: controlId)
            }
            return [.gamepadReport(buildGamepadReport())]
        case .gamepadTrigger(let isRight):
            if isRight {
                if active { activeRightTriggerSources.insert(controlId); gamepadConnected = true }
                else { activeRightTriggerSources.remove(controlId) }
            } else {
                if active { activeLeftTriggerSources.insert(controlId); gamepadConnected = true }
                else { activeLeftTriggerSources.remove(controlId) }
            }
            return [.gamepadReport(buildGamepadReport())]
        }
    }

    private func buildGamepadReport() -> GamepadReportModel {
        gamepadSeq &+= 1
        return GamepadReportModel(
            slot: 0,
            connected: true,
            buttons: currentGamepadButtons,
            leftTrigger: activeLeftTriggerSources.isEmpty ? 0 : 255,
            rightTrigger: activeRightTriggerSources.isEmpty ? 0 : 255,
            thumbLx: leftStickX,
            thumbLy: leftStickY,
            thumbRx: rightStickX,
            thumbRy: rightStickY,
            seq: gamepadSeq
        )
    }

    private static func floatToThumbAxis(_ v: Float) -> Int16 {
        let clamped = max(-1.0, min(1.0, v))
        if clamped >= 0 {
            return Int16((clamped * 32767.0).rounded())
        } else {
            return Int16(max(-32768.0, (clamped * 32768.0).rounded()))
        }
    }
}
