import Foundation
import UIKit
import UniformTypeIdentifiers

/// Lightweight iOS Share Sheet extension with ZERO Rust/XCFramework linkage (stays well under the
/// 120 MiB iOS extension memory ceiling). Streams shared files and images via file representation
/// into the App Group inbox (`group.digital.versyx.versyxdesk/ShareInbox/<batchId>/manifest.json`)
/// with `completeFileProtectionUntilFirstUserAuthentication` so the host VersyxDesk app discovers
/// and streams them via chunked transfer on launch or foreground return.
final class ShareViewController: UIViewController {
    private static let appGroupId = "group.digital.versyx.versyxdesk"
    private static let maxBatchFiles = 16
    private static let maxSingleFileBytes: UInt64 = 2 * 1024 * 1024 * 1024 // 2 GiB

    /// Exact shared JSON schema mirrored verbatim by `ShareInboxService.StagedItem`.
    private struct StagedItem: Codable {
        let originalName: String
        let storedName: String
        let byteCount: UInt64
    }

    /// Exact shared JSON schema mirrored verbatim by `ShareInboxService.StagedBatchManifest`.
    private struct StagedBatchManifest: Codable {
        let batchId: String
        let createdAtUnix: Int64
        let items: [StagedItem]
    }

    private let statusLabel = UILabel()
    private let spinner = UIActivityIndicatorView(style: .medium)

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = UIColor(red: 0.024, green: 0.024, blue: 0.024, alpha: 1.0)
        setupUi()
        stageSharedItems()
    }

    private func setupUi() {
        spinner.color = .white
        spinner.startAnimating()
        spinner.translatesAutoresizingMaskIntoConstraints = false

        statusLabel.text = "Staging files for VersyxDesk…"
        statusLabel.textColor = UIColor(white: 0.92, alpha: 1.0)
        statusLabel.font = .preferredFont(forTextStyle: .subheadline)
        statusLabel.textAlignment = .center
        statusLabel.numberOfLines = 3
        statusLabel.translatesAutoresizingMaskIntoConstraints = false

        view.addSubview(spinner)
        view.addSubview(statusLabel)

        NSLayoutConstraint.activate([
            spinner.centerXAnchor.constraint(equalTo: view.centerXAnchor),
            spinner.centerYAnchor.constraint(equalTo: view.centerYAnchor, constant: -18),
            statusLabel.topAnchor.constraint(equalTo: spinner.bottomAnchor, constant: 12),
            statusLabel.leadingAnchor.constraint(equalTo: view.leadingAnchor, constant: 24),
            statusLabel.trailingAnchor.constraint(equalTo: view.trailingAnchor, constant: -24)
        ])
    }

    private func stageSharedItems() {
        guard let containerURL = FileManager.default.containerURL(
            forSecurityApplicationGroupIdentifier: Self.appGroupId
        ) else {
            finishWithError("App Group container unavailable.")
            return
        }

        let batchId = UUID().uuidString.lowercased()
        let inboxRoot = containerURL
            .appendingPathComponent("ShareInbox", isDirectory: true)
            .appendingPathComponent(batchId, isDirectory: true)

        do {
            try FileManager.default.createDirectory(at: inboxRoot, withIntermediateDirectories: true)
        } catch {
            finishWithError("Could not create staging directory.")
            return
        }

        let providers = collectAttachments().prefix(Self.maxBatchFiles)
        guard !providers.isEmpty else {
            finishWithError("No supported files or images selected.")
            return
        }

        let group = DispatchGroup()
        let lock = NSLock()
        var stagedItems: [StagedItem] = []

        for (index, provider) in providers.enumerated() {
            let typeId: String?
            if provider.hasItemConformingToTypeIdentifier(UTType.fileURL.identifier) {
                typeId = UTType.fileURL.identifier
            } else if provider.hasItemConformingToTypeIdentifier(UTType.image.identifier) {
                typeId = UTType.image.identifier
            } else if provider.hasItemConformingToTypeIdentifier(UTType.movie.identifier) {
                typeId = UTType.movie.identifier
            } else if provider.hasItemConformingToTypeIdentifier(UTType.data.identifier) {
                typeId = UTType.data.identifier
            } else {
                typeId = nil
            }

            guard let resolvedTypeId = typeId else { continue }
            group.enter()
            if resolvedTypeId == UTType.fileURL.identifier {
                provider.loadItem(forTypeIdentifier: resolvedTypeId, options: nil) { item, _ in
                    defer { group.leave() }
                    guard let url = item as? URL else { return }
                    let accessed = url.startAccessingSecurityScopedResource()
                    defer { if accessed { url.stopAccessingSecurityScopedResource() } }
                    if let staged = Self.copyFileToBatch(srcURL: url, batchDir: inboxRoot, index: index, fallbackName: nil) {
                        lock.lock()
                        stagedItems.append(staged)
                        lock.unlock()
                    }
                }
            } else {
                // Stream images/movies/data via loadFileRepresentation so large assets never spike extension RAM.
                provider.loadFileRepresentation(forTypeIdentifier: resolvedTypeId) { tempURL, _ in
                    defer { group.leave() }
                    guard let tempURL else { return }
                    let fallback = resolvedTypeId == UTType.image.identifier
                        ? "shared-image-\(index + 1).png"
                        : "shared-file-\(index + 1).bin"
                    if let staged = Self.copyFileToBatch(srcURL: tempURL, batchDir: inboxRoot, index: index, fallbackName: fallback) {
                        lock.lock()
                        stagedItems.append(staged)
                        lock.unlock()
                    }
                }
            }
        }

        group.notify(queue: .main) { [weak self] in
            guard let self else { return }
            guard !stagedItems.isEmpty else {
                try? FileManager.default.removeItem(at: inboxRoot)
                self.finishWithError("No readable files could be staged.")
                return
            }

            let manifest = StagedBatchManifest(
                batchId: batchId,
                createdAtUnix: Int64(Date().timeIntervalSince1970),
                items: stagedItems
            )
            let manifestURL = inboxRoot.appendingPathComponent("manifest.json")
            do {
                let encoded = try JSONEncoder().encode(manifest)
                try encoded.write(to: manifestURL, options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
            } catch {
                try? FileManager.default.removeItem(at: inboxRoot)
                self.finishWithError("Could not write share manifest.")
                return
            }

            self.spinner.stopAnimating()
            self.statusLabel.text = "Staged \(stagedItems.count) item(s). Open VersyxDesk to upload."
            if let handoffURL = URL(string: "versyxdesk://share-upload?batch=\(batchId)") {
                self.extensionContext?.open(handoffURL) { _ in
                    self.extensionContext?.completeRequest(returningItems: nil)
                }
            } else {
                self.extensionContext?.completeRequest(returningItems: nil)
            }
        }
    }

    private func collectAttachments() -> [NSItemProvider] {
        guard let items = extensionContext?.inputItems as? [NSExtensionItem] else { return [] }
        return items.compactMap(\.attachments).flatMap { $0 }
    }

    private static func copyFileToBatch(srcURL: URL, batchDir: URL, index: Int, fallbackName: String?) -> StagedItem? {
        let fm = FileManager.default
        guard let attrs = try? fm.attributesOfItem(atPath: srcURL.path) else { return nil }
        if let fileType = attrs[.type] as? FileAttributeType, fileType != .typeRegular {
            return nil
        }
        let rawSize = (attrs[.size] as? NSNumber)?.int64Value ?? -1
        guard rawSize >= 0 else { return nil }
        let byteCount = UInt64(rawSize)
        guard byteCount <= maxSingleFileBytes else { return nil }

        let candidateName = srcURL.lastPathComponent.isEmpty ? (fallbackName ?? "") : srcURL.lastPathComponent
        let safeOriginal = sanitizeFilename(candidateName, fallbackIndex: index)
        let storedName = String(format: "%02d_%@", index, safeOriginal)
        let destURL = batchDir.appendingPathComponent(storedName)
        do {
            try fm.copyItem(at: srcURL, to: destURL)
            try? fm.setAttributes(
                [.protectionKey: FileProtectionType.completeUntilFirstUserAuthentication],
                ofItemAtPath: destURL.path
            )
            return StagedItem(originalName: safeOriginal, storedName: storedName, byteCount: byteCount)
        } catch {
            return nil
        }
    }

    private static func sanitizeFilename(_ raw: String, fallbackIndex: Int) -> String {
        let stripped = raw
            .replacingOccurrences(of: "/", with: "_")
            .replacingOccurrences(of: "\\", with: "_")
            .replacingOccurrences(of: "..", with: "_")
            .trimmingCharacters(in: .whitespacesAndNewlines)
        return stripped.isEmpty ? "file-\(fallbackIndex + 1).bin" : String(stripped.prefix(128))
    }

    private func finishWithError(_ message: String) {
        spinner.stopAnimating()
        statusLabel.text = message
        DispatchQueue.main.asyncAfter(deadline: .now() + 1.2) { [weak self] in
            self?.extensionContext?.cancelRequest(
                withError: NSError(
                    domain: "digital.versyx.versyxdesk.share",
                    code: 1,
                    userInfo: [NSLocalizedDescriptionKey: message]
                )
            )
        }
    }
}
