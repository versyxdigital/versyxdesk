import SwiftUI
import VersyxDeskLogic

/// Monochrome Mission Control target card showing reachability dot, protocol/transport/SSH/Tailscale
/// badges, endpoint in Geist Mono, tags, and 1-click Wake-on-LAN action.
struct HostCardView: View {
    let host: SavedHostMetadata
    let reachability: HostReachabilityModel?
    let onConnect: () -> Void
    let onWake: () -> Void
    let onEdit: () -> Void
    let onDelete: () -> Void

    var body: some View {
        let state = reachability?.state ?? .unknown
        let isSleeping = (state == .sleeping)

        VStack(alignment: .leading, spacing: 10) {
            HStack(alignment: .center, spacing: 8) {
                ReachabilityDot(state: state)

                Text(host.name)
                    .font(VersyxTheme.ui(15, weight: .semibold))
                    .foregroundStyle(VersyxTheme.textPrimary)
                    .lineLimit(1)

                Spacer(minLength: 4)

                if let latency = reachability?.latencyMs, state == .online {
                    Text("\(latency)ms")
                        .font(VersyxTheme.mono(10, weight: .medium))
                        .foregroundStyle(VersyxTheme.liveGreen)
                } else if isSleeping {
                    Text("SLEEPING")
                        .font(VersyxTheme.mono(9, weight: .semibold))
                        .foregroundStyle(VersyxTheme.warningAmber)
                }

                VersyxBadge(text: host.`protocol`.badgeLabel)
            }

            HStack(spacing: 6) {
                Text(host.endpointDisplay)
                    .font(VersyxTheme.mono(12, weight: .regular))
                    .foregroundStyle(VersyxTheme.textSecondary)
                    .lineLimit(1)

                if host.`protocol` == .native && host.transportMode != .tcp {
                    VersyxBadge(text: host.transportMode.shortLabel.uppercased())
                }
                if host.isSshTunneled {
                    VersyxBadge(
                        text: "SSH",
                        tint: VersyxTheme.accentSky,
                        fill: VersyxTheme.accentSky.opacity(0.12),
                        border: VersyxTheme.accentSky.opacity(0.35)
                    )
                }
                if host.isTailscaleTarget {
                    VersyxBadge(text: "TAILSCALE")
                }
                if host.pinnedCertSha256 != nil {
                    Image(systemName: "checkmark.shield")
                        .font(.system(size: 11))
                        .foregroundStyle(VersyxTheme.liveGreen)
                }
            }

            if let desc = host.description, !desc.isEmpty {
                Text(desc)
                    .font(VersyxTheme.ui(12, weight: .regular))
                    .foregroundStyle(VersyxTheme.textMuted)
                    .lineLimit(2)
            }

            if !host.tags.isEmpty || host.hasValidWolMac {
                HStack(spacing: 6) {
                    ForEach(host.tags.prefix(4), id: \.self) { tag in
                        Text("#\(tag)")
                            .font(VersyxTheme.mono(10, weight: .regular))
                            .foregroundStyle(VersyxTheme.textMuted)
                            .padding(.horizontal, 6)
                            .padding(.vertical, 2)
                            .background(
                                RoundedRectangle(cornerRadius: 3, style: .continuous)
                                    .fill(VersyxTheme.input)
                            )
                            .overlay(
                                RoundedRectangle(cornerRadius: 3, style: .continuous)
                                    .strokeBorder(VersyxTheme.hairlineSubtle, lineWidth: 1)
                            )
                    }

                    Spacer()

                    if host.hasValidWolMac {
                        Button(action: onWake) {
                            Label("Wake PC", systemImage: "power")
                                .font(VersyxTheme.ui(11, weight: .semibold))
                        }
                        .buttonStyle(VersyxChromeButtonStyle(variant: isSleeping ? .amber : .secondary, compact: true))
                    }
                }
            }
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(
            RoundedRectangle(cornerRadius: VersyxTheme.radiusMD, style: .continuous)
                .fill(VersyxTheme.card)
        )
        .overlay(
            RoundedRectangle(cornerRadius: VersyxTheme.radiusMD, style: .continuous)
                .strokeBorder(isSleeping ? VersyxTheme.warningAmber.opacity(0.4) : VersyxTheme.hairline, lineWidth: 1)
        )
        .contentShape(Rectangle())
        .onTapGesture(perform: onConnect)
        .contextMenu {
            Button(action: onConnect) {
                Label("Connect", systemImage: "display")
            }
            if host.hasValidWolMac {
                Button(action: onWake) {
                    Label("Wake PC (WoL)", systemImage: "power")
                }
            }
            Button(action: onEdit) {
                Label("Edit Target", systemImage: "pencil")
            }
            Divider()
            Button(role: .destructive, action: onDelete) {
                Label("Delete Target", systemImage: "trash")
            }
        }
    }
}
