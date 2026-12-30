import Foundation

/// Pure-Swift viewport state reducer managing `Fit`/`Fill`/`1:1` scaling, pinch-to-zoom/pan,
/// rotation re-clamping, and automatic cursor-safe viewport panning above the mobile keyboard.
/// Delegates exact math to `versyxdesk-mobile-core` via `VersyxCoreBridgeProtocol` when attached,
/// with an identical built-in pure-Swift implementation for offline SPM unit tests.
public struct ViewportStateReducer: Equatable, Sendable {
    public var viewportW: Float
    public var viewportH: Float
    public var desktopW: UInt32
    public var desktopH: UInt32
    public var scaleMode: ViewportScaleModeModel
    public var zoom: Float
    public var panX: Float
    public var panY: Float
    public var bottomInsetH: Float
    private var preKeyboardPanY: Float?

    public init(
        viewportW: Float = 390,
        viewportH: Float = 844,
        desktopW: UInt32 = 1920,
        desktopH: UInt32 = 1080,
        scaleMode: ViewportScaleModeModel = .fit,
        zoom: Float = 1.0,
        panX: Float = 0,
        panY: Float = 0,
        bottomInsetH: Float = 0
    ) {
        self.viewportW = viewportW
        self.viewportH = viewportH
        self.desktopW = max(1, desktopW)
        self.desktopH = max(1, desktopH)
        self.scaleMode = scaleMode
        self.zoom = zoom
        self.panX = panX
        self.panY = panY
        self.bottomInsetH = max(0, bottomInsetH)
    }

    public func layout(using bridge: VersyxCoreBridgeProtocol? = nil) -> ViewportLayoutModel {
        if let bridge {
            return bridge.computeViewportLayout(
                viewportW: viewportW,
                viewportH: viewportH,
                desktopW: desktopW,
                desktopH: desktopH,
                scaleMode: scaleMode,
                zoom: zoom,
                panX: panX,
                panY: panY,
                bottomInsetH: bottomInsetH
            )
        }
        return Self.fallbackComputeLayout(
            viewportW: viewportW,
            viewportH: viewportH,
            desktopW: desktopW,
            desktopH: desktopH,
            scaleMode: scaleMode,
            zoom: zoom,
            panX: panX,
            panY: panY,
            bottomInsetH: bottomInsetH
        )
    }

    public func desktopPoint(
        viewX: Float,
        viewY: Float,
        using bridge: VersyxCoreBridgeProtocol? = nil
    ) -> DesktopPointModel {
        let current = layout(using: bridge)
        if let bridge {
            return bridge.viewportPointToDesktop(viewX: viewX, viewY: viewY, layout: current)
        }
        return Self.fallbackViewportPointToDesktop(viewX: viewX, viewY: viewY, layout: current)
    }

    public mutating func setScaleMode(_ mode: ViewportScaleModeModel, using bridge: VersyxCoreBridgeProtocol? = nil) {
        scaleMode = mode
        zoom = 1.0
        panX = 0
        panY = 0
        preKeyboardPanY = nil
        clampCurrentTransform(using: bridge)
    }

    public mutating func resetZoomAndPan(using bridge: VersyxCoreBridgeProtocol? = nil) {
        zoom = 1.0
        panX = 0
        panY = 0
        preKeyboardPanY = nil
        clampCurrentTransform(using: bridge)
    }

    public mutating func updateViewportSize(width: Float, height: Float, using bridge: VersyxCoreBridgeProtocol? = nil) {
        guard width.isFinite, height.isFinite, width > 0, height > 0 else { return }
        viewportW = width
        viewportH = height
        clampCurrentTransform(using: bridge)
    }

    public mutating func updateDesktopSize(width: UInt32, height: UInt32, using bridge: VersyxCoreBridgeProtocol? = nil) {
        desktopW = max(1, width)
        desktopH = max(1, height)
        clampCurrentTransform(using: bridge)
    }

    public mutating func applyPanDelta(dx: Float, dy: Float, using bridge: VersyxCoreBridgeProtocol? = nil) {
        panX += dx
        panY += dy
        clampCurrentTransform(using: bridge)
    }

    public mutating func applyPinch(
        targetZoom: Float,
        focusX: Float,
        focusY: Float,
        using bridge: VersyxCoreBridgeProtocol? = nil
    ) {
        let next: ViewportTransformModel
        if let bridge {
            next = bridge.computePinchZoomPan(
                viewportW: viewportW,
                viewportH: viewportH,
                desktopW: desktopW,
                desktopH: desktopH,
                scaleMode: scaleMode,
                currentZoom: zoom,
                currentPanX: panX,
                currentPanY: panY,
                targetZoom: targetZoom,
                focusX: focusX,
                focusY: focusY,
                bottomInsetH: bottomInsetH
            )
        } else {
            next = Self.fallbackComputePinchZoomPan(
                viewportW: viewportW,
                viewportH: viewportH,
                desktopW: desktopW,
                desktopH: desktopH,
                scaleMode: scaleMode,
                currentZoom: zoom,
                currentPanX: panX,
                currentPanY: panY,
                targetZoom: targetZoom,
                focusX: focusX,
                focusY: focusY,
                bottomInsetH: bottomInsetH
            )
        }
        zoom = next.zoom
        panX = next.panX
        panY = next.panY
    }

