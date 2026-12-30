import Foundation

/// Pure-Swift USB HID Keyboard Usage (`UIKeyboardHIDUsage.rawValue`) → canonical VersyxDesk key
/// name mapper (verified against `crates/versyxdesk-core/src/desktop/keysyms.rs`), with held-key
/// tracking and `Ctrl+Alt+G` relative-pointer-lock escape chord detection.
public final class HardwareKeyboardMapper {
    public private(set) var heldKeyNames: Set<String> = []

    public init() {}

    /// Maps a USB HID Keyboard Usage Page (`0x07`) code to a canonical VersyxDesk key name.
    public static func keyName(forHidUsage usage: Int) -> String? {
        switch usage {
        // Letters A..Z (0x04..0x1D)
        case 0x04...0x1D:
            let scalar = UnicodeScalar(Int(UnicodeScalar("a").value) + (usage - 0x04))
            return scalar.map { String($0) }
        // Numbers 1..9, 0 (0x1E..0x27)
        case 0x1E...0x26:
            return String(usage - 0x1E + 1)
        case 0x27: return "0"
        // Controls & Punctuation
        case 0x28: return "enter"
        case 0x29: return "escape"
        case 0x2A: return "backspace"
        case 0x2B: return "tab"
        case 0x2C: return "space"
        case 0x2D: return "minus"
        case 0x2E: return "equal"
        case 0x2F: return "["
        case 0x30: return "]"
        case 0x31: return "backslash"
        case 0x33: return "semicolon"
        case 0x34: return "quote"
        case 0x35: return "backtick"
        case 0x36: return "comma"
        case 0x37: return "period"
        case 0x38: return "slash"
        case 0x39: return "capslock"
        // Function keys F1..F12 (0x3A..0x45)
        case 0x3A...0x45:
            return "f\(usage - 0x3A + 1)"
        // Navigation cluster
        case 0x46: return "printscreen"
        case 0x47: return "scrolllock"
        case 0x48: return "pause"
        case 0x49: return "insert"
        case 0x4A: return "home"
        case 0x4B: return "pageup"
        case 0x4C: return "delete"
        case 0x4D: return "end"
        case 0x4E: return "pagedown"
        case 0x4F: return "right"
        case 0x50: return "left"
        case 0x51: return "down"
        case 0x52: return "up"
        case 0x53: return "numlock"
        // Keypad common keys
        case 0x54: return "slash"
        case 0x55: return "*"
        case 0x56: return "minus"
        case 0x57: return "plus"
        case 0x58: return "enter"
        case 0x59...0x61: return String(usage - 0x59 + 1)
        case 0x62: return "0"
        case 0x63: return "period"
        case 0x65: return "menu"
        // Modifiers (0xE0..0xE7)
        case 0xE0: return "ctrl"
        case 0xE1: return "shift"
        case 0xE2: return "alt"
        case 0xE3: return "win"
        case 0xE4: return "rctrl"
        case 0xE5: return "rshift"
        case 0xE6: return "ralt"
        case 0xE7: return "rwin"
        default:
            return nil
        }
    }

    /// Processes a physical key press/release. Returns `(keyName, isEscapeChord)`.
    /// When `Ctrl+Alt+G` is pressed while pointer lock is armed, callers should release pointer
    /// lock locally instead of forwarding `G` to the remote Windows host.
    public func handleKey(hidUsage: Int, pressed: Bool, pointerLocked: Bool) -> (keyName: String?, triggeredPointerUnlock: Bool) {
        guard let name = Self.keyName(forHidUsage: hidUsage) else {
            return (nil, false)
        }
        if pressed {
            heldKeyNames.insert(name)
            let hasCtrl = heldKeyNames.contains("ctrl") || heldKeyNames.contains("rctrl")
            let hasAlt = heldKeyNames.contains("alt") || heldKeyNames.contains("ralt")
            if pointerLocked && hasCtrl && hasAlt && name == "g" {
                return (nil, true)
            }
        } else {
            heldKeyNames.remove(name)
        }
        return (name, false)
    }

    /// Releases every currently held physical key cleanly (called on focus loss / disconnect).
    public func releaseAll() -> [KeyPressEvent] {
        let released = heldKeyNames.sorted().map { KeyPressEvent(keyName: $0, pressed: false) }
        heldKeyNames.removeAll()
        return released
    }
}
