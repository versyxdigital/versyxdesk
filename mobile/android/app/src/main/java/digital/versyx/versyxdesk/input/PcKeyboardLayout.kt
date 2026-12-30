package digital.versyx.versyxdesk.input

enum class StickyModifierState {
    OFF,
    ARMED,
    LOCKED,
}

enum class PcModifierKey(val label: String, val keyName: String) {
    CTRL("Ctrl", "ctrl"),
    ALT("Alt", "alt"),
    SHIFT("Shift", "shift"),
    WIN("Win", "win"),
}

data class KeyDispatchStep(
    val keyName: String,
    val pressed: Boolean,
)

/**
 * 3-state sticky modifier state machine (`OFF` -> `ARMED` one-shot -> `LOCKED` on double-tap ->
 * `OFF`) guaranteeing every pressed modifier emits a matching key-up on auto-release, mode switch,
 * or session teardown.
 */
class StickyModifierStateMachine(
    private val doubleTapWindowMs: Long = 350L,
    private val clockMs: () -> Long = { System.currentTimeMillis() },
) {
    private val states = mutableMapOf(
        PcModifierKey.CTRL to StickyModifierState.OFF,
        PcModifierKey.ALT to StickyModifierState.OFF,
        PcModifierKey.SHIFT to StickyModifierState.OFF,
        PcModifierKey.WIN to StickyModifierState.OFF,
    )
    private val lastTapMs = mutableMapOf<PcModifierKey, Long>()

    fun snapshot(): Map<PcModifierKey, StickyModifierState> = states.toMap()

    fun activeKeyNames(): List<String> =
        PcModifierKey.entries
            .filter { states[it] != StickyModifierState.OFF }
            .map { it.keyName }

    fun onModifierTapped(modifier: PcModifierKey): List<KeyDispatchStep> {
        val now = clockMs()
        val current = states[modifier] ?: StickyModifierState.OFF
        val prevTap = lastTapMs[modifier] ?: 0L
        lastTapMs[modifier] = now

        return when (current) {
            StickyModifierState.OFF -> {
                states[modifier] = StickyModifierState.ARMED
                listOf(KeyDispatchStep(modifier.keyName, pressed = true))
            }
            StickyModifierState.ARMED -> {
                if (now - prevTap <= doubleTapWindowMs) {
                    states[modifier] = StickyModifierState.LOCKED
                    // Modifier is already held down on host; keep it down.
                    emptyList()
                } else {
                    states[modifier] = StickyModifierState.OFF
                    listOf(KeyDispatchStep(modifier.keyName, pressed = false))
                }
            }
            StickyModifierState.LOCKED -> {
                states[modifier] = StickyModifierState.OFF
                listOf(KeyDispatchStep(modifier.keyName, pressed = false))
            }
        }
    }

    /**
     * Produces the exact key-down/key-up sequence for a non-modifier PC key press, automatically
     * releasing all one-shot [StickyModifierState.ARMED] modifiers while keeping [LOCKED] ones held.
     */
    fun onRegularKeyTapped(keyName: String): List<KeyDispatchStep> {
        val steps = mutableListOf<KeyDispatchStep>()
        steps += KeyDispatchStep(keyName, pressed = true)
        steps += KeyDispatchStep(keyName, pressed = false)
        for (mod in PcModifierKey.entries) {
            if (states[mod] == StickyModifierState.ARMED) {
                states[mod] = StickyModifierState.OFF
                steps += KeyDispatchStep(mod.keyName, pressed = false)
            }
        }
        return steps
    }

    /**
     * Releases every currently held (`ARMED` or `LOCKED`) modifier cleanly. Must be invoked on
     * keyboard mode switch, session disconnect, or Activity backgrounding.
     */
    fun releaseAll(): List<KeyDispatchStep> {
        val steps = mutableListOf<KeyDispatchStep>()
        for (mod in PcModifierKey.entries) {
            if (states[mod] != StickyModifierState.OFF) {
                states[mod] = StickyModifierState.OFF
                steps += KeyDispatchStep(mod.keyName, pressed = false)
            }
        }
        lastTapMs.clear()
        return steps
    }
}

data class PcKeyCap(
    val label: String,
    val keyName: String,
    val weight: Float = 1f,
    val modifier: PcModifierKey? = null,
)

