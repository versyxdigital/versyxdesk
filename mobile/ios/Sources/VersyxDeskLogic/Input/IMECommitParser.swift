import Foundation

public enum IMECommitAction: Equatable, Sendable {
    case backspace(count: Int)
    case keyName(String)
    case unicodeText(String)
    case modifiedKey(keyName: String)
}

/// Pure-Swift sentinel-based IME commit parser for `IMEProxyTextView`.
///
/// How it works on iOS (supporting English, European diacritics, Cyrillic, Japanese Romaji/Kana/Kanji,
/// Simplified/Traditional Chinese Pinyin, Korean Hangul, and QuickType predictive text):
/// 1. The invisible `UITextView` always holds a 1-character zero-width-space sentinel (`"\u{200B}"`).
/// 2. While `markedTextRange != nil` (active CJK / dead-key composition), no actions are emitted.
/// 3. Once `markedTextRange == nil`, `parseCommittedBuffer(_:hasActiveModifiers:)` compares the buffer
///    against the sentinel:
///    - Empty buffer (`""`): the user tapped Backspace -> emit `.backspace(count: 1)` and restore sentinel.
///    - Committed Unicode text after stripping the sentinel: split `\n` -> `.keyName("enter")`,
///      `\t` -> `.keyName("tab")`, single ASCII char with active sticky modifiers -> `.modifiedKey(...)`,
///      otherwise -> `.unicodeText(...)` routed to `MobileDesktopSession.sendText(text:)` (`KEYEVENTF_UNICODE`).
public enum IMECommitParser {
    public static let sentinel: String = "\u{200B}"

    public static func parseCommittedBuffer(
        _ rawBuffer: String,
        isComposing: Bool,
        hasActiveStickyModifiers: Bool
    ) -> [IMECommitAction] {
        guard !isComposing else { return [] }

        if rawBuffer.isEmpty {
            return [.backspace(count: 1)]
        }

        if rawBuffer == sentinel {
            return []
        }

        let stripped = rawBuffer.replacingOccurrences(of: sentinel, with: "")
        guard !stripped.isEmpty else { return [] }

        // If sticky modifiers (e.g. Ctrl/Alt/Win) are armed and a single ASCII character was typed,
        // dispatch as a named key press so StickyModifierState composes `Ctrl+C` cleanly.
        if hasActiveStickyModifiers, stripped.count == 1, let ch = stripped.first {
            if ch == "\n" || ch == "\r" {
                return [.modifiedKey(keyName: "enter")]
            }
            if ch == "\t" {
                return [.modifiedKey(keyName: "tab")]
            }
            if ch == " " {
                return [.modifiedKey(keyName: "space")]
            }
            if ch.isASCII {
                return [.modifiedKey(keyName: String(ch).lowercased())]
            }
        }

        var actions: [IMECommitAction] = []
        var textChunk = ""

        func flushChunk() {
            if !textChunk.isEmpty {
                actions.append(.unicodeText(textChunk))
                textChunk.removeAll(keepingCapacity: true)
            }
        }

        for scalar in stripped.unicodeScalars {
            if scalar == "\n" || scalar == "\r" {
                flushChunk()
                actions.append(.keyName("enter"))
            } else if scalar == "\t" {
                flushChunk()
                actions.append(.keyName("tab"))
            } else {
                textChunk.unicodeScalars.append(scalar)
            }
        }
        flushChunk()
        return actions
    }
}
