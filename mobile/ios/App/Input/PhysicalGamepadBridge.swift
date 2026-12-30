import CoreHaptics
import Foundation
import GameController
import VersyxDeskLogic

/// Bridges up to 4 physical MFi / Xbox / PlayStation DualSense / Switch Pro controllers via
/// `GameController.GCController` into wire-exact XUSB `0x3E GamepadEvent` reports (with
/// `CoreHaptics` `CHHapticEngine` rumble feedback from `0x4C GamepadStatus`) AND automatic
/// Controller-to-Keymap fallback when the remote host has ViGEmBus disabled or unavailable.
@MainActor
final class PhysicalGamepadBridge {
    private let mapper = GamepadInputMapper()
    private var connectObserver: NSObjectProtocol?
    private var disconnectObserver: NSObjectProtocol?
    private var controllersById: [String: GCController] = [:]
    private var hapticEnginesBySlot: [UInt8: CHHapticEngine] = [:]
    private var activeRumblePlayersBySlot: [UInt8: CHHapticAdvancedPatternPlayer] = [:]

    /// Set true only when host reports `gamepadAllowed == true && driverState == .ready`.
    var hostSupportsNativeGamepad: Bool = false
    /// When true and host lacks ViGEmBus, routes physical controllers to WASD/mouse actions.
    var fallbackToKeymapEnabled: Bool = true

    var onControllersChanged: (([String]) -> Void)?
    var onGamepadReport: ((GamepadReportModel) -> Void)?
    var onFallbackActions: (([KeymapRuntimeAction]) -> Void)?

    func start() {
        stop()
        connectObserver = NotificationCenter.default.addObserver(
            forName: .GCControllerDidConnect,
            object: nil,
            queue: .main
        ) { [weak self] note in
            guard let controller = note.object as? GCController else { return }
            Task { @MainActor [weak self] in
                self?.attach(controller)
            }
        }
        disconnectObserver = NotificationCenter.default.addObserver(
            forName: .GCControllerDidDisconnect,
            object: nil,
            queue: .main
        ) { [weak self] note in
            guard let controller = note.object as? GCController else { return }
            Task { @MainActor [weak self] in
                self?.detach(controller)
            }
        }
        for controller in GCController.controllers() {
            attach(controller)
        }
    }

    func stop() {
        if let obs = connectObserver {
            NotificationCenter.default.removeObserver(obs)
            connectObserver = nil
        }
        if let obs = disconnectObserver {
            NotificationCenter.default.removeObserver(obs)
            disconnectObserver = nil
        }
        for (_, controller) in controllersById {
            controller.extendedGamepad?.valueChangedHandler = nil
        }
        controllersById.removeAll()
        stopAllHaptics()

        let unplugReports = mapper.unplugAll()
        for report in unplugReports {
            onGamepadReport?(report)
        }
        let releasedFallback = mapper.releaseFallbackInputs()
        if !releasedFallback.isEmpty {
            onFallbackActions?(releasedFallback)
        }
        onControllersChanged?([])
    }

    /// Drives controller haptic rumble motors from host `0x4C GamepadStatus(.rumble)`.
    func applyRumble(slot: UInt8, largeMotor: UInt8, smallMotor: UInt8) {
        if let prev = activeRumblePlayersBySlot.removeValue(forKey: slot) {
            try? prev.stop(atTime: CHHapticTimeImmediate)
        }
        let intensity = max(Float(largeMotor) / 255.0, Float(smallMotor) / 255.0)
        guard intensity > 0.02 else { return }
        let sharpness = Float(smallMotor) / 255.0

        guard let engine = ensureHapticEngine(forSlot: slot) else { return }
        do {
            try playRumble(on: engine, slot: slot, intensity: intensity, sharpness: sharpness)
        } catch {
            // Audio interruption or backgrounding can invalidate a cached CHHapticEngine; evict and retry once.
            evictHapticEngine(forSlot: slot)
            if let fresh = ensureHapticEngine(forSlot: slot) {
                try? playRumble(on: fresh, slot: slot, intensity: intensity, sharpness: sharpness)
            }
        }
    }

    private func playRumble(on engine: CHHapticEngine, slot: UInt8, intensity: Float, sharpness: Float) throws {
        try engine.start()
        let event = CHHapticEvent(
            eventType: .hapticContinuous,
            parameters: [
                CHHapticEventParameter(parameterID: .hapticIntensity, value: intensity),
                CHHapticEventParameter(parameterID: .hapticSharpness, value: max(0.15, sharpness))
            ],
            relativeTime: 0,
            duration: 0.45
        )
        let pattern = try CHHapticPattern(events: [event], parameters: [])
        let player = try engine.makeAdvancedPlayer(with: pattern)
        try player.start(atTime: CHHapticTimeImmediate)
        activeRumblePlayersBySlot[slot] = player
    }

    private func evictHapticEngine(forSlot slot: UInt8) {
        activeRumblePlayersBySlot.removeValue(forKey: slot)
        hapticEnginesBySlot.removeValue(forKey: slot)
    }

