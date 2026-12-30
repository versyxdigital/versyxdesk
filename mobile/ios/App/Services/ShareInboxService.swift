import Foundation

/// Reads, validates, discovers, and cleans up files staged by `VersyxShareExtension` inside the
/// shared App Group container (`group.digital.versyx.versyxdesk/ShareInbox/<batchId>/`).
final class ShareInboxService: @unchecked Sendable {
    static let appGroupId = "group.digital.versyx.versyxdesk"
    static let maxSingleFileBytes: UInt64 = 2 * 1024 * 1024 * 1024 // 2 GiB
    static let maxBatchItems = 16

    struct StagedItem: Identifiable, Codable, Equatable, Sendable {
        var id: String { storedName }
        var originalName: String
        var storedName: String
        var byteCount: UInt64
    }

    struct StagedBatchManifest: Codable, Equatable, Sendable {
        var batchId: String
        var createdAtUnix: Int64
        var items: [StagedItem]
    }

    struct ResolvedStagedFile: Identifiable, Equatable, Sendable {
        var id: String { url.path }
        var filename: String
        var url: URL
        var byteCount: UInt64
    }

    private let baseInboxDirectoryProvider: @Sendable () -> URL?
    private let fm = FileManager.default

    init(baseInboxDirectoryProvider: (@Sendable () -> URL?)? = nil) {
        if let custom = baseInboxDirectoryProvider {
            self.baseInboxDirectoryProvider = custom
        } else {
            self.baseInboxDirectoryProvider = {
                FileManager.default
                    .containerURL(forSecurityApplicationGroupIdentifier: Self.appGroupId)?
                    .appendingPathComponent("ShareInbox", isDirectory: true)
            }
        }
    }

    /// Scans `ShareInbox/` for valid staged batches (newest first) so the host app automatically
    /// discovers Share Extension drops on launch and foreground return even when iOS Share
    /// Extensions do not deep-link directly into the host app.
    func listPendingBatchIds() -> [String] {
        guard let root = baseInboxDirectoryProvider(),
              let entries = try? fm.contentsOfDirectory(
                  at: root,
                  includingPropertiesForKeys: [.isDirectoryKey, .contentModificationDateKey],
                  options: [.skipsHiddenFiles]
              ) else {
            return []
        }

        var valid: [(id: String, modified: Date)] = []
        for entry in entries {
            let batchId = entry.lastPathComponent
            guard isValidBatchId(batchId) else { continue }
            let values = try? entry.resourceValues(forKeys: [.isDirectoryKey, .contentModificationDateKey])
            guard values?.isDirectory == true else { continue }
            let files = loadBatch(batchId: batchId)
            if files.isEmpty {
                try? fm.removeItem(at: entry)
                continue
            }
            valid.append((batchId, values?.contentModificationDate ?? .distantPast))
        }
        return valid.sorted { $0.modified > $1.modified }.map(\.id)
    }

    /// Loads and strictly validates every staged item in `<batchId>`:
    /// - Batch ID must be alphanumeric/dash/underscore (`1..64` chars, zero path traversal).
    /// - Rejects symlinks, missing files, path-escaped stored names, and files exceeding `2 GiB`.
    /// - Allows 0-byte regular files (aligned with `ShareViewController`).
    func loadBatch(batchId: String) -> [ResolvedStagedFile] {
        guard isValidBatchId(batchId), let root = baseInboxDirectoryProvider() else {
            return []
        }
        let batchDir = root.appendingPathComponent(batchId, isDirectory: true)
        let manifestUrl = batchDir.appendingPathComponent("manifest.json")
        guard let data = try? Data(contentsOf: manifestUrl),
              let manifest = try? JSONDecoder().decode(StagedBatchManifest.self, from: data) else {
            return []
        }

        let canonicalBatchPath = batchDir.resolvingSymlinksInPath().path
        var resolved: [ResolvedStagedFile] = []
        resolved.reserveCapacity(min(manifest.items.count, Self.maxBatchItems))

        for item in manifest.items.prefix(Self.maxBatchItems) {
            guard isSafeStoredName(item.storedName) else { continue }
            let fileUrl = batchDir.appendingPathComponent(item.storedName, isDirectory: false)
            guard let attrs = try? fm.attributesOfItem(atPath: fileUrl.path),
                  let fileType = attrs[.type] as? FileAttributeType,
                  fileType == .typeRegular else {
                continue
            }
            let canonicalFilePath = fileUrl.resolvingSymlinksInPath().path
            guard canonicalFilePath.hasPrefix(canonicalBatchPath + "/") else {
                continue
            }
            let byteCount = (attrs[.size] as? NSNumber)?.uint64Value ?? item.byteCount
            guard byteCount <= Self.maxSingleFileBytes else {
                continue
            }
            let safeName = sanitizeFilename(item.originalName)
            resolved.append(ResolvedStagedFile(filename: safeName, url: fileUrl, byteCount: byteCount))
        }
        return resolved
    }

    /// Removes the temporary staged batch directory after upload completes or is dismissed.
    func cleanupBatch(batchId: String) {
        guard isValidBatchId(batchId), let root = baseInboxDirectoryProvider() else { return }
        let batchDir = root.appendingPathComponent(batchId, isDirectory: true)
        try? fm.removeItem(at: batchDir)
    }

    /// Removes any orphaned share batches older than `maxAgeSeconds` (default 24 hours).
    func pruneStaleBatches(maxAgeSeconds: TimeInterval = 86_400, now: Date = Date()) {
        guard let root = baseInboxDirectoryProvider(),
              let entries = try? fm.contentsOfDirectory(at: root, includingPropertiesForKeys: [.contentModificationDateKey]) else {
            return
        }
        for entry in entries {
            let values = try? entry.resourceValues(forKeys: [.contentModificationDateKey])
            if let modified = values?.contentModificationDate, now.timeIntervalSince(modified) > maxAgeSeconds {
                try? fm.removeItem(at: entry)
            }
        }
    }

    private func isValidBatchId(_ raw: String) -> Bool {
        raw.range(of: "^[A-Za-z0-9_-]{1,64}$", options: .regularExpression) != nil
    }

    private func isSafeStoredName(_ raw: String) -> Bool {
        !raw.isEmpty && !raw.contains("/") && !raw.contains("\\") && raw != "." && raw != ".."
    }

    private func sanitizeFilename(_ raw: String) -> String {
        let base = (raw as NSString).lastPathComponent
        let cleaned = base
            .replacingOccurrences(of: "/", with: "_")
            .replacingOccurrences(of: "\\", with: "_")
            .trimmingCharacters(in: .whitespacesAndNewlines)
        return cleaned.isEmpty ? "shared-file.bin" : String(cleaned.prefix(200))
    }
}
