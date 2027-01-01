import SwiftUI
import UIKit
import VersyxDeskLogic

struct VersyxBadge: View {
    let text: String
    var tint: Color = VersyxTheme.textSecondary
    var fill: Color = VersyxTheme.hover
    var border: Color = VersyxTheme.hairline

    var body: some View {
        Text(text)
            .font(VersyxTheme.mono(10, weight: .medium))
            .foregroundStyle(tint)
            .padding(.horizontal, 6)
            .padding(.vertical, 2.5)
            .background(
                RoundedRectangle(cornerRadius: VersyxTheme.radiusXS, style: .continuous)
                    .fill(fill)
            )
            .overlay(
                RoundedRectangle(cornerRadius: VersyxTheme.radiusXS, style: .continuous)
                    .strokeBorder(border, lineWidth: 1)
            )
    }
}

struct ReachabilityDot: View {
    let state: HostReachabilityStateModel

    var body: some View {
        let color: Color
        switch state {
        case .online: color = VersyxTheme.liveGreen
        case .sleeping: color = VersyxTheme.warningAmber
        case .offline: color = VersyxTheme.textDim
        case .unknown: color = VersyxTheme.hairlineStrong
        }
        return Circle()
            .fill(color)
            .frame(width: 8, height: 8)
            .overlay(
                Circle()
                    .strokeBorder(color.opacity(state == .online ? 0.35 : 0.0), lineWidth: 2)
                    .frame(width: 12, height: 12)
            )
    }
}

struct HairlineDivider: View {
    var color: Color = VersyxTheme.hairline
    var body: some View {
        Rectangle()
            .fill(color)
            .frame(height: 1)
    }
}

struct VersyxToastBanner: View {
    let toast: ToastMessage
    let onDismiss: () -> Void

    var body: some View {
        let accent: Color
        let icon: String
        switch toast.tone {
        case .info:
            accent = VersyxTheme.textSecondary
            icon = "info.circle"
        case .success:
            accent = VersyxTheme.liveGreen
            icon = "checkmark.circle"
        case .warning:
            accent = VersyxTheme.warningAmber
            icon = "exclamationmark.triangle"
        case .error:
            accent = VersyxTheme.errorRed
            icon = "xmark.octagon"
        }

        return HStack(spacing: 10) {
            Image(systemName: icon)
                .font(.system(size: 16, weight: .semibold))
                .foregroundStyle(accent)
            Text(toast.text)
                .font(.subheadline.weight(.medium))
                .foregroundStyle(.primary)
                .lineLimit(3)
            Spacer(minLength: 4)
            Button(action: onDismiss) {
                Image(systemName: "xmark")
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundStyle(.secondary)
                    .padding(4)
            }
            .buttonStyle(.plain)
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 12)
        .background(.ultraThinMaterial, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
        .shadow(color: Color.black.opacity(0.35), radius: 14, x: 0, y: 6)
    }
}

struct VersyxSectionHeader: View {
    let title: String
    var count: Int? = nil

    var body: some View {
        HStack(spacing: 6) {
            Text(title)
                .font(VersyxTheme.sectionHeaderFont)
                .foregroundStyle(.secondary)
                .textCase(nil)
            if let count {
                Text("\(count)")
                    .font(.footnote.weight(.medium))
                    .foregroundStyle(.tertiary)
            }
            Spacer()
        }
    }
}

@MainActor
func versyxDismissKeyboard() {
    UIApplication.shared.sendAction(
        #selector(UIResponder.resignFirstResponder),
        to: nil,
        from: nil,
        for: nil
    )
}

/// Adds interactive scroll-to-dismiss AND a native iOS hide-keyboard icon button
/// (`keyboard.chevron.compact.down`) above the keyboard so users can effortlessly dismiss any
/// keyboard (including numeric keypads) consistently across all form and chat screens.
private struct VersyxKeyboardDismissModifier: ViewModifier {
    let dismissLabel: String

    func body(content: Content) -> some View {
        content
            .scrollDismissesKeyboard(.interactively)
            .toolbar {
                ToolbarItemGroup(placement: .keyboard) {
                    Spacer()
                    Button {
                        versyxDismissKeyboard()
                    } label: {
                        Image(systemName: "keyboard.chevron.compact.down")
                            .font(.system(size: 16, weight: .medium))
                    }
                    .accessibilityLabel(dismissLabel)
                }
            }
    }
}

extension View {
    func versyxKeyboardDismissBar(dismissLabel: String) -> some View {
        modifier(VersyxKeyboardDismissModifier(dismissLabel: dismissLabel))
    }
}
