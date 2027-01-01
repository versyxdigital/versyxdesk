import Foundation

public enum RemoteProtocol: String, Codable, CaseIterable, Hashable, Sendable {
    case native
    case rdp
    case vnc

    public var defaultPort: UInt16 {
        switch self {
        case .native: return 4685
        case .rdp: return 3389
        case .vnc: return 5900
        }
    }

    public var badgeLabel: String {
        switch self {
        case .native: return "NATIVE"
        case .rdp: return "RDP"
        case .vnc: return "VNC"
        }
    }

    public var displayName: String {
        switch self {
        case .native: return "Versyx Native v2"
        case .rdp: return "Direct RDP"
        case .vnc: return "Direct VNC"
        }
    }

    public var shortSegmentLabel: String {
        switch self {
        case .native: return "VersyxDesk"
        case .rdp: return "RDP"
        case .vnc: return "VNC"
        }
    }

    public var pickerLabel: String { shortSegmentLabel }
}

public enum NativeTransportPreference: String, Codable, CaseIterable, Hashable, Sendable {
    case auto
    case quic
    case tcp

    public var label: String {
        switch self {
        case .auto: return "Auto (QUIC + TCP)"
        case .quic: return "QUIC (UDP)"
        case .tcp: return "TCP Only"
        }
    }

    public var shortLabel: String {
        switch self {
        case .auto: return "Auto"
        case .quic: return "QUIC"
        case .tcp: return "TCP"
        }
    }

    public var pickerLabel: String {
        switch self {
        case .auto: return L10n.shared.tr(.commonAutomatic, fallback: "Automatic")
        case .quic: return "QUIC"
        case .tcp: return "TCP"
        }
    }
}

public enum RdpSecurityMode: String, Codable, CaseIterable, Hashable, Sendable {
    case any
    case nla
    case tls
    case rdp

    public var label: String {
        switch self {
        case .any: return L10n.shared.tr(.editorRdpSecAny, fallback: "Auto (Any)")
        case .nla: return "NLA (CredSSP)"
        case .tls: return "TLS"
        case .rdp: return L10n.shared.tr(.editorRdpSecStandard, fallback: "Standard RDP")
        }
    }
}

public enum SshAuthKind: String, Codable, CaseIterable, Hashable, Sendable {
    case privateKey
    case password

    public var label: String {
        switch self {
        case .privateKey: return L10n.shared.tr(.editorAuthPrivateKey, fallback: "Private Key (PEM)")
        case .password: return L10n.shared.common(.password, fallback: "Password")
        }
    }
}

/// Non-secret SSH jump-host metadata safe for storage in `catalog.json`.
/// All private keys, passphrases, and SSH passwords live exclusively in iOS Keychain (`SavedHostSecrets`).
public struct SshTunnelMetadata: Codable, Hashable, Sendable {
    public var enabled: Bool
    public var jumpHost: String
    public var jumpPort: UInt16
    public var username: String
    public var authMethod: SshAuthKind
    public var pinnedHostKeySha256: String?
    public var useKnownHosts: Bool

    public init(
        enabled: Bool = false,
        jumpHost: String = "",
        jumpPort: UInt16 = 22,
        username: String = "",
        authMethod: SshAuthKind = .privateKey,
        pinnedHostKeySha256: String? = nil,
        useKnownHosts: Bool = true
    ) {
        self.enabled = enabled
        self.jumpHost = jumpHost
        self.jumpPort = jumpPort == 0 ? 22 : jumpPort
        self.username = username
        self.authMethod = authMethod
        self.pinnedHostKeySha256 = pinnedHostKeySha256
        self.useKnownHosts = useKnownHosts
    }
}

/// Non-secret saved target metadata persisted to Application Support JSON.
/// NEVER stores access tokens, RDP/VNC passwords, or SSH private keys/passwords.
public struct SavedHostMetadata: Identifiable, Codable, Hashable, Sendable {
    public var id: String
    public var name: String
    public var description: String?
    public var `protocol`: RemoteProtocol
    public var hostname: String
    public var port: UInt16
    public var username: String?
    public var domain: String?
    public var rdpSecurity: RdpSecurityMode
    public var ignoreCert: Bool
    public var pinnedCertSha256: String?
    public var transportMode: NativeTransportPreference
    public var macAddress: String?
    public var wolBroadcast: String?
    public var width: UInt32?
    public var height: UInt32?
    public var dpi: UInt32?
    public var enableAudio: Bool
    public var enableMobileAbr: Bool
    public var sshTunnel: SshTunnelMetadata?
    public var tags: [String]
    public var createdAt: String
    public var updatedAt: String

