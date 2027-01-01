import Combine
import Foundation

/// Coordinates hardware-backed secret storage (iOS Keychain), Face ID / Touch ID locking,
/// idle timeout lock + RAM secret cache purging, and `.vxdbackup` import/export parity.
@MainActor
public final class VaultCoordinator: ObservableObject {
    public static let maxBackupFileBytes: Int = 16 * 1024 * 1024 // 16 MiB matching versyxdesk-core

    @Published public private(set) var isLocked: Bool = false
    @Published public private(set) var isAppPrivacyVeilActive: Bool = false
    @Published public private(set) var biometricLockEnabled: Bool = false
    @Published public private(set) var idleTimeoutSeconds: Int = 300
    @Published public private(set) var disconnectOnLock: Bool = false
    @Published public private(set) var availableBiometry: BiometryKind = .none
    @Published public private(set) var lastAuthError: String?

    private let keychain: KeychainStoreProtocol
    private let biometricAuth: BiometricAuthProtocol
    private let coreBridge: VersyxCoreBridgeProtocol
    private var secretCache: [String: SavedHostSecrets] = [:]
    private var companionSecretCache: [String: SavedCompanionSecrets] = [:]
    private var backgroundedAt: Date?
    public var onVaultLockedDisconnectRequested: (() -> Void)?
    public var onVaultLockedCompanionWipeRequested: (() -> Void)?

    public init(
        keychain: KeychainStoreProtocol,
        biometricAuth: BiometricAuthProtocol,
        coreBridge: VersyxCoreBridgeProtocol
    ) {
        self.keychain = keychain
        self.biometricAuth = biometricAuth
        self.coreBridge = coreBridge
        self.availableBiometry = biometricAuth.availableBiometry()
    }

    /// Applies persisted non-secret Vault settings loaded from `catalog.json`.
    public func applyCatalogSettings(_ catalog: MobileCatalogDocument) {
        self.biometricLockEnabled = catalog.vaultBiometricLockEnabled
        self.idleTimeoutSeconds = max(0, catalog.vaultIdleTimeoutSeconds)
        self.disconnectOnLock = catalog.disconnectOnVaultLock
        self.availableBiometry = biometricAuth.availableBiometry()
        if biometricLockEnabled {
            lockNow()
        } else {
            isLocked = false
        }
    }

    public func setBiometricLockEnabled(_ enabled: Bool) async throws {
        guard !isLocked else { throw VaultError.vaultLocked }
        if enabled != biometricLockEnabled {
            let reason = enabled
                ? "Confirm your identity to turn on Vault Lock."
                : "Confirm your identity to turn off Vault Lock."
            try await biometricAuth.authenticate(
                reason: reason,
                allowPasscodeFallback: true
            )
        }
        biometricLockEnabled = enabled
        lastAuthError = nil
        if !enabled {
            isLocked = false
        }
    }

    public func setIdleTimeoutSeconds(_ seconds: Int) {
        idleTimeoutSeconds = max(0, seconds)
    }

    public func setDisconnectOnLock(_ disconnect: Bool) {
        disconnectOnLock = disconnect
    }

    /// Immediately locks the Vault, wipes decrypted in-memory secret caches, and notifies active
    /// sessions if `disconnectOnLock` is enabled.
    public func lockNow() {
        purgeInMemorySecrets()
        if biometricLockEnabled {
            isLocked = true
            onVaultLockedCompanionWipeRequested?()
            if disconnectOnLock {
                onVaultLockedDisconnectRequested?()
            }
        }
    }

    public func purgeInMemorySecrets() {
        for key in Array(secretCache.keys) {
            secretCache[key]?.scrub()
        }
        secretCache.removeAll(keepingCapacity: false)
        for key in Array(companionSecretCache.keys) {
            companionSecretCache[key]?.scrub()
        }
        companionSecretCache.removeAll(keepingCapacity: false)
    }

    public func unlock() async {
        guard isLocked else { return }
        lastAuthError = nil
        do {
            try await biometricAuth.authenticate(
                reason: "Unlock VersyxDesk to access your saved connections and credentials.",
                allowPasscodeFallback: true
            )
            isLocked = false
            isAppPrivacyVeilActive = false
            backgroundedAt = nil
        } catch let err as VaultError {
            if case .biometricCancelled = err {
                lastAuthError = nil
            } else {
                lastAuthError = err.localizedDescription
            }
        } catch {
            lastAuthError = error.localizedDescription
        }
    }

    /// Called on SwiftUI `scenePhase` transitions so the iOS App Switcher snapshot never leaks
    /// sensitive host details or sessions when Vault Lock is enabled.
    public func handleScenePhase(active: Bool, background: Bool, now: Date = Date()) {
        if !active {
            if biometricLockEnabled {
                isAppPrivacyVeilActive = true
            }
            if background {
                backgroundedAt = now
                if biometricLockEnabled && idleTimeoutSeconds == 0 {
                    lockNow()
                }
            }
            return
        }

        // Returning to active foreground
        if biometricLockEnabled, let bgAt = backgroundedAt {
            let elapsed = now.timeIntervalSince(bgAt)
            if idleTimeoutSeconds == 0 || elapsed >= Double(idleTimeoutSeconds) {
                lockNow()
            }
        }
        backgroundedAt = nil
        isAppPrivacyVeilActive = isLocked
    }

    // MARK: - Keychain Secret Access

