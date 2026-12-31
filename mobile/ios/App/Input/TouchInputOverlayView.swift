import MetalKit
import SwiftUI
import UIKit
import VersyxDeskLogic

/// Hosts the zero-copy `MTKView` layered seamlessly beneath `TouchInputOverlayView` so raw
/// multi-touch (`UITouch` up to 10 fingers), Apple Pencil (`0x37 PenEvent`), hardware keyboard
/// (`UIPress` / `UIKeyboardHIDUsage`), hardware mouse hover (`UIPointerInteraction`), trackpad
/// gestures, double-tap drag-lock, two-finger scroll, and pinch-to-zoom/pan work natively across
/// portrait & landscape rotations — plus `prefersPointerLocked` for iPadOS 17+ relative gaming.
struct RemoteViewportCanvasView: UIViewControllerRepresentable {
    @ObservedObject var viewModel: SessionViewModel

    func makeUIViewController(context: Context) -> ViewportHostViewController {
        ViewportHostViewController(viewModel: viewModel)
    }

    func updateUIViewController(_ uiViewController: ViewportHostViewController, context: Context) {
        uiViewController.syncState(
            touchMode: viewModel.touchMode,
            viewportPanZoomMode: viewModel.viewportPanZoomMode,
            pointerLocked: viewModel.isPointerLocked,
            captureHardwareKeys: !viewModel.isKeyboardBarVisible
                && !viewModel.isShellDrawerPresented
                && !viewModel.isAnyModalSheetOpen
        )
    }

    static func dismantleUIViewController(_ uiViewController: ViewportHostViewController, coordinator: ()) {
        uiViewController.tearDown()
    }
}

final class ViewportHostViewController: UIViewController {
    private let hostView: ViewportHostUIView
    private var desiredPointerLocked: Bool = false

    init(viewModel: SessionViewModel) {
        self.hostView = ViewportHostUIView(viewModel: viewModel)
        super.init(nibName: nil, bundle: nil)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    override func loadView() {
        self.view = hostView
    }

    override var prefersPointerLocked: Bool {
        desiredPointerLocked
    }

    func syncState(
        touchMode: TouchInputMode,
        viewportPanZoomMode: Bool,
        pointerLocked: Bool,
        captureHardwareKeys: Bool
    ) {
        hostView.syncMode(
            touchMode: touchMode,
            viewportPanZoomMode: viewportPanZoomMode,
            captureHardwareKeys: captureHardwareKeys
        )
        if desiredPointerLocked != pointerLocked {
            desiredPointerLocked = pointerLocked
            setNeedsUpdateOfPrefersPointerLocked()
        }
    }

    func tearDown() {
        if desiredPointerLocked {
            desiredPointerLocked = false
            setNeedsUpdateOfPrefersPointerLocked()
        }
        hostView.tearDown()
    }
}

final class ViewportHostUIView: UIView {
    private let mtkView = MTKView()
    private let inputOverlay: TouchInputOverlayView
    private weak var viewModel: SessionViewModel?
    private var lastReportedSize: CGSize = .zero
    private var lastReportedScale: CGFloat = 0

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

    override func didMoveToWindow() {
        super.didMoveToWindow()
        guard window != nil else { return }
        viewModel?.renderer?.refreshDisplayLinkRate(for: mtkView)
        reportViewportGeometryIfNeeded()
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        reportViewportGeometryIfNeeded()
    }

    private func reportViewportGeometryIfNeeded() {
        guard bounds.width > 1, bounds.height > 1 else { return }
        let scale = max(1.0, window?.screen.scale ?? traitCollection.displayScale)
        if bounds.size != lastReportedSize || scale != lastReportedScale {
            lastReportedSize = bounds.size
            lastReportedScale = scale
            viewModel?.updateViewportSize(bounds.size, displayScale: scale)
        }
    }

    func syncMode(touchMode: TouchInputMode, viewportPanZoomMode: Bool, captureHardwareKeys: Bool) {
        inputOverlay.touchMode = touchMode
        inputOverlay.viewportPanZoomMode = viewportPanZoomMode
        inputOverlay.captureHardwareKeys = captureHardwareKeys
        if captureHardwareKeys, window != nil, !inputOverlay.isFirstResponder {
            inputOverlay.becomeFirstResponder()
        }
    }

