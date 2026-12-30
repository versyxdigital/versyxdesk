import SwiftUI
import UIKit
import VersyxDeskLogic

/// Compact, vertically draggable edge-docked session menu handle (snaps left or right edge so it
/// never obscures the Windows taskbar or window title bar). Expands into a monochrome floating
/// session dock containing all Milestone 26 controls plus clean extension slots for Milestone 27.
struct SessionMenuHandle: View {
    @ObservedObject var viewModel: SessionViewModel
    let containerSize: CGSize
    let safeAreaInsets: EdgeInsets
    let onDisconnect: () -> Void

    @State private var dockedRight: Bool = true
    @State private var normalizedY: CGFloat = 0.24
    @State private var dragStartPosition: CGPoint?

    private let haptic = UIImpactFeedbackGenerator(style: .light)

    var body: some View {
        ZStack {
            if viewModel.isMenuDockExpanded {
                Color.black.opacity(0.35)
                    .ignoresSafeArea()
                    .onTapGesture {
                        withAnimation(.easeOut(duration: 0.16)) {
                            viewModel.isMenuDockExpanded = false
                        }
                    }

                sessionDockSheet
                    .transition(.opacity.combined(with: .scale(scale: 0.96)))
            }

            edgeHandleButton
                .position(clampedHandlePosition)
        }
    }

    private var clampedHandlePosition: CGPoint {
        let minY = safeAreaInsets.top + 64
        let maxY = max(minY, containerSize.height - safeAreaInsets.bottom - 96)
        let y = min(max(normalizedY * containerSize.height, minY), maxY)
        let x: CGFloat = dockedRight
            ? max(24, containerSize.width - safeAreaInsets.trailing - 18)
            : max(18, safeAreaInsets.leading + 18)
        return CGPoint(x: x, y: y)
    }

    private var edgeHandleButton: some View {
        Button {
            haptic.impactOccurred()
            withAnimation(.easeOut(duration: 0.18)) {
                viewModel.isMenuDockExpanded.toggle()
            }
        } label: {
            VStack(spacing: 4) {
                Circle()
                    .fill(viewModel.state.isConnected ? VersyxTheme.liveGreen : VersyxTheme.warningAmber)
                    .frame(width: 5, height: 5)
                Image(systemName: viewModel.isMenuDockExpanded ? "xmark" : "slider.horizontal.3")
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundStyle(VersyxTheme.textPrimary)
            }
            .frame(width: 34, height: 48)
            .background(
                RoundedRectangle(cornerRadius: VersyxTheme.radiusMD, style: .continuous)
                    .fill(VersyxTheme.surface.opacity(0.88))
            )
            .overlay(
                RoundedRectangle(cornerRadius: VersyxTheme.radiusMD, style: .continuous)
                    .strokeBorder(VersyxTheme.hairlineStrong, lineWidth: 1)
            )
            .shadow(color: Color.black.opacity(0.45), radius: 8, x: 0, y: 3)
        }
        .buttonStyle(.plain)
        .simultaneousGesture(
            DragGesture(minimumDistance: 10, coordinateSpace: .global)
                .onChanged { value in
                    let start = dragStartPosition ?? clampedHandlePosition
                    if dragStartPosition == nil { dragStartPosition = start }
                    let nextY = start.y + value.translation.height
                    if containerSize.height > 1 {
                        normalizedY = min(max(nextY / containerSize.height, 0.08), 0.90)
                    }
                    let nextX = start.x + value.translation.width
                    dockedRight = nextX >= (containerSize.width * 0.5)
                }
                .onEnded { _ in
                    dragStartPosition = nil
                }
        )
    }

