import Foundation

public enum StickyModifierKey: String, CaseIterable, Hashable, Sendable {
    case ctrl
    case alt
    case shift
    case win

    public var displayLabel: String {
        switch self {
        case .ctrl: return "Ctrl"
        case .alt: return "Alt"
        case .shift: return "Shift"
        case .win: return "Win"
        }
    }

    /// Canonical key name accepted by `versyxdesk-mobile-core`'s `resolve_keysym` / `send_key_name`.
    public var coreKeyName: String {
        rawValue
    }
}

public enum StickyKeyLatchState: Equatable, Sendable {
    case off
    case oneShot
    case locked

    public var isActive: Bool {
        self != .off
    }
}

public struct KeyPressEvent: Equatable, Sendable {
    public var keyName: String
    public var pressed: Bool

    public init(keyName: String, pressed: Bool) {
        self.keyName = keyName
        self.pressed = pressed
    }
}

/// 3-state sticky modifier state machine (`off -> oneShot -> locked -> off`) for `Ctrl`, `Alt`,
/// `Shift`, and `Win`. Ensures remote modifier key-down/key-up edges stay strictly paired and
/// automatically releases one-shot modifiers after a regular keystroke or all modifiers on cleanup.
public struct StickyModifierState: Equatable, Sendable {
    private var states: [StickyModifierKey: StickyKeyLatchState] = [
        .ctrl: .off,
        .alt: .off,
        .shift: .off,
        .win: .off
    ]

    public init() {}

    public func state(of modifier: StickyModifierKey) -> StickyKeyLatchState {
        states[modifier] ?? .off
    }

    public var activeModifiers: [StickyModifierKey] {
        StickyModifierKey.allCases.filter { state(of: $0).isActive }
    }

    public var hasActiveModifiers: Bool {
        !activeModifiers.isEmpty
    }

    /// Cycles a modifier on tap:
    /// - `.off` -> `.oneShot` (emits remote key-down)
    /// - `.oneShot` -> `.locked` (keeps remote key held across multiple keystrokes)
    /// - `.locked` -> `.off` (emits remote key-up)
    public mutating func toggle(_ modifier: StickyModifierKey) -> [KeyPressEvent] {
        let current = state(of: modifier)
        switch current {
        case .off:
            states[modifier] = .oneShot
            return [KeyPressEvent(keyName: modifier.coreKeyName, pressed: true)]
        case .oneShot:
            states[modifier] = .locked
            return []
        case .locked:
            states[modifier] = .off
            return [KeyPressEvent(keyName: modifier.coreKeyName, pressed: false)]
        }
    }

    /// Emits down+up for a regular key while respecting currently held modifiers, then releases
    /// any `.oneShot` modifiers in reverse order (keeping `.locked` modifiers held).
    public mutating func pressRegularKey(_ keyName: String) -> [KeyPressEvent] {
        var events: [KeyPressEvent] = [
            KeyPressEvent(keyName: keyName, pressed: true),
            KeyPressEvent(keyName: keyName, pressed: false)
        ]
        for modifier in StickyModifierKey.allCases.reversed() where state(of: modifier) == .oneShot {
            states[modifier] = .off
            events.append(KeyPressEvent(keyName: modifier.coreKeyName, pressed: false))
        }
        return events
    }

    /// Releases every active (`.oneShot` or `.locked`) modifier immediately.
    /// Must be called on keyboard collapse, mode switch, disconnect, or app backgrounding.
    public mutating func releaseAll() -> [KeyPressEvent] {
        var events: [KeyPressEvent] = []
        for modifier in StickyModifierKey.allCases.reversed() where state(of: modifier).isActive {
            states[modifier] = .off
            events.append(KeyPressEvent(keyName: modifier.coreKeyName, pressed: false))
        }
        return events
    }
}
