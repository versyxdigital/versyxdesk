import Foundation

/// Thin localization helper wired to `versyxdesk-mobile-core`'s 12-locale catalog (`i18n_t`)
/// with graceful English fallbacks for Milestone 26 mobile-specific strings.
/// Milestone 27 Item 3 expands mobile-specific keys across all 12 production locales in one pass.
public final class L10n: @unchecked Sendable {
    public typealias CoreLookup = @Sendable (_ localeBcp47: String, _ key: String) -> String?
    public typealias CoreFormatLookup = @Sendable (_ localeBcp47: String, _ key: String, _ args: [(String, String)]) -> String?

    private let lock = NSLock()
    private var activeLocaleBcp47: String = "en"
    private var lookup: CoreLookup?
    private var formatLookup: CoreFormatLookup?

    public static let shared = L10n()

    public init(
        localeBcp47: String = "en",
        lookup: CoreLookup? = nil,
        formatLookup: CoreFormatLookup? = nil
    ) {
        self.activeLocaleBcp47 = localeBcp47
        self.lookup = lookup
        self.formatLookup = formatLookup
    }

    public var currentLocale: String {
        lock.lock()
        defer { lock.unlock() }
        return activeLocaleBcp47
    }

    public func configure(
        localeBcp47: String,
        lookup: CoreLookup? = nil,
        formatLookup: CoreFormatLookup? = nil
    ) {
        lock.lock()
        defer { lock.unlock() }
        self.activeLocaleBcp47 = localeBcp47.isEmpty ? "en" : localeBcp47
        if let lookup { self.lookup = lookup }
        if let formatLookup { self.formatLookup = formatLookup }
    }

    public func setLocale(_ localeBcp47: String) {
        lock.lock()
        defer { lock.unlock() }
        self.activeLocaleBcp47 = localeBcp47.isEmpty ? "en" : localeBcp47
    }

    /// Resolves `key` through `versyxdesk-mobile-core` if registered, otherwise returns `fallback`.
    public func tr(_ key: String, fallback: String) -> String {
        lock.lock()
        let locale = activeLocaleBcp47
        let fn = lookup
        lock.unlock()
        if let resolved = fn?(locale, key), !resolved.isEmpty {
            return resolved
        }
        return fallback
    }

    /// Resolves and interpolates named `{placeholder}` tokens single-pass.
    public func trFmt(_ key: String, fallback: String, args: [(String, String)]) -> String {
        lock.lock()
        let locale = activeLocaleBcp47
        let fn = formatLookup
        lock.unlock()
        if let resolved = fn?(locale, key, args), !resolved.isEmpty {
            return resolved
        }
        return Self.interpolate(template: fallback, args: args)
    }

    /// Single-pass `{name}` placeholder replacement preventing recursive expansion of arg values.
    public static func interpolate(template: String, args: [(String, String)]) -> String {
        guard !args.isEmpty else { return template }
        var map: [String: String] = [:]
        map.reserveCapacity(args.count)
        for (k, v) in args {
            map[k] = v
        }
        var out = ""
        out.reserveCapacity(template.count)
        var idx = template.startIndex
        while idx < template.endIndex {
            let ch = template[idx]
            if ch == "{", let close = template[idx...].firstIndex(of: "}") {
                let nameStart = template.index(after: idx)
                let name = String(template[nameStart..<close])
                if let replacement = map[name] {
                    out.append(replacement)
                    idx = template.index(after: close)
                    continue
                }
            }
            out.append(ch)
            idx = template.index(after: idx)
        }
        return out
    }
}
