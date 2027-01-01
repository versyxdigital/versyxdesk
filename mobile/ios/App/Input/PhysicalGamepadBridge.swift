import CoreHaptics
import Foundation
import GameController
import VersyxDeskLogic

/// Bridges up to 4 physical MFi / Xbox / PlayStation DualSense / Switch Pro controllers via
/// `GameController.GCController` into wire-exact XUSB `0x3E GamepadEvent` reports (with
/// off-MainActor `CoreHaptics` `CHHapticEngine` rumble feedback from `0x4C GamepadStatus`) AND
/// automatic Controller-to-Keymap fallback when the remote host has ViGEmBus disabled.
///
/// Latency guarantees:
/// - Controller input callbacks run directly on `inputQueue` (`.userInteractive`) without hopping
///   through `@MainActor`, keeping 120–250 Hz analog stick polling jitter-free.
/// - `CHHapticEngine` creation, start, and rumble playback run on `hapticsQueue` off `@MainActor`.
final class PhysicalGamepadBridge: @unchecked Sendable {
    private let inputQueue = DispatchQueue(label: "digital.versyx.gamepad.input", qos: .userInteractive)
    private let hapticsQueue = DispatchQueue(label: "digital.versyx.gamepad.haptics", qos: .userInitiated)
    private let observerLock = NSLock()

    // Accessed strictly on `inputQueue`.
    private let mapper = GamepadInputMapper()
    private var controllersById: [String: GCController] = [:]

    // Accessed strictly on `hapticsQueue`.
    private var controllerForSlot: [UInt8: GCController] = [:]
    private var hapticEnginesBySlot: [UInt8: CHHapticEngine] = [:]
    private var activeRumblePlayersBySlot: [UInt8: CHHapticAdvancedPatternPlayer] = [:]

    private var connectObserver: NSObjectProtocol?
    private var disconnectObserver: NSObjectProtocol?

    private let nativeGamepadFlag = AtomicBoolFlag(false)
    private let fallbackKeymapFlag = AtomicBoolFlag(true)

    /// Set true only when host reports `gamepadAllowed == true && driverState == .ready`.
    var hostSupportsNativeGamepad: Bool {
        get { nativeGamepadFlag.value }
        set { nativeGamepadFlag.value = newValue }
    }

    /// When true and host lacks ViGEmBus, routes physical controllers to WASD/mouse actions.
    var fallbackToKeymapEnabled: Bool {
        get { fallbackKeymapFlag.value }
        set { fallbackKeymapFlag.value = newValue }
    }

    var onControllersChanged: (@Sendable ([String]) -> Void)?
    var onGamepadReport: (@Sendable (GamepadReportModel) -> Void)?
    var onFallbackActions: (@Sendable ([KeymapRuntimeAction]) -> Void)?

    func start() {
        stop()
        let cObs = NotificationCenter.default.addObserver(
            forName: .GCControllerDidConnect,
            object: nil,
            queue: .main
        ) { [weak self] note in
            guard let controller = note.object as? GCController else { return }
            self?.inputQueue.async { [weak self] in
                self?.attachOnInputQueue(controller)
            }
        }
        let dObs = NotificationCenter.default.addObserver(
            forName: .GCControllerDidDisconnect,
            object: nil,
            queue: .main
        ) { [weak self] note in
            guard let controller = note.object as? GCController else { return }
            self?.inputQueue.async { [weak self] in
                self?.detachOnInputQueue(controller)
            }
        }
        observerLock.lock()
        connectObserver = cObs
        disconnectObserver = dObs
        observerLock.unlock()

        let existing = GCController.controllers()
        inputQueue.async { [weak self] in
            for controller in existing {
                self?.attachOnInputQueue(controller)
            }
        }
    }

    func stop() {
        observerLock.lock()
        let cObs = connectObserver
        let dObs = disconnectObserver
        connectObserver = nil
        disconnectObserver = nil
        observerLock.unlock()

        if let cObs { NotificationCenter.default.removeObserver(cObs) }
        if let dObs { NotificationCenter.default.removeObserver(dObs) }

        inputQueue.async { [weak self] in
            guard let self else { return }
            for (_, controller) in self.controllersById {
                controller.extendedGamepad?.valueChangedHandler = nil
            }
            self.controllersById.removeAll()
            let unplugReports = self.mapper.unplugAll()
            for report in unplugReports {
                self.onGamepadReport?(report)
            }
            let releasedFallback = self.mapper.releaseFallbackInputs()
            if !releasedFallback.isEmpty {
                self.onFallbackActions?(releasedFallback)
            }
            self.onControllersChanged?([])
        }

        hapticsQueue.async { [weak self] in
            guard let self else { return }
            self.stopAllHapticsOnQueue()
            self.controllerForSlot.removeAll()
        }
    }

    /// Drives controller haptic rumble motors from host `0x4C GamepadStatus(.rumble)` off `@MainActor`.
    func applyRumble(slot: UInt8, largeMotor: UInt8, smallMotor: UInt8) {
        hapticsQueue.async { [weak self] in
            self?.applyRumbleOnQueue(slot: slot, largeMotor: largeMotor, smallMotor: smallMotor)
        }
    }