    func tearDown() {
        inputOverlay.resignFirstResponder()
        viewModel?.renderer?.detach()
    }
}

/// Transparent multi-touch overlay handling Trackpad gestures, Direct Touch (`0x3F` up to 10
/// simultaneous `UITouch` contacts), Apple Pencil (`0x37 PenEvent` with pressure/tilt/roll/hover/
/// barrel eraser), physical keyboard (`UIPress` / `UIKeyboardHIDUsage`), and hardware pointer hover.
final class TouchInputOverlayView: UIView, UIGestureRecognizerDelegate, UIPencilInteractionDelegate, UIPointerInteractionDelegate {
    private weak var viewModel: SessionViewModel?
    var touchMode: TouchInputMode = .trackpad {
        didSet {
            guard touchMode != oldValue else { return }
            updateGestureAvailability()
        }
    }
    var viewportPanZoomMode: Bool = false {
        didSet {
            guard viewportPanZoomMode != oldValue else { return }
            updateGestureAvailability()
        }
    }
    var captureHardwareKeys: Bool = true

    private let lightHaptic = UIImpactFeedbackGenerator(style: .light)
    private let mediumHaptic = UIImpactFeedbackGenerator(style: .medium)

    private var twoFingerTapGR: UITapGestureRecognizer!
    private var oneFingerPanGR: UIPanGestureRecognizer!
    private var twoFingerPanGR: UIPanGestureRecognizer!
    private var pinchGR: UIPinchGestureRecognizer!
    private var longPressGR: UILongPressGestureRecognizer!
    private var pencilHoverGR: UIHoverGestureRecognizer!
    private var pointerHoverGR: UIHoverGestureRecognizer!

    private var lastPanPoint: CGPoint = .zero
    private var lastTapTimestamp: TimeInterval = 0
    private var lastTapLocation: CGPoint = .zero
    private var doubleTapDragging: Bool = false
    private var lastTwoFingerPoint: CGPoint = .zero
    private var pencilEraserToggled: Bool = false

    // Low-latency direct 1-finger Trackpad tracking (bypasses UIPanGestureRecognizer's ~10 pt
    // drag deadzone and UITapGestureRecognizer's tap recognition delay while keeping 2-finger
    // tap, 2-finger scroll, and pinch gestures intact). Tracks ONLY `.direct` touches owned by
    // this overlay view so concurrent sibling SwiftUI overlays (e.g. Floating Virtual Mouse LMB
    // hold) never interfere with or wedge Trackpad movement.
    private var ownedDirectTouchIds: Set<ObjectIdentifier> = []
    private weak var activeTrackpadTouch: UITouch?
    private var trackpadStartLocation: CGPoint = .zero
    private var trackpadLastLocation: CGPoint = .zero
    private var trackpadStartTimestamp: TimeInterval = 0
    private var trackpadLastTimestamp: TimeInterval = 0
    private var trackpadMoved: Bool = false
    private var trackpadPendingDoubleTapDrag: Bool = false
    private var trackpadSuppressedByMultiTouch: Bool = false

