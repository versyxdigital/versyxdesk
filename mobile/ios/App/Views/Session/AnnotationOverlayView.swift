import SwiftUI
import VersyxDeskLogic

/// Interactive Laser Pointer & Freehand Drawing annotation overlay (`0x39 AnnotationEvent`)
/// mounted over the live viewport whenever `viewModel.annotationMode != .off`.
/// Streams ONLY unsent point deltas (`previewPoints[lastSentPointIndex...]`) so the host
/// overlay appends smooth segments cleanly without overlap or hitting `MAX_POINTS_PER_STROKE`.
struct AnnotationOverlayView: View {
    @ObservedObject var viewModel: SessionViewModel
    @EnvironmentObject private var l10n: LocalizationStore

    @State private var currentStrokeId: UInt64?
    @State private var previewPoints: [CGPoint] = []
    @State private var lastSentPointIndex: Int = 0
    @State private var laserPoint: CGPoint?

    private let palette: [(label: String, rgb: UInt32)] = [
        ("Green", 0x22C55E),
        ("Amber", 0xF59E0B),
        ("Red", 0xEF4444),
        ("Sky", 0x38BDF8),
        ("White", 0xEDEDED)
    ]

    var body: some View {
        ZStack(alignment: .bottom) {
            Canvas { context, _ in
                if previewPoints.count >= 2 {
                    var path = Path()
                    path.addLines(previewPoints)
                    context.stroke(
                        path,
                        with: .color(Color(hex: viewModel.annotationColorRgb)),
                        style: StrokeStyle(lineWidth: CGFloat(viewModel.annotationThicknessPx), lineCap: .round, lineJoin: .round)
                    )
                }
                if let pt = laserPoint {
                    let rect = CGRect(x: pt.x - 8, y: pt.y - 8, width: 16, height: 16)
                    context.fill(Path(ellipseIn: rect), with: .color(Color(hex: viewModel.annotationColorRgb).opacity(0.85)))
                }
            }
            .contentShape(Rectangle())
            .gesture(
                DragGesture(minimumDistance: 0)
                    .onChanged { value in
                        switch viewModel.annotationMode {
                        case .laser:
                            laserPoint = value.location
                            viewModel.sendLaserPoint(viewPoint: value.location)
                        case .draw:
                            let strokeId = currentStrokeId ?? {
                                let id = viewModel.allocateStrokeId()
                                currentStrokeId = id
                                lastSentPointIndex = 0
                                return id
                            }()
                            previewPoints.append(value.location)
                            let unsentCount = previewPoints.count - lastSentPointIndex
                            if unsentCount >= 4 {
                                let delta = Array(previewPoints[lastSentPointIndex..<previewPoints.count])
                                lastSentPointIndex = previewPoints.count
                                viewModel.sendAnnotationPoints(strokeId: strokeId, viewPoints: delta, finished: false)
                            }
                        case .off:
                            break
                        }
                    }
                    .onEnded { _ in
                        switch viewModel.annotationMode {
                        case .laser:
                            laserPoint = nil
                            viewModel.endLaser()
                        case .draw:
                            if let strokeId = currentStrokeId, !previewPoints.isEmpty {
                                let tail: [CGPoint]
                                if lastSentPointIndex < previewPoints.count {
                                    tail = Array(previewPoints[lastSentPointIndex..<previewPoints.count])
                                } else if let last = previewPoints.last {
                                    tail = [last]
                                } else {
                                    tail = []
                                }
                                if !tail.isEmpty {
                                    viewModel.sendAnnotationPoints(strokeId: strokeId, viewPoints: tail, finished: true)
                                }
                            }
                            currentStrokeId = nil
                            lastSentPointIndex = 0
                            previewPoints.removeAll()
                        case .off:
                            break
                        }
                    }
            )

            annotationToolbar
                .padding(.bottom, 18)
        }
    }

    private var annotationToolbar: some View {
        HStack(spacing: 10) {
            ForEach([AnnotationToolMode.laser, AnnotationToolMode.draw], id: \.self) { mode in
                let active = viewModel.annotationMode == mode
                Button {
                    viewModel.annotationMode = mode
                } label: {
                    Text(mode.label)
                        .font(VersyxTheme.mono(11, weight: active ? .semibold : .regular))
                        .foregroundStyle(active ? VersyxTheme.stage : VersyxTheme.textPrimary)
                        .padding(.horizontal, 10)
                        .padding(.vertical, 6)
                        .background(Capsule().fill(active ? VersyxTheme.textPrimary : VersyxTheme.surface))
                }
                .buttonStyle(.plain)
            }

            HStack(spacing: 6) {
                ForEach(palette, id: \.rgb) { item in
                    Button {
                        viewModel.annotationColorRgb = item.rgb
                    } label: {
                        Circle()
                            .fill(Color(hex: item.rgb))
                            .frame(width: 18, height: 18)
                            .overlay(
                                Circle().stroke(
                                    viewModel.annotationColorRgb == item.rgb ? VersyxTheme.textPrimary : Color.clear,
                                    lineWidth: 2
                                )
                            )
                    }
                    .buttonStyle(.plain)
                }
            }

            Button(l10n.common(.clear, fallback: "Clear")) {
                previewPoints.removeAll()
                lastSentPointIndex = 0
                currentStrokeId = nil
                viewModel.clearAnnotations()
            }
            .buttonStyle(VersyxChromeButtonStyle(variant: .secondary, compact: true))

            Button {
                viewModel.endLaser()
                viewModel.annotationMode = .off
            } label: {
                Image(systemName: "xmark")
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundStyle(VersyxTheme.textPrimary)
                    .padding(6)
            }
            .buttonStyle(.plain)
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .background(
            Capsule().fill(VersyxTheme.elevated.opacity(0.95))
        )
        .overlay(Capsule().stroke(VersyxTheme.hairlineStrong, lineWidth: 1))
        .shadow(color: Color.black.opacity(0.55), radius: 12, x: 0, y: 4)
    }
}
