import Foundation

public enum KeymapButtonShapeModel: String, Codable, CaseIterable, Hashable, Sendable {
    case circle
    case pill

    public var label: String {
        switch self {
        case .circle: return "Circle"
        case .pill: return "Pill"
        }
    }
}

public enum KeymapStickSideModel: String, Codable, CaseIterable, Hashable, Sendable {
    case left
    case right

    public var label: String {
        switch self {
        case .left: return "Left Stick"
        case .right: return "Right Stick"
        }
    }
}

/// Pure-Swift mirror of Rust `MobileKeymapAction` (`crates/versyxdesk-mobile-core/src/keymap.rs`).
public enum KeymapActionModel: Codable, Hashable, Sendable {
    case keyChord(keys: [String])
    case mouseButton(buttonMask: UInt8)
    case mouseWheel(deltaY: Int16, deltaX: Int16)
    case gamepadButton(buttonMask: UInt16)
    case gamepadTrigger(isRight: Bool)

    public var summaryLabel: String {
        switch self {
        case .keyChord(let keys):
            return keys.map { $0.uppercased() }.joined(separator: "+")
        case .mouseButton(let mask):
            if mask & 0x01 != 0 { return "LMB" }
            if mask & 0x04 != 0 { return "RMB" }
            if mask & 0x02 != 0 { return "MMB" }
            if mask & 0x08 != 0 { return "X1" }
            if mask & 0x10 != 0 { return "X2" }
            return "Mouse"
        case .mouseWheel(let dy, _):
            return dy >= 0 ? "Wheel Up" : "Wheel Down"
        case .gamepadButton(let mask):
            return Self.gamepadButtonLabel(mask)
        case .gamepadTrigger(let isRight):
            return isRight ? "RT" : "LT"
        }
    }

    private static func gamepadButtonLabel(_ mask: UInt16) -> String {
        switch mask {
        case 0x1000: return "A"
        case 0x2000: return "B"
        case 0x4000: return "X"
        case 0x8000: return "Y"
        case 0x0100: return "LB"
        case 0x0200: return "RB"
        case 0x0040: return "L3"
        case 0x0080: return "R3"
        case 0x0010: return "Start"
        case 0x0020: return "Back"
        case 0x0001: return "D-Up"
        case 0x0002: return "D-Down"
        case 0x0004: return "D-Left"
        case 0x0008: return "D-Right"
        default: return String(format: "BTN 0x%04X", mask)
        }
    }
}

public struct KeymapRadialSliceModel: Codable, Hashable, Sendable {
    public var label: String
    public var action: KeymapActionModel

    public init(label: String, action: KeymapActionModel) {
        self.label = label
        self.action = action
    }
}

/// Pure-Swift mirror of Rust `MobileKeymapControlKind`.
public enum KeymapControlKindModel: Codable, Hashable, Sendable {
    case wasdStick(upKey: String, downKey: String, leftKey: String, rightKey: String, sprintKey: String?, deadzone: Float)
    case analogStick(side: KeymapStickSideModel, deadzone: Float, clickButton: Bool)
    case dPad(up: KeymapActionModel, down: KeymapActionModel, left: KeymapActionModel, right: KeymapActionModel)
    case keyButton(label: String, shape: KeymapButtonShapeModel, action: KeymapActionModel, toggleHold: Bool)
    case radialMenu(label: String, slices: [KeymapRadialSliceModel])
    case touchLookPad(width: Float, height: Float, sensitivity: Float, invertY: Bool)

    public var displayTitle: String {
        switch self {
        case .wasdStick: return "WASD"
        case .analogStick(let side, _, _): return side == .left ? "LS" : "RS"
        case .dPad: return "D-Pad"
        case .keyButton(let label, _, _, _): return label
        case .radialMenu(let label, _): return label
        case .touchLookPad: return "Look"
        }
    }
}

public struct KeymapControlModel: Identifiable, Codable, Hashable, Sendable {
    public var id: String
    public var x: Float
    public var y: Float
    public var size: Float
    public var opacity: Float
    public var kind: KeymapControlKindModel

    public init(
        id: String = "ctrl-\(UUID().uuidString.prefix(8).lowercased())",
        x: Float,
        y: Float,
        size: Float = 0.12,
        opacity: Float = 0.72,
        kind: KeymapControlKindModel
    ) {
        self.id = id
        self.x = min(max(x, 0.0), 1.0)
        self.y = min(max(y, 0.0), 1.0)
        self.size = min(max(size, 0.04), 0.50)
        self.opacity = min(max(opacity, 0.15), 1.0)
        self.kind = kind
    }
}

public struct KeymapProfileModel: Identifiable, Codable, Hashable, Sendable {
    public static let schemaVersion: UInt32 = 1
    public static let maxJsonBytes: Int = 256 * 1024
    public static let maxControls: Int = 48

    public var schemaVersion: UInt32
    public var id: String
    public var name: String
    public var description: String?
    public var hostId: String?
    public var controls: [KeymapControlModel]
    public var updatedAt: String

    public init(
        schemaVersion: UInt32 = KeymapProfileModel.schemaVersion,
        id: String = "profile-\(UUID().uuidString.prefix(8).lowercased())",
        name: String,
        description: String? = nil,
        hostId: String? = nil,
        controls: [KeymapControlModel] = [],
        updatedAt: String = ISO8601DateFormatter().string(from: Date())
    ) {
        self.schemaVersion = schemaVersion
        self.id = id
        self.name = name
        self.description = description
        self.hostId = hostId
        self.controls = Array(controls.prefix(Self.maxControls))
        self.updatedAt = updatedAt
    }
}