    public init(
        id: String = UUID().uuidString.lowercased(),
        name: String,
        description: String? = nil,
        protocol: RemoteProtocol = .native,
        hostname: String,
        port: UInt16? = nil,
        username: String? = nil,
        domain: String? = nil,
        rdpSecurity: RdpSecurityMode = .any,
        ignoreCert: Bool = false,
        pinnedCertSha256: String? = nil,
        transportMode: NativeTransportPreference = .auto,
        macAddress: String? = nil,
        wolBroadcast: String? = nil,
        width: UInt32? = nil,
        height: UInt32? = nil,
        dpi: UInt32? = nil,
        enableAudio: Bool = true,
        enableMobileAbr: Bool = true,
        sshTunnel: SshTunnelMetadata? = nil,
        tags: [String] = [],
        createdAt: String = ISO8601DateFormatter().string(from: Date()),
        updatedAt: String = ISO8601DateFormatter().string(from: Date())
    ) {
        self.id = id
        self.name = name
        self.description = description
        self.`protocol` = `protocol`
        self.hostname = hostname
        self.port = port ?? `protocol`.defaultPort
        self.username = username
        self.domain = domain
        self.rdpSecurity = rdpSecurity
        self.ignoreCert = ignoreCert
        self.pinnedCertSha256 = pinnedCertSha256
        self.transportMode = transportMode
        self.macAddress = macAddress
        self.wolBroadcast = wolBroadcast
        self.width = width
        self.height = height
        self.dpi = dpi
        self.enableAudio = enableAudio
        self.enableMobileAbr = enableMobileAbr
        self.sshTunnel = sshTunnel
        self.tags = TailscaleClassifier.sanitizeTags(tags)
        self.createdAt = createdAt
        self.updatedAt = updatedAt
    }

    public var isSshTunneled: Bool {
        sshTunnel?.enabled == true
    }

    public var isTailscaleTarget: Bool {
        TailscaleClassifier.isTailscaleAddress(hostname)
    }

    public var hasValidWolMac: Bool {
        guard let mac = macAddress else { return false }
        return TailscaleClassifier.normalizeMacAddress(mac) != nil
    }

    public var endpointDisplay: String {
        "\(hostname):\(port)"
    }
}

/// Strictly Keychain-resident secrets for a single saved host.
/// Stored exclusively with `kSecAttrAccessibleWhenUnlockedThisDeviceOnly` and `kSecAttrSynchronizable = false`.
/// CustomStringConvertible and CustomDebugStringConvertible ALWAYS redact every secret field.
public struct SavedHostSecrets: Codable, Equatable, Sendable, CustomStringConvertible, CustomDebugStringConvertible {
    public static let maxSshPrivateKeyBytes = 1_048_576 // 1 MiB, matching versyxdesk-core

    public var passwordOrToken: String?
    public var sshPassword: String?
    public var sshPrivateKeyPem: String?
    public var sshKeyPassphrase: String?

    public init(
        passwordOrToken: String? = nil,
        sshPassword: String? = nil,
        sshPrivateKeyPem: String? = nil,
        sshKeyPassphrase: String? = nil
    ) {
        self.passwordOrToken = passwordOrToken?.isEmpty == true ? nil : passwordOrToken
        self.sshPassword = sshPassword?.isEmpty == true ? nil : sshPassword
        self.sshPrivateKeyPem = sshPrivateKeyPem?.isEmpty == true ? nil : sshPrivateKeyPem
        self.sshKeyPassphrase = sshKeyPassphrase?.isEmpty == true ? nil : sshKeyPassphrase
    }

    public var isEmpty: Bool {
        passwordOrToken == nil && sshPassword == nil && sshPrivateKeyPem == nil && sshKeyPassphrase == nil
    }

    public var hasAnySshSecret: Bool {
        sshPassword != nil || sshPrivateKeyPem != nil || sshKeyPassphrase != nil
    }

    public mutating func scrub() {
        passwordOrToken = nil
        sshPassword = nil
        sshPrivateKeyPem = nil
        sshKeyPassphrase = nil
    }

    public var description: String {
        debugDescription
    }

    public var debugDescription: String {
        "SavedHostSecrets(passwordOrToken: \(passwordOrToken == nil ? "nil" : "[REDACTED]"), sshPassword: \(sshPassword == nil ? "nil" : "[REDACTED]"), sshPrivateKeyPem: \(sshPrivateKeyPem == nil ? "nil" : "[REDACTED]"), sshKeyPassphrase: \(sshKeyPassphrase == nil ? "nil" : "[REDACTED]"))"
    }
}

/// Complete resolved connection spec passed across the FFI bridge to open a session.
/// Redacts all secrets in string/debug output.
public struct HostConnectionSpec: Equatable, Sendable, CustomStringConvertible, CustomDebugStringConvertible {
    public var host: SavedHostMetadata
    public var secrets: SavedHostSecrets
    public var clientName: String
    public var hardwareVideoH264: Bool
    public var hardwareVideoHevc: Bool
    public var autoReconnect: Bool
    public var enableTouchInput: Bool
    public var enableGamepad: Bool

