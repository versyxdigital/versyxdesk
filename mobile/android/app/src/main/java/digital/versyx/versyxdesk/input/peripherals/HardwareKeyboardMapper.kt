package digital.versyx.versyxdesk.input.peripherals

import android.view.KeyEvent

/**
 * Translates physical Bluetooth/USB Android [KeyEvent] keycodes into VersyxDesk's canonical
 * cross-platform key tokens (`versyxdesk-core::desktop::keysyms`), and detects the local
 * `Ctrl+Alt+G` hardware pointer-capture release chord.
 */
object HardwareKeyboardMapper {

    /** Returns `true` when the key event matches the local `Ctrl+Alt+G` pointer release shortcut. */
    fun isPointerReleaseChord(event: KeyEvent): Boolean =
        event.keyCode == KeyEvent.KEYCODE_G && event.isCtrlPressed && event.isAltPressed

    /** Maps an Android [KeyEvent.keyCode] to a canonical VersyxDesk key name, or `null` if unmapped. */
    fun mapKeyCode(keyCode: Int): String? = when (keyCode) {
        // Letters
        KeyEvent.KEYCODE_A -> "a"
        KeyEvent.KEYCODE_B -> "b"
        KeyEvent.KEYCODE_C -> "c"
        KeyEvent.KEYCODE_D -> "d"
        KeyEvent.KEYCODE_E -> "e"
        KeyEvent.KEYCODE_F -> "f"
        KeyEvent.KEYCODE_G -> "g"
        KeyEvent.KEYCODE_H -> "h"
        KeyEvent.KEYCODE_I -> "i"
        KeyEvent.KEYCODE_J -> "j"
        KeyEvent.KEYCODE_K -> "k"
        KeyEvent.KEYCODE_L -> "l"
        KeyEvent.KEYCODE_M -> "m"
        KeyEvent.KEYCODE_N -> "n"
        KeyEvent.KEYCODE_O -> "o"
        KeyEvent.KEYCODE_P -> "p"
        KeyEvent.KEYCODE_Q -> "q"
        KeyEvent.KEYCODE_R -> "r"
        KeyEvent.KEYCODE_S -> "s"
        KeyEvent.KEYCODE_T -> "t"
        KeyEvent.KEYCODE_U -> "u"
        KeyEvent.KEYCODE_V -> "v"
        KeyEvent.KEYCODE_W -> "w"
        KeyEvent.KEYCODE_X -> "x"
        KeyEvent.KEYCODE_Y -> "y"
        KeyEvent.KEYCODE_Z -> "z"

        // Digits
        KeyEvent.KEYCODE_0, KeyEvent.KEYCODE_NUMPAD_0 -> "0"
        KeyEvent.KEYCODE_1, KeyEvent.KEYCODE_NUMPAD_1 -> "1"
        KeyEvent.KEYCODE_2, KeyEvent.KEYCODE_NUMPAD_2 -> "2"
        KeyEvent.KEYCODE_3, KeyEvent.KEYCODE_NUMPAD_3 -> "3"
        KeyEvent.KEYCODE_4, KeyEvent.KEYCODE_NUMPAD_4 -> "4"
        KeyEvent.KEYCODE_5, KeyEvent.KEYCODE_NUMPAD_5 -> "5"
        KeyEvent.KEYCODE_6, KeyEvent.KEYCODE_NUMPAD_6 -> "6"
        KeyEvent.KEYCODE_7, KeyEvent.KEYCODE_NUMPAD_7 -> "7"
        KeyEvent.KEYCODE_8, KeyEvent.KEYCODE_NUMPAD_8 -> "8"
        KeyEvent.KEYCODE_9, KeyEvent.KEYCODE_NUMPAD_9 -> "9"

        // Function keys
        KeyEvent.KEYCODE_F1 -> "f1"
        KeyEvent.KEYCODE_F2 -> "f2"
        KeyEvent.KEYCODE_F3 -> "f3"
        KeyEvent.KEYCODE_F4 -> "f4"
        KeyEvent.KEYCODE_F5 -> "f5"
        KeyEvent.KEYCODE_F6 -> "f6"
        KeyEvent.KEYCODE_F7 -> "f7"
        KeyEvent.KEYCODE_F8 -> "f8"
        KeyEvent.KEYCODE_F9 -> "f9"
        KeyEvent.KEYCODE_F10 -> "f10"
        KeyEvent.KEYCODE_F11 -> "f11"
        KeyEvent.KEYCODE_F12 -> "f12"

        // Modifiers
        KeyEvent.KEYCODE_CTRL_LEFT, KeyEvent.KEYCODE_CTRL_RIGHT -> "ctrl"
        KeyEvent.KEYCODE_ALT_LEFT, KeyEvent.KEYCODE_ALT_RIGHT -> "alt"
        KeyEvent.KEYCODE_SHIFT_LEFT, KeyEvent.KEYCODE_SHIFT_RIGHT -> "shift"
        KeyEvent.KEYCODE_META_LEFT, KeyEvent.KEYCODE_META_RIGHT -> "win"

        // Navigation & editing
        KeyEvent.KEYCODE_ESCAPE -> "escape"
        KeyEvent.KEYCODE_TAB -> "tab"
        KeyEvent.KEYCODE_ENTER, KeyEvent.KEYCODE_NUMPAD_ENTER -> "enter"
        KeyEvent.KEYCODE_SPACE -> "space"
        KeyEvent.KEYCODE_DEL -> "backspace"
        KeyEvent.KEYCODE_FORWARD_DEL -> "delete"
        KeyEvent.KEYCODE_INSERT -> "insert"
        KeyEvent.KEYCODE_MOVE_HOME -> "home"
        KeyEvent.KEYCODE_MOVE_END -> "end"
        KeyEvent.KEYCODE_PAGE_UP -> "pageup"
        KeyEvent.KEYCODE_PAGE_DOWN -> "pagedown"
        KeyEvent.KEYCODE_DPAD_UP -> "up"
        KeyEvent.KEYCODE_DPAD_DOWN -> "down"
        KeyEvent.KEYCODE_DPAD_LEFT -> "left"
        KeyEvent.KEYCODE_DPAD_RIGHT -> "right"
        KeyEvent.KEYCODE_CAPS_LOCK -> "capslock"
        KeyEvent.KEYCODE_SYSRQ -> "printscreen"
        KeyEvent.KEYCODE_BREAK -> "pause"

        // Punctuation (exact canonical tokens recognized by versyxdesk-core::desktop::keysyms)
        KeyEvent.KEYCODE_MINUS, KeyEvent.KEYCODE_NUMPAD_SUBTRACT -> "minus"
        KeyEvent.KEYCODE_EQUALS, KeyEvent.KEYCODE_NUMPAD_EQUALS -> "equal"
        KeyEvent.KEYCODE_LEFT_BRACKET -> "["
        KeyEvent.KEYCODE_RIGHT_BRACKET -> "]"
        KeyEvent.KEYCODE_BACKSLASH -> "backslash"
        KeyEvent.KEYCODE_SEMICOLON -> "semicolon"
        KeyEvent.KEYCODE_APOSTROPHE -> "quote"
        KeyEvent.KEYCODE_GRAVE -> "backtick"
        KeyEvent.KEYCODE_COMMA, KeyEvent.KEYCODE_NUMPAD_COMMA -> "comma"
        KeyEvent.KEYCODE_PERIOD, KeyEvent.KEYCODE_NUMPAD_DOT -> "period"
        KeyEvent.KEYCODE_SLASH, KeyEvent.KEYCODE_NUMPAD_DIVIDE -> "slash"
        else -> null
    }
}
