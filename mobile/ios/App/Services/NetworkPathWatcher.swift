import Foundation
import Network

/// Observes iOS `NWPathMonitor` network transitions (Wi-Fi <-> 5G/Cellular, Tailscale VPN utun,
/// offline -> online) so live sessions immediately invoke `session.setNetworkChanged()` and
/// optionally engage cellular low-bandwidth ABR. Instantiates a fresh `NWPathMonitor` per `start()`
/// because cancelled Apple `NWPathMonitor` instances cannot be restarted.
final class NetworkPathWatcher: @unchecked Sendable {
    struct PathSnapshot: Equatable, Sendable {
        let isSatisfied: Bool
        let isCellular: Bool
        let isWiFi: Bool
        let isExpensive: Bool
        let isConstrained: Bool
    }

    private let queue = DispatchQueue(label: "digital.versyx.networkpath", qos: .utility)
    private let lock = NSLock()
    private var monitor: NWPathMonitor?
    private var lastSnapshot: PathSnapshot?
    private let onTransition: @Sendable (_ snapshot: PathSnapshot, _ isInitial: Bool) -> Void

    init(onTransition: @escaping @Sendable (_ snapshot: PathSnapshot, _ isInitial: Bool) -> Void) {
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
                isExpensive: path.isExpensive,
                isConstrained: path.isConstrained
            )
            self.lock.lock()
            let previous = self.lastSnapshot
            self.lastSnapshot = next
            self.lock.unlock()

            if let previous {
                if previous != next {
                    self.onTransition(next, false)
                }
            } else {
                self.onTransition(next, true)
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
