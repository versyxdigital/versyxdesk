import SwiftUI
import VersyxDeskLogic

/// Compact floating monochrome telemetry pill (`QUIC`/`TCP`/`SSH`, RTT, FPS, bitrate, active codec)
/// expanding on tap to expose codec selection (`Auto`/`H.264`/`HEVC`/`Tiles`), Low-Bandwidth Cellular
/// ABR, host CPU/RAM, and QUIC loss/CWND metrics.
struct SessionTelemetryHUD: View {
    @ObservedObject var viewModel: SessionViewModel

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Button {
                withAnimation(.easeOut(duration: 0.16)) {
                    viewModel.isTelemetryExpanded.toggle()
                }
            } label: {
                HStack(spacing: 6) {
                    Circle()
                        .fill(VersyxTheme.liveGreen)
                        .frame(width: 6, height: 6)

                    Text(viewModel.capabilities.activeTransport.badge)
                        .font(VersyxTheme.mono(10, weight: .semibold))
                        .foregroundStyle(VersyxTheme.textPrimary)

                    if let rtt = viewModel.telemetry.rttMs {
                        Text("\(rtt)ms")
                            .font(VersyxTheme.mono(10, weight: .regular))
                            .foregroundStyle(rtt > 120 ? VersyxTheme.warningAmber : VersyxTheme.textSecondary)
                    }

                    Text(String(format: "%.0f fps", viewModel.telemetry.fps))
                        .font(VersyxTheme.mono(10, weight: .regular))
                        .foregroundStyle(VersyxTheme.textSecondary)

                    Text(viewModel.telemetry.formattedBitrate)
                        .font(VersyxTheme.mono(10, weight: .regular))
                        .foregroundStyle(VersyxTheme.textMuted)

                    Text(viewModel.codecStatus.compactBadge)
                        .font(VersyxTheme.mono(9, weight: .semibold))
                        .foregroundStyle(VersyxTheme.textSecondary)
                        .padding(.horizontal, 4)
                        .padding(.vertical, 1)
                        .background(
                            RoundedRectangle(cornerRadius: 3, style: .continuous)
                                .fill(VersyxTheme.hover)
                        )
                }
                .padding(.horizontal, 9)
                .padding(.vertical, 5)
                .background(
                    RoundedRectangle(cornerRadius: VersyxTheme.radiusSM, style: .continuous)
                        .fill(VersyxTheme.surface.opacity(0.86))
                )
                .overlay(
                    RoundedRectangle(cornerRadius: VersyxTheme.radiusSM, style: .continuous)
                        .strokeBorder(VersyxTheme.hairline, lineWidth: 1)
                )
            }
            .buttonStyle(.plain)

            if viewModel.isTelemetryExpanded {
                expandedTelemetryCard
                    .transition(.opacity.combined(with: .move(edge: .top)))
            }
        }
    }

    private var expandedTelemetryCard: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                Text(viewModel.host.name)
                    .font(VersyxTheme.ui(12, weight: .semibold))
                    .foregroundStyle(VersyxTheme.textPrimary)
                    .lineLimit(1)
                Spacer()
                Text(viewModel.capabilities.activeTransport.detailLabel)
                    .font(VersyxTheme.mono(10, weight: .regular))
                    .foregroundStyle(VersyxTheme.textMuted)
            }

            HStack(spacing: 12) {
                metricCell("RESOLUTION", "\(viewModel.desktopWidth)×\(viewModel.desktopHeight)")
                if let cpu = viewModel.telemetry.hostCpuPercent {
                    metricCell("HOST CPU", String(format: "%.0f%%", cpu))
                }
                if let ramPct = viewModel.telemetry.hostRamPercent {
                    metricCell("HOST RAM", String(format: "%.0f%%", ramPct))
                }
                if let lost = viewModel.telemetry.quicLostPackets {
                    metricCell("QUIC LOSS", "\(lost)")
                }
            }

            if viewModel.host.`protocol` == .native {
                HairlineDivider()

                VStack(alignment: .leading, spacing: 6) {
                    Text("VIDEO CODEC")
                        .font(VersyxTheme.mono(9, weight: .semibold))
                        .foregroundStyle(VersyxTheme.textMuted)

                    HStack(spacing: 4) {
                        ForEach(VideoCodecModeModel.allCases, id: \.self) { mode in
                            let selected = (viewModel.selectedCodecMode == mode)
                            Button {
                                viewModel.setVideoCodecMode(mode)
                            } label: {
                                Text(mode.label)
                                    .font(VersyxTheme.mono(10, weight: selected ? .semibold : .regular))
                                    .foregroundStyle(selected ? VersyxTheme.textPrimary : VersyxTheme.textMuted)
                                    .padding(.horizontal, 8)
                                    .padding(.vertical, 4)
                                    .background(
                                        RoundedRectangle(cornerRadius: VersyxTheme.radiusXS, style: .continuous)
                                            .fill(selected ? VersyxTheme.active : VersyxTheme.input)
                                    )
                                    .overlay(
                                        RoundedRectangle(cornerRadius: VersyxTheme.radiusXS, style: .continuous)
                                            .strokeBorder(selected ? VersyxTheme.hairlineStrong : VersyxTheme.hairline, lineWidth: 1)
                                    )
                            }
                            .buttonStyle(.plain)
                        }
                    }

                    Toggle(isOn: Binding(
                        get: { viewModel.lowBandwidthAbr },
                        set: { viewModel.setLowBandwidthAbr($0) }
                    )) {
                        Text("Cellular Low-Bandwidth ABR (300 kbps floor)")
                            .font(VersyxTheme.ui(11, weight: .regular))
                            .foregroundStyle(VersyxTheme.textSecondary)
                    }
                    .tint(VersyxTheme.liveGreen)
                }
            }
        }
        .padding(10)
        .frame(maxWidth: 310, alignment: .leading)
        .background(
            RoundedRectangle(cornerRadius: VersyxTheme.radiusMD, style: .continuous)
                .fill(VersyxTheme.elevated.opacity(0.95))
        )
        .overlay(
            RoundedRectangle(cornerRadius: VersyxTheme.radiusMD, style: .continuous)
                .strokeBorder(VersyxTheme.hairlineStrong, lineWidth: 1)
        )
        .shadow(color: Color.black.opacity(0.55), radius: 14, x: 0, y: 6)
    }

    private func metricCell(_ title: String, _ value: String) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(title)
                .font(VersyxTheme.mono(8, weight: .semibold))
                .foregroundStyle(VersyxTheme.textDim)
            Text(value)
                .font(VersyxTheme.mono(11, weight: .medium))
                .foregroundStyle(VersyxTheme.textPrimary)
        }
    }
}
