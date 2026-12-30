import Foundation

/// Pure-Swift bidirectional clipboard echo-suppression tracker for UTF-8 text and PNG images.
/// Prevents remote-to-local `UIPasteboard` writes from looping back onto the Windows host,
/// using `versyxdesk-mobile-core`'s canonical `hashClipboardImageRgbaSha256` so iOS PNG
/// re-compression never defeats image echo suppression.
public final class ClipboardHashTracker: @unchecked Sendable {
    private let lock = NSLock()
    private var lastRemoteText: String?
    private var lastSentText: String?
    private var lastRemoteImageHash: String?
    private var lastSentImageHash: String?

    public init() {}

    /// Records text received from the remote Windows host so local pasteboard polling ignores it.
    public func recordRemoteText(_ text: String) {
        lock.lock()
        lastRemoteText = text
        lock.unlock()
    }

    /// Returns `true` if `text` represents a new local clipboard value that should be forwarded.
    public func shouldSendLocalText(_ text: String) -> Bool {
        guard !text.isEmpty else { return false }
        lock.lock()
        defer { lock.unlock() }
        if text == lastRemoteText || text == lastSentText {
            return false
        }
        lastSentText = text
        return true
    }

    /// Records canonical RGBA SHA-256 hash received from the remote host.
    public func recordRemoteImageHash(_ rgbaSha256Hex: String) {
        lock.lock()
        lastRemoteImageHash = rgbaSha256Hex.lowercased()
        lock.unlock()
    }

    /// Returns `true` if `rgbaSha256Hex` is a genuinely new local image that should be forwarded.
    public func shouldSendLocalImageHash(_ rgbaSha256Hex: String) -> Bool {
        let norm = rgbaSha256Hex.lowercased()
        guard !norm.isEmpty else { return false }
        lock.lock()
        defer { lock.unlock() }
        if norm == lastRemoteImageHash || norm == lastSentImageHash {
            return false
        }
        lastSentImageHash = norm
        return true
    }

    public func reset() {
        lock.lock()
        lastRemoteText = nil
        lastSentText = nil
        lastRemoteImageHash = nil
        lastSentImageHash = nil
        lock.unlock()
    }
}
