import SwiftUI
import VersyxDeskLogic

/// Native iOS inset-grouped computer row for Mission Control: SF Symbol icon with live status
/// indicator, computer name and address, subtle latency/status text, and context menu.
struct HostCardView: View {
    let host: SavedHostMetadata
    let reachability: HostReachabilityModel?
    let onConnect: () -> Void
    let onWake: () -> Void
    let onEdit: () -> Void
    let onDelete: () -> Void

    @EnvironmentObject private var l10n: LocalizationStore

    var body: some View {
        let state = reachability?.state ?? .unknown
        let isSleeping = (state == .sleeping)

        HStack(spacing: 12) {
            Button(action: onConnect) {
                HStack(spacing: 14) {
                    ZStack(alignment: .bottomTrailing) {
                        Image(systemName: "desktopcomputer")
                            .font(.system(size: 22, weight: .regular))
                            .foregroundStyle(.primary)
                            .frame(width: 34, height: 30)

                        if state != .unknown {
                            Circle()
                                .fill(dotColor(for: state))
                                .frame(width: 9, height: 9)
                                .overlay(
                                    Circle()
                                        .stroke(VersyxTheme.groupedBackground, lineWidth: 1.5)
                                )
                                .offset(x: 2, y: 2)
                        }
                    }

                    VStack(alignment: .leading, spacing: 2) {
                        Text(host.name)
                            .font(.body.weight(.medium))
                            .foregroundStyle(.primary)
                            .lineLimit(1)

                        HStack(spacing: 6) {
                            Text(host.hostname)
                                .font(.subheadline)
                                .foregroundStyle(.secondary)
                                .lineLimit(1)

                            if let detail = trailingSubtitle(state: state) {
                                Text("·")
                                    .font(.subheadline)
                                    .foregroundStyle(.tertiary)
                                Text(detail.text)
                                    .font(.subheadline)
                                    .foregroundStyle(detail.color)
                                    .lineLimit(1)
                            }
                        }

                        if let desc = host.description, !desc.isEmpty {
                            Text(desc)
                                .font(.footnote)
                                .foregroundStyle(.tertiary)
                                .lineLimit(1)
                        }
                    }

                    Spacer(minLength: 8)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)

            if isSleeping && host.hasValidWolMac {
                Button(action: onWake) {
                    HStack(spacing: 5) {
                        Image(systemName: "power")
                        Text(l10n.tr(.commonWake, fallback: "Wake"))
                    }
                    .font(.subheadline.weight(.medium))
                }
                .buttonStyle(.bordered)
                .tint(VersyxTheme.warningAmber)
                .controlSize(.small)
            } else {
                Image(systemName: "chevron.right")
                    .font(.footnote.weight(.semibold))
                    .foregroundStyle(.tertiary)
            }
        }
        .padding(.vertical, 4)
        .contextMenu {
            Button(action: onConnect) {
                Label(l10n.tr(.commonConnect, fallback: "Connect"), systemImage: "display")
            }
            if host.hasValidWolMac {
                Button(action: onWake) {
                    Label(l10n.tr(.commonWakePc, fallback: "Wake PC"), systemImage: "power")
                }
            }
            Button(action: onEdit) {
                Label(l10n.tr(.commonEdit, fallback: "Edit"), systemImage: "pencil")
            }
            Divider()
            Button(role: .destructive, action: onDelete) {
                Label(l10n.tr(.commonRemove, fallback: "Remove"), systemImage: "trash")
            }
        }
    }

    private func dotColor(for state: HostReachabilityStateModel) -> Color {
        switch state {
        case .online: return VersyxTheme.liveGreen
        case .sleeping: return VersyxTheme.warningAmber
        case .offline: return Color(uiColor: .systemGray3)
        case .unknown: return .clear
        }
    }

    private func trailingSubtitle(state: HostReachabilityStateModel) -> (text: String, color: Color)? {
        if let latency = reachability?.latencyMs, state == .online {
            return ("\(latency) ms", VersyxTheme.liveGreen)
        }
        if state == .sleeping {
            return (l10n.common(.sleeping, fallback: "Sleeping"), VersyxTheme.warningAmber)
        }
        if host.isSshTunneled {
            return ("SSH", .secondary)
        }
        if host.`protocol` != .native {
            return (host.`protocol`.pickerLabel, .secondary)
        }
        return nil
    }
}
