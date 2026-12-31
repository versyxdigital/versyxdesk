import SwiftUI
import UIKit
import VersyxDeskLogic

/// Unified 3-Mode Mobile Keyboard Bar (`Input` | `Shortcuts` | `PC Keys`) with automatic
/// keyboard-height observation driving cursor-safe viewport panning above the soft keyboard.
struct MobileKeyboardBar: View {
    @ObservedObject var viewModel: SessionViewModel
    let mode: KeyboardBarMode
    let containerHeight: CGFloat

    @EnvironmentObject private var l10n: LocalizationStore
    @State private var systemKeyboardHeight: CGFloat = 0
    @State private var barHeight: CGFloat = 44
    @State private var armedCadButtonId: String? = nil
    @State private var inputFocusNonce: Int = 0

    private let lightHaptic = UIImpactFeedbackGenerator(style: .light)

    var body: some View {
        VStack(spacing: 0) {
            // Hidden IME text view active only in `.input` mode
            IMEProxyTextView(
                isActive: mode == .input,
                focusNonce: inputFocusNonce,
                hasActiveStickyModifiers: viewModel.stickyModifiers.hasActiveModifiers
            ) { actions in
                viewModel.handleIMEActions(actions)
            }
            .frame(width: 1, height: 1)
            .opacity(0.01)
            .allowsHitTesting(false)

            HairlineDivider(color: VersyxTheme.hairlineStrong)

            // Mode header bar
            HStack(spacing: 6) {
                HStack(spacing: 2) {
                    ForEach(KeyboardBarMode.allCases, id: \.self) { tab in
                        Button {
                            lightHaptic.impactOccurred()
                            armedCadButtonId = nil
                            if tab == .input {
                                inputFocusNonce &+= 1
                            }
                            viewModel.setKeyboardBarMode(tab)
                        } label: {
                            Text(tab.label)
                                .font(VersyxTheme.ui(12, weight: mode == tab ? .semibold : .medium))
                                .foregroundStyle(mode == tab ? VersyxTheme.textPrimary : VersyxTheme.textMuted)
                                .padding(.horizontal, 10)
                                .padding(.vertical, 5)
                                .background(
                                    RoundedRectangle(cornerRadius: VersyxTheme.radiusXS, style: .continuous)
                                        .fill(mode == tab ? VersyxTheme.active : Color.clear)
                                )
                        }
                        .buttonStyle(.plain)
                    }
                }
                .padding(2)
                .background(
                    RoundedRectangle(cornerRadius: VersyxTheme.radiusSM, style: .continuous)
                        .fill(VersyxTheme.input)
                )
                .overlay(
                    RoundedRectangle(cornerRadius: VersyxTheme.radiusSM, style: .continuous)
                        .strokeBorder(VersyxTheme.hairline, lineWidth: 1)
                )

                Spacer()

                if viewModel.stickyModifiers.hasActiveModifiers {
                    Button {
                        viewModel.releaseAllStickyModifiers()
                    } label: {
                        VersyxBadge(
                            text: viewModel.stickyModifiers.activeModifiers.map(\.displayLabel).joined(separator: "+"),
                            tint: VersyxTheme.warningAmber,
                            fill: VersyxTheme.warningAmber.opacity(0.14),
                            border: VersyxTheme.warningAmber.opacity(0.45)
                        )
                    }
                    .buttonStyle(.plain)
                }

                Button {
                    viewModel.setKeyboardBarMode(nil)
                } label: {
                    Image(systemName: "keyboard.chevron.compact.down")
                        .font(.system(size: 14, weight: .medium))
                        .foregroundStyle(VersyxTheme.textSecondary)
                        .padding(6)
                }
                .buttonStyle(.plain)
                .accessibilityLabel(l10n.tr(.sessionShellDismissKeyboard, fallback: "Dismiss keyboard"))
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 6)
            .background(VersyxTheme.surface)

            HairlineDivider(color: VersyxTheme.hairline)

            switch mode {
            case .input:
                inputQuickAccessoryRow
            case .shortcuts:
                shortcutsDeckGrid
            case .pcKeyboard:
                tactilePcKeyboard
            }
        }
        .background(
            GeometryReader { geo in
                Color.clear
                    .onAppear {
                        barHeight = geo.size.height
                        syncOcclusion()
                    }
                    .onChange(of: geo.size.height) { _, newHeight in
                        barHeight = newHeight
                        syncOcclusion()
                    }
            }
        )
        .onReceive(NotificationCenter.default.publisher(for: UIResponder.keyboardWillChangeFrameNotification)) { notif in
            guard let endFrame = notif.userInfo?[UIResponder.keyboardFrameEndUserInfoKey] as? CGRect else { return }
            let referenceHeight = activeWindowBoundsHeight() ?? containerHeight
            let height = max(0, referenceHeight - endFrame.origin.y)
            systemKeyboardHeight = height
            syncOcclusion()
        }
        .onReceive(NotificationCenter.default.publisher(for: UIResponder.keyboardWillHideNotification)) { _ in
            systemKeyboardHeight = 0
            syncOcclusion()
        }
        .onDisappear {
            viewModel.updateKeyboardOcclusion(keyboardHeight: 0, toolbarHeight: 0)
        }
    }

