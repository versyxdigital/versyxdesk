import Foundation

/// Tailscale CGNAT (`100.64.0.0/10`), IP/port, and Wake-on-LAN MAC address helpers.
public enum TailscaleClassifier {
    /// Curated Tailscale IP presets & helper templates surfaced inside Add/Edit Target on iOS
    /// (since iOS sandboxed apps cannot spawn the desktop `tailscale status` CLI).
    public struct TailscalePreset: Identifiable, Hashable, Sendable {
        public let id: String
        public let label: String
        public let addressHint: String
        public let detail: String

        public init(id: String, label: String, addressHint: String, detail: String) {
            self.id = id
            self.label = label
            self.addressHint = addressHint
            self.detail = detail
        }
    }

    public static let defaultPresets: [TailscalePreset] = [
        TailscalePreset(
            id: "ts-cgnat",
            label: "Tailscale IPv4",
            addressHint: "100.64.",
            detail: "100.64.0.0/10 CGNAT"
        ),
        TailscalePreset(
            id: "ts-magicdns",
            label: "MagicDNS",
            addressHint: ".ts.net",
            detail: "host.tailnet.ts.net"
        )
    ]

    /// Returns `true` when `host` is a Tailscale CGNAT IPv4 (`100.64.0.0` – `100.127.255.255`),
    /// Tailscale IPv6 ULA (`fd7a:115c:a1e0::/48`), or `.ts.net` MagicDNS hostname.
    public static func isTailscaleAddress(_ rawHost: String) -> Bool {
        let host = stripBrackets(rawHost).lowercased()
        if host.isEmpty { return false }
        if host.hasSuffix(".ts.net") { return true }
        if host.hasPrefix("fd7a:115c:a1e0:") { return true }

        let octets = host.split(separator: ".", omittingEmptySubsequences: false)
        guard octets.count == 4,
              let a = UInt8(octets[0]),
              let b = UInt8(octets[1]),
              UInt8(octets[2]) != nil,
              UInt8(octets[3]) != nil
        else {
            return false
        }
        return a == 100 && (64...127).contains(b)
    }

    /// Returns `true` when `host` is an RFC-1918 private LAN IPv4 or `.local` Bonjour hostname.
    public static func isPrivateLanAddress(_ rawHost: String) -> Bool {
        let host = stripBrackets(rawHost).lowercased()
        if host.hasSuffix(".local") { return true }
        let octets = host.split(separator: ".", omittingEmptySubsequences: false)
        guard octets.count == 4,
              let a = UInt8(octets[0]),
              let b = UInt8(octets[1]),
              UInt8(octets[2]) != nil,
              UInt8(octets[3]) != nil
        else {
            return false
        }
        if a == 10 { return true }
        if a == 172 && (16...31).contains(b) { return true }
        if a == 192 && b == 168 { return true }
        return false
    }

    /// Normalizes a MAC address (`AA:BB:CC:DD:EE:FF`, `aa-bb-...`, or 12 hex chars) or returns `nil`.
    public static func normalizeMacAddress(_ raw: String) -> String? {
        let hex = raw.trimmingCharacters(in: .whitespacesAndNewlines)
            .filter { $0 != ":" && $0 != "-" && $0 != "." && $0 != " " }
            .uppercased()
        guard hex.count == 12, hex.allSatisfy({ $0.isHexDigit }) else {
            return nil
        }
        var parts: [String] = []
        parts.reserveCapacity(6)
        var idx = hex.startIndex
        for _ in 0..<6 {
            let next = hex.index(idx, offsetBy: 2)
            parts.append(String(hex[idx..<next]))
            idx = next
        }
        return parts.joined(separator: ":")
    }

    /// Normalizes a SHA-256 certificate fingerprint (optional `SHA256:` prefix / colons / spaces)
    /// into 64 lowercase hex characters, or returns `nil` if malformed.
    public static func normalizeSha256Hex(_ raw: String) -> String? {
        var trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmed.lowercased().hasPrefix("sha256:") {
            trimmed = String(trimmed.dropFirst(7))
        }
        let hex = trimmed
            .filter { $0 != ":" && $0 != " " && $0 != "-" }
            .lowercased()
        guard hex.count == 64, hex.allSatisfy({ $0.isHexDigit }) else {
            return nil
        }
        return hex
    }

    public static func stripBrackets(_ host: String) -> String {
        let trimmed = host.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmed.hasPrefix("["), trimmed.hasSuffix("]"), trimmed.count >= 2 {
            return String(trimmed.dropFirst().dropLast()).trimmingCharacters(in: .whitespacesAndNewlines)
        }
        return trimmed
    }

    /// Sanitizes and deduplicates tag strings (trimmed, max 32 chars each, case-insensitive dedupe).
    public static func sanitizeTags(_ rawTags: [String]) -> [String] {
        var seen: Set<String> = []
        var out: [String] = []
        for raw in rawTags {
            let cleaned = raw
                .trimmingCharacters(in: .whitespacesAndNewlines)
                .trimmingCharacters(in: CharacterSet(charactersIn: "#"))
            guard !cleaned.isEmpty else { continue }
            let bounded = String(cleaned.prefix(32))
            let key = bounded.lowercased()
            if seen.insert(key).inserted {
                out.append(bounded)
            }
            if out.count >= 16 { break }
        }
        return out
    }
}
