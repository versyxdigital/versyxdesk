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

            Button(l10n.tr(.commonKeep, fallback: "Keep"), action: onKeep)
                .buttonStyle(.borderedProminent)
                .controlSize(.small)

            Button(l10n.tr(.commonRevert, fallback: "Revert"), action: onRevert)
                .buttonStyle(.bordered)
                .tint(VersyxTheme.warningAmber)
                .controlSize(.small)
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 10)
        .background(.ultraThinMaterial, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 16, style: .continuous)
                .strokeBorder(VersyxTheme.warningAmber.opacity(0.45), lineWidth: 0.5)
        )
        .shadow(color: Color.black.opacity(0.35), radius: 12, x: 0, y: 4)
    }
}
