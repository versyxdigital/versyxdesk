import SwiftUI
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
                .font(.system(size: 14, weight: .semibold))
                .foregroundStyle(accent)
            Text(toast.text)
                .font(VersyxTheme.ui(13, weight: .medium))
                .foregroundStyle(VersyxTheme.textPrimary)
                .lineLimit(3)
            Spacer(minLength: 4)
            Button(action: onDismiss) {
                Image(systemName: "xmark")
                    .font(.system(size: 11, weight: .semibold))
                    .foregroundStyle(VersyxTheme.textMuted)
                    .padding(4)
            }
            .buttonStyle(.plain)
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 10)
        .background(
            RoundedRectangle(cornerRadius: VersyxTheme.radiusMD, style: .continuous)
                .fill(VersyxTheme.elevated)
        )
        .overlay(
            RoundedRectangle(cornerRadius: VersyxTheme.radiusMD, style: .continuous)
                .strokeBorder(accent.opacity(0.45), lineWidth: 1)
        )
        .shadow(color: Color.black.opacity(0.45), radius: 12, x: 0, y: 6)
    }
}

struct VersyxSectionHeader: View {
    let title: String
    var count: Int? = nil

    var body: some View {
        HStack(spacing: 6) {
            Text(title.uppercased())
                .font(VersyxTheme.mono(11, weight: .semibold))
                .foregroundStyle(VersyxTheme.textMuted)
                .tracking(0.8)
            if let count {
                Text("\(count)")
                    .font(VersyxTheme.mono(10, weight: .medium))
                    .foregroundStyle(VersyxTheme.textDim)
                    .padding(.horizontal, 5)
                    .padding(.vertical, 1)
                    .background(
                        RoundedRectangle(cornerRadius: 3, style: .continuous)
                            .fill(VersyxTheme.surface)
                    )
            }
            Spacer()
        }
    }
}
