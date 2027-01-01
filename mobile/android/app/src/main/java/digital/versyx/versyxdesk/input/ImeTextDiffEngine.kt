package digital.versyx.versyxdesk.input

import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.TextFieldValue

sealed class ImeActionEvent {
    data class UnicodeText(val text: String) : ImeActionEvent()
    data class Backspace(val count: Int) : ImeActionEvent()
    data object Enter : ImeActionEvent()
    data class Hotkey(val keys: List<String>) : ImeActionEvent()
}

data class ImeProcessResult(
    val events: List<ImeActionEvent>,
    val nextFieldValue: TextFieldValue,
    val composingPreview: String,
    val consumedStickyModifiers: Boolean = false,
)

/**
 * Pure-Kotlin composition-safe Android IME diff engine for European, Slavic, and CJK (Japanese,
 * Standard Chinese, Korean) input methods.
 *
 * Key invariants:
 * 1. While `value.composition != null`, ZERO partial pre-edit characters are emitted to the remote
 *    Windows PC so Kanji/Hanzi/Hangul conversion and swipe-typing never corrupt remote fields.
 * 2. Maintains a single invisible sentinel prefix (`\u200B`) so tapping Backspace on an empty input
 *    cleanly deletes the sentinel, emits `ImeActionEvent.Backspace(1)`, and restores the sentinel.
 * 3. When sticky PC modifiers (`Ctrl`/`Alt`/`Win`) are active and a single printable ASCII key is
 *    committed, intercepts it as `ImeActionEvent.Hotkey` (e.g. `Ctrl+C`) instead of plain typing.
 */
class ImeTextDiffEngine {
    private var lastCommittedBody: String = ""

    fun initialValue(): TextFieldValue = TextFieldValue(
        text = SENTINEL,
        selection = TextRange(SENTINEL.length),
    )

    fun reset(): TextFieldValue {
        lastCommittedBody = ""
        return initialValue()
    }

    fun processChange(
        newValue: TextFieldValue,
        activeStickyModifiers: List<String> = emptyList(),
    ): ImeProcessResult {
        val raw = newValue.text

        // Case 1: Active IME composition (CJK pre-edit, dead keys, underlined swipe word).
        if (newValue.composition != null) {
            val preview = raw.removePrefix(SENTINEL)
            return ImeProcessResult(
                events = emptyList(),
                nextFieldValue = newValue,
                composingPreview = preview,
            )
        }

        // Case 2: User pressed Backspace when the body was already empty (deleted sentinel).
        if (raw.isEmpty()) {
            val events = if (lastCommittedBody.isNotEmpty()) {
                val count = lastCommittedBody.codePointCount(0, lastCommittedBody.length)
                lastCommittedBody = ""
                listOf(ImeActionEvent.Backspace(count))
            } else {
                listOf(ImeActionEvent.Backspace(1))
            }
            return ImeProcessResult(
                events = events,
                nextFieldValue = initialValue(),
                composingPreview = "",
            )
        }

        val currentBody = raw.removePrefix(SENTINEL)
        if (currentBody == lastCommittedBody) {
            val normalized = ensureSentinel(currentBody, newValue.selection)
            return ImeProcessResult(
                events = emptyList(),
                nextFieldValue = normalized,
                composingPreview = "",
            )
        }

        // Compute minimal prefix diff between previous committed text and new committed text.
        val commonPrefix = commonPrefixLength(lastCommittedBody, currentBody)
        val deletedTail = lastCommittedBody.substring(commonPrefix)
        val insertedTail = currentBody.substring(commonPrefix)

        val events = mutableListOf<ImeActionEvent>()
        var consumedModifiers = false

        if (deletedTail.isNotEmpty()) {
            val deleteCount = deletedTail.codePointCount(0, deletedTail.length)
            if (deleteCount > 0) {
                events += ImeActionEvent.Backspace(deleteCount)
            }
        }

        if (insertedTail.isNotEmpty()) {
            val nonShiftMods = activeStickyModifiers.filterNot { it.equals("shift", ignoreCase = true) }
            if (nonShiftMods.isNotEmpty() && insertedTail.length == 1 && insertedTail[0] in '!'..'~') {
                events += ImeActionEvent.Hotkey(activeStickyModifiers + insertedTail[0].lowercaseChar().toString())
                consumedModifiers = true
            } else {
                emitTextWithNewlines(insertedTail, events)
            }
        }

        // Reset long committed buffer back to sentinel once safe so typing stays O(1).
        val shouldCompact = currentBody.contains('\n') ||
            consumedModifiers ||
            currentBody.length > MAX_RETAINED_BUFFER_CHARS

        val nextField = if (shouldCompact) {
            lastCommittedBody = ""
            initialValue()
        } else {
            lastCommittedBody = currentBody
            val textWithSentinel = SENTINEL + currentBody
            TextFieldValue(
                text = textWithSentinel,
                selection = TextRange(textWithSentinel.length),
            )
        }

        return ImeProcessResult(
            events = events,
            nextFieldValue = nextField,
            composingPreview = "",
            consumedStickyModifiers = consumedModifiers,
        )
    }

    private fun emitTextWithNewlines(delta: String, out: MutableList<ImeActionEvent>) {
        val normalized = delta.replace("\r\n", "\n").replace('\r', '\n')
        val segments = normalized.split('\n')
        segments.forEachIndexed { idx, segment ->
            if (segment.isNotEmpty()) {
                out += ImeActionEvent.UnicodeText(segment)
            }
            if (idx < segments.lastIndex) {
                out += ImeActionEvent.Enter
            }
        }
    }

    private fun ensureSentinel(body: String, currentSelection: TextRange): TextFieldValue {
        val text = SENTINEL + body
        val clampedStart = currentSelection.start.coerceIn(SENTINEL.length, text.length)
        val clampedEnd = currentSelection.end.coerceIn(SENTINEL.length, text.length)
        return TextFieldValue(text = text, selection = TextRange(clampedStart, clampedEnd))
    }

    private fun commonPrefixLength(a: String, b: String): Int {
        val minLen = minOf(a.length, b.length)
        var i = 0
        while (i < minLen && a[i] == b[i]) {
            i += 1
        }
        // Never split a UTF-16 surrogate pair across the boundary.
        if (i > 0 && i < a.length && Character.isLowSurrogate(a[i])) {
            i -= 1
        }
        return i
    }

    companion object {
        const val SENTINEL = "\u200B"
        const val MAX_RETAINED_BUFFER_CHARS = 48
    }
}
