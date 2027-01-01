import SwiftUI
import VersyxDeskLogic

/// Native translucent status overlay for `Connecting`, Knock-to-Connect `ApprovalPending`,
/// `Reconnecting`, and `Disconnected` session states.
struct SessionStateOverlay: View {
    let host: SavedHostMetadata
    let state: SessionStateModel
    let knockRemainingSeconds: Int?
    let isTlsPinMismatch: Bool
    let onRetryNow: () -> Void
    let onClose: () -> Void

    @EnvironmentObject private var l10n: LocalizationStore

    var body: some View {
        ZStack {
            Color.black.opacity(0.76)
                .ignoresSafeArea()

            VStack(spacing: 14) {
                switch state {
                case .connecting:
                    ProgressView()
                        .controlSize(.large)
                    Text(l10n.commonFmt(.connectingHost, fallback: "Connecting to {host}…", args: [("host", host.name)]))
                        .font(.headline)
                        .foregroundStyle(.primary)
                    Text(host.endpointDisplay)
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                    Button(l10n.common(.cancel, fallback: "Cancel"), action: onClose)
                        .buttonStyle(.bordered)
                        .padding(.top, 2)

                case .approvalPending(let timeoutSecs):
                    let secs = knockRemainingSeconds ?? Int(timeoutSecs)
                    Image(systemName: "hand.raised.fill")
                        .font(.system(size: 32))
                        .foregroundStyle(VersyxTheme.warningAmber)
                    Text(l10n.tr(.sessionWaitingApproval, fallback: "Waiting for Approval"))
                        .font(.headline)
                        .foregroundStyle(.primary)
                    Text("\(secs)s")
                        .font(.title2.weight(.semibold).monospacedDigit())
                        .foregroundStyle(VersyxTheme.warningAmber)
                    Text(
                        l10n.trFmt(
                            .sessionWaitingApprovalBody,
                            fallback: "Approval is required on {host}. Approve this connection on the PC to continue.",
                            args: [("host", host.name)]
                        )
                    )
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                        .multilineTextAlignment(.center)
                    Button(l10n.common(.cancel, fallback: "Cancel"), action: onClose)
                        .buttonStyle(.bordered)
                        .padding(.top, 2)

                case .reconnecting(let attempt, let maxAttempts, let delayMs, let reason):
                    ProgressView()
                        .tint(VersyxTheme.warningAmber)
                    Text(
                        l10n.trFmt(
                            .sessionReconnectingAttempt,
                            fallback: "Reconnecting ({attempt}/{max})",
                            args: [("attempt", String(attempt)), ("max", String(maxAttempts))]
                        )
                    )
                        .font(.headline)
                        .foregroundStyle(.primary)
                    Text(
                        l10n.trFmt(
                            .sessionRetryingIn,
                            fallback: "Retrying in {seconds}s · {reason}",
                            args: [("seconds", String(format: "%.1f", Double(delayMs) / 1000.0)), ("reason", reason)]
                        )
                    )
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                        .multilineTextAlignment(.center)
                        .lineLimit(3)
                    HStack(spacing: 10) {
                        Button(l10n.tr(.sessionRetryNow, fallback: "Retry Now"), action: onRetryNow)
                            .buttonStyle(.borderedProminent)
                        Button(l10n.common(.cancel, fallback: "Cancel"), action: onClose)
                            .buttonStyle(.bordered)
                    }
                    .padding(.top, 2)

                case .disconnected(let reason, let recoverable):
                    Image(systemName: isTlsPinMismatch ? "shield.slash.fill" : "bolt.slash")
                        .font(.system(size: 30))
                        .foregroundStyle(isTlsPinMismatch ? VersyxTheme.errorRed : .secondary)
                    Text(
                        isTlsPinMismatch
                            ? l10n.tr(.sessionCertChanged, fallback: "Security Certificate Changed")
                            : l10n.common(.disconnected, fallback: "Disconnected")
                    )
                        .font(.headline)
                        .foregroundStyle(isTlsPinMismatch ? VersyxTheme.errorRed : .primary)
                    if let reason, !reason.isEmpty {
                        Text(reason)
                            .font(.subheadline)
                            .foregroundStyle(.secondary)
                            .multilineTextAlignment(.center)
                            .lineLimit(5)
                    }
                    HStack(spacing: 10) {
                        if recoverable && !isTlsPinMismatch {
                            Button(l10n.common(.reconnect, fallback: "Reconnect"), action: onRetryNow)
                                .buttonStyle(.borderedProminent)
                        }
                        Button(l10n.common(.done, fallback: "Done"), action: onClose)
                            .buttonStyle(.bordered)
                    }
                    .padding(.top, 2)

                case .connected:
                    EmptyView()
                }
            }
            .padding(24)
            .frame(maxWidth: 320)
            .background(.ultraThinMaterial, in: RoundedRectangle(cornerRadius: 20, style: .continuous))
            .overlay(
                RoundedRectangle(cornerRadius: 20, style: .continuous)
                    .strokeBorder(
                        isTlsPinMismatch ? VersyxTheme.errorRed.opacity(0.45) : Color.white.opacity(0.12),
                        lineWidth: 0.5
                    )
            )
            .padding(.horizontal, 24)
        }
    }
}
