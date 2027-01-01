import Foundation

/// Events emitted by `TrackpadGestureEngine` for forwarding to `DesktopSessionDriverProtocol`.
public enum TrackpadOutputAction: Equatable, Sendable {
    case relativeMove(dx: Int32, dy: Int32, buttonMask: UInt8)
    case absoluteMove(x: Int32, y: Int32, buttonMask: UInt32)
    case wheel(x: Int32, y: Int32, buttonMask: UInt32, deltaY: Int16, deltaX: Int16)
}

/// Pure-Swift trackpad cursor & gesture engine:
/// - 1-finger pan with velocity-adaptive acceleration curve (relative mouse on Native v2; absolute fallback on RDP/VNC)
/// - 1-finger tap = Left Click (`0x01`)
/// - 2-finger tap = Right Click (`0x04`)
/// - Double-tap & hold = LMB Drag-Lock (`0x01`)
/// - 2-finger drag = smooth vertical & horizontal scroll wheel
/// - Tracks virtual cursor `(cursorX, cursorY)` clamped to active desktop bounds for Metal cursor & keyboard-safe pan.
public final class TrackpadGestureEngine {
    public private(set) var desktopWidth: Int32
    public private(set) var desktopHeight: Int32
    public private(set) var cursorX: Double
    public private(set) var cursorY: Double
    public private(set) var activeButtons: MouseButtonMask = []
    public private(set) var isDragLocked: Bool = false

    public var relativeMouseSupported: Bool
    public var inputAllowed: Bool
    public var naturalScrolling: Bool
    public var sensitivity: Double

    private var residualDx: Double = 0
    private var residualDy: Double = 0
    private var residualScrollY: Double = 0
    private var residualScrollX: Double = 0

    public init(
        desktopWidth: Int32 = 1920,
        desktopHeight: Int32 = 1080,
        relativeMouseSupported: Bool = true,
        inputAllowed: Bool = true,
        naturalScrolling: Bool = true,
        sensitivity: Double = 1.35
    ) {
        self.desktopWidth = max(1, desktopWidth)
        self.desktopHeight = max(1, desktopHeight)
        self.cursorX = Double(max(1, desktopWidth)) * 0.5
        self.cursorY = Double(max(1, desktopHeight)) * 0.5
        self.relativeMouseSupported = relativeMouseSupported
        self.inputAllowed = inputAllowed
        self.naturalScrolling = naturalScrolling
        self.sensitivity = sensitivity
    }

    public var cursorDesktopX: Int32 {
        Int32(min(max(Int(cursorX.rounded()), 0), Int(max(1, desktopWidth) - 1)))
    }

    public var cursorDesktopY: Int32 {
        Int32(min(max(Int(cursorY.rounded()), 0), Int(max(1, desktopHeight) - 1)))
    }

    public func updateDesktopSize(width: Int32, height: Int32) {
        desktopWidth = max(1, width)
        desktopHeight = max(1, height)
        cursorX = min(max(cursorX, 0), Double(desktopWidth - 1))
        cursorY = min(max(cursorY, 0), Double(desktopHeight - 1))
    }

    public func setCursorPosition(x: Int32, y: Int32) {
        cursorX = Double(min(max(x, 0), desktopWidth - 1))
        cursorY = Double(min(max(y, 0), desktopHeight - 1))
    }

    /// Processes a 1-finger pan delta (in iOS points) with smooth velocity acceleration.
    public func handlePan(deltaPointsX: Double, deltaPointsY: Double, dtSeconds: Double) -> [TrackpadOutputAction] {
        guard inputAllowed else { return [] }
        let dt = max(0.004, min(dtSeconds, 0.1))
        let distance = hypot(deltaPointsX, deltaPointsY)
        let speedPtsPerSec = distance / dt

        // Velocity-adaptive gain: 0.9x for fine pixel work, smoothly accelerating up to 2.8x on fast sweeps.
        let accel: Double
        if speedPtsPerSec < 80 {
            accel = 0.9
        } else if speedPtsPerSec < 400 {
            accel = 0.9 + ((speedPtsPerSec - 80) / 320.0) * 1.1
        } else {
            accel = min(2.8, 2.0 + ((speedPtsPerSec - 400) / 600.0) * 0.8)
        }

        let scaledX = deltaPointsX * sensitivity * accel + residualDx
        let scaledY = deltaPointsY * sensitivity * accel + residualDy
        let intDx = Int32(scaledX.rounded(.towardZero))
        let intDy = Int32(scaledY.rounded(.towardZero))
        residualDx = scaledX - Double(intDx)
        residualDy = scaledY - Double(intDy)

        guard intDx != 0 || intDy != 0 else { return [] }

        cursorX = min(max(cursorX + Double(intDx), 0), Double(desktopWidth - 1))
        cursorY = min(max(cursorY + Double(intDy), 0), Double(desktopHeight - 1))

        if relativeMouseSupported {
            return [.relativeMove(dx: intDx, dy: intDy, buttonMask: activeButtons.relativeMask)]
        } else {
            return [.absoluteMove(x: cursorDesktopX, y: cursorDesktopY, buttonMask: activeButtons.absoluteMask)]
        }
    }

