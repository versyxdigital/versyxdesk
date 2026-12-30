import SwiftUI
import VersyxDeskLogic

/// Translucent monochrome lifecycle HUD for `Connecting`, Knock-to-Connect `ApprovalPending`
/// (with live 1-second countdown), exponential-backoff `Reconnecting`, and `Disconnected`
/// (with distinct TLS cert pin mismatch UX).
struct SessionStateOverlay: View {
    let host: SavedHostMetadata
    let state: SessionStateModel
    let knockRemainingSeconds: Int?
    let isTlsPinMismatch: Bool
    let onRetryNow: () -> Void
    let onClose: () -> Void

    var body: some View {
        ZStack {
            VersyxTheme.stage.opacity(0.84)
                .ignoresSafeArea()

            VStack(spacing: 14) {
                switch state {
                case .connecting:
                    ProgressView()
                        .tint(VersyxTheme.textPrimary)
                        .scaleEffect(1.1)
                    Text("Connecting to \(host.name)")
                        .font(VersyxTheme.ui(15, weight: .semibold))
                        .foregroundStyle(VersyxTheme.textPrimary)
                    Text("\(host.endpointDisplay) · \(host.`protocol`.displayName)")
                        .font(VersyxTheme.mono(11, weight: .regular))
                        .foregroundStyle(VersyxTheme.textMuted)
                    Button("Cancel", action: onClose)
                        .buttonStyle(VersyxChromeButtonStyle(variant: .secondary))

                case .approvalPending(let timeoutSecs):
                    let secs = knockRemainingSeconds ?? Int(timeoutSecs)
                    Image(systemName: "hand.raised.fill")
                        .font(.system(size: 26))
                        .foregroundStyle(VersyxTheme.warningAmber)
                    Text("Awaiting Host Approval")
                        .font(VersyxTheme.ui(15, weight: .semibold))
                        .foregroundStyle(VersyxTheme.textPrimary)
                    Text("\(secs)s")
                        .font(VersyxTheme.mono(22, weight: .semibold))
                        .foregroundStyle(VersyxTheme.warningAmber)
                    Text("Knock to Connect is enabled on \(host.name). Approve this connection on the Windows Host Card.")
                        .font(VersyxTheme.ui(12, weight: .regular))
                        .foregroundStyle(VersyxTheme.textSecondary)
                        .multilineTextAlignment(.center)
                    Button("Cancel", action: onClose)
                        .buttonStyle(VersyxChromeButtonStyle(variant: .amber))

                case .reconnecting(let attempt, let maxAttempts, let delayMs, let reason):
                    ProgressView()
                        .tint(VersyxTheme.warningAmber)
                    Text("Reconnecting (\(attempt)/\(maxAttempts))")
                        .font(VersyxTheme.ui(15, weight: .semibold))
                        .foregroundStyle(VersyxTheme.textPrimary)
                    Text(String(format: "Retrying in %.1fs · %@", Double(delayMs) / 1000.0, reason))
                        .font(VersyxTheme.mono(11, weight: .regular))
                        .foregroundStyle(VersyxTheme.textSecondary)
                        .multilineTextAlignment(.center)
                        .lineLimit(3)
                    HStack(spacing: 10) {
                        Button("Retry Now", action: onRetryNow)
                            .buttonStyle(VersyxChromeButtonStyle(variant: .primary))
                        Button("Cancel", action: onClose)
                            .buttonStyle(VersyxChromeButtonStyle(variant: .secondary))
                    }

                case .disconnected(let reason, let recoverable):
                    Image(systemName: isTlsPinMismatch ? "shield.slash.fill" : "bolt.slash")
                        .font(.system(size: 26))
                        .foregroundStyle(isTlsPinMismatch ? VersyxTheme.errorRed : VersyxTheme.textSecondary)
                    Text(isTlsPinMismatch ? "TLS Certificate Pin Mismatch" : "Session Disconnected")
                        .font(VersyxTheme.ui(15, weight: .semibold))
                        .foregroundStyle(isTlsPinMismatch ? VersyxTheme.errorRed : VersyxTheme.textPrimary)
                    if let reason, !reason.isEmpty {
                        Text(reason)
                            .font(VersyxTheme.mono(11, weight: .regular))
                            .foregroundStyle(VersyxTheme.textSecondary)
                            .multilineTextAlignment(.center)
                            .lineLimit(5)
                    }
                    HStack(spacing: 10) {
                        if recoverable && !isTlsPinMismatch {
                            Button("Reconnect", action: onRetryNow)
                                .buttonStyle(VersyxChromeButtonStyle(variant: .primary))
                        }
                        Button("Mission Control", action: onClose)
                            .buttonStyle(VersyxChromeButtonStyle(variant: .secondary))
                    }

                case .connected:
                    EmptyView()
                }
            }
            .padding(22)
            .frame(maxWidth: 340)
            .background(
                RoundedRectangle(cornerRadius: VersyxTheme.radiusLG, style: .continuous)
                    .fill(VersyxTheme.elevated)
            )
            .overlay(
                RoundedRectangle(cornerRadius: VersyxTheme.radiusLG, style: .continuous)
                    .strokeBorder(
                        isTlsPinMismatch ? VersyxTheme.errorRed.opacity(0.6) : VersyxTheme.hairlineStrong,
                        lineWidth: 1
                    )
            )
            .padding(.horizontal, 24)
        }
    }
}
