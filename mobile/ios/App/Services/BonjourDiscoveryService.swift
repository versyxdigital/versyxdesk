import Combine
import Foundation
import Network
import VersyxDeskLogic

/// Native iOS Bonjour (`NWBrowser`) discovery service for `_versyxdesk._tcp` LAN hosts.
/// Triggers Apple's `NSLocalNetworkUsageDescription` consent cleanly and resolves advertised TXT
/// metadata (`v`, `fp`, `quic`, `name`) plus concrete LAN IP/port endpoints.
@MainActor
final class BonjourDiscoveryService: ObservableObject {
    @Published private(set) var discoveredHosts: [DiscoveredHostModel] = []
    @Published private(set) var isScanning: Bool = false
    @Published private(set) var errorMessage: String?

    private var browser: NWBrowser?
    private let queue = DispatchQueue(label: "digital.versyx.bonjour", qos: .userInitiated)
    private var resolvedByName: [String: DiscoveredHostModel] = [:]
    private var activeResolutions: [String: NWConnection] = [:]

    func startScanning() {
        stopScanning()
        isScanning = true
        errorMessage = nil
        resolvedByName.removeAll()
        discoveredHosts = []

        let params = NWParameters()
        params.includePeerToPeer = false
        let descriptor = NWBrowser.Descriptor.bonjourWithTXTRecord(type: "_versyxdesk._tcp", domain: nil)
        let newBrowser = NWBrowser(for: descriptor, using: params)

        newBrowser.stateUpdateHandler = { [weak self] state in
            Task { @MainActor [weak self] in
                guard let self else { return }
                switch state {
                case .failed(let error):
                    self.errorMessage = "Local network discovery failed: \(error.localizedDescription)"
                    self.isScanning = false
                case .cancelled:
                    self.isScanning = false
                default:
                    break
                }
            }
        }

        newBrowser.browseResultsChangedHandler = { [weak self] results, _ in
            Task { @MainActor [weak self] in
                self?.handleBrowseResults(results)
            }
        }

        browser = newBrowser
        newBrowser.start(queue: queue)
    }

    func stopScanning() {
        browser?.cancel()
        browser = nil
        for (_, conn) in activeResolutions {
            conn.cancel()
        }
        activeResolutions.removeAll()
        isScanning = false
    }

    private func handleBrowseResults(_ results: Set<NWBrowser.Result>) {
        var activeNames = Set<String>()

        for result in results {
            guard case .service(let name, let type, let domain, _) = result.endpoint else {
                continue
            }
            activeNames.insert(name)

            var txtDict: [String: String] = [:]
            if case .bonjour(let record) = result.metadata {
                txtDict = record.dictionary
            }

            let displayName = txtDict["name"]?.trimmingCharacters(in: .whitespacesAndNewlines)
            let finalName = (displayName?.isEmpty == false) ? displayName! : name
            let hostVersion = txtDict["v"]
            let certFpPrefix = txtDict["fp"]
            let quicEnabled = txtDict["quic"] != "0"

            if resolvedByName[name] == nil {
                // Seed immediate placeholder entry while resolving concrete IPv4/IPv6 + port.
                let fallbackHost = "\(name).\(domain.isEmpty ? "local" : domain)"
                    .trimmingCharacters(in: CharacterSet(charactersIn: "."))
                resolvedByName[name] = DiscoveredHostModel(
                    source: .lan,
                    name: finalName,
                    hostname: fallbackHost,
                    ip: fallbackHost,
                    port: 4685,
                    hostVersion: hostVersion,
                    certFpPrefix: certFpPrefix,
                    quicEnabled: quicEnabled,
                    online: true,
                    hostReady: true
                )
                resolveServiceEndpoint(
                    key: name,
                    endpoint: .service(name: name, type: type, domain: domain, interface: nil),
                    displayName: finalName,
                    hostVersion: hostVersion,
                    certFpPrefix: certFpPrefix,
                    quicEnabled: quicEnabled
                )
            }
        }

        for existing in Array(resolvedByName.keys) where !activeNames.contains(existing) {
            resolvedByName.removeValue(forKey: existing)
            activeResolutions.removeValue(forKey: existing)?.cancel()
        }

        discoveredHosts = resolvedByName.values.sorted {
            $0.name.localizedCaseInsensitiveCompare($1.name) == .orderedAscending
        }
    }

    private func resolveServiceEndpoint(
        key: String,
        endpoint: NWEndpoint,
        displayName: String,
        hostVersion: String?,
        certFpPrefix: String?,
        quicEnabled: Bool
    ) {
        activeResolutions[key]?.cancel()
        let connection = NWConnection(to: endpoint, using: .tcp)
        activeResolutions[key] = connection

        connection.stateUpdateHandler = { [weak self] state in
            switch state {
            case .ready:
                let resolvedEndpoint = connection.currentPath?.remoteEndpoint
                // Cancel the probe socket immediately on `queue` regardless of `self` lifetime.
                connection.cancel()
                if case .hostPort(let host, let port) = resolvedEndpoint {
                    let ipString = Self.extractHostString(host)
                    let portValue = port.rawValue
                    Task { @MainActor [weak self] in
                        guard let self else { return }
                        self.resolvedByName[key] = DiscoveredHostModel(
                            source: .lan,
                            name: displayName,
                            hostname: ipString,
                            ip: ipString,
                            port: portValue,
                            hostVersion: hostVersion,
                            certFpPrefix: certFpPrefix,
                            quicEnabled: quicEnabled,
                            online: true,
                            hostReady: true
                        )
                        self.discoveredHosts = self.resolvedByName.values.sorted {
                            $0.name.localizedCaseInsensitiveCompare($1.name) == .orderedAscending
                        }
                        self.activeResolutions.removeValue(forKey: key)
                    }
                } else {
                    Task { @MainActor [weak self] in
                        self?.activeResolutions.removeValue(forKey: key)
                    }
                }
            case .failed, .cancelled:
                Task { @MainActor [weak self] in
                    self?.activeResolutions.removeValue(forKey: key)
                }
            default:
                break
            }
        }
        connection.start(queue: queue)
    }

    private nonisolated static func extractHostString(_ host: NWEndpoint.Host) -> String {
        switch host {
        case .ipv4(let addr):
            return stripInterfaceScope("\(addr)")
        case .ipv6(let addr):
            return stripInterfaceScope("\(addr)")
        case .name(let name, _):
            return name
        @unknown default:
            return "\(host)"
        }
    }

    private nonisolated static func stripInterfaceScope(_ raw: String) -> String {
        if let pct = raw.firstIndex(of: "%") {
            return String(raw[..<pct])
        }
        return raw
    }
}
