package digital.versyx.versyxdesk.input

import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.TextFieldValue
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class ImeTextDiffEngineTest {

    @Test
    fun suppressesCjkPreEditDuringCompositionAndEmitsSingleCommittedKanjiAndHangul() {
        val engine = ImeTextDiffEngine()
        val s = ImeTextDiffEngine.SENTINEL

        // Japanese MS-IME / Gboard pre-edit: composition != null -> ZERO events transmitted!
        val composing1 = engine.processChange(
            TextFieldValue(text = "${s}nihon", selection = TextRange(6), composition = TextRange(1, 6)),
        )
        assertTrue(composing1.events.isEmpty())
        assertEquals("nihon", composing1.composingPreview)

        val composing2 = engine.processChange(
            TextFieldValue(text = "${s}にほん", selection = TextRange(4), composition = TextRange(1, 4)),
        )
        assertTrue(composing2.events.isEmpty())
        assertEquals("にほん", composing2.composingPreview)

        // Commit Japanese Kanji (composition == null) -> emits exact Unicode string once.
        val committedJa = engine.processChange(
            TextFieldValue(text = "${s}日本語", selection = TextRange(4), composition = null),
        )
        assertEquals(listOf(ImeActionEvent.UnicodeText("日本語")), committedJa.events)
        assertEquals("", committedJa.composingPreview)

        // Commit Korean Hangul + Polish diacritics + Cyrillic seamlessly.
        val committedMulti = engine.processChange(
            TextFieldValue(text = "${s}日本語 한국어 zażółć привет", selection = TextRange(22), composition = null),
        )
        assertEquals(listOf(ImeActionEvent.UnicodeText(" 한국어 zażółć привет")), committedMulti.events)
    }

    @Test
    fun sentinelBackspaceOnEmptyFieldEmitsRemoteBackspaceAndRestoresSentinel() {
        val engine = ImeTextDiffEngine()

        // Deleting the invisible sentinel triggers exactly 1 remote Backspace and restores sentinel.
        val res = engine.processChange(TextFieldValue(text = "", selection = TextRange(0)))
        assertEquals(listOf(ImeActionEvent.Backspace(1)), res.events)
        assertEquals(ImeTextDiffEngine.SENTINEL, res.nextFieldValue.text)
    }

    @Test
    fun enterKeyAndStickyModifierHotkeyInterceptionWorkCleanly() {
        val engine = ImeTextDiffEngine()
        val s = ImeTextDiffEngine.SENTINEL

        val enterRes = engine.processChange(TextFieldValue(text = "${s}hello\n", selection = TextRange(7)))
        assertEquals(
            listOf(ImeActionEvent.UnicodeText("hello"), ImeActionEvent.Enter),
            enterRes.events,
        )
        assertEquals(ImeTextDiffEngine.SENTINEL, enterRes.nextFieldValue.text)

        // Sticky Ctrl armed + typing 'c' intercepts as Hotkey(["ctrl", "c"]).
        val hotkeyRes = engine.processChange(
            newValue = TextFieldValue(text = "${s}C", selection = TextRange(2)),
            activeStickyModifiers = listOf("ctrl"),
        )
        assertEquals(listOf(ImeActionEvent.Hotkey(listOf("ctrl", "c"))), hotkeyRes.events)
        assertTrue(hotkeyRes.consumedStickyModifiers)
    }
}
