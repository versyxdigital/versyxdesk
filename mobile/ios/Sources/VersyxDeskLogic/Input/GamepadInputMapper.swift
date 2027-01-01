import Foundation

/// Normalized physical controller snapshot (decoupled from `GameController.GCExtendedGamepad`
/// so mapping, slot allocation, and controller-to-keymap fallback are 100% pure-Swift testable).
public struct PhysicalGamepadSnapshot: Equatable, Sendable {
    public var dpadUp: Bool
    public var dpadDown: Bool
    public var dpadLeft: Bool
    public var dpadRight: Bool
    public var buttonA: Bool
    public var buttonB: Bool
    public var buttonX: Bool
    public var buttonY: Bool
    public var leftShoulder: Bool
    public var rightShoulder: Bool
    public var leftThumbstickButton: Bool
    public var rightThumbstickButton: Bool
    public var buttonMenu: Bool
    public var buttonOptions: Bool
    public var buttonHome: Bool
    public var leftTrigger: Float   // 0...1
    public var rightTrigger: Float  // 0...1
    public var leftStickX: Float    // -1...1 (+right)
    public var leftStickY: Float    // -1...1 (+up)
    public var rightStickX: Float   // -1...1 (+right)
    public var rightStickY: Float   // -1...1 (+up)

    public init(
        dpadUp: Bool = false,
        dpadDown: Bool = false,
        dpadLeft: Bool = false,
        dpadRight: Bool = false,
        buttonA: Bool = false,
        buttonB: Bool = false,
        buttonX: Bool = false,
        buttonY: Bool = false,
        leftShoulder: Bool = false,
        rightShoulder: Bool = false,
        leftThumbstickButton: Bool = false,
        rightThumbstickButton: Bool = false,
        buttonMenu: Bool = false,
        buttonOptions: Bool = false,
        buttonHome: Bool = false,
        leftTrigger: Float = 0,
        rightTrigger: Float = 0,
        leftStickX: Float = 0,
        leftStickY: Float = 0,
        rightStickX: Float = 0,
        rightStickY: Float = 0
    ) {
        self.dpadUp = dpadUp
        self.dpadDown = dpadDown
        self.dpadLeft = dpadLeft
        self.dpadRight = dpadRight
        self.buttonA = buttonA
        self.buttonB = buttonB
        self.buttonX = buttonX
        self.buttonY = buttonY
        self.leftShoulder = leftShoulder
        self.rightShoulder = rightShoulder
        self.leftThumbstickButton = leftThumbstickButton
        self.rightThumbstickButton = rightThumbstickButton
        self.buttonMenu = buttonMenu
        self.buttonOptions = buttonOptions
        self.buttonHome = buttonHome
        self.leftTrigger = leftTrigger
        self.rightTrigger = rightTrigger
        self.leftStickX = leftStickX
        self.leftStickY = leftStickY
        self.rightStickX = rightStickX
        self.rightStickY = rightStickY
    }
}

/// Pure-Swift XUSB `0x3E GamepadEvent` mapper (`0..=3` slots, exact `0xF7FF` bitmask, deadzone)
/// plus Controller-to-Keymap fallback when the remote host has ViGEmBus disabled/missing.
public final class GamepadInputMapper {
    public static let maxSlots: Int = 4

    // Microsoft XUSB / XInput Xbox 360 bitmask (bit 11 `0x0800` reserved, masked `& 0xF7FF`)
    public static let btnDpadUp: UInt16 = 0x0001
    public static let btnDpadDown: UInt16 = 0x0002
    public static let btnDpadLeft: UInt16 = 0x0004
    public static let btnDpadRight: UInt16 = 0x0008
    public static let btnStart: UInt16 = 0x0010
    public static let btnBack: UInt16 = 0x0020
    public static let btnLeftThumb: UInt16 = 0x0040
    public static let btnRightThumb: UInt16 = 0x0080
    public static let btnLeftShoulder: UInt16 = 0x0100
    public static let btnRightShoulder: UInt16 = 0x0200
    public static let btnGuide: UInt16 = 0x0400
    public static let btnA: UInt16 = 0x1000
    public static let btnB: UInt16 = 0x2000
    public static let btnX: UInt16 = 0x4000
    public static let btnY: UInt16 = 0x8000

