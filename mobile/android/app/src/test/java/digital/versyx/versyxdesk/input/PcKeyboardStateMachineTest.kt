package digital.versyx.versyxdesk.input

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class PcKeyboardStateMachineTest {

    @Test
    fun oneShotArmedModifierReleasesAutomaticallyAfterRegularKey() {
        var now = 1_000L
        val sm = StickyModifierStateMachine(clockMs = { now })

        val armSteps = sm.onModifierTapped(PcModifierKey.CTRL)
        assertEquals(listOf(KeyDispatchStep("ctrl", true)), armSteps)
        assertEquals(StickyModifierState.ARMED, sm.snapshot()[PcModifierKey.CTRL])

        val keySteps = sm.onRegularKeyTapped("c")
        assertEquals(
            listOf(
                KeyDispatchStep("c", true),
                KeyDispatchStep("c", false),
                KeyDispatchStep("ctrl", false),
            ),
            keySteps,
        )
        assertEquals(StickyModifierState.OFF, sm.snapshot()[PcModifierKey.CTRL])
    }

    @Test
    fun doubleTapLocksModifierUntilTappedAgainOrReleasedAll() {
        var now = 1_000L
        val sm = StickyModifierStateMachine(doubleTapWindowMs = 350L, clockMs = { now })

        sm.onModifierTapped(PcModifierKey.ALT)
        now += 150L
        val lockSteps = sm.onModifierTapped(PcModifierKey.ALT)
        assertTrue("Double-tap keeps Alt held without redundant key-up", lockSteps.isEmpty())
        assertEquals(StickyModifierState.LOCKED, sm.snapshot()[PcModifierKey.ALT])

        // Regular key does NOT auto-release a LOCKED modifier (enables repeated Alt+Tab).
        val tabSteps = sm.onRegularKeyTapped("tab")
        assertEquals(
            listOf(KeyDispatchStep("tab", true), KeyDispatchStep("tab", false)),
            tabSteps,
        )
        assertEquals(StickyModifierState.LOCKED, sm.snapshot()[PcModifierKey.ALT])

        // Also arm Shift, then verify releaseAll() emits key-up for both held modifiers.
        sm.onModifierTapped(PcModifierKey.SHIFT)
        val cleanup = sm.releaseAll()
        assertEquals(
            setOf(KeyDispatchStep("alt", false), KeyDispatchStep("shift", false)),
            cleanup.toSet(),
        )
        assertTrue(sm.activeKeyNames().isEmpty())
    }
}
