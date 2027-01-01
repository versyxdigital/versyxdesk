import Foundation
import GameController

/// Bridges Bluetooth / USB hardware mice (`GameController.GCMouse`) into relative gaming mouse
/// deltas (`0x36 RelativeMouseEvent`), full 5-button masks (`L/M/R/X1/X2`), and scroll wheels.
///
/// Latency & precision guarantees:
/// - Dispatches high-rate mouse movement, button, and wheel callbacks directly on a dedicated
///   `.userInteractive` serial queue (zero `@MainActor` round-trip latency).
/// - Maintains sub-pixel fractional residual accumulators for mouse deltas and scroll wheels so
///   slow, precise micro-movements never truncate to zero.
/// - Tracks every attached `GCMouse` instance so teardown clears all handlers without leaks.
final class HardwarePeripheralBridge: @unchecked Sendable {
    private let inputQueue = DispatchQueue(label: "digital.versyx.hwmouse", qos: .userInteractive)
    private let lock = NSLock()
    private var connectObserver: NSObjectProtocol?
    private var disconnectObserver: NSObjectProtocol?
    private var attachedMice: [ObjectIdentifier: GCMouse] = [:]

    // Accessed strictly on `inputQueue`.
    private var buttonMask: UInt8 = 0
    private var residualX: Float = 0
    private var residualY: Float = 0
    private var scrollResidualX: Float = 0
    private var scrollResidualY: Float = 0

    var onMouseConnectionChanged: (@Sendable (Bool) -> Void)?
    var onRelativeDelta: (@Sendable (Int32, Int32, UInt8, Int16, Int16) -> Void)?

    func start() {
        stop()
        let connectObs = NotificationCenter.default.addObserver(
            forName: .GCMouseDidConnect,
            object: nil,
            queue: .main
        ) { [weak self] note in
            guard let mouse = note.object as? GCMouse else { return }
            self?.attach(mouse)
        }
        let disconnectObs = NotificationCenter.default.addObserver(
            forName: .GCMouseDidDisconnect,
            object: nil,
            queue: .main
        ) { [weak self] note in
            let mouse = note.object as? GCMouse
            self?.handleMouseDisconnect(mouse)
        }
        lock.lock()
        connectObserver = connectObs
        disconnectObserver = disconnectObs
        lock.unlock()

        let existing = GCMouse.mice()
        if existing.isEmpty {
            onMouseConnectionChanged?(false)
        } else {
            for mouse in existing {
                attach(mouse)
            }
        }
    }

    func stop() {
        lock.lock()
        let cObs = connectObserver
        let dObs = disconnectObserver
        connectObserver = nil
        disconnectObserver = nil
        let mice = Array(attachedMice.values)
        attachedMice.removeAll()
        lock.unlock()

        if let cObs { NotificationCenter.default.removeObserver(cObs) }
        if let dObs { NotificationCenter.default.removeObserver(dObs) }
        for mouse in mice {
            clearHandlers(on: mouse)
        }
        releaseHeldButtons()
    }

    func releaseHeldButtons() {
        inputQueue.async { [weak self] in
            guard let self else { return }
            self.residualX = 0
            self.residualY = 0
            self.scrollResidualX = 0
            self.scrollResidualY = 0
            if self.buttonMask != 0 {
                self.buttonMask = 0
                self.onRelativeDelta?(0, 0, 0, 0, 0)
            }
        }
    }

    private func attach(_ mouse: GCMouse) {
        guard let input = mouse.mouseInput else { return }
        mouse.handlerQueue = inputQueue

        lock.lock()
        attachedMice[ObjectIdentifier(mouse)] = mouse
        lock.unlock()
        onMouseConnectionChanged?(true)

        input.mouseMovedHandler = { [weak self] _, dx, dy in
            guard let self else { return }
            // GCMouse +Y is up; Windows desktop +Y is down.
            let totalX = dx + self.residualX
            let totalY = (-dy) + self.residualY
            let ix = Int32(totalX.rounded(.towardZero))
            let iy = Int32(totalY.rounded(.towardZero))
            self.residualX = totalX - Float(ix)
            self.residualY = totalY - Float(iy)
            guard ix != 0 || iy != 0 else { return }
            self.onRelativeDelta?(ix, iy, self.buttonMask, 0, 0)
        }

        input.leftButton.pressedChangedHandler = { [weak self] _, _, pressed in
            self?.updateButtonOnQueue(bit: 0x01, pressed: pressed)
        }
        input.middleButton?.pressedChangedHandler = { [weak self] _, _, pressed in
            self?.updateButtonOnQueue(bit: 0x02, pressed: pressed)
        }
        input.rightButton?.pressedChangedHandler = { [weak self] _, _, pressed in
            self?.updateButtonOnQueue(bit: 0x04, pressed: pressed)
        }
        if let aux = input.auxiliaryButtons {
            if aux.indices.contains(0) {
                aux[0].pressedChangedHandler = { [weak self] _, _, pressed in
                    self?.updateButtonOnQueue(bit: 0x08, pressed: pressed)
                }
            }
            if aux.indices.contains(1) {
                aux[1].pressedChangedHandler = { [weak self] _, _, pressed in
                    self?.updateButtonOnQueue(bit: 0x10, pressed: pressed)
                }
            }
        }

        input.scroll.valueChangedHandler = { [weak self] _, xValue, yValue in
            guard let self else { return }
            let totalY = yValue * 120.0 + self.scrollResidualY
            let totalX = xValue * 120.0 + self.scrollResidualX
            let dy = Int16(clamping: Int(totalY.rounded(.towardZero)))
            let dx = Int16(clamping: Int(totalX.rounded(.towardZero)))
            self.scrollResidualY = totalY - Float(dy)
            self.scrollResidualX = totalX - Float(dx)
            guard dx != 0 || dy != 0 else { return }
            self.onRelativeDelta?(0, 0, self.buttonMask, dy, dx)
        }
    }

    private func clearHandlers(on mouse: GCMouse) {
        guard let input = mouse.mouseInput else { return }
        input.mouseMovedHandler = nil
        input.leftButton.pressedChangedHandler = nil
        input.rightButton?.pressedChangedHandler = nil
        input.middleButton?.pressedChangedHandler = nil
        input.scroll.valueChangedHandler = nil
        if let aux = input.auxiliaryButtons {
            for btn in aux { btn.pressedChangedHandler = nil }
        }
    }

    private func updateButtonOnQueue(bit: UInt8, pressed: Bool) {
        if pressed {
            buttonMask |= bit
        } else {
            buttonMask &= ~bit
        }
        onRelativeDelta?(0, 0, buttonMask, 0, 0)
    }

    private func handleMouseDisconnect(_ mouse: GCMouse?) {
        if let mouse {
            clearHandlers(on: mouse)
            lock.lock()
            attachedMice.removeValue(forKey: ObjectIdentifier(mouse))
            lock.unlock()
        }
        let stillConnected = !GCMouse.mice().isEmpty
        if !stillConnected {
            releaseHeldButtons()
        }
        onMouseConnectionChanged?(stillConnected)
    }
}