    public init(
        host: SavedHostMetadata,
        secrets: SavedHostSecrets,
        clientName: String = "VersyxDesk iOS",
        hardwareVideoH264: Bool = true,
        hardwareVideoHevc: Bool = true,
        autoReconnect: Bool = true,
        enableTouchInput: Bool = true,
        enableGamepad: Bool = false
    ) {
        self.host = host
        self.secrets = secrets
        self.clientName = clientName
        self.hardwareVideoH264 = hardwareVideoH264
        self.hardwareVideoHevc = hardwareVideoHevc
        self.autoReconnect = autoReconnect
        self.enableTouchInput = enableTouchInput
        self.enableGamepad = enableGamepad
    }

    public var description: String { debugDescription }
    public var debugDescription: String {
        "HostConnectionSpec(host: \(host.name) [\(host.endpointDisplay)], protocol: \(host.`protocol`), secrets: \(secrets.debugDescription))"
    }
}

/// Non-secret metadata for a paired Mobile AI Co-Pilot Companion Bridge desktop/server.
/// The Companion device token and optional SSH tunnel secrets live strictly in iOS Keychain
/// under `"companion.<id>"` (`kSecAttrAccessibleWhenUnlockedThisDeviceOnly`, non-sync) and are
/// NEVER exported inside `.vxdbackup` archives.
public struct SavedCompanionMetadata: Identifiable, Codable, Hashable, Sendable {
    public var id: String
    public var name: String
    public var host: String
    public var port: UInt16
    public var pinnedCertSha256: String
    public var deviceLabel: String?
    public var sshTunnel: SshTunnelMetadata?
    public var createdAt: String

    public init(
        id: String = UUID().uuidString.lowercased(),
        name: String,
        host: String,
        port: UInt16 = 4686,
        pinnedCertSha256: String,
        deviceLabel: String? = nil,
        sshTunnel: SshTunnelMetadata? = nil,
        createdAt: String = ISO8601DateFormatter().string(from: Date())
    ) {
        self.id = id
        self.name = name
        self.host = host
        self.port = port == 0 ? 4686 : port
        self.pinnedCertSha256 = pinnedCertSha256
        self.deviceLabel = deviceLabel
        self.sshTunnel = sshTunnel
        self.createdAt = createdAt
    }

    public var endpointDisplay: String {
        "\(host):\(port)"
    }
}

/// Strictly Keychain-resident secrets for a paired Mobile AI Co-Pilot Companion Bridge.
/// Always redacted in `description` / `debugDescription`.
public struct SavedCompanionSecrets: Codable, Equatable, Sendable, CustomStringConvertible, CustomDebugStringConvertible {
    public var deviceToken: String
    public var sshPassword: String?
    public var sshPrivateKeyPem: String?
    public var sshKeyPassphrase: String?

    public init(
        deviceToken: String,
        sshPassword: String? = nil,
        sshPrivateKeyPem: String? = nil,
        sshKeyPassphrase: String? = nil
    ) {
        self.deviceToken = deviceToken
        self.sshPassword = sshPassword?.isEmpty == true ? nil : sshPassword
        self.sshPrivateKeyPem = sshPrivateKeyPem?.isEmpty == true ? nil : sshPrivateKeyPem
        self.sshKeyPassphrase = sshKeyPassphrase?.isEmpty == true ? nil : sshKeyPassphrase
    }

    public mutating func scrub() {
        deviceToken = ""
        sshPassword = nil
        sshPrivateKeyPem = nil
        sshKeyPassphrase = nil
    }

    public var description: String { debugDescription }
    public var debugDescription: String {
        "SavedCompanionSecrets(deviceToken: [REDACTED], sshPassword: \(sshPassword == nil ? "nil" : "[REDACTED]"), sshPrivateKeyPem: \(sshPrivateKeyPem == nil ? "nil" : "[REDACTED]"), sshKeyPassphrase: \(sshKeyPassphrase == nil ? "nil" : "[REDACTED]"))"
    }
}

/// Global non-secret catalog persisted on disk alongside Keychain-resident secrets.
public struct MobileCatalogDocument: Codable, Equatable, Sendable {
    public var schemaVersion: Int
    public var hosts: [SavedHostMetadata]
    public var companions: [SavedCompanionMetadata]
    public var customKeyDeck: [ShortcutButtonModel]
    public var uiLanguageBcp47: String?
    public var groupByTag: Bool
    public var vaultBiometricLockEnabled: Bool
    public var vaultIdleTimeoutSeconds: Int
    public var disconnectOnVaultLock: Bool
    public var preferredTouchMode: TouchInputMode
    public var naturalScrolling: Bool
    public var autoSyncClipboard: Bool
    public var controllerFallbackToKeymap: Bool