    init(viewModel: SessionViewModel) {
        self.viewModel = viewModel
        super.init(frame: .zero)
        isMultipleTouchEnabled = true
        backgroundColor = .clear
        installRecognizers()
        installPeripheralInteractions()
        updateGestureAvailability()
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    override var canBecomeFirstResponder: Bool {
        captureHardwareKeys
    }

    private func installRecognizers() {
        twoFingerTapGR = UITapGestureRecognizer(target: self, action: #selector(onTwoFingerTap(_:)))
        twoFingerTapGR.numberOfTapsRequired = 1
        twoFingerTapGR.numberOfTouchesRequired = 2
        twoFingerTapGR.allowedTouchTypes = [NSNumber(value: UITouch.TouchType.direct.rawValue)]
        twoFingerTapGR.cancelsTouchesInView = false
        twoFingerTapGR.delegate = self

        oneFingerPanGR = UIPanGestureRecognizer(target: self, action: #selector(onOneFingerPan(_:)))
        oneFingerPanGR.minimumNumberOfTouches = 1
        oneFingerPanGR.maximumNumberOfTouches = 1
        oneFingerPanGR.allowedTouchTypes = [NSNumber(value: UITouch.TouchType.direct.rawValue)]
        oneFingerPanGR.cancelsTouchesInView = false
        oneFingerPanGR.delegate = self

        twoFingerPanGR = UIPanGestureRecognizer(target: self, action: #selector(onTwoFingerPan(_:)))
        twoFingerPanGR.minimumNumberOfTouches = 2
        twoFingerPanGR.maximumNumberOfTouches = 2
        twoFingerPanGR.allowedTouchTypes = [NSNumber(value: UITouch.TouchType.direct.rawValue)]
        twoFingerPanGR.cancelsTouchesInView = false
        twoFingerPanGR.delegate = self

        pinchGR = UIPinchGestureRecognizer(target: self, action: #selector(onPinch(_:)))
        pinchGR.cancelsTouchesInView = false
        pinchGR.delegate = self

        longPressGR = UILongPressGestureRecognizer(target: self, action: #selector(onLongPress(_:)))
        longPressGR.minimumPressDuration = 0.45
        longPressGR.allowableMovement = 14
        longPressGR.allowedTouchTypes = [NSNumber(value: UITouch.TouchType.direct.rawValue)]
        longPressGR.cancelsTouchesInView = false
        longPressGR.delegate = self

        pencilHoverGR = UIHoverGestureRecognizer(target: self, action: #selector(onPencilHover(_:)))
        pencilHoverGR.allowedTouchTypes = [NSNumber(value: UITouch.TouchType.pencil.rawValue)]
        pencilHoverGR.cancelsTouchesInView = false

        pointerHoverGR = UIHoverGestureRecognizer(target: self, action: #selector(onPointerHover(_:)))
        pointerHoverGR.allowedTouchTypes = [NSNumber(value: UITouch.TouchType.indirectPointer.rawValue)]
        pointerHoverGR.cancelsTouchesInView = false

        addGestureRecognizer(twoFingerTapGR)
        addGestureRecognizer(oneFingerPanGR)
        addGestureRecognizer(twoFingerPanGR)
        addGestureRecognizer(pinchGR)
        addGestureRecognizer(longPressGR)
        addGestureRecognizer(pencilHoverGR)
        addGestureRecognizer(pointerHoverGR)
    }

    private func installPeripheralInteractions() {
        let pencilInteraction = UIPencilInteraction()
        pencilInteraction.delegate = self
        addInteraction(pencilInteraction)

        let pointerInteraction = UIPointerInteraction(delegate: self)
        addInteraction(pointerInteraction)
    }

    private func updateGestureAvailability() {
        let isTrackpad = (touchMode == .trackpad)
        let panZoomOnly = (!isTrackpad && viewportPanZoomMode)

        // 1-finger Trackpad move/tap/drag-lock is handled directly in `touchesBegan/Moved/Ended`
        // for zero drag-threshold hysteresis; `oneFingerPanGR` remains active when Pan/Zoom mode
        // is enabled.
        twoFingerTapGR.isEnabled = isTrackpad && !viewportPanZoomMode
        oneFingerPanGR.isEnabled = viewportPanZoomMode
        twoFingerPanGR.isEnabled = isTrackpad || panZoomOnly
        pinchGR.isEnabled = isTrackpad || panZoomOnly
        longPressGR.isEnabled = (!isTrackpad && !panZoomOnly)
        if !isTrackpad || viewportPanZoomMode {
            ownedDirectTouchIds.removeAll()
            resetTrackpadTouchState(releaseDrag: true)
            trackpadSuppressedByMultiTouch = false
        }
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

    // MARK: - UIPencilInteractionDelegate & UIPointerInteractionDelegate

    func pencilInteractionDidTap(_ interaction: UIPencilInteraction) {
        pencilEraserToggled.toggle()
        lightHaptic.impactOccurred()
        viewModel?.setPencilEraserActive(pencilEraserToggled)
    }

    func pointerInteraction(_ interaction: UIPointerInteraction, styleFor region: UIPointerRegion) -> UIPointerStyle? {
        if viewModel?.isPointerLocked == true {
            return UIPointerStyle.hidden()
        }
        return nil
    }

    // MARK: - Physical Keyboard (`UIPress` / `UIKeyboardHIDUsage`)

    override func pressesBegan(_ presses: Set<UIPress>, with event: UIPressesEvent?) {
        guard captureHardwareKeys, let vm = viewModel else {
            super.pressesBegan(presses, with: event)
            return
        }
        var handledAny = false
        for press in presses {
            if let key = press.key {
                if vm.handleHardwareKey(hidUsage: Int(key.keyCode.rawValue), pressed: true) {
                    handledAny = true
                }
            }
        }
        if !handledAny {
            super.pressesBegan(presses, with: event)
        }
    }

    override func pressesEnded(_ presses: Set<UIPress>, with event: UIPressesEvent?) {
        guard captureHardwareKeys, let vm = viewModel else {
            super.pressesEnded(presses, with: event)
            return
        }
        var handledAny = false
        for press in presses {
            if let key = press.key {
                if vm.handleHardwareKey(hidUsage: Int(key.keyCode.rawValue), pressed: false) {
                    handledAny = true
                }
            }
        }
        if !handledAny {
            super.pressesEnded(presses, with: event)
        }
    }

    override func pressesCancelled(_ presses: Set<UIPress>, with event: UIPressesEvent?) {
        guard captureHardwareKeys, let vm = viewModel else {
            super.pressesCancelled(presses, with: event)
            return
        }
        for press in presses {
            if let key = press.key {
                _ = vm.handleHardwareKey(hidUsage: Int(key.keyCode.rawValue), pressed: false)
            }
        }
        super.pressesCancelled(presses, with: event)
    }

    // MARK: - Apple Pencil Hover & Hardware Pointer Hover (Isolated by TouchType)

    @objc private func onPencilHover(_ gr: UIHoverGestureRecognizer) {
        guard let vm = viewModel else { return }
        let phase: PenPhaseModel?
        switch gr.state {
        case .began: phase = .hoverEnter
        case .changed: phase = .hoverMove
        case .ended: phase = .hoverLeave
        case .cancelled: phase = .cancel
        default: phase = nil
        }
        guard let phase else { return }
        let loc = gr.location(in: self)
        let desktopPt = vm.mapViewPointToDesktop(loc)
        let roll: Double
        if #available(iOS 17.5, *) {
            roll = Double(gr.rollAngle)
        } else {
            roll = 0
        }
        let ev = ApplePencilMapper.makePenEvent(
            monitorIndex: vm.activeMonitorIndex,
            desktopX: desktopPt.x,
            desktopY: desktopPt.y,
            phase: phase,
            force: 0,
            maximumPossibleForce: 1,
            altitudeAngleRadians: Double(gr.altitudeAngle),
            azimuthAngleRadians: Double(gr.azimuthAngle(in: self)),
            rollAngleRadians: roll,
            barrelPressed: false,
            eraserActive: pencilEraserToggled
        )
        vm.handlePenEvent(ev)
    }

    @objc private func onPointerHover(_ gr: UIHoverGestureRecognizer) {
        guard let vm = viewModel, !vm.isPointerLocked else { return }
        guard gr.state == .began || gr.state == .changed else { return }
        let loc = gr.location(in: self)
        let desktopPt = vm.mapViewPointToDesktop(loc)
        vm.handlePointerHoverMove(desktopX: desktopPt.x, desktopY: desktopPt.y)
    }

    // MARK: - Trackpad & Viewport Zoom/Pan Handlers

    @objc private func onTwoFingerTap(_ gr: UITapGestureRecognizer) {
        guard gr.state == .ended else { return }
        mediumHaptic.impactOccurred()
        viewModel?.handleTrackpadTwoFingerTap()
    }

    @objc private func onOneFingerPan(_ gr: UIPanGestureRecognizer) {
        guard let vm = viewModel, viewportPanZoomMode else { return }
        let location = gr.location(in: self)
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

    // MARK: - Raw Multi-Touch Routing (Low-Latency Trackpad, Apple Pencil `0x37` & Direct Touch `0x3F`)

    private func resetTrackpadTouchState(releaseDrag: Bool) {
        activeTrackpadTouch = nil
        trackpadMoved = false
        trackpadPendingDoubleTapDrag = false
        if releaseDrag && doubleTapDragging {
            doubleTapDragging = false
            viewModel?.setVirtualMouseButton(.left, pressed: false)
        }
    }

    override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent?) {
        super.touchesBegan(touches, with: event)
        if touchMode == .trackpad && !viewportPanZoomMode {
            handleTrackpadTouchesBegan(touches, event: event)
        }
        routeTouches(touches, touchPhase: .down, penPhase: .down)
    }

    override func touchesMoved(_ touches: Set<UITouch>, with event: UIEvent?) {
        super.touchesMoved(touches, with: event)
        if touchMode == .trackpad && !viewportPanZoomMode {
            handleTrackpadTouchesMoved(touches, event: event)
        }
        routeTouches(touches, touchPhase: .move, penPhase: .move)
    }

    override func touchesEnded(_ touches: Set<UITouch>, with event: UIEvent?) {
        super.touchesEnded(touches, with: event)
        if touchMode == .trackpad && !viewportPanZoomMode {
            handleTrackpadTouchesEndedOrCancelled(touches, event: event, cancelled: false)
        }
        routeTouches(touches, touchPhase: .up, penPhase: .up)
    }

    override func touchesCancelled(_ touches: Set<UITouch>, with event: UIEvent?) {
        super.touchesCancelled(touches, with: event)
        if touchMode == .trackpad && !viewportPanZoomMode {
            handleTrackpadTouchesEndedOrCancelled(touches, event: event, cancelled: true)
        }
        routeTouches(touches, touchPhase: .cancel, penPhase: .cancel)
    }

    private func handleTrackpadTouchesBegan(_ touches: Set<UITouch>, event: UIEvent?) {
        let directTouches = touches.filter { $0.type == .direct }
        guard !directTouches.isEmpty else { return }
        for t in directTouches {
            ownedDirectTouchIds.insert(ObjectIdentifier(t))
        }

        if ownedDirectTouchIds.count >= 2 {
            trackpadSuppressedByMultiTouch = true
            resetTrackpadTouchState(releaseDrag: true)
            return
        }
        guard !trackpadSuppressedByMultiTouch, activeTrackpadTouch == nil, let first = directTouches.first else {
            return
        }
        let loc = first.location(in: self)
        let now = first.timestamp > 0 ? first.timestamp : ProcessInfo.processInfo.systemUptime
        activeTrackpadTouch = first
        trackpadStartLocation = loc
        trackpadLastLocation = loc
        trackpadStartTimestamp = now
        trackpadLastTimestamp = now
        trackpadMoved = false
        let sinceTap = now - lastTapTimestamp
        let distFromTap = hypot(loc.x - lastTapLocation.x, loc.y - lastTapLocation.y)
        trackpadPendingDoubleTapDrag = (sinceTap < 0.30 && distFromTap < 36)
    }

    private func handleTrackpadTouchesMoved(_ touches: Set<UITouch>, event: UIEvent?) {
        guard let vm = viewModel else { return }
        if ownedDirectTouchIds.count >= 2 {
            trackpadSuppressedByMultiTouch = true
            resetTrackpadTouchState(releaseDrag: true)
            return
        }
        guard !trackpadSuppressedByMultiTouch,
              let tracked = activeTrackpadTouch,
              touches.contains(tracked) else {
            return
        }
        let loc = tracked.location(in: self)
        let now = tracked.timestamp > 0 ? tracked.timestamp : ProcessInfo.processInfo.systemUptime

        if !trackpadMoved {
            let moveThreshold: CGFloat = trackpadPendingDoubleTapDrag ? 3.0 : 5.5
            let totalDist = hypot(loc.x - trackpadStartLocation.x, loc.y - trackpadStartLocation.y)
            guard totalDist >= moveThreshold else {
                // Suppress sub-threshold thumb-pad jitter so taps stay pinned on small UI buttons.
                return
            }
            trackpadMoved = true
            if trackpadPendingDoubleTapDrag && !doubleTapDragging {
                doubleTapDragging = true
                mediumHaptic.impactOccurred()
                vm.setVirtualMouseButton(.left, pressed: true)
            }
            let delta = CGPoint(x: loc.x - trackpadStartLocation.x, y: loc.y - trackpadStartLocation.y)
            let dt = max(0.004, now - trackpadStartTimestamp)
            trackpadLastLocation = loc
            trackpadLastTimestamp = now
            vm.handleTrackpadPan(deltaPoints: delta, dt: dt)
            return
        }

        let delta = CGPoint(x: loc.x - trackpadLastLocation.x, y: loc.y - trackpadLastLocation.y)
        let dt = max(0.004, now - trackpadLastTimestamp)
        trackpadLastLocation = loc
        trackpadLastTimestamp = now
        vm.handleTrackpadPan(deltaPoints: delta, dt: dt)
    }

    private func handleTrackpadTouchesEndedOrCancelled(_ touches: Set<UITouch>, event: UIEvent?, cancelled: Bool) {
        let directTouches = touches.filter { $0.type == .direct }
        guard !directTouches.isEmpty else { return }
        for t in directTouches {
            ownedDirectTouchIds.remove(ObjectIdentifier(t))
        }

        if let tracked = activeTrackpadTouch, directTouches.contains(tracked) {
            let now = tracked.timestamp > 0 ? tracked.timestamp : ProcessInfo.processInfo.systemUptime
            let loc = tracked.location(in: self)
            let duration = now - trackpadStartTimestamp
            let shouldTap = !cancelled
                && !trackpadSuppressedByMultiTouch
                && !doubleTapDragging
                && !trackpadMoved
                && duration < 0.28

            resetTrackpadTouchState(releaseDrag: true)

            if shouldTap {
                lastTapTimestamp = now
                lastTapLocation = loc
                lightHaptic.impactOccurred()
                viewModel?.handleTrackpadSingleTap()
            }
        }

        if ownedDirectTouchIds.isEmpty {
            trackpadSuppressedByMultiTouch = false
        }
    }

    private func routeTouches(_ touches: Set<UITouch>, touchPhase: TouchContactPhase, penPhase: PenPhaseModel) {
        guard let vm = viewModel else { return }
        var fingerSamples: [RawTouchSample] = []

        for touch in touches {
            let loc = touch.location(in: self)
            let desktopPt = vm.mapViewPointToDesktop(loc)

            if touch.type == .pencil {
                let roll: Double
                if #available(iOS 17.5, *) {
                    roll = Double(touch.rollAngle)
                } else {
                    roll = 0
                }
                let ev = ApplePencilMapper.makePenEvent(
                    monitorIndex: vm.activeMonitorIndex,
                    desktopX: desktopPt.x,
                    desktopY: desktopPt.y,
                    phase: penPhase,
                    force: Double(touch.force),
                    maximumPossibleForce: Double(touch.maximumPossibleForce),
                    altitudeAngleRadians: Double(touch.altitudeAngle),
                    azimuthAngleRadians: Double(touch.azimuthAngle(in: self)),
                    rollAngleRadians: roll,
                    barrelPressed: false,
                    eraserActive: pencilEraserToggled
                )
                vm.handlePenEvent(ev)
                continue
            }

            guard touchMode == .directTouch, !viewportPanZoomMode else { continue }
            let normPressure: Double
            if touch.maximumPossibleForce > 0 {
                normPressure = Double(touch.force / touch.maximumPossibleForce)
            } else {
                normPressure = (touchPhase == .up || touchPhase == .cancel) ? 0.0 : 0.5
            }
            let radius = UInt16(clamping: Int(max(4.0, min(64.0, touch.majorRadius)).rounded()))
            let touchKey = ObjectIdentifier(touch).hashValue
            fingerSamples.append(
                RawTouchSample(
                    touchKey: touchKey,
                    phase: touchPhase,
                    desktopX: desktopPt.x,
                    desktopY: desktopPt.y,
                    contactRadiusPx: radius,
                    normalizedPressure: normPressure
                )
            )
        }

        if !fingerSamples.isEmpty {
            vm.handleDirectTouches(fingerSamples)
        }
    }
}
