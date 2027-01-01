import Foundation
import UIKit
import VersyxDeskLogic

/// Foreground bidirectional text & PNG image clipboard synchronizer backed by `UIPasteboard.general`
/// and `ClipboardHashTracker` echo suppression using `versyxdesk-mobile-core`'s pixel-canonical SHA-256.
@MainActor
final class ClipboardSyncService {
    static let maxClipboardImageBytes = 16 * 1024 * 1024 // 16 MiB matching versyxdesk-core PNG cap

    private let coreBridge: VersyxCoreBridgeProtocol
    private var tracker = ClipboardHashTracker()
    private var lastObservedChangeCount: Int = UIPasteboard.general.changeCount

    init(coreBridge: VersyxCoreBridgeProtocol) {
        self.coreBridge = coreBridge
    }

    func reset() {
        tracker.reset()
        lastObservedChangeCount = UIPasteboard.general.changeCount
    }

    /// Writes remote host text to `UIPasteboard.general` and records its digest so our own
    /// next foreground poll does not bounce it back.
    func applyRemoteText(_ text: String) {
        tracker.recordRemoteText(text)
        UIPasteboard.general.string = text
        lastObservedChangeCount = UIPasteboard.general.changeCount
    }

    /// Writes remote host PNG image to `UIPasteboard.general` and records its canonical RGBA SHA-256
    /// digest so subsequent foreground sync skips the exact echo.
    func applyRemoteImage(pngBytes: Data) {
        guard pngBytes.count <= Self.maxClipboardImageBytes, let image = UIImage(data: pngBytes) else {
            return
        }
        if let hash = try? coreBridge.hashClipboardImageRgbaSha256(pngBytes: pngBytes) {
            tracker.recordRemoteImageHash(hash)
        }
        UIPasteboard.general.image = image
        lastObservedChangeCount = UIPasteboard.general.changeCount
    }

    /// Checks `UIPasteboard.general` when the app returns to foreground (only when user opted into
    /// auto-sync and the Biometric Vault is unlocked) and sends non-echo text or PNG images.
    func syncLocalPasteboardIfChanged(
        allowImages: Bool,
        sendText: (String) -> Void,
        sendImagePng: (Data) throws -> Void
    ) {
        let pb = UIPasteboard.general
        guard pb.changeCount != lastObservedChangeCount else { return }
        lastObservedChangeCount = pb.changeCount
        pushCurrentPasteboard(allowImages: allowImages, sendText: sendText, sendImagePng: sendImagePng)
    }

    /// Explicitly pushes the current `UIPasteboard.general` text or image (from user tap).
    @discardableResult
    func pushCurrentPasteboard(
        allowImages: Bool,
        sendText: (String) -> Void,
        sendImagePng: (Data) throws -> Void
    ) -> Bool {
        let pb = UIPasteboard.general
        if allowImages, pb.hasImages, let image = pb.image, let png = Self.encodeSafePng(image) {
            if let hash = try? coreBridge.hashClipboardImageRgbaSha256(pngBytes: png) {
                guard tracker.shouldSendLocalImageHash(hash) else { return false }
            }
            try? sendImagePng(png)
            return true
        }
        if pb.hasStrings, let str = pb.string, !str.isEmpty {
            guard tracker.shouldSendLocalText(str) else { return false }
            sendText(str)
            return true
        }
        return false
    }

    /// Converts an arbitrary `UIImage` (e.g. from `PhotosPicker`) into PNG bytes bounded under 16 MiB
    /// and transmits it while priming echo suppression.
    func preparePngForUpload(from imageData: Data) -> Data? {
        guard let image = UIImage(data: imageData) else { return nil }
        guard let png = Self.encodeSafePng(image) else { return nil }
        if let hash = try? coreBridge.hashClipboardImageRgbaSha256(pngBytes: png) {
            _ = tracker.shouldSendLocalImageHash(hash)
        }
        return png
    }

    private static func encodeSafePng(_ image: UIImage) -> Data? {
        if let png = image.pngData(), png.count <= maxClipboardImageBytes {
            return png
        }
        // Downscale proportionally if raw PNG exceeds 16 MiB.
        let maxDim: CGFloat = 2048
        let size = image.size
        guard size.width > 0, size.height > 0 else { return nil }
        let scale = min(1.0, maxDim / max(size.width, size.height))
        let target = CGSize(width: floor(size.width * scale), height: floor(size.height * scale))
        let renderer = UIGraphicsImageRenderer(size: target)
        let resized = renderer.image { _ in
            image.draw(in: CGRect(origin: .zero, size: target))
        }
        guard let png = resized.pngData(), png.count <= maxClipboardImageBytes else { return nil }
        return png
    }
}
