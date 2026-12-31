import SwiftUI
import VersyxDeskLogic

/// Isolated observable store for high-frequency (1–2 Hz) session telemetry and codec status so
/// periodic HUD updates re-render ONLY `SessionTelemetryHUD` instead of triggering SwiftUI body
/// invalidation across `RemoteSessionView`, `RemoteViewportCanvasView`, and `GamingKeymapOverlayView`.
@MainActor
final class SessionTelemetryStore: ObservableObject {
    @Published var telemetry: SessionTelemetryModel = SessionTelemetryModel()
    @Published var codecStatus: VideoCodecStatusModel = VideoCodecStatusModel()
}

/// Compact translucent telemetry pill (`QUIC`/`TCP`/`SSH`, RTT, FPS, bitrate, codec)
/// expanding on tap to expose native codec picker, mobile-data saving toggle, and host metrics.
struct SessionTelemetryHUD: View {
    @ObservedObject var viewModel: SessionViewModel
    @ObservedObject var telemetryStore: SessionTelemetryStore
    @EnvironmentObject private var l10n: LocalizationStore

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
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
                        .font(VersyxTheme.mono(11, weight: .semibold))
                        .foregroundStyle(.primary)

                    if let rtt = telemetryStore.telemetry.rttMs {
                        Text("\(rtt)ms")
                            .font(VersyxTheme.mono(11, weight: .regular))
                            .foregroundStyle(rtt > 120 ? VersyxTheme.warningAmber : .secondary)
                    }

                    Text(String(format: "%.0f fps", telemetryStore.telemetry.fps))
                        .font(VersyxTheme.mono(11, weight: .regular))
                        .foregroundStyle(.secondary)

                    Text(telemetryStore.telemetry.formattedBitrate)
                        .font(VersyxTheme.mono(11, weight: .regular))
                        .foregroundStyle(.secondary)

                    Text(telemetryStore.codecStatus.compactBadge)
                        .font(VersyxTheme.mono(10, weight: .medium))
                        .foregroundStyle(.secondary)
                }
                .lineLimit(1)
                .minimumScaleFactor(0.85)
                .padding(.horizontal, 11)
                .frame(height: 30)
                .background(.ultraThinMaterial, in: Capsule())
                .overlay(
                    Capsule()
                        .strokeBorder(Color.white.opacity(0.14), lineWidth: 0.5)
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
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                Text(viewModel.host.name)
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(.primary)
                    .lineLimit(1)
                Spacer()
                Text(viewModel.capabilities.activeTransport.detailLabel)
                    .font(.footnote)
                    .foregroundStyle(.secondary)
            }

            HStack(spacing: 14) {
                metricCell(l10n.tr(.sessionMetricResolution, fallback: "Resolution"), "\(viewModel.desktopWidth)×\(viewModel.desktopHeight)")
                if let cpu = telemetryStore.telemetry.hostCpuPercent {
                    metricCell(l10n.tr(.sessionMetricCpu, fallback: "CPU"), String(format: "%.0f%%", cpu))
                }
                if let ramPct = telemetryStore.telemetry.hostRamPercent {
                    metricCell(l10n.tr(.sessionMetricMemory, fallback: "Memory"), String(format: "%.0f%%", ramPct))
                }
                if let lost = telemetryStore.telemetry.quicLostPackets {
                    metricCell(l10n.tr(.sessionMetricLoss, fallback: "Loss"), "\(lost)")
                }
            }

            if viewModel.host.`protocol` == .native {
                Divider()

                HStack {
                    Text(l10n.tr(.sessionVideoCodec, fallback: "Video codec"))
                        .font(.subheadline)
                        .foregroundStyle(.primary)
                    Spacer()
                    Picker(l10n.tr(.sessionVideoCodec, fallback: "Video codec"), selection: Binding(
                        get: { viewModel.selectedCodecMode },
                        set: { viewModel.setVideoCodecMode($0) }
                    )) {
                        ForEach(VideoCodecModeModel.allCases, id: \.self) { mode in
                            Text(mode.label).tag(mode)
                        }
                    }
                    .pickerStyle(.menu)
                    .tint(.secondary)
                    .labelsHidden()
                }

                Toggle(isOn: Binding(
                    get: { viewModel.lowBandwidthAbr },
                    set: { viewModel.setLowBandwidthAbr($0) }
                )) {
                    Text(l10n.tr(.sessionLowBandwidthAbr, fallback: "Save mobile data"))
                        .font(.subheadline)
                        .foregroundStyle(.primary)
                }
            }
        }
        .padding(14)
        .frame(maxWidth: 300, alignment: .leading)
        .background(.ultraThinMaterial, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 16, style: .continuous)
                .strokeBorder(Color.white.opacity(0.14), lineWidth: 0.5)
        )
        .shadow(color: Color.black.opacity(0.45), radius: 14, x: 0, y: 6)
    }

    private func metricCell(_ title: String, _ value: String) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(title)
                .font(.caption2)
                .foregroundStyle(.secondary)
            Text(value)
                .font(VersyxTheme.mono(12, weight: .medium))
                .foregroundStyle(.primary)
        }
    }
}
