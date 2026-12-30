import Foundation

/// Pure-Swift ConPTY terminal grid & mobile-display geometry calculators shared across
/// the Remote Shell Drawer, Dynamic Display Match, and unit tests.
public enum TerminalGridLayout {
    public static let minCols: UInt16 = 20
    public static let maxCols: UInt16 = 300
    public static let minRows: UInt16 = 5
    public static let maxRows: UInt16 = 120

    public struct GridDimensions: Equatable, Sendable {
        public var cols: UInt16
        public var rows: UInt16

        public init(cols: UInt16, rows: UInt16) {
            self.cols = cols
            self.rows = rows
        }
    }

    /// Computes dynamic ConPTY `(cols, rows)` from container point bounds and monospace cell metrics.
    public static func compute(
        availableWidth: Double,
        availableHeight: Double,
        cellWidth: Double,
        cellHeight: Double,
        horizontalPadding: Double = 16,
        verticalPadding: Double = 12
    ) -> GridDimensions {
        guard cellWidth > 0, cellHeight > 0 else {
            return GridDimensions(cols: 80, rows: 24)
        }
        let usableW = max(0, availableWidth - horizontalPadding)
        let usableH = max(0, availableHeight - verticalPadding)
        let rawCols = Int(floor(usableW / cellWidth))
        let rawRows = Int(floor(usableH / cellHeight))
        let cols = UInt16(max(Int(minCols), min(Int(maxCols), rawCols)))
        let rows = UInt16(max(Int(minRows), min(Int(maxRows), rawRows)))
        return GridDimensions(cols: cols, rows: rows)
    }
}

/// Computes a safe Windows desktop resolution & DPI scale matching the iOS device's pixel geometry.
public enum DisplayMatchCalculator {
    public static let minWidth: UInt32 = 800
    public static let maxWidth: UInt32 = 7680
    public static let minHeight: UInt32 = 600
    public static let maxHeight: UInt32 = 4320
    public static let minDpiPct: UInt32 = 100
    public static let maxDpiPct: UInt32 = 200

    public struct TargetDisplayRequest: Equatable, Sendable {
        public var width: UInt32
        public var height: UInt32
        public var dpiScalePct: UInt32

        public init(width: UInt32, height: UInt32, dpiScalePct: UInt32) {
            self.width = width
            self.height = height
            self.dpiScalePct = dpiScalePct
        }
    }

    /// Rounds dimensions to even integers (required by NV12 hardware video encoders) and clamps to
    /// Versyx Native v2 safe bounds (`800×600`..`7680×4320`, DPI `100%`..`200%`).
    public static func computeMatch(
        viewportPointsWidth: Double,
        viewportPointsHeight: Double,
        screenScale: Double,
        maxLongEdge: UInt32 = 2560
    ) -> TargetDisplayRequest {
        let scale = max(1.0, min(4.0, screenScale.isFinite ? screenScale : 2.0))
        let safeW = max(320.0, viewportPointsWidth.isFinite ? viewportPointsWidth : 844.0)
        let safeH = max(320.0, viewportPointsHeight.isFinite ? viewportPointsHeight : 390.0)

        var pxW = safeW * scale
        var pxH = safeH * scale

        let longEdge = max(pxW, pxH)
        if longEdge > Double(maxLongEdge) {
            let ratio = Double(maxLongEdge) / longEdge
            pxW *= ratio
            pxH *= ratio
        }

        // Preserve aspect ratio if clamping up to minimum supported Windows resolution.
        if pxW < Double(minWidth) || pxH < Double(minHeight) {
            let upRatio = max(Double(minWidth) / max(1.0, pxW), Double(minHeight) / max(1.0, pxH))
            pxW *= upRatio
            pxH *= upRatio
        }

        let clampedW = UInt32(max(Double(minWidth), min(Double(maxWidth), pxW)))
        let clampedH = UInt32(max(Double(minHeight), min(Double(maxHeight), pxH)))
        // Ensure even pixels for YUV420/NV12 encoding.
        let evenW = clampedW & ~1
        let evenH = clampedH & ~1

        // Map screen scale to a clean Windows DPI step (100 / 125 / 150 / 175 / 200).
        let rawDpi: UInt32
        if scale >= 2.8 {
            rawDpi = 175
        } else if scale >= 2.0 {
            rawDpi = 150
        } else if scale >= 1.4 {
            rawDpi = 125
        } else {
            rawDpi = 100
        }
        let dpi = max(minDpiPct, min(maxDpiPct, rawDpi))
        return TargetDisplayRequest(width: max(minWidth, evenW), height: max(minHeight, evenH), dpiScalePct: dpi)
    }
}
