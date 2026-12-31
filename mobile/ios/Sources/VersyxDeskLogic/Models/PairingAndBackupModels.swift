import Foundation

public enum ScopedTokenRole: String, Codable, Hashable, Sendable {
    case owner
    case supportGuest
    case aiAgent
    case viewOnly
    case custom

    public var displayBadge: String {
        switch self {
        case .owner: return L10n.shared.common(.roleOwner, fallback: "Owner")
        case .supportGuest: return L10n.shared.common(.roleSupportGuest, fallback: "Support Guest")
        case .aiAgent: return L10n.shared.common(.roleAiAgent, fallback: "AI Agent")
        case .viewOnly: return L10n.shared.common(.roleViewOnly, fallback: "View-Only")
        case .custom: return L10n.shared.common(.roleCustom, fallback: "Custom")
        }
    }

    public var isRestricted: Bool {
        self != .owner
    }
}

/// Parsed `versyxdesk://pair?...` host pairing draft. Redacts `token` in all string output.
public struct ParsedHostPairing: Equatable, Sendable, CustomStringConvertible, CustomDebugStringConvertible {
    public var host: String
    public var port: UInt16
    public var name: String?
    public var token: String?
    public var fingerprintSha256: String?
    public var role: ScopedTokenRole?
    public var expiresAtUnix: Int64?

    public init(
        host: String,
        port: UInt16,
        name: String? = nil,
        token: String? = nil,
        fingerprintSha256: String? = nil,
        role: ScopedTokenRole? = nil,
        expiresAtUnix: Int64? = nil
    ) {
        self.host = host
        self.port = port
        self.name = name
        self.token = token
        self.fingerprintSha256 = fingerprintSha256
        self.role = role
        self.expiresAtUnix = expiresAtUnix
    }

    public func isExpired(now: Date = Date()) -> Bool {
        guard let exp = expiresAtUnix else { return false }
        return Int64(now.timeIntervalSince1970) >= exp
    }

    public func remainingSeconds(now: Date = Date()) -> Int64? {
        guard let exp = expiresAtUnix else { return nil }
        return exp - Int64(now.timeIntervalSince1970)
    }

    public func expiryBadgeText(now: Date = Date()) -> String? {
        guard let remaining = remainingSeconds(now: now) else { return nil }
        if remaining <= 0 {
            return L10n.shared.tr(.editorExpiryExpired, fallback: "Expired link")
        }
        if remaining < 60 {
            return L10n.shared.trFmt(
                .editorExpirySecs,
                fallback: "Expires in {seconds}s",
                args: [("seconds", String(remaining))]
            )
        }
        if remaining < 3600 {
            return L10n.shared.trFmt(
                .editorExpiryMins,
                fallback: "Expires in {minutes}m",
                args: [("minutes", String(remaining / 60))]
            )
        }
        let hours = remaining / 3600
        let mins = (remaining % 3600) / 60
        if mins > 0 {
            return L10n.shared.trFmt(
                .editorExpiryHoursMins,
                fallback: "Expires in {hours}h {minutes}m",
                args: [("hours", String(hours)), ("minutes", String(mins))]
            )
        }
        return L10n.shared.trFmt(
            .editorExpiryHours,
            fallback: "Expires in {hours}h",
            args: [("hours", String(hours))]
        )
    }

    public var description: String { debugDescription }
    public var debugDescription: String {
        "ParsedHostPairing(host: \(host):\(port), name: \(name ?? "nil"), token: \(token == nil ? "nil" : "[REDACTED]"), fp: \(fingerprintSha256 ?? "nil"), role: \(role?.rawValue ?? "nil"), exp: \(expiresAtUnix.map(String.init) ?? "nil"))"
    }
}

/// Parsed `versyxdesk://companion?...` pairing payload (architectural seam ready for Milestone 27).
public struct ParsedCompanionPairing: Equatable, Sendable, CustomStringConvertible, CustomDebugStringConvertible {
    public var host: String
    public var port: UInt16
    public var fingerprintSha256: String
    public var token: String
    public var name: String?
    public var device: String?
    public var version: UInt8
    public var tunnelSsh: Bool