    /// 1-finger tap: Left-Click (`0x01`). Cancels drag-lock if previously latched.
    public func handleSingleTap() -> [TrackpadOutputAction] {
        guard inputAllowed else { return [] }
        if isDragLocked {
            return setDragLock(false)
        }
        return click(button: .left)
    }

    /// 2-finger tap: Right-Click (`0x04`).
    public func handleTwoFingerTap() -> [TrackpadOutputAction] {
        guard inputAllowed else { return [] }
        return click(button: .right)
    }

    /// Virtual mouse button press/release (works concurrently with 1-finger trackpad movement).
    public func setButton(_ button: MouseButtonMask, pressed: Bool) -> [TrackpadOutputAction] {
        guard inputAllowed else { return [] }
        if pressed {
            activeButtons.insert(button)
        } else {
            activeButtons.remove(button)
            if button == .left {
                isDragLocked = false
            }
        }
        return [emitCurrentButtonState()]
    }

    /// Double-tap-and-hold or Virtual Mouse Drag-Lock toggle for latching Left Mouse Button (`0x01`).
    public func setDragLock(_ locked: Bool) -> [TrackpadOutputAction] {
        guard inputAllowed else { return [] }
        isDragLocked = locked
        if locked {
            activeButtons.insert(.left)
        } else {
            activeButtons.remove(.left)
        }
        return [emitCurrentButtonState()]
    }

    /// 2-finger scroll or right-edge scroll strip delta (in iOS points).
    /// Win32 `MOUSEEVENTF_WHEEL`: positive `deltaY` scrolls up (away from user); `120` = 1 detent.
    public func handleScroll(deltaPointsX: Double, deltaPointsY: Double) -> [TrackpadOutputAction] {
        guard inputAllowed else { return [] }
        let sign: Double = naturalScrolling ? 1.0 : -1.0
        let scale: Double = 6.0 // ~20 pt finger drag == 120 wheel detent
        let accY = deltaPointsY * scale * sign + residualScrollY
        let accX = deltaPointsX * scale * (-sign) + residualScrollX

        let stepY = Int16(clamping: Int(accY.rounded(.towardZero)))
        let stepX = Int16(clamping: Int(accX.rounded(.towardZero)))
        residualScrollY = accY - Double(stepY)
        residualScrollX = accX - Double(stepX)

        guard stepY != 0 || stepX != 0 else { return [] }
        return [.wheel(x: cursorDesktopX, y: cursorDesktopY, buttonMask: activeButtons.absoluteMask, deltaY: stepY, deltaX: stepX)]
    }

    /// Releases any held mouse buttons and drag-lock cleanly on disconnect or mode switch.
    public func releaseAllButtons() -> [TrackpadOutputAction] {
        guard !activeButtons.isEmpty || isDragLocked else { return [] }
        activeButtons = []
        isDragLocked = false
        residualDx = 0
        residualDy = 0
        return [emitCurrentButtonState()]
    }

    private func click(button: MouseButtonMask) -> [TrackpadOutputAction] {
        let downMask = activeButtons.union(button)
        let upMask = activeButtons.subtracting(button)
        if relativeMouseSupported {
            return [
                .relativeMove(dx: 0, dy: 0, buttonMask: downMask.relativeMask),
                .relativeMove(dx: 0, dy: 0, buttonMask: upMask.relativeMask)
            ]
        } else {
            return [
                .absoluteMove(x: cursorDesktopX, y: cursorDesktopY, buttonMask: downMask.absoluteMask),
                .absoluteMove(x: cursorDesktopX, y: cursorDesktopY, buttonMask: upMask.absoluteMask)
            ]
        }
    }

    private func emitCurrentButtonState() -> TrackpadOutputAction {
        if relativeMouseSupported {
            return .relativeMove(dx: 0, dy: 0, buttonMask: activeButtons.relativeMask)
        } else {
            return .absoluteMove(x: cursorDesktopX, y: cursorDesktopY, buttonMask: activeButtons.absoluteMask)
        }
    }
}