    public init(
        schemaVersion: Int = 2,
        hosts: [SavedHostMetadata] = [],
        companions: [SavedCompanionMetadata] = [],
        customKeyDeck: [ShortcutButtonModel] = [],
        uiLanguageBcp47: String? = nil,
        groupByTag: Bool = false,
        vaultBiometricLockEnabled: Bool = false,
        vaultIdleTimeoutSeconds: Int = 300,
        disconnectOnVaultLock: Bool = false,
        preferredTouchMode: TouchInputMode = .trackpad,
        naturalScrolling: Bool = true,
        autoSyncClipboard: Bool = false,
        controllerFallbackToKeymap: Bool = true
    ) {
        self.schemaVersion = schemaVersion
        self.hosts = hosts
        self.companions = companions
        self.customKeyDeck = customKeyDeck
        self.uiLanguageBcp47 = uiLanguageBcp47
        self.groupByTag = groupByTag
        self.vaultBiometricLockEnabled = vaultBiometricLockEnabled
        self.vaultIdleTimeoutSeconds = vaultIdleTimeoutSeconds
        self.disconnectOnVaultLock = disconnectOnVaultLock
        self.preferredTouchMode = preferredTouchMode
        self.naturalScrolling = naturalScrolling
        self.autoSyncClipboard = autoSyncClipboard
        self.controllerFallbackToKeymap = controllerFallbackToKeymap
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.schemaVersion = try c.decodeIfPresent(Int.self, forKey: .schemaVersion) ?? 1
        self.hosts = try c.decodeIfPresent([SavedHostMetadata].self, forKey: .hosts) ?? []
        self.companions = try c.decodeIfPresent([SavedCompanionMetadata].self, forKey: .companions) ?? []
        self.customKeyDeck = try c.decodeIfPresent([ShortcutButtonModel].self, forKey: .customKeyDeck) ?? []
        self.uiLanguageBcp47 = try c.decodeIfPresent(String.self, forKey: .uiLanguageBcp47)
        self.groupByTag = try c.decodeIfPresent(Bool.self, forKey: .groupByTag) ?? false
        self.vaultBiometricLockEnabled = try c.decodeIfPresent(Bool.self, forKey: .vaultBiometricLockEnabled) ?? false
        self.vaultIdleTimeoutSeconds = try c.decodeIfPresent(Int.self, forKey: .vaultIdleTimeoutSeconds) ?? 300
        self.disconnectOnVaultLock = try c.decodeIfPresent(Bool.self, forKey: .disconnectOnVaultLock) ?? false
        self.preferredTouchMode = try c.decodeIfPresent(TouchInputMode.self, forKey: .preferredTouchMode) ?? .trackpad
        self.naturalScrolling = try c.decodeIfPresent(Bool.self, forKey: .naturalScrolling) ?? true
        self.autoSyncClipboard = try c.decodeIfPresent(Bool.self, forKey: .autoSyncClipboard) ?? false
        self.controllerFallbackToKeymap = try c.decodeIfPresent(Bool.self, forKey: .controllerFallbackToKeymap) ?? true
    }
}

/// Shared shortcut button model (mirrors Rust `MobileShortcutButton` / `KeyDeckEntry`).
public struct ShortcutButtonModel: Identifiable, Codable, Hashable, Sendable {
    public var id: String
    public var label: String
    public var keys: [String]
    public var detail: String?

    public init(id: String, label: String, keys: [String], detail: String? = nil) {
        self.id = id
        self.label = label
        self.keys = keys
        self.detail = detail
    }

    public var comboDisplay: String {
        keys.map { token in
            switch token.lowercased() {
            case "ctrl": return "Ctrl"
            case "alt": return "Alt"
            case "shift": return "Shift"
            case "win": return "Win"
            case "delete": return "Del"
            case "escape": return "Esc"
            case "tab": return "Tab"
            default: return token.count == 1 ? token.uppercased() : token.capitalized
            }
        }.joined(separator: "+")
    }

    public var isDestructiveCad: Bool {
        let lower = Set(keys.map { $0.lowercased() })
        return lower.contains("ctrl") && lower.contains("alt") && (lower.contains("delete") || lower.contains("del"))
    }
}

public enum TouchInputMode: String, Codable, CaseIterable, Hashable, Sendable {
    case trackpad
    case directTouch

    public var label: String {
        switch self {
        case .trackpad: return L10n.shared.tr(.inputTrackpad, fallback: "Trackpad")
        case .directTouch: return L10n.shared.tr(.inputDirectTouch, fallback: "Direct Touch")
        }
    }
}
