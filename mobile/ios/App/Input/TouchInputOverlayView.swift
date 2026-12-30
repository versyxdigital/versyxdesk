import MetalKit
import SwiftUI
import UIKit
import VersyxDeskLogic

/// Hosts the zero-copy `MTKView` layered seamlessly beneath `TouchInputOverlayView` so raw
/// multi-touch (`UITouch` up to 10 fingers), trackpad gestures, double-tap drag-lock, two-finger
/// scroll, and pinch-to-zoom/pan work natively across portrait & landscape rotations.
struct RemoteViewportCanvasView: UIViewRepresentable {
    @ObservedObject var viewModel: SessionViewModel

    func makeUIView(context: Context) -> ViewportHostUIView {
        let host = ViewportHostUIView(viewModel: viewModel)
        return host
    }

    func updateUIView(_ uiView: ViewportHostUIView, context: Context) {
        uiView.syncMode(
            touchMode: viewModel.touchMode,
            viewportPanZoomMode: viewModel.viewportPanZoomMode
        )
    }

    static func dismantleUIView(_ uiView: ViewportHostUIView, coordinator: ()) {
        uiView.tearDown()
    }
}

final class ViewportHostUIView: UIView {
    private let mtkView = MTKView()
    private let inputOverlay: TouchInputOverlayView
    private weak var viewModel: SessionViewModel?
    private var lastReportedSize: CGSize = .zero

    init(viewModel: SessionViewModel) {
        self.viewModel = viewModel
        self.inputOverlay = TouchInputOverlayView(viewModel: viewModel)
        super.init(frame: .zero)
        backgroundColor = UIColor(red: 0.0235, green: 0.0235, blue: 0.0235, alpha: 1.0) // #060606

        mtkView.translatesAutoresizingMaskIntoConstraints = false
        inputOverlay.translatesAutoresizingMaskIntoConstraints = false
        addSubview(mtkView)
        addSubview(inputOverlay)

        NSLayoutConstraint.activate([
            mtkView.leadingAnchor.constraint(equalTo: leadingAnchor),
            mtkView.trailingAnchor.constraint(equalTo: trailingAnchor),
            mtkView.topAnchor.constraint(equalTo: topAnchor),
            mtkView.bottomAnchor.constraint(equalTo: bottomAnchor),

            inputOverlay.leadingAnchor.constraint(equalTo: leadingAnchor),
            inputOverlay.trailingAnchor.constraint(equalTo: trailingAnchor),
            inputOverlay.topAnchor.constraint(equalTo: topAnchor),
            inputOverlay.bottomAnchor.constraint(equalTo: bottomAnchor)
        ])

        viewModel.renderer?.attach(to: mtkView)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        if bounds.size != lastReportedSize, bounds.width > 1, bounds.height > 1 {
            lastReportedSize = bounds.size
            viewModel?.updateViewportSize(bounds.size)
        }
    }

    func syncMode(touchMode: TouchInputMode, viewportPanZoomMode: Bool) {
        inputOverlay.touchMode = touchMode
        inputOverlay.viewportPanZoomMode = viewportPanZoomMode
    }

    func tearDown() {
        viewModel?.renderer?.detach()
    }
}

/// Transparent multi-touch overlay handling Trackpad gestures, Direct Touch (`0x3F` up to 10
/// simultaneous `UITouch` contacts), pinch-to-zoom/pan, and M27 Apple Pencil / pointer seams.
final class TouchInputOverlayView: UIView, UIGestureRecognizerDelegate {
    private weak var viewModel: SessionViewModel?
    var touchMode: TouchInputMode = .trackpad {
        didSet { updateGestureAvailability() }
    }
    var viewportPanZoomMode: Bool = false {
        didSet { updateGestureAvailability() }
    }

    private let lightHaptic = UIImpactFeedbackGenerator(style: .light)
    private let mediumHaptic = UIImpactFeedbackGenerator(style: .medium)

    private var singleTapGR: UITapGestureRecognizer!
    private var twoFingerTapGR: UITapGestureRecognizer!
    private var oneFingerPanGR: UIPanGestureRecognizer!
    private var twoFingerPanGR: UIPanGestureRecognizer!
    private var pinchGR: UIPinchGestureRecognizer!
    private var longPressGR: UILongPressGestureRecognizer!

    private var lastPanPoint: CGPoint = .zero
    private var lastPanTimestamp: TimeInterval = 0
    private var lastTapTimestamp: TimeInterval = 0
    private var lastTapLocation: CGPoint = .zero
    private var doubleTapDragging: Bool = false
    private var lastTwoFingerPoint: CGPoint = .zero