    private var sessionDockSheet: some View {
        VStack(alignment: .leading, spacing: 12) {
            // Header
            HStack {
                VStack(alignment: .leading, spacing: 2) {
                    Text(viewModel.host.name)
                        .font(VersyxTheme.ui(14, weight: .semibold))
                        .foregroundStyle(VersyxTheme.textPrimary)
                        .lineLimit(1)
                    Text("\(viewModel.host.endpointDisplay) · \(viewModel.capabilities.activeTransport.badge)")
                        .font(VersyxTheme.mono(11, weight: .regular))
                        .foregroundStyle(VersyxTheme.textMuted)
                }
                Spacer()
                Button {
                    viewModel.isMenuDockExpanded = false
                } label: {
                    Image(systemName: "xmark")
                        .font(.system(size: 13, weight: .semibold))
                        .foregroundStyle(VersyxTheme.textSecondary)
                        .padding(6)
                }
                .buttonStyle(.plain)
            }

            HairlineDivider()

            // Touch Mode segmented control
            HStack(spacing: 6) {
                ForEach(TouchInputMode.allCases, id: \.self) { mode in
                    let selected = (viewModel.touchMode == mode)
                    Button {
                        haptic.impactOccurred()
                        viewModel.setTouchMode(mode)
                    } label: {
                        HStack(spacing: 5) {
                            Image(systemName: mode == .trackpad ? "cursorarrow.motionlines" : "hand.tap")
                                .font(.system(size: 12, weight: .medium))
                            Text(mode.label)
                                .font(VersyxTheme.ui(12, weight: selected ? .semibold : .medium))
                        }
                        .frame(maxWidth: .infinity)
                        .padding(.vertical, 8)
                        .foregroundStyle(selected ? VersyxTheme.textPrimary : VersyxTheme.textMuted)
                        .background(
                            RoundedRectangle(cornerRadius: VersyxTheme.radiusSM, style: .continuous)
                                .fill(selected ? VersyxTheme.active : VersyxTheme.input)
                        )
                        .overlay(
                            RoundedRectangle(cornerRadius: VersyxTheme.radiusSM, style: .continuous)
                                .strokeBorder(selected ? VersyxTheme.hairlineStrong : VersyxTheme.hairline, lineWidth: 1)
                        )
                    }
                    .buttonStyle(.plain)
                }
            }

            // Primary ergonomic toggles
            LazyVGrid(columns: [GridItem(.flexible()), GridItem(.flexible()), GridItem(.flexible())], spacing: 8) {
                dockToggleTile(
                    icon: "keyboard",
                    title: "Keyboard",
                    active: viewModel.keyboardBarMode != nil
                ) {
                    viewModel.isMenuDockExpanded = false
                    viewModel.setKeyboardBarMode(viewModel.keyboardBarMode == nil ? .input : nil)
                }

                dockToggleTile(
                    icon: "computermouse",
                    title: "Mouse Pod",
                    active: viewModel.showVirtualMouse
                ) {
                    viewModel.showVirtualMouse.toggle()
                    viewModel.isMenuDockExpanded = false
                }

                dockToggleTile(
                    icon: viewModel.audioMuted ? "speaker.slash" : "speaker.wave.2",
                    title: viewModel.audioMuted ? "Muted" : "Audio",
                    active: !viewModel.audioMuted
                ) {
                    viewModel.toggleAudioMute()
                }
            }

            // Scale Mode (`Fit` / `Fill` / `1:1`) + Reset Zoom
            HStack(spacing: 6) {
                ForEach(ViewportScaleModeModel.allCases, id: \.self) { mode in
                    let selected = (viewModel.scaleMode == mode)
                    Button {
                        viewModel.setScaleMode(mode)
                    } label: {
                        Text(mode.label)
                            .font(VersyxTheme.mono(11, weight: selected ? .semibold : .regular))
                            .frame(maxWidth: .infinity)
                            .padding(.vertical, 7)
                            .foregroundStyle(selected ? VersyxTheme.textPrimary : VersyxTheme.textMuted)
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

                Button("Reset") {
                    viewModel.resetZoom()
                }
                .buttonStyle(VersyxChromeButtonStyle(variant: .secondary, compact: true))
            }

            // Multi-monitor quick switcher (when remote PC has 2+ displays)
            if viewModel.capabilities.monitors.count > 1 {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 6) {
                        ForEach(viewModel.capabilities.monitors) { mon in
                            let active = (viewModel.activeMonitorIndex == mon.index)
                            Button {
                                viewModel.selectMonitor(mon.index)
                            } label: {
                                Text("Display \(mon.index + 1) · \(mon.width)×\(mon.height)")
                                    .font(VersyxTheme.mono(10, weight: active ? .semibold : .regular))
                                    .foregroundStyle(active ? VersyxTheme.textPrimary : VersyxTheme.textMuted)
                                    .padding(.horizontal, 8)
                                    .padding(.vertical, 5)
                                    .background(
                                        RoundedRectangle(cornerRadius: VersyxTheme.radiusXS, style: .continuous)
                                            .fill(active ? VersyxTheme.active : VersyxTheme.input)
                                    )
                                    .overlay(
                                        RoundedRectangle(cornerRadius: VersyxTheme.radiusXS, style: .continuous)
                                            .strokeBorder(active ? VersyxTheme.hairlineStrong : VersyxTheme.hairline, lineWidth: 1)
                                    )
                            }
                            .buttonStyle(.plain)
                        }
                    }
                }
            }

            // Utility & M27-ready action row
            HStack(spacing: 8) {
                Button {
                    viewModel.requestKeyframe()
                    viewModel.isMenuDockExpanded = false
                } label: {
                    Label("Keyframe", systemImage: "arrow.clockwise")
                        .frame(maxWidth: .infinity)
                }
                .buttonStyle(VersyxChromeButtonStyle(variant: .secondary, compact: true))

                Button {
                    viewModel.isMenuDockExpanded = false
                    onDisconnect()
                } label: {
                    Label("Disconnect", systemImage: "xmark.circle")
                        .frame(maxWidth: .infinity)
                }
                .buttonStyle(VersyxChromeButtonStyle(variant: .destructive, compact: true))
            }
        }
        .padding(14)
        .frame(maxWidth: 340)
        .background(
            RoundedRectangle(cornerRadius: VersyxTheme.radiusLG, style: .continuous)
                .fill(VersyxTheme.elevated)
        )
        .overlay(
            RoundedRectangle(cornerRadius: VersyxTheme.radiusLG, style: .continuous)
                .strokeBorder(VersyxTheme.hairlineStrong, lineWidth: 1)
        )
        .shadow(color: Color.black.opacity(0.6), radius: 20, x: 0, y: 8)
        .padding(.horizontal, 20)
    }

    private func dockToggleTile(icon: String, title: String, active: Bool, action: @escaping () -> Void) -> some View {
        Button {
            haptic.impactOccurred()
            action()
        } label: {
            VStack(spacing: 5) {
                Image(systemName: icon)
                    .font(.system(size: 15, weight: .medium))
                Text(title)
                    .font(VersyxTheme.ui(11, weight: .medium))
            }
            .frame(maxWidth: .infinity)
            .padding(.vertical, 10)
            .foregroundStyle(active ? VersyxTheme.textPrimary : VersyxTheme.textMuted)
            .background(
                RoundedRectangle(cornerRadius: VersyxTheme.radiusSM, style: .continuous)
                    .fill(active ? VersyxTheme.active : VersyxTheme.input)
            )
            .overlay(
                RoundedRectangle(cornerRadius: VersyxTheme.radiusSM, style: .continuous)
                    .strokeBorder(active ? VersyxTheme.hairlineStrong : VersyxTheme.hairline, lineWidth: 1)
            )
        }
        .buttonStyle(.plain)
    }
}