    private var slotByDeviceId: [String: UInt8] = [:]
    private var seqBySlot: [UInt8: UInt16] = [:]
    private var fallbackHeldKeys: Set<String> = []
    private var fallbackMouseMask: UInt8 = 0
    public var stickDeadzone: Float = 0.08

    public init(stickDeadzone: Float = 0.08) {
        self.stickDeadzone = stickDeadzone
    }

    public func assignSlot(forDeviceId deviceId: String) -> UInt8? {
        if let existing = slotByDeviceId[deviceId] {
            return existing
        }
        let used = Set(slotByDeviceId.values)
        for candidate in UInt8(0)..<UInt8(Self.maxSlots) where !used.contains(candidate) {
            slotByDeviceId[deviceId] = candidate
            return candidate
        }
        return nil
    }

    public func slot(forDeviceId deviceId: String) -> UInt8? {
        slotByDeviceId[deviceId]
    }

    /// Removes `deviceId` and returns a guaranteed neutral unplug report (`connected: false`).
    public func removeDevice(_ deviceId: String) -> GamepadReportModel? {
        guard let slot = slotByDeviceId.removeValue(forKey: deviceId) else { return nil }
        let seq = nextSeq(for: slot)
        return GamepadReportModel.neutral(slot: slot, connected: false, seq: seq)
    }

    /// Releases every connected slot with a neutral unplug report.
    public func unplugAll() -> [GamepadReportModel] {
        let slots = slotByDeviceId.values.sorted()
        slotByDeviceId.removeAll()
        return slots.map { slot in
            GamepadReportModel.neutral(slot: slot, connected: false, seq: nextSeq(for: slot))
        }
    }

    /// Converts a physical controller snapshot into a wire-exact `0x3E GamepadReportModel`.
    public func buildReport(slot: UInt8, snapshot: PhysicalGamepadSnapshot) -> GamepadReportModel {
        var bits: UInt16 = 0
        if snapshot.dpadUp { bits |= Self.btnDpadUp }
        if snapshot.dpadDown { bits |= Self.btnDpadDown }
        if snapshot.dpadLeft { bits |= Self.btnDpadLeft }
        if snapshot.dpadRight { bits |= Self.btnDpadRight }
        if snapshot.buttonMenu { bits |= Self.btnStart }
        if snapshot.buttonOptions { bits |= Self.btnBack }
        if snapshot.leftThumbstickButton { bits |= Self.btnLeftThumb }
        if snapshot.rightThumbstickButton { bits |= Self.btnRightThumb }
        if snapshot.leftShoulder { bits |= Self.btnLeftShoulder }
        if snapshot.rightShoulder { bits |= Self.btnRightShoulder }
        if snapshot.buttonHome { bits |= Self.btnGuide }
        if snapshot.buttonA { bits |= Self.btnA }
        if snapshot.buttonB { bits |= Self.btnB }
        if snapshot.buttonX { bits |= Self.btnX }
        if snapshot.buttonY { bits |= Self.btnY }

        let lt = UInt8((max(0, min(1, snapshot.leftTrigger)) * 255.0).rounded())
        let rt = UInt8((max(0, min(1, snapshot.rightTrigger)) * 255.0).rounded())

        return GamepadReportModel(
            slot: slot,
            connected: true,
            buttons: bits & GamepadReportModel.validButtonsMask,
            leftTrigger: lt,
            rightTrigger: rt,
            thumbLx: scaleAxis(snapshot.leftStickX),
            thumbLy: scaleAxis(snapshot.leftStickY),
            thumbRx: scaleAxis(snapshot.rightStickX),
            thumbRy: scaleAxis(snapshot.rightStickY),
            seq: nextSeq(for: slot)
        )
    }

