import SwiftUI
import UIKit
import VersyxDeskLogic

/// Repositionable translucent Floating Virtual Mouse Overlay (`LMB`, `MMB / Drag-Lock`, `RMB`)
/// paired with a docked right-edge vertical scroll strip for effortless single-handed control.
struct FloatingVirtualMouseOverlay: View {
    @ObservedObject var viewModel: SessionViewModel
    let containerSize: CGSize
    let safeAreaInsets: EdgeInsets

    @EnvironmentObject private var l10n: LocalizationStore
    @State private var normalizedCenter: CGPoint = CGPoint(x: 0.28, y: 0.72)
    @State private var dragStartCenter: CGPoint?
    @State private var scrollLastY: CGFloat?

    private let podWidth: CGFloat = 178
    private let podHeight: CGFloat = 76
    private let lightHaptic = UIImpactFeedbackGenerator(style: .light)
    private let mediumHaptic = UIImpactFeedbackGenerator(style: .medium)

    var body: some View {
        ZStack {
            mousePod
                .position(clampedPodCenter)

            rightEdgeScrollStrip
                .position(
                    x: max(22, containerSize.width - safeAreaInsets.trailing - 20),
                    y: containerSize.height * 0.5
                )
        }
    }

    private var clampedPodCenter: CGPoint {
        let minX = safeAreaInsets.leading + podWidth * 0.5 + 12
        let maxX = max(minX, containerSize.width - safeAreaInsets.trailing - podWidth * 0.5 - 48)
        let minY = safeAreaInsets.top + podHeight * 0.5 + 56
        let maxY = max(minY, containerSize.height - safeAreaInsets.bottom - podHeight * 0.5 - 24)
        let rawX = normalizedCenter.x * containerSize.width
        let rawY = normalizedCenter.y * containerSize.height
        return CGPoint(
            x: min(max(rawX, minX), maxX),
            y: min(max(rawY, minY), maxY)
        )
    }

    private var mousePod: some View {
        VStack(spacing: 4) {
            // Drag grip handle
            HStack(spacing: 6) {
                Capsule()
                    .fill(VersyxTheme.hairlineStrong)
                    .frame(width: 28, height: 3.5)
                Spacer()
                Text(l10n.tr(.keymapVirtualMouseTitle, fallback: "MOUSE"))
                    .font(VersyxTheme.mono(9, weight: .semibold))
                    .foregroundStyle(VersyxTheme.textDim)
                Spacer()
                Button {
                    viewModel.showVirtualMouse = false
                } label: {
                    Image(systemName: "xmark")
                        .font(.system(size: 9, weight: .bold))
                        .foregroundStyle(VersyxTheme.textMuted)
                }
                .buttonStyle(.plain)
            }
            .padding(.horizontal, 8)
            .padding(.top, 5)
            .contentShape(Rectangle())
            .gesture(
                DragGesture(coordinateSpace: .global)
                    .onChanged { value in
                        let start = dragStartCenter ?? clampedPodCenter
                        if dragStartCenter == nil { dragStartCenter = start }
                        let nextX = start.x + value.translation.width
                        let nextY = start.y + value.translation.height
                        if containerSize.width > 1 && containerSize.height > 1 {
                            normalizedCenter = CGPoint(
                                x: min(max(nextX / containerSize.width, 0.05), 0.95),
                                y: min(max(nextY / containerSize.height, 0.08), 0.92)
                            )
                        }
                    }
                    .onEnded { _ in
                        dragStartCenter = nil
                    }
            )

            // LMB | MMB / Drag-Lock | RMB
            HStack(spacing: 5) {
                VirtualMouseHoldButton(
                    label: l10n.tr(.inputMouseLmb, fallback: "LMB"),
                    isLatched: viewModel.isDragLocked,
                    accent: VersyxTheme.textPrimary
                ) { pressed in
                    lightHaptic.impactOccurred()
                    viewModel.setVirtualMouseButton(.left, pressed: pressed)
                }

                // Mutually exclusive LongPress (Drag-Lock toggle) vs Tap (Middle Click) so
                // releasing a long press never fires an unintended middle mouse button click.
                VStack(spacing: 1) {
                    Text(viewModel.isDragLocked ? l10n.tr(.keymapVirtualDrag, fallback: "DRAG") : l10n.tr(.inputMouseMmb, fallback: "MMB"))
                        .font(VersyxTheme.mono(10, weight: .semibold))
                    Text(viewModel.isDragLocked ? l10n.tr(.keymapVirtualLock, fallback: "LOCK") : l10n.tr(.keymapVirtualHold, fallback: "HOLD"))
                        .font(VersyxTheme.mono(8, weight: .regular))
                        .foregroundStyle(viewModel.isDragLocked ? VersyxTheme.warningAmber : VersyxTheme.textDim)
                }
                .frame(maxWidth: .infinity, minHeight: 40)
                .foregroundStyle(viewModel.isDragLocked ? VersyxTheme.warningAmber : VersyxTheme.textSecondary)
                .background(
                    RoundedRectangle(cornerRadius: VersyxTheme.radiusSM, style: .continuous)
                        .fill(viewModel.isDragLocked ? VersyxTheme.warningAmber.opacity(0.18) : VersyxTheme.hover)
                )
                .overlay(
                    RoundedRectangle(cornerRadius: VersyxTheme.radiusSM, style: .continuous)
                        .strokeBorder(viewModel.isDragLocked ? VersyxTheme.warningAmber : VersyxTheme.hairline, lineWidth: 1)
                )
                .contentShape(Rectangle())
                .gesture(
                    LongPressGesture(minimumDuration: 0.35)
                        .exclusively(before: TapGesture())
                        .onEnded { result in
                            switch result {
                            case .first(true):
                                mediumHaptic.impactOccurred()
                                viewModel.toggleDragLock()
                            case .second:
                                lightHaptic.impactOccurred()
                                viewModel.setVirtualMouseButton(.middle, pressed: true)
                                DispatchQueue.main.asyncAfter(deadline: .now() + 0.04) {
                                    viewModel.setVirtualMouseButton(.middle, pressed: false)
                                }
                            default:
                                break
                            }
                        }
                )

                VirtualMouseHoldButton(
                    label: l10n.tr(.inputMouseRmb, fallback: "RMB"),
                    isLatched: false,
                    accent: VersyxTheme.textPrimary
                ) { pressed in
                    lightHaptic.impactOccurred()
                    viewModel.setVirtualMouseButton(.right, pressed: pressed)
                }
            }
            .padding(.horizontal, 6)
            .padding(.bottom, 6)
        }
        .frame(width: podWidth)
        .background(
            RoundedRectangle(cornerRadius: VersyxTheme.radiusMD, style: .continuous)
                .fill(VersyxTheme.surface.opacity(0.88))
        )
        .overlay(
            RoundedRectangle(cornerRadius: VersyxTheme.radiusMD, style: .continuous)
                .strokeBorder(VersyxTheme.hairlineStrong, lineWidth: 1)
        )
        .shadow(color: Color.black.opacity(0.5), radius: 10, x: 0, y: 4)
    }