    private func attach(_ controller: GCController) {
        guard let gamepad = controller.extendedGamepad else { return }
        let deviceId = String(ObjectIdentifier(controller).hashValue)
        guard let slot = mapper.assignSlot(forDeviceId: deviceId) else { return }
        controllersById[deviceId] = controller
        controller.playerIndex = GCControllerPlayerIndex(rawValue: Int(slot)) ?? .index1

        gamepad.valueChangedHandler = { [weak self] pad, _ in
            let snap = Self.snapshot(from: pad)
            Task { @MainActor [weak self] in
                self?.handleGamepadInput(deviceId: deviceId, slot: slot, snapshot: snap)
            }
        }
        emitConnectedNames()
    }

    private func detach(_ controller: GCController) {
        let deviceId = String(ObjectIdentifier(controller).hashValue)
        controller.extendedGamepad?.valueChangedHandler = nil
        controllersById.removeValue(forKey: deviceId)
        if let unplug = mapper.removeDevice(deviceId) {
            stopHaptics(forSlot: unplug.slot)
            onGamepadReport?(unplug)
        }
        let releasedFallback = mapper.releaseFallbackInputs()
        if !releasedFallback.isEmpty {
            onFallbackActions?(releasedFallback)
        }
        emitConnectedNames()
    }

    private func handleGamepadInput(deviceId: String, slot: UInt8, snapshot: PhysicalGamepadSnapshot) {
        if hostSupportsNativeGamepad {
            let report = mapper.buildReport(slot: slot, snapshot: snapshot)
            onGamepadReport?(report)
        } else if fallbackToKeymapEnabled {
            let actions = mapper.mapFallbackKeymapActions(snapshot: snapshot)
            if !actions.isEmpty {
                onFallbackActions?(actions)
            }
        }
    }

    private func ensureHapticEngine(forSlot slot: UInt8) -> CHHapticEngine? {
        if let existing = hapticEnginesBySlot[slot] {
            return existing
        }
        guard let pair = controllersById.first(where: { mapper.slot(forDeviceId: $0.key) == slot }),
              let haptics = pair.value.haptics else {
            return nil
        }
        let locality: GCHapticsLocality = haptics.supportedLocalities.contains(.handles) ? .handles : .default
        guard let engine = haptics.createEngine(withLocality: locality) else {
            return nil
        }
        engine.resetHandler = { [weak self] in
            Task { @MainActor [weak self] in
                self?.evictHapticEngine(forSlot: slot)
            }
        }
        engine.stoppedHandler = { [weak self] _ in
            Task { @MainActor [weak self] in
                self?.evictHapticEngine(forSlot: slot)
            }
        }
        hapticEnginesBySlot[slot] = engine
        return engine
    }

    private func stopHaptics(forSlot slot: UInt8) {
        if let player = activeRumblePlayersBySlot.removeValue(forKey: slot) {
            try? player.stop(atTime: CHHapticTimeImmediate)
        }
        if let engine = hapticEnginesBySlot.removeValue(forKey: slot) {
            engine.stop(completionHandler: nil)
        }
    }

    private func stopAllHaptics() {
        for slot in Array(hapticEnginesBySlot.keys) {
            stopHaptics(forSlot: slot)
        }
    }

    private func emitConnectedNames() {
        let names = controllersById.values.map { $0.vendorName ?? "Controller" }.sorted()
        onControllersChanged?(names)
    }

    private nonisolated static func snapshot(from pad: GCExtendedGamepad) -> PhysicalGamepadSnapshot {
        PhysicalGamepadSnapshot(
            dpadUp: pad.dpad.up.isPressed,
            dpadDown: pad.dpad.down.isPressed,
            dpadLeft: pad.dpad.left.isPressed,
            dpadRight: pad.dpad.right.isPressed,
            buttonA: pad.buttonA.isPressed,
            buttonB: pad.buttonB.isPressed,
            buttonX: pad.buttonX.isPressed,
            buttonY: pad.buttonY.isPressed,
            leftShoulder: pad.leftShoulder.isPressed,
            rightShoulder: pad.rightShoulder.isPressed,
            leftThumbstickButton: pad.leftThumbstickButton?.isPressed ?? false,
            rightThumbstickButton: pad.rightThumbstickButton?.isPressed ?? false,
            buttonMenu: pad.buttonMenu.isPressed,
            buttonOptions: pad.buttonOptions?.isPressed ?? false,
            buttonHome: pad.buttonHome?.isPressed ?? false,
            leftTrigger: pad.leftTrigger.value,
            rightTrigger: pad.rightTrigger.value,
            leftStickX: pad.leftThumbstick.xAxis.value,
            leftStickY: pad.leftThumbstick.yAxis.value,
            rightStickX: pad.rightThumbstick.xAxis.value,
            rightStickY: pad.rightThumbstick.yAxis.value
        )
    }
}