    init(viewModel: SessionViewModel) {
        self.viewModel = viewModel
        super.init(frame: .zero)
        isMultipleTouchEnabled = true
        backgroundColor = .clear
        installRecognizers()
        updateGestureAvailability()
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    private func installRecognizers() {
        singleTapGR = UITapGestureRecognizer(target: self, action: #selector(onSingleTap(_:)))
        singleTapGR.numberOfTapsRequired = 1
        singleTapGR.numberOfTouchesRequired = 1
        singleTapGR.cancelsTouchesInView = false
        singleTapGR.delegate = self

        twoFingerTapGR = UITapGestureRecognizer(target: self, action: #selector(onTwoFingerTap(_:)))
        twoFingerTapGR.numberOfTapsRequired = 1
        twoFingerTapGR.numberOfTouchesRequired = 2
        twoFingerTapGR.cancelsTouchesInView = false
        twoFingerTapGR.delegate = self

        oneFingerPanGR = UIPanGestureRecognizer(target: self, action: #selector(onOneFingerPan(_:)))
        oneFingerPanGR.minimumNumberOfTouches = 1
        oneFingerPanGR.maximumNumberOfTouches = 1
        oneFingerPanGR.cancelsTouchesInView = false
        oneFingerPanGR.delegate = self

        twoFingerPanGR = UIPanGestureRecognizer(target: self, action: #selector(onTwoFingerPan(_:)))
        twoFingerPanGR.minimumNumberOfTouches = 2
        twoFingerPanGR.maximumNumberOfTouches = 2
        twoFingerPanGR.cancelsTouchesInView = false
        twoFingerPanGR.delegate = self

        pinchGR = UIPinchGestureRecognizer(target: self, action: #selector(onPinch(_:)))
        pinchGR.cancelsTouchesInView = false
        pinchGR.delegate = self

        longPressGR = UILongPressGestureRecognizer(target: self, action: #selector(onLongPress(_:)))
        longPressGR.minimumPressDuration = 0.45
        longPressGR.allowableMovement = 14
        longPressGR.cancelsTouchesInView = false
        longPressGR.delegate = self

        addGestureRecognizer(singleTapGR)
        addGestureRecognizer(twoFingerTapGR)
        addGestureRecognizer(oneFingerPanGR)
        addGestureRecognizer(twoFingerPanGR)
        addGestureRecognizer(pinchGR)
        addGestureRecognizer(longPressGR)
    }

    private func updateGestureAvailability() {
        let isTrackpad = (touchMode == .trackpad)
        let panZoomOnly = (!isTrackpad && viewportPanZoomMode)

        singleTapGR.isEnabled = isTrackpad
        twoFingerTapGR.isEnabled = isTrackpad
        oneFingerPanGR.isEnabled = isTrackpad || panZoomOnly
        twoFingerPanGR.isEnabled = isTrackpad || panZoomOnly
        pinchGR.isEnabled = isTrackpad || panZoomOnly
        longPressGR.isEnabled = (!isTrackpad && !panZoomOnly)
    }

    func gestureRecognizer(
        _ gestureRecognizer: UIGestureRecognizer,
        shouldRecognizeSimultaneouslyWith otherGestureRecognizer: UIGestureRecognizer
    ) -> Bool {
        if (gestureRecognizer === pinchGR && otherGestureRecognizer === twoFingerPanGR)
            || (gestureRecognizer === twoFingerPanGR && otherGestureRecognizer === pinchGR) {
            return viewportPanZoomMode
        }
        return false
    }

    // MARK: - Trackpad & Viewport Zoom/Pan Handlers

    @objc private func onSingleTap(_ gr: UITapGestureRecognizer) {
        guard gr.state == .ended else { return }
        lastTapTimestamp = ProcessInfo.processInfo.systemUptime
        lastTapLocation = gr.location(in: self)
        lightHaptic.impactOccurred()
        viewModel?.handleTrackpadSingleTap()
    }

    @objc private func onTwoFingerTap(_ gr: UITapGestureRecognizer) {
        guard gr.state == .ended else { return }
        mediumHaptic.impactOccurred()
        viewModel?.handleTrackpadTwoFingerTap()
    }

    @objc private func onOneFingerPan(_ gr: UIPanGestureRecognizer) {
        guard let vm = viewModel else { return }
        let location = gr.location(in: self)
        let now = ProcessInfo.processInfo.systemUptime

        if touchMode == .directTouch && viewportPanZoomMode {
            switch gr.state {
            case .began:
                lastPanPoint = location
            case .changed:
                let delta = CGPoint(x: location.x - lastPanPoint.x, y: location.y - lastPanPoint.y)
                lastPanPoint = location
                vm.handleViewportPan(delta: delta)
            default:
                break
            }
            return
        }

        switch gr.state {
        case .began:
            lastPanPoint = location
            lastPanTimestamp = now
            // Double-tap-and-hold initiates LMB drag-lock cleanly.
            let sinceTap = now - lastTapTimestamp
            let distFromTap = hypot(location.x - lastTapLocation.x, location.y - lastTapLocation.y)
            if sinceTap < 0.32 && distFromTap < 36 {
                doubleTapDragging = true
                mediumHaptic.impactOccurred()
                vm.setVirtualMouseButton(.left, pressed: true)
            } else {
                doubleTapDragging = false
            }
        case .changed:
            let delta = CGPoint(x: location.x - lastPanPoint.x, y: location.y - lastPanPoint.y)
            let dt = max(0.004, now - lastPanTimestamp)
            lastPanPoint = location
            lastPanTimestamp = now
            vm.handleTrackpadPan(deltaPoints: delta, dt: dt)
        case .ended, .cancelled, .failed:
            if doubleTapDragging {
                doubleTapDragging = false
                vm.setVirtualMouseButton(.left, pressed: false)
            }
        default:
            break
        }
    }

    @objc private func onTwoFingerPan(_ gr: UIPanGestureRecognizer) {
        guard let vm = viewModel else { return }
        let location = gr.location(in: self)
        switch gr.state {
        case .began:
            lastTwoFingerPoint = location
        case .changed:
            let delta = CGPoint(x: location.x - lastTwoFingerPoint.x, y: location.y - lastTwoFingerPoint.y)
            lastTwoFingerPoint = location
            if viewportPanZoomMode {
                vm.handleViewportPan(delta: delta)
            } else {
                vm.handleTrackpadScroll(deltaPoints: delta)
            }
        default:
            break
        }
    }

    @objc private func onPinch(_ gr: UIPinchGestureRecognizer) {
        guard let vm = viewModel else { return }
        if gr.state == .changed {
            let centroid = gr.location(in: self)
            vm.handlePinchZoom(scaleFactor: gr.scale, centroid: centroid)
            gr.scale = 1.0
        }
    }

    @objc private func onLongPress(_ gr: UILongPressGestureRecognizer) {
        guard gr.state == .began else { return }
        mediumHaptic.impactOccurred()
        viewModel?.handleDirectTouchLongPress(at: gr.location(in: self))
    }

    // MARK: - Raw Multi-Touch Routing (Direct Touch `0x3F` up to 10 contacts; M27 Pencil seam)

    override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent?) {
        super.touchesBegan(touches, with: event)
        forwardDirectTouches(touches, phase: .down)
    }

    override func touchesMoved(_ touches: Set<UITouch>, with event: UIEvent?) {
        super.touchesMoved(touches, with: event)
        forwardDirectTouches(touches, phase: .move)
    }

    override func touchesEnded(_ touches: Set<UITouch>, with event: UIEvent?) {
        super.touchesEnded(touches, with: event)
        forwardDirectTouches(touches, phase: .up)
    }

    override func touchesCancelled(_ touches: Set<UITouch>, with event: UIEvent?) {
        super.touchesCancelled(touches, with: event)
        forwardDirectTouches(touches, phase: .cancel)
    }

    private func forwardDirectTouches(_ touches: Set<UITouch>, phase: TouchContactPhase) {
        guard touchMode == .directTouch, !viewportPanZoomMode, let vm = viewModel else { return }
        var samples: [RawTouchSample] = []
        samples.reserveCapacity(min(touches.count, TouchContactModel.maxContactsPerEvent))

        for touch in touches {
            // M27 seam: Apple Pencil (`touch.type == .pencil`) routes cleanly to `0x37 PenEvent`.
            let loc = touch.location(in: self)
            let desktopPt = vm.mapViewPointToDesktop(loc)
            let normPressure: Double
            if touch.maximumPossibleForce > 0 {
                normPressure = Double(touch.force / touch.maximumPossibleForce)
            } else {
                normPressure = (phase == .up || phase == .cancel) ? 0.0 : 0.5
            }
            let radius = UInt16(clamping: Int(max(4.0, min(64.0, touch.majorRadius)).rounded()))
            let touchKey = ObjectIdentifier(touch).hashValue
            samples.append(
                RawTouchSample(
                    touchKey: touchKey,
                    phase: phase,
                    desktopX: desktopPt.x,
                    desktopY: desktopPt.y,
                    contactRadiusPx: radius,
                    normalizedPressure: normPressure
                )
            )
        }
        if !samples.isEmpty {
            vm.handleDirectTouches(samples)
        }
    }
}
