import SwiftUI
import UIKit
import VersyxDeskLogic

/// Invisible native `UITextView` proxy routing full iOS soft-keyboard input (including European
/// accented dead-keys, Cyrillic, Japanese Romaji/Kana/Kanji, Chinese Pinyin, Korean Hangul, and
/// QuickType predictive commits) into `IMECommitParser` without interfering with active composition.
struct IMEProxyTextView: UIViewRepresentable {
    let isActive: Bool
    let focusNonce: Int
    let hasActiveStickyModifiers: Bool
    let onActions: ([IMECommitAction]) -> Void

    func makeCoordinator() -> Coordinator {
        Coordinator(onActions: onActions)
    }

    func makeUIView(context: Context) -> SentinelTextView {
        let tv = SentinelTextView()
        tv.delegate = context.coordinator
        tv.backgroundColor = .clear
        tv.textColor = .clear
        tv.tintColor = .clear
        tv.autocorrectionType = .default
        tv.autocapitalizationType = .none
        tv.smartQuotesType = .no
        tv.smartDashesType = .no
        tv.smartInsertDeleteType = .no
        tv.spellCheckingType = .no
        tv.keyboardAppearance = .dark
        tv.returnKeyType = .default
        tv.text = IMECommitParser.sentinel
        tv.selectedRange = NSRange(location: tv.text.utf16.count, length: 0)
        return tv
    }

    func updateUIView(_ uiView: SentinelTextView, context: Context) {
        context.coordinator.hasActiveStickyModifiers = hasActiveStickyModifiers
        context.coordinator.onActions = onActions

        // Only claim or resign first responder on actual `isActive` edge transitions or explicit
        // user tap (`focusNonce`), so 1 Hz SwiftUI telemetry ticks never re-open a dismissed keyboard.
        let previouslyActive = context.coordinator.wasActive
        let explicitRefocus = isActive && (context.coordinator.lastFocusNonce != focusNonce)
        if isActive != previouslyActive || explicitRefocus {
            context.coordinator.wasActive = isActive
            context.coordinator.lastFocusNonce = focusNonce
            if isActive {
                if !uiView.isFirstResponder {
                    DispatchQueue.main.async {
                        uiView.becomeFirstResponder()
                    }
                }
            } else {
                if uiView.isFirstResponder {
                    DispatchQueue.main.async {
                        uiView.resignFirstResponder()
                    }
                }
            }
        }
    }

    final class SentinelTextView: UITextView {
        override var canBecomeFirstResponder: Bool { true }
    }

    final class Coordinator: NSObject, UITextViewDelegate {
        var wasActive: Bool = false
        var lastFocusNonce: Int = -1
        var hasActiveStickyModifiers: Bool = false
        var onActions: ([IMECommitAction]) -> Void
        private var isResettingSentinel = false

        init(onActions: @escaping ([IMECommitAction]) -> Void) {
            self.onActions = onActions
        }

        func textViewDidChange(_ textView: UITextView) {
            guard !isResettingSentinel else { return }
            let isComposing = (textView.markedTextRange != nil)
            let buffer = textView.text ?? ""
            let actions = IMECommitParser.parseCommittedBuffer(
                buffer,
                isComposing: isComposing,
                hasActiveStickyModifiers: hasActiveStickyModifiers
            )
            guard !isComposing else { return }

            if !actions.isEmpty {
                onActions(actions)
            }
            resetSentinel(in: textView)
        }

        private func resetSentinel(in textView: UITextView) {
            isResettingSentinel = true
            textView.text = IMECommitParser.sentinel
            let end = (textView.text as NSString).length
            textView.selectedRange = NSRange(location: end, length: 0)
            isResettingSentinel = false
        }
    }
}
