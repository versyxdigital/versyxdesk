import Foundation
import VersyxDeskLogic

/// Atomic local JSON storage for Gaming Keymap profiles (`keymaps.json`) inside Application Support
/// with `completeFileProtectionUntilFirstUserAuthentication` and iCloud backup exclusion.
final class KeymapFileStorage: KeymapStorageProtocol, @unchecked Sendable {
    private let fileUrl: URL
    private let encoder: JSONEncoder = {
        let enc = JSONEncoder()
        enc.outputFormatting = [.prettyPrinted, .sortedKeys]
        return enc
    }()
    private let decoder = JSONDecoder()

    init(fileUrl: URL? = nil) {
        if let custom = fileUrl {
            self.fileUrl = custom
        } else {
            let base = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
                ?? FileManager.default.temporaryDirectory
            self.fileUrl = base
                .appendingPathComponent("VersyxDesk", isDirectory: true)
                .appendingPathComponent("keymaps.json")
        }
    }

    func loadProfiles() throws -> [KeymapProfileModel]? {
        guard FileManager.default.fileExists(atPath: fileUrl.path) else {
            return nil
        }
        let data = try Data(contentsOf: fileUrl)
        return try decoder.decode([KeymapProfileModel].self, from: data)
    }

    func saveProfiles(_ profiles: [KeymapProfileModel]) throws {
        let dir = fileUrl.deletingLastPathComponent()
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let data = try encoder.encode(profiles)
        try data.write(to: fileUrl, options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
        var mutableUrl = fileUrl
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        try? mutableUrl.setResourceValues(values)
    }
}
