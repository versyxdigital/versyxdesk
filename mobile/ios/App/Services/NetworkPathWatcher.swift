import Foundation
import Network

/// Observes iOS `NWPathMonitor` network transitions (Wi-Fi <-> 5G/Mobile Data, Wired Ethernet,
/// Tailscale VPN utun, offline -> online) so live sessions immediately invoke
/// `session.setNetworkChanged()` on real interface/reachability transitions and optionally engage
/// mobile-data ABR. Instantiates a fresh `NWPathMonitor` per `start()` because cancelled Apple
/// `NWPathMonitor` instances cannot be restarted.
final class NetworkPathWatcher: @unchecked Sendable {
    struct PathSnapshot: Equatable, Sendable {
        let isSatisfied: Bool
        let isCellular: Bool
        let isWiFi: Bool
        let isWiredEthernet: Bool
        let isExpensive: Bool
        let isConstrained: Bool

        var wantsMobileDataAbr: Bool {
            isSatisfied && isCellular && !isWiFi && !isWiredEthernet
        }

        func hasTransportTransition(from previous: PathSnapshot) -> Bool {
            guard isSatisfied else { return false }
            if !previous.isSatisfied { return true }
            return isCellular != previous.isCellular
                || isWiFi != previous.isWiFi
                || isWiredEthernet != previous.isWiredEthernet
        }
    }

    private let queue = DispatchQueue(label: "digital.versyx.networkpath", qos: .utility)
    private let lock = NSLock()
    private var monitor: NWPathMonitor?
    private var lastSnapshot: PathSnapshot?
    private let onTransition: @Sendable (_ snapshot: PathSnapshot, _ isInitial: Bool, _ shouldRebindTransport: Bool) -> Void

    init(
        onTransition: @escaping @Sendable (_ snapshot: PathSnapshot, _ isInitial: Bool, _ shouldRebindTransport: Bool) -> Void
    ) {
        self.onTransition = onTransition
    }

    deinit {
        stop()
    }

    func start() {
        lock.lock()
        guard monitor == nil else {
            lock.unlock()
            return
        }
        let freshMonitor = NWPathMonitor()
        monitor = freshMonitor
        lastSnapshot = nil
        lock.unlock()

        freshMonitor.pathUpdateHandler = { [weak self] path in
            guard let self else { return }
            let next = PathSnapshot(
                isSatisfied: path.status == .satisfied,
                isCellular: path.usesInterfaceType(.cellular),
                isWiFi: path.usesInterfaceType(.wifi),
                isWiredEthernet: path.usesInterfaceType(.wiredEthernet),
                isExpensive: path.isExpensive,
                isConstrained: path.isConstrained
            )
            self.lock.lock()
            let previous = self.lastSnapshot
            self.lastSnapshot = next
            self.lock.unlock()

            if let previous {
                if previous != next {
                    let shouldRebind = next.hasTransportTransition(from: previous)
                    self.onTransition(next, false, shouldRebind)
                }
            } else {
                self.onTransition(next, true, false)
            }
        }
        freshMonitor.start(queue: queue)
    }

    func stop() {
        lock.lock()
        let active = monitor
        monitor = nil
        lastSnapshot = nil
        lock.unlock()
        active?.cancel()
    }
}
