import Foundation

public struct RawTouchSample: Equatable, Sendable {
    public var touchKey: Int
    public var phase: TouchContactPhase
    public var desktopX: Int32
    public var desktopY: Int32
    public var contactRadiusPx: UInt16
    public var normalizedPressure: Double // 0.0 ... 1.0

    public init(
        touchKey: Int,
        phase: TouchContactPhase,
        desktopX: Int32,
        desktopY: Int32,
        contactRadiusPx: UInt16 = 8,
        normalizedPressure: Double = 0.5
    ) {
        self.touchKey = touchKey
        self.phase = phase
        self.desktopX = desktopX
        self.desktopY = desktopY
        self.contactRadiusPx = contactRadiusPx
        self.normalizedPressure = normalizedPressure
    }
}

public enum DirectTouchAction: Equatable, Sendable {
    case nativeTouch(contacts: [TouchContactModel])
    case fallbackMouse(x: Int32, y: Int32, buttonMask: UInt32)
}

/// Pure-Swift Direct Touch engine supporting up to 10 simultaneous Windows `PT_TOUCH` (`0x3F`)
/// contacts with stable contact ID allocation, primary-finger flagging, pressure scaling
/// (`0..=1024`), and clean absolute-mouse fallback for Direct RDP / VNC / legacy hosts.
public final class DirectTouchEngine {
    public var touchInputSupported: Bool
    public var inputAllowed: Bool

    private var activeContactIds: [Int: UInt32] = [:]
    private var primaryTouchKey: Int?
    private var nextContactId: UInt32 = 1
    private var fallbackPrimaryKey: Int?
    public private(set) var lastDesktopX: Int32 = 0
    public private(set) var lastDesktopY: Int32 = 0

    public init(touchInputSupported: Bool = true, inputAllowed: Bool = true) {
        self.touchInputSupported = touchInputSupported
        self.inputAllowed = inputAllowed
    }

    public var activeContactCount: Int {
        activeContactIds.count
    }

    public func processTouches(_ samples: [RawTouchSample]) -> [DirectTouchAction] {
        guard inputAllowed, !samples.isEmpty else { return [] }

        if touchInputSupported {
            return processNativeMultiTouch(samples)
        } else {
            return processMouseFallback(samples)
        }
    }

    /// Long-press right-click helper used when host does not support native `0x3F` touch (RDP/VNC).
    public func emitFallbackRightClick(desktopX: Int32, desktopY: Int32) -> [DirectTouchAction] {
        guard inputAllowed else { return [] }
        lastDesktopX = desktopX
        lastDesktopY = desktopY
        return [
            .fallbackMouse(x: desktopX, y: desktopY, buttonMask: MouseButtonMask.right.absoluteMask),
            .fallbackMouse(x: desktopX, y: desktopY, buttonMask: 0)
        ]
    }

    /// Emits clean cancel/up events for all active contacts (called on disconnect or gesture interrupt).
    public func cancelAllTouches() -> [DirectTouchAction] {
        if touchInputSupported {
            guard !activeContactIds.isEmpty else { return [] }
            let contacts: [TouchContactModel] = activeContactIds.map { key, cid in
                var flags = TouchContactFlag.confidence
                if key == primaryTouchKey {
                    flags.insert(.primary)
                }
                return TouchContactModel(
                    contactId: cid,
                    phase: .cancel,
                    flags: flags.rawValue,
                    x: lastDesktopX,
                    y: lastDesktopY,
                    contactWidth: 12,
                    contactHeight: 12,
                    pressure: 0
                )
            }
            activeContactIds.removeAll()
            primaryTouchKey = nil
            return [.nativeTouch(contacts: Array(contacts.prefix(TouchContactModel.maxContactsPerEvent)))]
        } else if fallbackPrimaryKey != nil {
            fallbackPrimaryKey = nil
            return [.fallbackMouse(x: lastDesktopX, y: lastDesktopY, buttonMask: 0)]
        }
        return []
    }

    private func processNativeMultiTouch(_ samples: [RawTouchSample]) -> [DirectTouchAction] {
        var contacts: [TouchContactModel] = []
        contacts.reserveCapacity(min(samples.count, TouchContactModel.maxContactsPerEvent))

        for sample in samples {
            let contactId: UInt32
            if let existing = activeContactIds[sample.touchKey] {
                contactId = existing
            } else {
                guard sample.phase == .down, activeContactIds.count < TouchContactModel.maxContactsPerEvent else {
                    continue
                }
                contactId = allocateContactId()
                activeContactIds[sample.touchKey] = contactId
                if primaryTouchKey == nil {
                    primaryTouchKey = sample.touchKey
                }
            }

            if sample.touchKey == primaryTouchKey {
                lastDesktopX = sample.desktopX
                lastDesktopY = sample.desktopY
            }

            var flags = TouchContactFlag.confidence
            if sample.touchKey == primaryTouchKey {
                flags.insert(.primary)
            }

            let clampedNorm = min(max(sample.normalizedPressure, 0.0), 1.0)
            let pressureVal: UInt16 = (sample.phase == .up || sample.phase == .cancel)
                ? 0
                : UInt16((clampedNorm * Double(TouchContactModel.maxPressure)).rounded())
            let diameter = max(UInt16(4), min(sample.contactRadiusPx &* 2, 128))

            contacts.append(
                TouchContactModel(
                    contactId: contactId,
                    phase: sample.phase,
                    flags: flags.rawValue,
                    x: sample.desktopX,
                    y: sample.desktopY,
                    contactWidth: diameter,
                    contactHeight: diameter,
                    pressure: pressureVal
                )
            )

            if sample.phase == .up || sample.phase == .cancel {
                activeContactIds.removeValue(forKey: sample.touchKey)
                if primaryTouchKey == sample.touchKey {
                    primaryTouchKey = activeContactIds.keys.sorted().first
                }
            }

            if contacts.count >= TouchContactModel.maxContactsPerEvent {
                break
            }
        }

        return contacts.isEmpty ? [] : [.nativeTouch(contacts: contacts)]
    }

    private func processMouseFallback(_ samples: [RawTouchSample]) -> [DirectTouchAction] {
        var actions: [DirectTouchAction] = []
        for sample in samples {
            switch sample.phase {
            case .down:
                if fallbackPrimaryKey == nil {
                    fallbackPrimaryKey = sample.touchKey
                    lastDesktopX = sample.desktopX
                    lastDesktopY = sample.desktopY
                    actions.append(.fallbackMouse(x: sample.desktopX, y: sample.desktopY, buttonMask: MouseButtonMask.left.absoluteMask))
                }
            case .move:
                if fallbackPrimaryKey == sample.touchKey {
                    lastDesktopX = sample.desktopX
                    lastDesktopY = sample.desktopY
                    actions.append(.fallbackMouse(x: sample.desktopX, y: sample.desktopY, buttonMask: MouseButtonMask.left.absoluteMask))
                }
            case .up, .cancel:
                if fallbackPrimaryKey == sample.touchKey {
                    fallbackPrimaryKey = nil
                    lastDesktopX = sample.desktopX
                    lastDesktopY = sample.desktopY
                    actions.append(.fallbackMouse(x: sample.desktopX, y: sample.desktopY, buttonMask: 0))
                }
            }
        }
        return actions
    }

    private func allocateContactId() -> UInt32 {
        let allocated = nextContactId
        nextContactId = nextContactId >= 0x7FFF_FFFF ? 1 : nextContactId + 1
        return allocated
    }
}