    // MARK: - Input Queue Logic

    private func attachOnInputQueue(_ controller: GCController) {
        guard let gamepad = controller.extendedGamepad else { return }
        let deviceId = String(ObjectIdentifier(controller).hashValue)
        guard let slot = mapper.assignSlot(forDeviceId: deviceId) else { return }
        controllersById[deviceId] = controller
        controller.handlerQueue = inputQueue
        controller.playerIndex = GCControllerPlayerIndex(rawValue: Int(slot)) ?? .index1

        hapticsQueue.async { [weak self] in
            self?.controllerForSlot[slot] = controller
        }

        gamepad.valueChangedHandler = { [weak self] pad, _ in
            guard let self else { return }
            let snap = Self.snapshot(from: pad)
            self.handleGamepadInputOnQueue(slot: slot, snapshot: snap)
        }
        emitConnectedNamesOnQueue()
    }

    private func detachOnInputQueue(_ controller: GCController) {
        let deviceId = String(ObjectIdentifier(controller).hashValue)
        controller.extendedGamepad?.valueChangedHandler = nil
        controllersById.removeValue(forKey: deviceId)
        if let unplug = mapper.removeDevice(deviceId) {
            let slot = unplug.slot
            hapticsQueue.async { [weak self] in
                self?.stopHapticsOnQueue(forSlot: slot)
                self?.controllerForSlot.removeValue(forKey: slot)
            }
            onGamepadReport?(unplug)
        }
        let releasedFallback = mapper.releaseFallbackInputs()
        if !releasedFallback.isEmpty {
            onFallbackActions?(releasedFallback)
        }
        emitConnectedNamesOnQueue()
    }

    private func handleGamepadInputOnQueue(slot: UInt8, snapshot: PhysicalGamepadSnapshot) {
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

    private func emitConnectedNamesOnQueue() {
        let names = controllersById.values.map { $0.vendorName ?? "Controller" }.sorted()
        onControllersChanged?(names)
    }

    // MARK: - Haptics Queue Logic

    private func applyRumbleOnQueue(slot: UInt8, largeMotor: UInt8, smallMotor: UInt8) {
        if let prev = activeRumblePlayersBySlot.removeValue(forKey: slot) {
            try? prev.stop(atTime: CHHapticTimeImmediate)
        }
        let intensity = max(Float(largeMotor) / 255.0, Float(smallMotor) / 255.0)
        guard intensity > 0.02 else { return }
        let sharpness = Float(smallMotor) / 255.0

        guard let engine = ensureHapticEngineOnQueue(forSlot: slot) else { return }
        do {
            try playRumbleOnQueue(on: engine, slot: slot, intensity: intensity, sharpness: sharpness)
        } catch {
            // Audio interruption or backgrounding can invalidate a cached CHHapticEngine; evict and retry once.
            evictHapticEngineOnQueue(forSlot: slot)
            if let fresh = ensureHapticEngineOnQueue(forSlot: slot) {
                try? playRumbleOnQueue(on: fresh, slot: slot, intensity: intensity, sharpness: sharpness)
            }
        }
    }

    private func playRumbleOnQueue(on engine: CHHapticEngine, slot: UInt8, intensity: Float, sharpness: Float) throws {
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

    private func ensureHapticEngineOnQueue(forSlot slot: UInt8) -> CHHapticEngine? {
        if let existing = hapticEnginesBySlot[slot] {
            return existing
        }
        guard let controller = controllerForSlot[slot],
              let haptics = controller.haptics else {
            return nil
        }
        let locality: GCHapticsLocality = haptics.supportedLocalities.contains(.handles) ? .handles : .default
        guard let engine = haptics.createEngine(withLocality: locality) else {
            return nil
        }
        engine.resetHandler = { [weak self] in
            self?.hapticsQueue.async { [weak self] in
                self?.evictHapticEngineOnQueue(forSlot: slot)
            }
        }
        engine.stoppedHandler = { [weak self] _ in
            self?.hapticsQueue.async { [weak self] in
                self?.evictHapticEngineOnQueue(forSlot: slot)
            }
        }
        hapticEnginesBySlot[slot] = engine
        return engine
    }

    private func evictHapticEngineOnQueue(forSlot slot: UInt8) {
        activeRumblePlayersBySlot.removeValue(forKey: slot)
        hapticEnginesBySlot.removeValue(forKey: slot)
    }

    private func stopHapticsOnQueue(forSlot slot: UInt8) {
        if let player = activeRumblePlayersBySlot.removeValue(forKey: slot) {
            try? player.stop(atTime: CHHapticTimeImmediate)
        }
        if let engine = hapticEnginesBySlot.removeValue(forKey: slot) {
            engine.stop(completionHandler: nil)
        }
    }

    private func stopAllHapticsOnQueue() {
        for slot in Array(hapticEnginesBySlot.keys) {
            stopHapticsOnQueue(forSlot: slot)
        }
    }

    private static func snapshot(from pad: GCExtendedGamepad) -> PhysicalGamepadSnapshot {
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