object PcKeyboardRows {
    val functionStrip: List<PcKeyCap> = listOf(
        PcKeyCap("Esc", "escape"),
        PcKeyCap("F1", "f1"),
        PcKeyCap("F2", "f2"),
        PcKeyCap("F3", "f3"),
        PcKeyCap("F4", "f4"),
        PcKeyCap("F5", "f5"),
        PcKeyCap("F6", "f6"),
        PcKeyCap("F7", "f7"),
        PcKeyCap("F8", "f8"),
        PcKeyCap("F9", "f9"),
        PcKeyCap("F10", "f10"),
        PcKeyCap("F11", "f11"),
        PcKeyCap("F12", "f12"),
        PcKeyCap("PrtSc", "printscreen"),
        PcKeyCap("Ins", "insert"),
        PcKeyCap("Del", "delete"),
        PcKeyCap("Home", "home"),
        PcKeyCap("End", "end"),
        PcKeyCap("PgUp", "pageup"),
        PcKeyCap("PgDn", "pagedown"),
    )

    val rowNumbers: List<PcKeyCap> = listOf(
        PcKeyCap("`", "backtick"),
        PcKeyCap("1", "1"),
        PcKeyCap("2", "2"),
        PcKeyCap("3", "3"),
        PcKeyCap("4", "4"),
        PcKeyCap("5", "5"),
        PcKeyCap("6", "6"),
        PcKeyCap("7", "7"),
        PcKeyCap("8", "8"),
        PcKeyCap("9", "9"),
        PcKeyCap("0", "0"),
        PcKeyCap("-", "minus"),
        PcKeyCap("=", "equal"),
        PcKeyCap("⌫", "backspace", weight = 1.4f),
    )

    val rowTopAlpha: List<PcKeyCap> = listOf(
        PcKeyCap("Tab", "tab", weight = 1.3f),
        PcKeyCap("Q", "q"),
        PcKeyCap("W", "w"),
        PcKeyCap("E", "e"),
        PcKeyCap("R", "r"),
        PcKeyCap("T", "t"),
        PcKeyCap("Y", "y"),
        PcKeyCap("U", "u"),
        PcKeyCap("I", "i"),
        PcKeyCap("O", "o"),
        PcKeyCap("P", "p"),
        PcKeyCap("[", "["),
        PcKeyCap("]", "]"),
        PcKeyCap("\\", "backslash"),
    )

    val rowHomeAlpha: List<PcKeyCap> = listOf(
        PcKeyCap("Caps", "capslock", weight = 1.4f),
        PcKeyCap("A", "a"),
        PcKeyCap("S", "s"),
        PcKeyCap("D", "d"),
        PcKeyCap("F", "f"),
        PcKeyCap("G", "g"),
        PcKeyCap("H", "h"),
        PcKeyCap("J", "j"),
        PcKeyCap("K", "k"),
        PcKeyCap("L", "l"),
        PcKeyCap(";", "semicolon"),
        PcKeyCap("'", "quote"),
        PcKeyCap("Enter", "enter", weight = 1.6f),
    )

    val rowBottomAlpha: List<PcKeyCap> = listOf(
        PcKeyCap("Shift", "shift", weight = 1.5f, modifier = PcModifierKey.SHIFT),
        PcKeyCap("Z", "z"),
        PcKeyCap("X", "x"),
        PcKeyCap("C", "c"),
        PcKeyCap("V", "v"),
        PcKeyCap("B", "b"),
        PcKeyCap("N", "n"),
        PcKeyCap("M", "m"),
        PcKeyCap(",", "comma"),
        PcKeyCap(".", "period"),
        PcKeyCap("/", "slash"),
        PcKeyCap("↑", "up"),
        PcKeyCap("Del", "delete", weight = 1.1f),
    )

    val rowModifiersAndArrows: List<PcKeyCap> = listOf(
        PcKeyCap("Ctrl", "ctrl", weight = 1.25f, modifier = PcModifierKey.CTRL),
        PcKeyCap("Win", "win", weight = 1.1f, modifier = PcModifierKey.WIN),
        PcKeyCap("Alt", "alt", weight = 1.1f, modifier = PcModifierKey.ALT),
        PcKeyCap("Space", "space", weight = 3.4f),
        PcKeyCap("←", "left"),
        PcKeyCap("↓", "down"),
        PcKeyCap("→", "right"),
    )
}