    /// Pans the viewport upward just enough to keep `(cursorDesktopX, cursorDesktopY)` comfortably
    /// visible above `keyboardInsetH + toolbarH`, and restores the prior pan cleanly when dismissed.
    public mutating func updateKeyboardOcclusion(
        keyboardInsetH: Float,
        toolbarH: Float,
        cursorDesktopX: Int32,
        cursorDesktopY: Int32,
        using bridge: VersyxCoreBridgeProtocol? = nil
    ) {
        let totalInset = max(0, keyboardInsetH) + max(0, toolbarH)
        if totalInset <= 1 {
            bottomInsetH = 0
            if let savedPanY = preKeyboardPanY {
                panY = savedPanY
                preKeyboardPanY = nil
            }
            clampCurrentTransform(using: bridge)
            return
        }

        if preKeyboardPanY == nil {
            preKeyboardPanY = panY
        }
        bottomInsetH = totalInset
        let current = layout(using: bridge)
        let adjusted: ViewportTransformModel
        if let bridge {
            adjusted = bridge.computeKeyboardSafePan(
                viewportW: viewportW,
                viewportH: viewportH,
                keyboardInsetH: keyboardInsetH,
                toolbarH: toolbarH,
                cursorDesktopX: cursorDesktopX,
                cursorDesktopY: cursorDesktopY,
                layout: current
            )
        } else {
            adjusted = Self.fallbackComputeKeyboardSafePan(
                viewportW: viewportW,
                viewportH: viewportH,
                keyboardInsetH: keyboardInsetH,
                toolbarH: toolbarH,
                cursorDesktopX: cursorDesktopX,
                cursorDesktopY: cursorDesktopY,
                layout: current
            )
        }
        zoom = adjusted.zoom
        panX = adjusted.panX
        panY = adjusted.panY
    }

    /// Returns `true` when crisp nearest-neighbor Metal sampling should be preferred over linear.
    public func prefersNearestFiltering(using bridge: VersyxCoreBridgeProtocol? = nil) -> Bool {
        let current = layout(using: bridge)
        if scaleMode == .oneToOne && abs(current.effectiveScale - 1.0) < 0.01 {
            return true
        }
        if current.effectiveScale >= 2.0 {
            let nearestInt = round(current.effectiveScale)
            return abs(current.effectiveScale - nearestInt) < 0.04
        }
        return false
    }

    private mutating func clampCurrentTransform(using bridge: VersyxCoreBridgeProtocol?) {
        let l = layout(using: bridge)
        zoom = l.zoom
        panX = l.panX
        panY = l.panY
    }

    // MARK: - Pure-Swift Mirror of `versyxdesk-mobile-core::viewport` (for offline `swift test`)

    public static func fallbackComputeLayout(
        viewportW: Float,
        viewportH: Float,
        desktopW: UInt32,
        desktopH: UInt32,
        scaleMode: ViewportScaleModeModel,
        zoom: Float,
        panX: Float,
        panY: Float,
        bottomInsetH: Float
    ) -> ViewportLayoutModel {
        let vw = (viewportW.isFinite && viewportW > 0) ? viewportW : 1
        let vh = (viewportH.isFinite && viewportH > 0) ? viewportH : 1
        let dw = max(1, desktopW)
        let dh = max(1, desktopH)
        let dwf = Float(dw)
        let dhf = Float(dh)
        let inset = (bottomInsetH.isFinite && bottomInsetH > 0) ? min(bottomInsetH, vh) : 0

        let baseScale: Float
        switch scaleMode {
        case .fit:
            baseScale = min(vw / dwf, vh / dhf)
        case .fill:
            baseScale = max(vw / dwf, vh / dhf)
        case .oneToOne:
            baseScale = 1.0
        }

        let minZoom: Float = (scaleMode == .oneToOne) ? 0.25 : 1.0
        let safeZoom = zoom.isFinite ? min(max(zoom, minZoom), 8.0) : 1.0
        let effectiveScale = max(0.0001, baseScale * safeZoom)
        let renderedW = dwf * effectiveScale
        let renderedH = dhf * effectiveScale

        let centeredX = (vw - renderedW) * 0.5
        let centeredY = (vh - renderedH) * 0.5

        let maxPanX = max(0, (renderedW - vw) * 0.5)
        let clampedPanX = (panX.isFinite ? min(max(panX, -maxPanX), maxPanX) : 0)

        let maxPanYDown = max(0, (renderedH - vh) * 0.5)
        let minPanYUp = -max(0, (renderedH - (vh - inset)) * 0.5 + inset * 0.5)
        let clampedPanY = (panY.isFinite ? min(max(panY, minPanYUp), maxPanYDown) : 0)

        return ViewportLayoutModel(
            viewportW: vw,
            viewportH: vh,
            desktopW: dw,
            desktopH: dh,
            scaleMode: scaleMode,
            baseScale: baseScale,
            zoom: safeZoom,
            effectiveScale: effectiveScale,
            renderedW: renderedW,
            renderedH: renderedH,
            offsetX: centeredX + clampedPanX,
            offsetY: centeredY + clampedPanY,
            panX: clampedPanX,
            panY: clampedPanY,
            bottomInsetH: inset
        )
    }

