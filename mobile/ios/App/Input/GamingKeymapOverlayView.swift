import SwiftUI
import VersyxDeskLogic

/// Live playable Virtual Gaming Keymap HUD overlay supporting all 6 control types
/// (`wasdStick`, `analogStick`, `dPad`, `keyButton`, `radialMenu`, `touchLookPad`)
/// with simultaneous multi-touch tracking and restrained monochrome styling.
struct GamingKeymapOverlayView: View {
    let profile: KeymapProfileModel
    @ObservedObject var viewModel: SessionViewModel

    var body: some View {
        GeometryReader { geo in
            ZStack {
                ForEach(profile.controls) { control in
                    controlView(control, containerSize: geo.size)
                        .position(
                            x: CGFloat(control.x) * geo.size.width,
                            y: CGFloat(control.y) * geo.size.height
                        )
                        .opacity(Double(control.opacity))
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .ignoresSafeArea(.keyboard)
    }

    @ViewBuilder
    private func controlView(_ control: KeymapControlModel, containerSize: CGSize) -> some View {
        let baseDim = max(44, min(containerSize.width, containerSize.height) * CGFloat(control.size))
        switch control.kind {
        case .wasdStick(let upKey, let downKey, let leftKey, let rightKey, let sprintKey, let deadzone):
            VirtualStickControl(
                diameter: baseDim,
                centerLabel: "WASD",
                accentActive: false,
                onMove: { nx, ny in
                    viewModel.handleKeymapWasdStick(
                        controlId: control.id,
                        normX: nx,
                        normY: ny,
                        upKey: upKey,
                        downKey: downKey,
                        leftKey: leftKey,
                        rightKey: rightKey,
                        sprintKey: sprintKey,
                        deadzone: deadzone
                    )
                },
                onRelease: {
                    viewModel.releaseKeymapWasdStick(controlId: control.id)
                }
            )

        case .analogStick(let side, let deadzone, _):
            VirtualStickControl(
                diameter: baseDim,
                centerLabel: side == .left ? "LS" : "RS",
                accentActive: true,
                onMove: { nx, ny in
                    viewModel.handleKeymapAnalogStick(side: side, normX: nx, normY: ny, deadzone: deadzone)
                },
                onRelease: {
                    viewModel.releaseKeymapAnalogStick(side: side)
                }
            )

        case .dPad(let up, let down, let left, let right):
            VirtualDPadControl(
                diameter: baseDim,
                onDirection: { dir, pressed in
                    let action: KeymapActionModel
                    switch dir {
                    case .up: action = up
                    case .down: action = down
                    case .left: action = left
                    case .right: action = right
                    }
                    viewModel.handleKeymapActionButton(
                        controlId: "\(control.id)-\(dir.rawValue)",
                        action: action,
                        pressed: pressed,
                        toggleHold: false
                    )
                }
            )

        case .keyButton(let label, let shape, let action, let toggleHold):
            VirtualKeyButtonControl(
                label: label,
                shape: shape,
                diameter: baseDim,
                isLatched: viewModel.isKeymapToggleLatched(control.id),
                onPressChanged: { pressed in
                    viewModel.handleKeymapActionButton(
                        controlId: control.id,
                        action: action,
                        pressed: pressed,
                        toggleHold: toggleHold
                    )
                }
            )

        case .radialMenu(let label, let slices):
            VirtualRadialMenuControl(
                label: label,
                diameter: baseDim,
                slices: slices,
                onBegin: { viewModel.beginKeymapRadialMenu(controlId: control.id) },
                onUpdate: { dx, dy in
                    viewModel.updateKeymapRadialMenu(controlId: control.id, dx: dx, dy: dy, sliceCount: slices.count)
                },
                onEnd: { viewModel.endKeymapRadialMenu(controlId: control.id, slices: slices) },
                onCancel: { viewModel.cancelKeymapRadialMenu(controlId: control.id) }
            )

        case .touchLookPad(let width, let height, let sensitivity, let invertY):
            VirtualTouchLookPadControl(
                size: CGSize(
                    width: max(80, CGFloat(width) * containerSize.width),
                    height: max(80, CGFloat(height) * containerSize.height)
                ),
                onDelta: { dx, dy in
                    viewModel.handleKeymapTouchLook(
                        dx: dx,
                        dy: dy,
                        sensitivity: sensitivity,
                        invertY: invertY
                    )
                },
                onEndOrCancel: {
                    viewModel.resetKeymapTouchLookResiduals()
                }
            )
        }
    }
}

private struct VirtualStickControl: View {
    let diameter: CGFloat
    let centerLabel: String
    let accentActive: Bool
    let onMove: (Float, Float) -> Void
    let onRelease: () -> Void

    @GestureState private var isGestureActive: Bool = false
    @State private var knobOffset: CGSize = .zero

    var body: some View {
        let radius = diameter * 0.5
        let knobSize = diameter * 0.42
        ZStack {
            Circle()
                .fill(VersyxTheme.surface.opacity(0.62))
                .overlay(
                    Circle().stroke(
                        isGestureActive && accentActive ? VersyxTheme.liveGreen : VersyxTheme.hairlineStrong,
                        lineWidth: 1.5
                    )
                )
            Circle()
                .fill(isGestureActive ? VersyxTheme.textPrimary.opacity(0.28) : VersyxTheme.elevated.opacity(0.85))
                .overlay(Circle().stroke(VersyxTheme.textPrimary.opacity(0.65), lineWidth: 1))
                .frame(width: knobSize, height: knobSize)
                .overlay(
                    Text(centerLabel)
                        .font(VersyxTheme.mono(10, weight: .semibold))
                        .foregroundStyle(VersyxTheme.textPrimary)
                )
                .offset(isGestureActive ? knobOffset : .zero)
        }
        .frame(width: diameter, height: diameter)
        .contentShape(Circle())
        .gesture(
            DragGesture(minimumDistance: 0)
                .updating($isGestureActive) { _, state, _ in state = true }
                .onChanged { value in
                    let dx = value.location.x - radius
                    let dy = value.location.y - radius
                    let maxR = max(12, radius - knobSize * 0.45)
                    let dist = hypot(dx, dy)
                    let clampedX = dist > maxR ? (dx / dist) * maxR : dx
                    let clampedY = dist > maxR ? (dy / dist) * maxR : dy
                    knobOffset = CGSize(width: clampedX, height: clampedY)
                    onMove(Float(clampedX / maxR), Float(-clampedY / maxR))
                }
                .onEnded { _ in
                    knobOffset = .zero
                    onRelease()
                }
        )
        .onChange(of: isGestureActive) { _, active in
            if !active {
                knobOffset = .zero
                onRelease()
            }
        }
        .onDisappear {
            knobOffset = .zero
            onRelease()
        }
    }
}

private enum DPadDir: String {
    case up, down, left, right
}

private struct VirtualDPadControl: View {
    let diameter: CGFloat
    let onDirection: (DPadDir, Bool) -> Void

    @GestureState private var isGestureActive: Bool = false
    @State private var activeDir: DPadDir?

    var body: some View {
        let arm = diameter * 0.34
        ZStack {
            RoundedRectangle(cornerRadius: 6)
                .fill(VersyxTheme.surface.opacity(0.75))
                .overlay(RoundedRectangle(cornerRadius: 6).stroke(VersyxTheme.hairlineStrong, lineWidth: 1))
                .frame(width: arm, height: diameter)
            RoundedRectangle(cornerRadius: 6)
                .fill(VersyxTheme.surface.opacity(0.75))
                .overlay(RoundedRectangle(cornerRadius: 6).stroke(VersyxTheme.hairlineStrong, lineWidth: 1))
                .frame(width: diameter, height: arm)
            VStack {
                Image(systemName: "chevron.up").font(.system(size: 11, weight: .bold))
                Spacer()
                Image(systemName: "chevron.down").font(.system(size: 11, weight: .bold))
            }
            .padding(.vertical, 6)
            .foregroundStyle(VersyxTheme.textSecondary)
            HStack {
                Image(systemName: "chevron.left").font(.system(size: 11, weight: .bold))
                Spacer()
                Image(systemName: "chevron.right").font(.system(size: 11, weight: .bold))
            }
            .padding(.horizontal, 6)
            .foregroundStyle(VersyxTheme.textSecondary)
        }
        .frame(width: diameter, height: diameter)
        .contentShape(Rectangle())
        .gesture(
            DragGesture(minimumDistance: 0)
                .updating($isGestureActive) { _, state, _ in state = true }
                .onChanged { value in
                    let dx = value.location.x - diameter * 0.5
                    let dy = value.location.y - diameter * 0.5
                    let next: DPadDir?
                    if hypot(dx, dy) < diameter * 0.12 {
                        next = nil
                    } else if abs(dx) > abs(dy) {
                        next = dx >= 0 ? .right : .left
                    } else {
                        next = dy >= 0 ? .down : .up
                    }
                    if next != activeDir {
                        if let prev = activeDir { onDirection(prev, false) }
                        if let n = next { onDirection(n, true) }
                        activeDir = next
                    }
                }
                .onEnded { _ in
                    if let prev = activeDir { onDirection(prev, false) }
                    activeDir = nil
                }
        )
        .onChange(of: isGestureActive) { _, active in
            if !active, let prev = activeDir {
                onDirection(prev, false)
                activeDir = nil
            }
        }
        .onDisappear {
            if let prev = activeDir {
                onDirection(prev, false)
                activeDir = nil
            }
        }
    }
}

private struct VirtualKeyButtonControl: View {
    let label: String
    let shape: KeymapButtonShapeModel
    let diameter: CGFloat
    let isLatched: Bool
    let onPressChanged: (Bool) -> Void

    @GestureState private var isGestureActive: Bool = false
    @State private var isPressed: Bool = false

    var body: some View {
        let active = isGestureActive || isPressed || isLatched
        let width = shape == .pill ? diameter * 1.45 : diameter
        let height = shape == .pill ? max(38, diameter * 0.68) : diameter
        Group {
            if shape == .pill {
                Capsule()
                    .fill(active ? VersyxTheme.textPrimary : VersyxTheme.surface.opacity(0.78))
                    .overlay(Capsule().stroke(isLatched ? VersyxTheme.liveGreen : VersyxTheme.hairlineStrong, lineWidth: 1.5))
            } else {
                Circle()
                    .fill(active ? VersyxTheme.textPrimary : VersyxTheme.surface.opacity(0.78))
                    .overlay(Circle().stroke(isLatched ? VersyxTheme.liveGreen : VersyxTheme.hairlineStrong, lineWidth: 1.5))
            }
        }
        .frame(width: width, height: height)
        .overlay(
            Text(label)
                .font(VersyxTheme.mono(max(10, min(14, diameter * 0.22)), weight: .semibold))
                .foregroundStyle(active ? VersyxTheme.stage : VersyxTheme.textPrimary)
                .lineLimit(1)
                .minimumScaleFactor(0.65)
                .padding(.horizontal, 6)
        )
        .contentShape(Rectangle())
        .gesture(
            DragGesture(minimumDistance: 0)
                .updating($isGestureActive) { _, state, _ in state = true }
                .onChanged { _ in
                    if !isPressed {
                        isPressed = true
                        onPressChanged(true)
                    }
                }
                .onEnded { _ in
                    if isPressed {
                        isPressed = false
                        onPressChanged(false)
                    }
                }
        )
        .onChange(of: isGestureActive) { _, active in
            if !active && isPressed {
                isPressed = false
                onPressChanged(false)
            }
        }
        .onDisappear {
            if isPressed {
                isPressed = false
                onPressChanged(false)
            }
        }
    }
}

private struct VirtualRadialMenuControl: View {
    let label: String
    let diameter: CGFloat
    let slices: [KeymapRadialSliceModel]
    let onBegin: () -> Void
    let onUpdate: (Float, Float) -> Int?
    let onEnd: () -> Void
    let onCancel: () -> Void

    @GestureState private var isGestureActive: Bool = false
    @State private var isOpen: Bool = false
    @State private var highlightedIndex: Int?

    var body: some View {
        let radius = diameter * 0.5
        ZStack {
            if isOpen {
                let wheelR = max(72, diameter * 1.15)
                Circle()
                    .fill(VersyxTheme.stage.opacity(0.92))
                    .overlay(Circle().stroke(VersyxTheme.hairlineStrong, lineWidth: 1.2))
                    .frame(width: wheelR * 2, height: wheelR * 2)
                ForEach(Array(slices.enumerated()), id: \.offset) { idx, slice in
                    let angle = (Double(idx) / Double(max(1, slices.count))) * Double.pi * 2.0 - Double.pi * 0.5
                    let px = cos(angle) * (wheelR * 0.66)
                    let py = sin(angle) * (wheelR * 0.66)
                    Text(slice.label)
                        .font(VersyxTheme.mono(10, weight: .semibold))
                        .foregroundStyle(highlightedIndex == idx ? VersyxTheme.stage : VersyxTheme.textPrimary)
                        .padding(.horizontal, 6)
                        .padding(.vertical, 3)
                        .background(
                            Capsule().fill(highlightedIndex == idx ? VersyxTheme.textPrimary : VersyxTheme.elevated)
                        )
                        .offset(x: px, y: py)
                }
            }
            Circle()
                .fill(isOpen ? VersyxTheme.textPrimary : VersyxTheme.surface.opacity(0.8))
                .overlay(Circle().stroke(VersyxTheme.hairlineStrong, lineWidth: 1.5))
                .frame(width: diameter, height: diameter)
                .overlay(
                    Text(label)
                        .font(VersyxTheme.mono(10, weight: .semibold))
                        .foregroundStyle(isOpen ? VersyxTheme.stage : VersyxTheme.textPrimary)
                        .lineLimit(1)
                        .minimumScaleFactor(0.6)
                        .padding(.horizontal, 4)
                )
        }
        .frame(width: diameter, height: diameter)
        .gesture(
            DragGesture(minimumDistance: 0)
                .updating($isGestureActive) { _, state, _ in state = true }
                .onChanged { value in
                    if !isOpen {
                        isOpen = true
                        onBegin()
                    }
                    let dx = Float(value.location.x - radius)
                    let dy = Float(-(value.location.y - radius))
                    highlightedIndex = onUpdate(dx, dy)
                }
                .onEnded { _ in
                    onEnd()
                    isOpen = false
                    highlightedIndex = nil
                }
        )
        .onChange(of: isGestureActive) { _, active in
            if !active && isOpen {
                isOpen = false
                highlightedIndex = nil
                onCancel()
            }
        }
        .onDisappear {
            if isOpen {
                isOpen = false
                highlightedIndex = nil
                onCancel()
            }
        }
    }
}

private struct VirtualTouchLookPadControl: View {
    let size: CGSize
    let onDelta: (Float, Float) -> Void
    let onEndOrCancel: () -> Void

    @GestureState private var isGestureActive: Bool = false
    @State private var lastPoint: CGPoint?

    var body: some View {
        RoundedRectangle(cornerRadius: 12)
            .fill(VersyxTheme.surface.opacity(0.18))
            .overlay(
                RoundedRectangle(cornerRadius: 12)
                    .stroke(VersyxTheme.hairline.opacity(0.65), style: StrokeStyle(lineWidth: 1, dash: [4, 4]))
            )
            .frame(width: size.width, height: size.height)
            .contentShape(Rectangle())
            .gesture(
                DragGesture(minimumDistance: 0)
                    .updating($isGestureActive) { _, state, _ in state = true }
                    .onChanged { value in
                        if let prev = lastPoint {
                            let dx = Float(value.location.x - prev.x)
                            let dy = Float(value.location.y - prev.y)
                            onDelta(dx, dy)
                        }
                        lastPoint = value.location
                    }
                    .onEnded { _ in
                        lastPoint = nil
                        onEndOrCancel()
                    }
            )
            .onChange(of: isGestureActive) { _, active in
                if !active {
                    lastPoint = nil
                    onEndOrCancel()
                }
            }
            .onDisappear {
                lastPoint = nil
                onEndOrCancel()
            }
    }
}
