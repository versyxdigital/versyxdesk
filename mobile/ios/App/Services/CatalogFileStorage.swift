import Foundation
import VersyxDeskLogic

/// Atomic non-secret JSON storage inside `Application Support/VersyxDesk/catalog.json`
/// with iOS Data Protection (`completeUntilFirstUserAuthentication`).
/// Strictly NEVER stores access tokens, passwords, or SSH private keys (those live in Keychain).
final class CatalogFileStorage: CatalogStorageProtocol, @unchecked Sendable {
    private let fileURL: URL
    private let encoder: JSONEncoder
    private let decoder: JSONDecoder

    init(fileURL: URL? = nil) {
        if let fileURL {
            self.fileURL = fileURL
        } else {
            let appSupport = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
                ?? FileManager.default.temporaryDirectory
            let dir = appSupport.appendingPathComponent("VersyxDesk", isDirectory: true)
            self.fileURL = dir.appendingPathComponent("catalog.json", isDirectory: false)
        }
        let enc = JSONEncoder()
        enc.outputFormatting = [.prettyPrinted, .sortedKeys]
        self.encoder = enc
        self.decoder = JSONDecoder()
    }

    func loadCatalog() throws -> MobileCatalogDocument? {
        guard FileManager.default.fileExists(atPath: fileURL.path) else {
            return nil
        }
        let data = try Data(contentsOf: fileURL)
        return try decoder.decode(MobileCatalogDocument.self, from: data)
    }

    func saveCatalog(_ catalog: MobileCatalogDocument) throws {
        let dir = fileURL.deletingLastPathComponent()
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let data = try encoder.encode(catalog)
        try data.write(to: fileURL, options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
    }
}