    private func activeWindowBoundsHeight() -> CGFloat? {
        for scene in UIApplication.shared.connectedScenes {
            guard let windowScene = scene as? UIWindowScene,
                  windowScene.activationState == .foregroundActive
            else { continue }
            if let keyWindow = windowScene.windows.first(where: \.isKeyWindow) {
                return keyWindow.bounds.height
            }
            return windowScene.screen.bounds.height
        }
        return nil
    }

    private func syncOcclusion() {
        let kbH = (mode == .input) ? systemKeyboardHeight : 0
        viewModel.updateKeyboardOcclusion(keyboardHeight: kbH, toolbarHeight: barHeight)
    }

    // MARK: - Mode 1: Input Accessory Row (above native iOS keyboard)

    private var inputQuickAccessoryRow: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 6) {
                quickKeyButton("Esc", keyName: "escape")
                quickKeyButton("Tab", keyName: "tab")
                stickyModifierPill(.ctrl)
                stickyModifierPill(.alt)
                stickyModifierPill(.win)
                stickyModifierPill(.shift)
                quickKeyButton("←", keyName: "left")
                quickKeyButton("↑", keyName: "up")
                quickKeyButton("↓", keyName: "down")
                quickKeyButton("→", keyName: "right")
                quickKeyButton("Del", keyName: "delete")
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 6)
        }
        .background(VersyxTheme.stage)
    }

    // MARK: - Mode 2: Shortcuts & Synced Custom Key Deck

    private var shortcutsDeckGrid: some View {
        ScrollView {
            LazyVGrid(
                columns: [GridItem(.adaptive(minimum: 106), spacing: 6)],
                spacing: 6
            ) {
                ForEach(viewModel.keyDeck) { item in
                    let isArmedCad = (armedCadButtonId == item.id)
                    Button {
                        lightHaptic.impactOccurred()
                        if item.isDestructiveCad && !isArmedCad {
                            armedCadButtonId = item.id
                            DispatchQueue.main.asyncAfter(deadline: .now() + 4.0) {
                                if armedCadButtonId == item.id {
                                    armedCadButtonId = nil
                                }
                            }
                            return
                        }
                        armedCadButtonId = nil
                        viewModel.sendShortcut(item)
                    } label: {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(isArmedCad ? l10n.tr(.commonTapAgainToSend, fallback: "Tap again to send") : item.label)
                                .font(VersyxTheme.ui(12, weight: .medium))
                                .foregroundStyle(isArmedCad ? VersyxTheme.warningAmber : VersyxTheme.textPrimary)
                                .lineLimit(1)
                            Text(item.comboDisplay)
                                .font(VersyxTheme.mono(10, weight: .regular))
                                .foregroundStyle(item.isDestructiveCad ? VersyxTheme.warningAmber.opacity(0.85) : VersyxTheme.textMuted)
                                .lineLimit(1)
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.horizontal, 10)
                        .padding(.vertical, 8)
                        .background(
                            RoundedRectangle(cornerRadius: VersyxTheme.radiusSM, style: .continuous)
                                .fill(isArmedCad ? VersyxTheme.warningAmber.opacity(0.16) : VersyxTheme.card)
                        )
                        .overlay(
                            RoundedRectangle(cornerRadius: VersyxTheme.radiusSM, style: .continuous)
                                .strokeBorder(isArmedCad ? VersyxTheme.warningAmber : VersyxTheme.hairline, lineWidth: 1)
                        )
                    }
                    .buttonStyle(.plain)
                }
            }
            .padding(10)
        }
        .frame(maxHeight: 208)
        .background(VersyxTheme.stage)
    }

    // MARK: - Mode 3: Full Tactile Monochrome PC Keyboard

    private var tactilePcKeyboard: some View {
        let shifted = viewModel.stickyModifiers.state(of: .shift).isActive
        return VStack(spacing: 5) {
            // Function + Navigation utility strip
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 4) {
                    pcKeyCap("Esc", keyName: "escape", width: 42)
                    ForEach(1...12, id: \.self) { n in
                        pcKeyCap("F\(n)", keyName: "f\(n)", width: 34)
                    }
                    pcKeyCap("PrtSc", keyName: "printscreen", width: 46)
                    pcKeyCap("Ins", keyName: "insert", width: 36)
                    pcKeyCap("Del", keyName: "delete", width: 36)
                    pcKeyCap("Home", keyName: "home", width: 44)
                    pcKeyCap("End", keyName: "end", width: 38)
                    pcKeyCap("PgUp", keyName: "pageup", width: 42)
                    pcKeyCap("PgDn", keyName: "pagedown", width: 42)
                }
                .padding(.horizontal, 6)
            }

            // Number row
            HStack(spacing: 4) {
                pcKeyCap(shifted ? "~" : "`", keyName: "backtick")
                pcKeyCap(shifted ? "!" : "1", keyName: "1")
                pcKeyCap(shifted ? "@" : "2", keyName: "2")
                pcKeyCap(shifted ? "#" : "3", keyName: "3")
                pcKeyCap(shifted ? "$" : "4", keyName: "4")
                pcKeyCap(shifted ? "%" : "5", keyName: "5")
                pcKeyCap(shifted ? "^" : "6", keyName: "6")
                pcKeyCap(shifted ? "&" : "7", keyName: "7")
                pcKeyCap(shifted ? "*" : "8", keyName: "8")
                pcKeyCap(shifted ? "(" : "9", keyName: "9")
                pcKeyCap(shifted ? ")" : "0", keyName: "0")
                pcKeyCap(shifted ? "_" : "-", keyName: "minus")
                pcKeyCap(shifted ? "+" : "=", keyName: "equal")
                pcKeyCap("⌫", keyName: "backspace", width: 42)
            }
            .padding(.horizontal, 6)

            // QWERTY row 1
            HStack(spacing: 4) {
                pcKeyCap("Tab", keyName: "tab", width: 40)
                ForEach(["q", "w", "e", "r", "t", "y", "u", "i", "o", "p"], id: \.self) { k in
                    pcKeyCap(shifted ? k.uppercased() : k, keyName: k)
                }
                pcKeyCap(shifted ? "{" : "[", keyName: "[")
                pcKeyCap(shifted ? "}" : "]", keyName: "]")
                pcKeyCap(shifted ? "|" : "\\", keyName: "backslash")
            }
            .padding(.horizontal, 6)

            // QWERTY row 2
            HStack(spacing: 4) {
                pcKeyCap("Caps", keyName: "capslock", width: 44)
                ForEach(["a", "s", "d", "f", "g", "h", "j", "k", "l"], id: \.self) { k in
                    pcKeyCap(shifted ? k.uppercased() : k, keyName: k)
                }
                pcKeyCap(shifted ? ":" : ";", keyName: "semicolon")
                pcKeyCap(shifted ? "\"" : "'", keyName: "quote")
                pcKeyCap("↵", keyName: "enter", width: 46)
            }
            .padding(.horizontal, 6)

            // QWERTY row 3
            HStack(spacing: 4) {
                stickyModifierPill(.shift, compact: true)
                ForEach(["z", "x", "c", "v", "b", "n", "m"], id: \.self) { k in
                    pcKeyCap(shifted ? k.uppercased() : k, keyName: k)
                }
                pcKeyCap(shifted ? "<" : ",", keyName: "comma")
                pcKeyCap(shifted ? ">" : ".", keyName: "period")
                pcKeyCap(shifted ? "?" : "/", keyName: "slash")
                pcKeyCap("↑", keyName: "up", width: 34)
            }
            .padding(.horizontal, 6)

            // Bottom modifiers + space + arrows
            HStack(spacing: 4) {
                stickyModifierPill(.ctrl, compact: true)
                stickyModifierPill(.win, compact: true)
                stickyModifierPill(.alt, compact: true)
                pcKeyCap("Space", keyName: "space")
                pcKeyCap("AltGr", keyName: "altgr", width: 42)
                pcKeyCap("←", keyName: "left", width: 32)
                pcKeyCap("↓", keyName: "down", width: 32)
                pcKeyCap("→", keyName: "right", width: 32)
            }
            .padding(.horizontal, 6)
        }
        .padding(.vertical, 8)
        .background(VersyxTheme.stage)
    }

    private func quickKeyButton(_ label: String, keyName: String) -> some View {
        Button {
            lightHaptic.impactOccurred()
            viewModel.pressPcKey(keyName)
        } label: {
            Text(label)
                .font(VersyxTheme.mono(12, weight: .medium))
                .foregroundStyle(VersyxTheme.textPrimary)
                .padding(.horizontal, 10)
                .frame(height: 32)
                .background(
                    RoundedRectangle(cornerRadius: VersyxTheme.radiusXS, style: .continuous)
                        .fill(VersyxTheme.card)
                )
                .overlay(
                    RoundedRectangle(cornerRadius: VersyxTheme.radiusXS, style: .continuous)
                        .strokeBorder(VersyxTheme.hairline, lineWidth: 1)
                )
        }
        .buttonStyle(.plain)
    }

    private func pcKeyCap(_ label: String, keyName: String, width: CGFloat? = nil) -> some View {
        Button {
            lightHaptic.impactOccurred()
            viewModel.pressPcKey(keyName)
        } label: {
            Text(label)
                .font(VersyxTheme.mono(label.count > 2 ? 10 : 12, weight: .medium))
                .foregroundStyle(VersyxTheme.textPrimary)
                .lineLimit(1)
                .minimumScaleFactor(0.7)
                .frame(maxWidth: width == nil ? .infinity : nil)
                .frame(width: width, height: 34)
                .background(
                    RoundedRectangle(cornerRadius: VersyxTheme.radiusXS, style: .continuous)
                        .fill(VersyxTheme.card)
                )
                .overlay(
                    RoundedRectangle(cornerRadius: VersyxTheme.radiusXS, style: .continuous)
                        .strokeBorder(VersyxTheme.hairline, lineWidth: 1)
                )
        }
        .buttonStyle(.plain)
    }

    private func stickyModifierPill(_ modifier: StickyModifierKey, compact: Bool = false) -> some View {
        let latch = viewModel.stickyModifiers.state(of: modifier)
        let fill: Color
        let border: Color
        let ink: Color

        switch latch {
        case .off:
            fill = VersyxTheme.surface
            border = VersyxTheme.hairline
            ink = VersyxTheme.textSecondary
        case .oneShot:
            fill = VersyxTheme.warningAmber.opacity(0.14)
            border = VersyxTheme.warningAmber
            ink = VersyxTheme.warningAmber
        case .locked:
            fill = VersyxTheme.warningAmber.opacity(0.28)
            border = VersyxTheme.warningAmber
            ink = VersyxTheme.textPrimary
        }

        return Button {
            lightHaptic.impactOccurred()
            viewModel.toggleStickyModifier(modifier)
        } label: {
            HStack(spacing: 3) {
                Text(modifier.displayLabel)
                    .font(VersyxTheme.mono(compact ? 10 : 11, weight: .semibold))
                if latch == .locked {
                    Image(systemName: "lock.fill")
                        .font(.system(size: 8))
                }
            }
            .foregroundStyle(ink)
            .padding(.horizontal, compact ? 7 : 10)
            .frame(height: compact ? 34 : 32)
            .background(
                RoundedRectangle(cornerRadius: VersyxTheme.radiusXS, style: .continuous)
                    .fill(fill)
            )
            .overlay(
                RoundedRectangle(cornerRadius: VersyxTheme.radiusXS, style: .continuous)
                    .strokeBorder(border, lineWidth: 1)
            )
        }
        .buttonStyle(.plain)
    }
}