    /// Translates physical controller state into WASD / Space / Esc / Mouse actions when the host
    /// does not have ViGEmBus installed or `allow_gamepad == false`.
    public func mapFallbackKeymapActions(
        snapshot: PhysicalGamepadSnapshot,
        cameraSensitivity: Float = 14.0
    ) -> [KeymapRuntimeAction] {
        var desiredKeys: Set<String> = []
        let dz = max(0.18, stickDeadzone)
        if snapshot.leftStickY > dz || snapshot.dpadUp { desiredKeys.insert("w") }
        if snapshot.leftStickY < -dz || snapshot.dpadDown { desiredKeys.insert("s") }
        if snapshot.leftStickX < -dz || snapshot.dpadLeft { desiredKeys.insert("a") }
        if snapshot.leftStickX > dz || snapshot.dpadRight { desiredKeys.insert("d") }
        if snapshot.leftThumbstickButton { desiredKeys.insert("shift") }
        if snapshot.buttonA { desiredKeys.insert("space") }
        if snapshot.buttonB { desiredKeys.insert("c") }
        if snapshot.buttonX { desiredKeys.insert("r") }
        if snapshot.buttonY { desiredKeys.insert("e") }
        if snapshot.buttonMenu { desiredKeys.insert("escape") }
        if snapshot.buttonOptions { desiredKeys.insert("tab") }

        var actions: [KeymapRuntimeAction] = []
        for released in fallbackHeldKeys.subtracting(desiredKeys).sorted() {
            actions.append(.keyName(name: released, pressed: false))
        }
        for pressed in desiredKeys.subtracting(fallbackHeldKeys).sorted() {
            actions.append(.keyName(name: pressed, pressed: true))
        }
        fallbackHeldKeys = desiredKeys

        var mouseMask: UInt8 = 0
        if snapshot.rightTrigger > 0.35 { mouseMask |= 0x01 } // RT -> LMB
        if snapshot.leftTrigger > 0.35 { mouseMask |= 0x04 }  // LT -> RMB
        if mouseMask != fallbackMouseMask {
            fallbackMouseMask = mouseMask
            actions.append(.mouseButton(mask: mouseMask))
        }

        let rx = abs(snapshot.rightStickX) >= stickDeadzone ? snapshot.rightStickX : 0
        let ry = abs(snapshot.rightStickY) >= stickDeadzone ? snapshot.rightStickY : 0
        if rx != 0 || ry != 0 {
            let dx = Int32((rx * cameraSensitivity).rounded())
            let dy = Int32((-ry * cameraSensitivity).rounded()) // +Y up -> screen -Y up
            if dx != 0 || dy != 0 {
                actions.append(.relativeMouse(dx: dx, dy: dy, buttonMask: fallbackMouseMask))
            }
        }
        return actions
    }

    public func releaseFallbackInputs() -> [KeymapRuntimeAction] {
        var out = fallbackHeldKeys.sorted().map { KeymapRuntimeAction.keyName(name: $0, pressed: false) }
        fallbackHeldKeys.removeAll()
        if fallbackMouseMask != 0 {
            fallbackMouseMask = 0
            out.append(.mouseButton(mask: 0))
        }
        return out
    }

    private func scaleAxis(_ value: Float) -> Int16 {
        let clamped = max(-1.0, min(1.0, value))
        if abs(clamped) < stickDeadzone { return 0 }
        let sign: Float = clamped >= 0 ? 1.0 : -1.0
        let rescaled = (abs(clamped) - stickDeadzone) / max(0.001, 1.0 - stickDeadzone)
        let v = sign * min(1.0, rescaled)
        return v >= 0 ? Int16((v * 32767.0).rounded()) : Int16(max(-32768.0, (v * 32768.0).rounded()))
    }

    private func nextSeq(for slot: UInt8) -> UInt16 {
        let next = (seqBySlot[slot] ?? 0) &+ 1
        seqBySlot[slot] = next
        return next
    }
}
