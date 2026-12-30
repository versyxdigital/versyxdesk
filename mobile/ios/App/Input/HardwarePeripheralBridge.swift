import Foundation
import GameController

/// Bridges Bluetooth / USB hardware mice (`GameController.GCMouse`) into relative gaming mouse
/// deltas (`0x36 RelativeMouseEvent`), full 5-button masks (`L/M/R/X1/X2`), and scroll wheels.
/// Tracks every attached `GCMouse` instance so teardown clears all handlers without leaks.
@MainActor
final class HardwarePeripheralBridge {
    private var connectObserver: NSObjectProtocol?
    private var disconnectObserver: NSObjectProtocol?
    private var attachedMice: [ObjectIdentifier: GCMouse] = [:]
    private var buttonMask: UInt8 = 0

    var onMouseConnectionChanged: ((Bool) -> Void)?
    var onRelativeDelta: ((Int32, Int32, UInt8, Int16, Int16) -> Void)?

    func start() {
        stop()
        connectObserver = NotificationCenter.default.addObserver(
            forName: .GCMouseDidConnect,
            object: nil,
            queue: .main
        ) { [weak self] note in
            guard let mouse = note.object as? GCMouse else { return }
            Task { @MainActor [weak self] in
                self?.attach(mouse)
            }
        }
        disconnectObserver = NotificationCenter.default.addObserver(
            forName: .GCMouseDidDisconnect,
            object: nil,
            queue: .main
        ) { [weak self] note in
            let mouse = note.object as? GCMouse
            Task { @MainActor [weak self] in
                self?.handleMouseDisconnect(mouse)
            }
        }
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
        if let obs = connectObserver {
            NotificationCenter.default.removeObserver(obs)
            connectObserver = nil
        }
        if let obs = disconnectObserver {
            NotificationCenter.default.removeObserver(obs)
            disconnectObserver = nil
        }
        for (_, mouse) in attachedMice {
            clearHandlers(on: mouse)
        }
        attachedMice.removeAll()
        releaseHeldButtons()
    }

    func releaseHeldButtons() {
        if buttonMask != 0 {
            buttonMask = 0
            onRelativeDelta?(0, 0, 0, 0, 0)
        }
    }

    private func attach(_ mouse: GCMouse) {
        guard let input = mouse.mouseInput else { return }
        attachedMice[ObjectIdentifier(mouse)] = mouse
        onMouseConnectionChanged?(true)

        input.mouseMovedHandler = { [weak self] _, dx, dy in
            let ix = Int32(dx.rounded())
            let iy = Int32((-dy).rounded()) // GCMouse +Y is up; Windows desktop +Y is down
            guard ix != 0 || iy != 0 else { return }
            Task { @MainActor [weak self] in
                guard let self else { return }
                self.onRelativeDelta?(ix, iy, self.buttonMask, 0, 0)
            }
        }

        input.leftButton.pressedChangedHandler = { [weak self] _, _, pressed in
            Task { @MainActor [weak self] in self?.updateButton(bit: 0x01, pressed: pressed) }
        }
        input.middleButton?.pressedChangedHandler = { [weak self] _, _, pressed in
            Task { @MainActor [weak self] in self?.updateButton(bit: 0x02, pressed: pressed) }
        }
        input.rightButton?.pressedChangedHandler = { [weak self] _, _, pressed in
            Task { @MainActor [weak self] in self?.updateButton(bit: 0x04, pressed: pressed) }
        }
        if let aux = input.auxiliaryButtons {
            if aux.indices.contains(0) {
                aux[0].pressedChangedHandler = { [weak self] _, _, pressed in
                    Task { @MainActor [weak self] in self?.updateButton(bit: 0x08, pressed: pressed) }
                }
            }
            if aux.indices.contains(1) {
                aux[1].pressedChangedHandler = { [weak self] _, _, pressed in
                    Task { @MainActor [weak self] in self?.updateButton(bit: 0x10, pressed: pressed) }
                }
            }
        }

        input.scroll.valueChangedHandler = { [weak self] _, xValue, yValue in
            let dy = Int16(clamping: Int((yValue * 120.0).rounded()))
            let dx = Int16(clamping: Int((xValue * 120.0).rounded()))
            guard dx != 0 || dy != 0 else { return }
            Task { @MainActor [weak self] in
                guard let self else { return }
                self.onRelativeDelta?(0, 0, self.buttonMask, dy, dx)
            }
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

    private func updateButton(bit: UInt8, pressed: Bool) {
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
            attachedMice.removeValue(forKey: ObjectIdentifier(mouse))
        }
        let stillConnected = !GCMouse.mice().isEmpty
        if !stillConnected {
            releaseHeldButtons()
        }
        onMouseConnectionChanged?(stillConnected)
    }
}