    public init(
        host: String,
        port: UInt16,
        fingerprintSha256: String,
        token: String,
        name: String? = nil,
        device: String? = nil,
        version: UInt8 = 1,
        tunnelSsh: Bool = false
    ) {
        self.host = host
        self.port = port
        self.fingerprintSha256 = fingerprintSha256
        self.token = token
        self.name = name
        self.device = device
        self.version = version
        self.tunnelSsh = tunnelSsh
    }

    public var description: String { debugDescription }
    public var debugDescription: String {
        "ParsedCompanionPairing(host: \(host):\(port), name: \(name ?? "nil"), token: [REDACTED], v: \(version), ssh: \(tunnelSsh))"
    }
}

public enum ParsedVersyxUri: Equatable, Sendable {
    case host(ParsedHostPairing)
    case companion(ParsedCompanionPairing)
}

public enum BackupImportModeChoice: String, CaseIterable, Hashable, Sendable {
    case merge
    case replace

    public var label: String {
        switch self {
        case .merge: return L10n.shared.tr(.backupModeMerge, fallback: "Merge")
        case .replace: return L10n.shared.tr(.backupModeReplace, fallback: "Replace")
        }
    }
}

public struct BackupHostEntryModel: Equatable, Sendable, CustomStringConvertible, CustomDebugStringConvertible {
    public var metadata: SavedHostMetadata
    public var secrets: SavedHostSecrets

    public init(metadata: SavedHostMetadata, secrets: SavedHostSecrets) {
        self.metadata = metadata
        self.secrets = secrets
    }

    public var description: String { debugDescription }
    public var debugDescription: String {
        "BackupHostEntryModel(host: \(metadata.name) [\(metadata.endpointDisplay)], secrets: \(secrets.debugDescription))"
    }
}

public struct BackupImportBundle: Equatable, Sendable, CustomStringConvertible, CustomDebugStringConvertible {
    public var createdAt: String
    public var appVersion: String
    public var hostsCount: UInt32
    public var hostsWithSecrets: UInt32
    public var playbooksCount: UInt32
    public var includesHostSecrets: Bool
    public var skippedSandboxHosts: UInt32
    public var hosts: [BackupHostEntryModel]
    public var keyDeck: [ShortcutButtonModel]
    public var uiLanguage: String?

    public init(
        createdAt: String,
        appVersion: String,
        hostsCount: UInt32,
        hostsWithSecrets: UInt32,
        playbooksCount: UInt32,
        includesHostSecrets: Bool,
        skippedSandboxHosts: UInt32,
        hosts: [BackupHostEntryModel],
        keyDeck: [ShortcutButtonModel],
        uiLanguage: String?
    ) {
        self.createdAt = createdAt
        self.appVersion = appVersion
        self.hostsCount = hostsCount
        self.hostsWithSecrets = hostsWithSecrets
        self.playbooksCount = playbooksCount
        self.includesHostSecrets = includesHostSecrets
        self.skippedSandboxHosts = skippedSandboxHosts
        self.hosts = hosts
        self.keyDeck = keyDeck
        self.uiLanguage = uiLanguage
    }

    public var description: String { debugDescription }
    public var debugDescription: String {
        "BackupImportBundle(createdAt: \(createdAt), appVersion: \(appVersion), hosts: \(hostsCount), withSecrets: \(hostsWithSecrets), keyDeck: \(keyDeck.count), skippedSandbox: \(skippedSandboxHosts))"
    }
}

public struct BackupExportPayload: Equatable, Sendable, CustomStringConvertible, CustomDebugStringConvertible {
    public var includeHostSecrets: Bool
    public var hosts: [BackupHostEntryModel]
    public var keyDeck: [ShortcutButtonModel]
    public var uiLanguage: String?

    public init(
        includeHostSecrets: Bool,
        hosts: [BackupHostEntryModel],
        keyDeck: [ShortcutButtonModel],
        uiLanguage: String?
    ) {
        self.includeHostSecrets = includeHostSecrets
        self.hosts = hosts
        self.keyDeck = keyDeck
        self.uiLanguage = uiLanguage
    }

    public var description: String { debugDescription }
    public var debugDescription: String {
        "BackupExportPayload(includeHostSecrets: \(includeHostSecrets), hosts: \(hosts.count), keyDeck: \(keyDeck.count))"
    }
}
