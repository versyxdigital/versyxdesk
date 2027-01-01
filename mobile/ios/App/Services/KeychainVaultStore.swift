import Foundation
import Security
import VersyxDeskLogic

/// Hardware-backed iOS Keychain vault store.
/// Security invariants:
/// - `kSecAttrAccessibleWhenUnlockedThisDeviceOnly` (never leaves device, unavailable while locked).
/// - `kSecAttrSynchronizable = kCFBooleanFalse` (zero iCloud Keychain sync of raw tokens/SSH keys).
/// - Never logs secret payloads or writes plaintext credentials to disk/UserDefaults.
final class KeychainVaultStore: KeychainStoreProtocol, @unchecked Sendable {
    private let service: String
    private let encoder = JSONEncoder()
    private let decoder = JSONDecoder()

    init(service: String = "digital.versyx.versyxdesk.vault.v1") {
        self.service = service
    }

    private func accountKey(forHostId hostId: String) -> String {
        "host.\(hostId)"
    }

    private func accountKey(forCompanionId companionId: String) -> String {
        "companion.\(companionId)"
    }

    private func saveItemData(_ data: Data, account: String) throws {
        let addQuery: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
            kSecAttrAccessible as String: kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
            kSecAttrSynchronizable as String: kCFBooleanFalse as Any,
            kSecValueData as String: data
        ]

        let addStatus = SecItemAdd(addQuery as CFDictionary, nil)
        if addStatus == errSecSuccess {
            return
        }

        if addStatus == errSecDuplicateItem {
            let matchQuery: [String: Any] = [
                kSecClass as String: kSecClassGenericPassword,
                kSecAttrService as String: service,
                kSecAttrAccount as String: account,
                kSecAttrSynchronizable as String: kCFBooleanFalse as Any
            ]
            let updateAttrs: [String: Any] = [
                kSecValueData as String: data,
                kSecAttrAccessible as String: kSecAttrAccessibleWhenUnlockedThisDeviceOnly
            ]
            let updateStatus = SecItemUpdate(matchQuery as CFDictionary, updateAttrs as CFDictionary)
            guard updateStatus == errSecSuccess else {
                throw VaultError.keychainFailure(
                    status: updateStatus,
                    message: Self.statusMessage(updateStatus)
                )
            }
            return
        }

        throw VaultError.keychainFailure(status: addStatus, message: Self.statusMessage(addStatus))
    }

    private func loadItemData(account: String) throws -> Data? {
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
            kSecAttrSynchronizable as String: kCFBooleanFalse as Any,
            kSecReturnData as String: kCFBooleanTrue as Any,
            kSecMatchLimit as String: kSecMatchLimitOne
        ]

        var item: CFTypeRef?
        let status = SecItemCopyMatching(query as CFDictionary, &item)
        if status == errSecItemNotFound {
            return nil
        }
        guard status == errSecSuccess else {
            throw VaultError.keychainFailure(status: status, message: Self.statusMessage(status))
        }
        guard let data = item as? Data else {
            throw VaultError.encodingFailed("Unexpected Keychain item payload type.")
        }
        return data
    }

    private func deleteItem(account: String) throws {
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
            kSecAttrSynchronizable as String: kCFBooleanFalse as Any
        ]
        let status = SecItemDelete(query as CFDictionary)
        guard status == errSecSuccess || status == errSecItemNotFound else {
            throw VaultError.keychainFailure(status: status, message: Self.statusMessage(status))
        }
    }

    func saveSecrets(_ secrets: SavedHostSecrets, forHostId hostId: String) throws {
        let data: Data
        do {
            data = try encoder.encode(secrets)
        } catch {
            throw VaultError.encodingFailed(error.localizedDescription)
        }
        try saveItemData(data, account: accountKey(forHostId: hostId))
    }

    func loadSecrets(forHostId hostId: String) throws -> SavedHostSecrets? {
        guard let data = try loadItemData(account: accountKey(forHostId: hostId)) else {
            return nil
        }
        do {
            return try decoder.decode(SavedHostSecrets.self, from: data)
        } catch {
            throw VaultError.encodingFailed(error.localizedDescription)
        }
    }

    func deleteSecrets(forHostId hostId: String) throws {
        try deleteItem(account: accountKey(forHostId: hostId))
    }

    func saveCompanionSecrets(_ secrets: SavedCompanionSecrets, forCompanionId companionId: String) throws {
        let data: Data
        do {
            data = try encoder.encode(secrets)
        } catch {
            throw VaultError.encodingFailed(error.localizedDescription)
        }
        try saveItemData(data, account: accountKey(forCompanionId: companionId))
    }

    func loadCompanionSecrets(forCompanionId companionId: String) throws -> SavedCompanionSecrets? {
        guard let data = try loadItemData(account: accountKey(forCompanionId: companionId)) else {
            return nil
        }
        do {
            return try decoder.decode(SavedCompanionSecrets.self, from: data)
        } catch {
            throw VaultError.encodingFailed(error.localizedDescription)
        }
    }

    func deleteCompanionSecrets(forCompanionId companionId: String) throws {
        try deleteItem(account: accountKey(forCompanionId: companionId))
    }

    func deleteAllSecrets() throws {
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrSynchronizable as String: kCFBooleanFalse as Any
        ]
        let status = SecItemDelete(query as CFDictionary)
        guard status == errSecSuccess || status == errSecItemNotFound else {
            throw VaultError.keychainFailure(status: status, message: Self.statusMessage(status))
        }
    }

    private static func statusMessage(_ status: OSStatus) -> String {
        (SecCopyErrorMessageString(status, nil) as String?) ?? "OSStatus \(status)"
    }
}