    public func saveSecrets(_ secrets: SavedHostSecrets, forHostId hostId: String) throws {
        guard !isLocked else { throw VaultError.vaultLocked }
        if secrets.isEmpty {
            try keychain.deleteSecrets(forHostId: hostId)
            secretCache[hostId]?.scrub()
            secretCache.removeValue(forKey: hostId)
            return
        }
        if let pem = secrets.sshPrivateKeyPem, pem.utf8.count > SavedHostSecrets.maxSshPrivateKeyBytes {
            throw CoreBridgeError.invalidArgument("SSH private key exceeds 1 MiB limit.")
        }
        try keychain.saveSecrets(secrets, forHostId: hostId)
        secretCache[hostId] = secrets
    }

    public func loadSecrets(forHostId hostId: String) throws -> SavedHostSecrets {
        guard !isLocked else { throw VaultError.vaultLocked }
        if let cached = secretCache[hostId] {
            return cached
        }
        let loaded = try keychain.loadSecrets(forHostId: hostId) ?? SavedHostSecrets()
        if !loaded.isEmpty {
            secretCache[hostId] = loaded
        }
        return loaded
    }

    public func deleteSecrets(forHostId hostId: String) throws {
        secretCache[hostId]?.scrub()
        secretCache.removeValue(forKey: hostId)
        try keychain.deleteSecrets(forHostId: hostId)
    }

    public func hasStoredSecrets(forHostId hostId: String) -> Bool {
        guard !isLocked else { return false }
        if let cached = secretCache[hostId], !cached.isEmpty { return true }
        return (try? keychain.loadSecrets(forHostId: hostId))?.isEmpty == false
    }

    // MARK: - Keychain Companion Bridge Secret Access (NEVER exported in .vxdbackup)

    public func saveCompanionSecrets(_ secrets: SavedCompanionSecrets, forCompanionId companionId: String) throws {
        guard !isLocked else { throw VaultError.vaultLocked }
        if let pem = secrets.sshPrivateKeyPem, pem.utf8.count > SavedHostSecrets.maxSshPrivateKeyBytes {
            throw CoreBridgeError.invalidArgument("SSH private key exceeds 1 MiB limit.")
        }
        try keychain.saveCompanionSecrets(secrets, forCompanionId: companionId)
        companionSecretCache[companionId] = secrets
    }

    public func loadCompanionSecrets(forCompanionId companionId: String) throws -> SavedCompanionSecrets? {
        guard !isLocked else { throw VaultError.vaultLocked }
        if let cached = companionSecretCache[companionId] {
            return cached
        }
        let loaded = try keychain.loadCompanionSecrets(forCompanionId: companionId)
        if let loaded {
            companionSecretCache[companionId] = loaded
        }
        return loaded
    }

    public func deleteCompanionSecrets(forCompanionId companionId: String) throws {
        companionSecretCache[companionId]?.scrub()
        companionSecretCache.removeValue(forKey: companionId)
        try keychain.deleteCompanionSecrets(forCompanionId: companionId)
    }

    // MARK: - Encrypted .vxdbackup Import & Export Parity

    /// Step 1 of `.vxdbackup` restore: validates the 16 MiB size cap and decrypts entirely in memory
    /// via `versyxdesk-mobile-core`'s Argon2id + XChaCha20-Poly1305 engine for dry-run preview.
    public func previewBackupArchive(rawBytes: Data, passphrase: String) async throws -> BackupImportBundle {
        guard !isLocked else { throw VaultError.vaultLocked }
        guard rawBytes.count <= Self.maxBackupFileBytes else {
            throw VaultError.backupTooLarge(maxBytes: Self.maxBackupFileBytes)
        }
        let bridge = self.coreBridge
        return try await Task.detached(priority: .userInitiated) {
            try bridge.decryptBackupArchive(rawBytes: rawBytes, passphrase: passphrase)
        }.value
    }

    /// Exports a portable `.vxdbackup` archive wire-compatible with VersyxDesk Desktop.
    /// Requires fresh Face ID / Touch ID confirmation whenever `includeHostSecrets == true`.
    public func exportEncryptedBackup(
        hosts: [SavedHostMetadata],
        keyDeck: [ShortcutButtonModel],
        uiLanguage: String?,
        includeHostSecrets: Bool,
        passphrase: String
    ) async throws -> Data {
        guard !isLocked else { throw VaultError.vaultLocked }
        if includeHostSecrets {
            try await biometricAuth.authenticate(
                reason: "Confirm your identity to include saved passwords and access keys in your backup.",
                allowPasscodeFallback: true
            )
        }

        var entries: [BackupHostEntryModel] = []
        entries.reserveCapacity(hosts.count)
        for host in hosts {
            let secrets: SavedHostSecrets
            if includeHostSecrets {
                secrets = try loadSecrets(forHostId: host.id)
            } else {
                secrets = SavedHostSecrets()
            }
            entries.append(BackupHostEntryModel(metadata: host, secrets: secrets))
        }

        let payload = BackupExportPayload(
            includeHostSecrets: includeHostSecrets,
            hosts: entries,
            keyDeck: keyDeck,
            uiLanguage: uiLanguage
        )
        let bridge = self.coreBridge
        return try await Task.detached(priority: .userInitiated) {
            try bridge.createEncryptedBackupArchive(payload: payload, passphrase: passphrase)
        }.value
    }
}
