import Foundation

public enum VaultError: Error, Equatable, LocalizedError, Sendable {
    case keychainFailure(status: Int32, message: String)
    case encodingFailed(String)
    case biometricUnavailable(String)
    case biometricCancelled
    case biometricFailed(String)
    case backupTooLarge(maxBytes: Int)
    case vaultLocked

    public var errorDescription: String? {
        switch self {
        case .keychainFailure:
            return "Could not access secure storage on this device."
        case .encodingFailed(let msg):
            return "Couldn't save vault data: \(msg)"
        case .biometricUnavailable(let msg):
            return msg
        case .biometricCancelled:
            return "Authentication was cancelled."
        case .biometricFailed(let msg):
            return msg
        case .backupTooLarge(let maxBytes):
            return "This backup file is too large (maximum \(maxBytes / (1024 * 1024)) MB)."
        case .vaultLocked:
            return "Security Vault is locked."
        }
    }
}

public enum BiometryKind: String, Equatable, Sendable {
    case none
    case faceID
    case touchID
    case opticID

    public var displayName: String {
        switch self {
        case .none: return L10n.shared.tr(.commonDevicePasscode, fallback: "Device Passcode")
        case .faceID: return "Face ID"
        case .touchID: return "Touch ID"
        case .opticID: return "Optic ID"
        }
    }
}

/// Hardware-backed secret storage abstraction.
/// Live implementation (`KeychainVaultStore`) writes exclusively with
/// `kSecAttrAccessibleWhenUnlockedThisDeviceOnly` and `kSecAttrSynchronizable = false`.
public protocol KeychainStoreProtocol: Sendable {
    func saveSecrets(_ secrets: SavedHostSecrets, forHostId hostId: String) throws
    func loadSecrets(forHostId hostId: String) throws -> SavedHostSecrets?
    func deleteSecrets(forHostId hostId: String) throws
    func saveCompanionSecrets(_ secrets: SavedCompanionSecrets, forCompanionId companionId: String) throws
    func loadCompanionSecrets(forCompanionId companionId: String) throws -> SavedCompanionSecrets?
    func deleteCompanionSecrets(forCompanionId companionId: String) throws
    func deleteAllSecrets() throws
}

/// Biometric unlock abstraction (`LAContext` on iOS; deterministic stub in `VersyxDeskLogicTests`).
public protocol BiometricAuthProtocol: Sendable {
    func availableBiometry() -> BiometryKind
    func authenticate(reason: String, allowPasscodeFallback: Bool) async throws
}

/// Non-secret catalog persistence abstraction (Application Support JSON on iOS; in-memory in tests).
public protocol CatalogStorageProtocol: Sendable {
    func loadCatalog() throws -> MobileCatalogDocument?
    func saveCatalog(_ catalog: MobileCatalogDocument) throws
}

/// Non-secret virtual gaming keymap profile storage abstraction.
public protocol KeymapStorageProtocol: Sendable {
    func loadProfiles() throws -> [KeymapProfileModel]?
    func saveProfiles(_ profiles: [KeymapProfileModel]) throws
}