    private var rightEdgeScrollStrip: some View {
        VStack(spacing: 4) {
            Image(systemName: "chevron.up")
                .font(.system(size: 9, weight: .bold))
                .foregroundStyle(VersyxTheme.textMuted)
            Spacer(minLength: 0)
            VStack(spacing: 4) {
                ForEach(0..<5, id: \.self) { _ in
                    Capsule()
                        .fill(VersyxTheme.hairlineStrong)
                        .frame(width: 10, height: 2)
                }
            }
            Spacer(minLength: 0)
            Image(systemName: "chevron.down")
                .font(.system(size: 9, weight: .bold))
                .foregroundStyle(VersyxTheme.textMuted)
        }
        .padding(.vertical, 8)
        .frame(width: 28, height: 156)
        .background(
            RoundedRectangle(cornerRadius: VersyxTheme.radiusMD, style: .continuous)
                .fill(VersyxTheme.surface.opacity(0.84))
        )
        .overlay(
            RoundedRectangle(cornerRadius: VersyxTheme.radiusMD, style: .continuous)
                .strokeBorder(VersyxTheme.hairline, lineWidth: 1)
        )
        .contentShape(Rectangle())
        .gesture(
            DragGesture(minimumDistance: 1)
                .onChanged { value in
                    let y = value.location.y
                    if let prev = scrollLastY {
                        let dy = y - prev
                        if abs(dy) >= 1.5 {
                            viewModel.handleTrackpadScroll(deltaPoints: CGPoint(x: 0, y: dy * 1.4))
                            scrollLastY = y
                        }
                    } else {
                        scrollLastY = y
                    }
                }
                .onEnded { _ in
                    scrollLastY = nil
                }
        )
    }
}

private struct VirtualMouseHoldButton: View {
    let label: String
    let isLatched: Bool
    let accent: Color
    let onChanged: (Bool) -> Void

    @GestureState private var isGestureDown: Bool = false
    @State private var reportedDown: Bool = false

    var body: some View {
        let active = isGestureDown || isLatched
        Text(label)
            .font(VersyxTheme.mono(11, weight: .semibold))
            .foregroundStyle(active ? accent : VersyxTheme.textSecondary)
            .frame(maxWidth: .infinity, minHeight: 40)
            .background(
                RoundedRectangle(cornerRadius: VersyxTheme.radiusSM, style: .continuous)
                    .fill(active ? VersyxTheme.active : VersyxTheme.hover)
            )
            .overlay(
                RoundedRectangle(cornerRadius: VersyxTheme.radiusSM, style: .continuous)
                    .strokeBorder(active ? VersyxTheme.hairlineStrong : VersyxTheme.hairline, lineWidth: 1)
            )
            .contentShape(Rectangle())
            .gesture(
                DragGesture(minimumDistance: 0)
                    .updating($isGestureDown) { _, state, _ in
                        state = true
                    }
            )
            .onChange(of: isGestureDown) { _, down in
                if down != reportedDown {
                    reportedDown = down
                    onChanged(down)
                }
            }
            .onDisappear {
                if reportedDown {
                    reportedDown = false
                    onChanged(false)
                }
            }
    }
}
