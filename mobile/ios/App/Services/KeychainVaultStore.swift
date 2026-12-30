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

    func saveSecrets(_ secrets: SavedHostSecrets, forHostId hostId: String) throws {
        let data: Data
        do {
            data = try encoder.encode(secrets)
        } catch {
            throw VaultError.encodingFailed(error.localizedDescription)
        }

        let account = accountKey(forHostId: hostId)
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

    func loadSecrets(forHostId hostId: String) throws -> SavedHostSecrets? {
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: accountKey(forHostId: hostId),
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
        do {
            return try decoder.decode(SavedHostSecrets.self, from: data)
        } catch {
            throw VaultError.encodingFailed(error.localizedDescription)
        }
    }

    func deleteSecrets(forHostId hostId: String) throws {
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: accountKey(forHostId: hostId),
            kSecAttrSynchronizable as String: kCFBooleanFalse as Any
        ]
        let status = SecItemDelete(query as CFDictionary)
        guard status == errSecSuccess || status == errSecItemNotFound else {
            throw VaultError.keychainFailure(status: status, message: Self.statusMessage(status))
        }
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
