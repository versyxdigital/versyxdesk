import Combine
import Foundation

/// Manages switchable per-game and per-host virtual gaming keymap profiles, backed by
/// `versyxdesk-mobile-core`'s portable JSON schema (`keymap.rs`) for iOS ↔ Android portability.
@MainActor
public final class KeymapProfileStore: ObservableObject {
    @Published public private(set) var profiles: [KeymapProfileModel] = []
    @Published public var activeProfileId: String?

    private let storage: KeymapStorageProtocol
    private let coreBridge: VersyxCoreBridgeProtocol

    public init(storage: KeymapStorageProtocol, coreBridge: VersyxCoreBridgeProtocol) {
        self.storage = storage
        self.coreBridge = coreBridge
        loadOrSeedPresets()
    }

    public func loadOrSeedPresets() {
        if let loaded = try? storage.loadProfiles(), !loaded.isEmpty {
            profiles = loaded
        } else {
            profiles = coreBridge.defaultKeymapPresets()
            try? storage.saveProfiles(profiles)
        }
    }

    public var activeProfile: KeymapProfileModel? {
        guard let id = activeProfileId else { return nil }
        return profiles.first { $0.id == id }
    }

    /// Selects the host-bound profile automatically when connecting to `hostId` (if one exists).
    public func preferredProfile(forHostId hostId: String) -> KeymapProfileModel? {
        profiles.first { $0.hostId == hostId }
    }

    public func selectProfile(_ id: String?) {
        activeProfileId = id
    }

    public func upsertProfile(_ profile: KeymapProfileModel) throws {
        var copy = profile
        copy.updatedAt = ISO8601DateFormatter().string(from: Date())
        let validated = try coreBridge.validateKeymapProfile(copy)
        if let idx = profiles.firstIndex(where: { $0.id == validated.id }) {
            profiles[idx] = validated
        } else {
            profiles.append(validated)
        }
        try storage.saveProfiles(profiles)
    }

    public func createBlankProfile(name: String, hostId: String? = nil) throws -> KeymapProfileModel {
        let profile = KeymapProfileModel(
            id: "profile-\(UUID().uuidString.prefix(8).lowercased())",
            name: name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? "Custom Profile" : name,
            description: nil,
            hostId: hostId,
            controls: []
        )
        try upsertProfile(profile)
        activeProfileId = profile.id
        return profile
    }

    public func bindProfile(_ profileId: String, toHostId hostId: String?) throws {
        guard var target = profiles.first(where: { $0.id == profileId }) else { return }
        // Unbind any other profile previously bound to this host for deterministic selection.
        if let hostId {
            for idx in profiles.indices where profiles[idx].id != profileId && profiles[idx].hostId == hostId {
                profiles[idx].hostId = nil
            }
        }
        target.hostId = hostId
        try upsertProfile(target)
    }

    public func deleteProfile(id: String) throws {
        profiles.removeAll { $0.id == id }
        if activeProfileId == id {
            activeProfileId = nil
        }
        try storage.saveProfiles(profiles)
    }

    public func importProfileJson(_ json: String) throws -> KeymapProfileModel {
        guard json.utf8.count <= KeymapProfileModel.maxJsonBytes else {
            throw CoreBridgeError.invalidArgument("Keymap JSON exceeds 256 KiB limit.")
        }
        let imported = try coreBridge.importKeymapProfileJson(json)
        try upsertProfile(imported)
        activeProfileId = imported.id
        return imported
    }

    public func exportProfileJson(id: String) throws -> String {
        guard let profile = profiles.first(where: { $0.id == id }) else {
            throw CoreBridgeError.notFound("Keymap profile not found.")
        }
        return try coreBridge.exportKeymapProfileJson(profile)
    }

    public func exportUnsavedProfileJson(_ profile: KeymapProfileModel) throws -> String {
        let validated = try coreBridge.validateKeymapProfile(profile)
        return try coreBridge.exportKeymapProfileJson(validated)
    }
}