    public static func fallbackViewportPointToDesktop(
        viewX: Float,
        viewY: Float,
        layout: ViewportLayoutModel
    ) -> DesktopPointModel {
        let sx = layout.effectiveScale > 0 ? layout.effectiveScale : 1.0
        let rawX = (viewX - layout.offsetX) / sx
        let rawY = (viewY - layout.offsetY) / sx
        let inBounds = rawX >= 0 && rawY >= 0 && rawX < Float(layout.desktopW) && rawY < Float(layout.desktopH)
        let cx = Int32(min(max(floor(rawX), 0), Float(max(1, layout.desktopW) - 1)))
        let cy = Int32(min(max(floor(rawY), 0), Float(max(1, layout.desktopH) - 1)))
        return DesktopPointModel(x: cx, y: cy, inBounds: inBounds)
    }

    public static func fallbackComputePinchZoomPan(
        viewportW: Float,
        viewportH: Float,
        desktopW: UInt32,
        desktopH: UInt32,
        scaleMode: ViewportScaleModeModel,
        currentZoom: Float,
        currentPanX: Float,
        currentPanY: Float,
        targetZoom: Float,
        focusX: Float,
        focusY: Float,
        bottomInsetH: Float
    ) -> ViewportTransformModel {
        let oldLayout = fallbackComputeLayout(
            viewportW: viewportW,
            viewportH: viewportH,
            desktopW: desktopW,
            desktopH: desktopH,
            scaleMode: scaleMode,
            zoom: currentZoom,
            panX: currentPanX,
            panY: currentPanY,
            bottomInsetH: bottomInsetH
        )
        let desktopAnchorX = (focusX - oldLayout.offsetX) / oldLayout.effectiveScale
        let desktopAnchorY = (focusY - oldLayout.offsetY) / oldLayout.effectiveScale

        let probeNew = fallbackComputeLayout(
            viewportW: viewportW,
            viewportH: viewportH,
            desktopW: desktopW,
            desktopH: desktopH,
            scaleMode: scaleMode,
            zoom: targetZoom,
            panX: 0,
            panY: 0,
            bottomInsetH: bottomInsetH
        )
        let desiredOffsetX = focusX - desktopAnchorX * probeNew.effectiveScale
        let desiredOffsetY = focusY - desktopAnchorY * probeNew.effectiveScale
        let desiredPanX = desiredOffsetX - (probeNew.viewportW - probeNew.renderedW) * 0.5
        let desiredPanY = desiredOffsetY - (probeNew.viewportH - probeNew.renderedH) * 0.5

        let finalLayout = fallbackComputeLayout(
            viewportW: viewportW,
            viewportH: viewportH,
            desktopW: desktopW,
            desktopH: desktopH,
            scaleMode: scaleMode,
            zoom: targetZoom,
            panX: desiredPanX,
            panY: desiredPanY,
            bottomInsetH: bottomInsetH
        )
        return ViewportTransformModel(zoom: finalLayout.zoom, panX: finalLayout.panX, panY: finalLayout.panY)
    }

    public static func fallbackComputeKeyboardSafePan(
        viewportW: Float,
        viewportH: Float,
        keyboardInsetH: Float,
        toolbarH: Float,
        cursorDesktopX: Int32,
        cursorDesktopY: Int32,
        layout: ViewportLayoutModel
    ) -> ViewportTransformModel {
        let clearance: Float = 24.0
        let totalInset = max(0, keyboardInsetH) + max(0, toolbarH)
        let safeBottomY = max(clearance, viewportH - totalInset - clearance)
        let cursorViewY = layout.offsetY + Float(cursorDesktopY) * layout.effectiveScale
        guard cursorViewY > safeBottomY else {
            return ViewportTransformModel(zoom: layout.zoom, panX: layout.panX, panY: layout.panY)
        }
        let deltaUp = cursorViewY - safeBottomY
        let updated = fallbackComputeLayout(
            viewportW: viewportW,
            viewportH: viewportH,
            desktopW: layout.desktopW,
            desktopH: layout.desktopH,
            scaleMode: layout.scaleMode,
            zoom: layout.zoom,
            panX: layout.panX,
            panY: layout.panY - deltaUp,
            bottomInsetH: totalInset
        )
        return ViewportTransformModel(zoom: updated.zoom, panX: updated.panX, panY: updated.panY)
    }
}
