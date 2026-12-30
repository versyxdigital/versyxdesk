import SwiftUI
import VersyxDeskLogic

/// Live 15-second Keep / Revert safety countdown banner shown immediately after a dynamic
/// Windows resolution change (`awaitingConfirm == true`).
struct DisplayRevertBanner: View {
    let remainingSeconds: Int
    let onKeep: () -> Void
    let onRevert: () -> Void

    @EnvironmentObject private var l10n: LocalizationStore

    var body: some View {
        HStack(spacing: 10) {
            Image(systemName: "display")
                .foregroundStyle(VersyxTheme.warningAmber)

            Text(
                l10n.trFmt(
                    .sessionDisplayKeepCountdown,
                    fallback: "Keep this display mode? Reverting in {seconds}s",
                    args: [("seconds", String(remainingSeconds))]
                )
            )
            .font(VersyxTheme.ui(12, weight: .medium))
            .foregroundStyle(VersyxTheme.textPrimary)
            .lineLimit(2)

            Spacer(minLength: 4)

            Button("Keep", action: onKeep)
                .buttonStyle(VersyxChromeButtonStyle(variant: .primary, compact: true))

            Button("Revert", action: onRevert)
                .buttonStyle(VersyxChromeButtonStyle(variant: .amber, compact: true))
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 9)
        .background(
            RoundedRectangle(cornerRadius: VersyxTheme.radiusMD, style: .continuous)
                .fill(VersyxTheme.elevated.opacity(0.96))
        )
        .overlay(
            RoundedRectangle(cornerRadius: VersyxTheme.radiusMD, style: .continuous)
                .strokeBorder(VersyxTheme.warningAmber.opacity(0.65), lineWidth: 1)
        )
        .shadow(color: Color.black.opacity(0.55), radius: 12, x: 0, y: 4)
    }
}
