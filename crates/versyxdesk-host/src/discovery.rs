use crate::SharedHostState;
use std::io::ErrorKind;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use tokio::net::UdpSocket as TokioUdpSocket;
use tokio::sync::watch;
use versyxdesk_core::desktop::discovery::{
    MAX_MDNS_RECV_PACKET_BYTES, MDNS_MULTICAST_V4, MDNS_PORT, MDNS_SERVICE_TYPE, MdnsServiceRecord,
    bind_mdns_multicast_socket, build_mdns_local_hostname, build_mdns_service_announcement,
    cert_fingerprint_prefix16, detect_primary_lan_ipv4, is_discoverable_lan_ipv4,
    parse_mdns_query_for_host, sanitize_mdns_instance_label,
};

const MDNS_RECORD_TTL_SECS: u32 = 120;
const MDNS_MULTICAST_REPLY_MIN_INTERVAL: Duration = Duration::from_millis(250);
const MDNS_UNICAST_REPLY_MIN_INTERVAL: Duration = Duration::from_millis(100);
const MDNS_IP_RECHECK_MIN_INTERVAL: Duration = Duration::from_secs(2);
const MDNS_RETRY_BACKOFF: Duration = Duration::from_secs(15);
/// RFC 6762 §17 allows LAN mDNS datagrams up to 9000 bytes; size the recv buffer above that so
/// unrelated large Bonjour/printer packets are drained cleanly instead of raising `WSAEMSGSIZE`.
const MDNS_RECV_BUF_BYTES: usize = 9216;
const WSAECONNRESET_RAW: i32 = 10054;
const WSAEMSGSIZE_RAW: i32 = 10040;

/// Determines the RFC 1918 / link-local IPv4 address eligible for LAN mDNS advertisement.
/// Returns `None` for loopback binds (`127.0.0.1` / `::1`), IPv6-only binds (Windows
/// `TcpListener::bind("[::]:port")` defaults to `IPV6_V6ONLY=1` so an IPv4 advertisement would be
/// unreachable), or public/non-LAN addresses so local test hosts and WAN-only binds NEVER broadcast
/// on `224.0.0.251:5353`.
pub fn resolve_advertised_lan_ipv4(listen_addr: SocketAddr) -> Option<Ipv4Addr> {
    match listen_addr.ip() {
        IpAddr::V4(v4) if v4.is_loopback() => None,
        IpAddr::V4(v4) if is_discoverable_lan_ipv4(v4) => Some(v4),
        IpAddr::V4(v4) if v4.is_unspecified() => detect_primary_lan_ipv4(),
        IpAddr::V4(_) | IpAddr::V6(_) => None,
    }
}

/// Returns true for transient Winsock / POSIX UDP datagram receive errors that must NOT tear down
/// the bound mDNS socket or emit a `TTL=0` goodbye (`WSAECONNRESET` from ICMP Port Unreachable
/// after a unicast reply to a closed ephemeral port, `WSAEMSGSIZE` on oversized unrelated packets,
/// `WouldBlock`, or `Interrupted`).
pub(crate) fn is_transient_udp_recv_error(err: &std::io::Error) -> bool {
    matches!(
        err.kind(),
        ErrorKind::ConnectionReset | ErrorKind::WouldBlock | ErrorKind::Interrupted
    ) || matches!(
        err.raw_os_error(),
        Some(WSAECONNRESET_RAW | WSAEMSGSIZE_RAW)
    )
}

/// Only emit unicast mDNS replies to discoverable private LAN or loopback IPv4 peers, preventing
/// off-LAN reflection/amplification if packets ever cross a routed boundary.
pub(crate) fn is_allowed_unicast_source(src: SocketAddr) -> bool {
    match src.ip() {
        IpAddr::V4(v4) => is_discoverable_lan_ipv4(v4) || v4.is_loopback(),
        IpAddr::V6(_) => false,
    }
}

pub fn build_host_mdns_record(
    host_name: &str,
    lan_ip: Ipv4Addr,
    listen_port: u16,
    host_version: &str,
    cert_fp: &str,
    quic_enabled: bool,
) -> MdnsServiceRecord {
    let instance_name = sanitize_mdns_instance_label(host_name);
    let hostname_local = build_mdns_local_hostname(&instance_name);
    let cert_fp_prefix = cert_fingerprint_prefix16(cert_fp).unwrap_or_default();
    MdnsServiceRecord {
        instance_name,
        hostname_local,
        ip: lan_ip,
        port: listen_port,
        host_version: host_version.to_string(),
        cert_fp_prefix,
        quic_enabled,
    }
}

async fn wait_backoff_or_signal(
    shared: &SharedHostState,
    shutdown_rx: &mut watch::Receiver<bool>,
    duration: Duration,
) {
    let notified = shared.discovery_notify.notified();
    tokio::pin!(notified);
    notified.as_mut().enable();
    if *shutdown_rx.borrow() || !shared.allow_discovery.load(Ordering::Acquire) {
        return;
    }
    tokio::select! {
        _ = shutdown_rx.changed() => {}
        _ = &mut notified => {}
        _ = tokio::time::sleep(duration) => {}
    }
}

/// Spawns a zero-idle-CPU Tokio IOCP mDNS responder task for `_versyxdesk._tcp.local.`.
///
/// Security & power invariants:
/// - Never binds UDP 5353 or sends multicast packets when bound to loopback (`127.0.0.1` / `::1`)
///   or IPv6-only sockets.
/// - Parks at 0.0% idle CPU / 0 wakeups/sec via `discovery_notify` when `allow_discovery == false`
///   and via IOCP `UdpSocket::recv_from` when enabled.
/// - Advertises ONLY host name, LAN IP, port, version, and 16-hex TLS fingerprint prefix — NEVER
///   access tokens, monitor lists, or credentials.
/// - Emits an RFC 6762 goodbye (`TTL = 0`) ONLY when toggled off or shutting down cleanly (never
///   on transient socket errors).
pub fn spawn_host_mdns_task(
    rt: &tokio::runtime::Runtime,
    shared: Arc<SharedHostState>,
    shutdown_rx: watch::Receiver<bool>,
) -> Option<tokio::task::JoinHandle<()>> {
    if shared.listen_addr.ip().is_loopback() || shared.listen_addr.is_ipv6() {
        tracing::debug!(
            "Skipping LAN mDNS responder on non-IPv4/loopback bind {}",
            shared.listen_addr
        );
        return None;
    }
    Some(rt.spawn(run_host_mdns_loop(shared, shutdown_rx)))
}

async fn run_host_mdns_loop(
    shared: Arc<SharedHostState>,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    let multicast_dest = SocketAddr::V4(SocketAddrV4::new(MDNS_MULTICAST_V4, MDNS_PORT));
    let mut logged_bind_failure = false;
    let mut logged_no_lan_ip = false;

    while !*shutdown_rx.borrow() {
        // 1. Park completely at 0 wakeups/sec while LAN discovery is disabled.
        if !shared.allow_discovery.load(Ordering::Acquire) {
            let notified = shared.discovery_notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if *shutdown_rx.borrow() || shared.allow_discovery.load(Ordering::Acquire) {
                continue;
            }
            tokio::select! {
                _ = shutdown_rx.changed() => {}
                _ = &mut notified => {}
            }
            continue;
        }

        // 2. Resolve private LAN IPv4; if offline/disconnected or bound to a non-LAN IP (e.g.
        //    Tailscale), log once and wait passively before retrying.
        let Some(lan_ip) = resolve_advertised_lan_ipv4(shared.listen_addr) else {
            if !logged_no_lan_ip {
                if !shared.listen_addr.ip().is_unspecified() {
                    tracing::warn!(
                        "LAN mDNS discovery is enabled, but host is bound to non-LAN address {} — bind to 0.0.0.0 or a private LAN IPv4 to advertise on Wi-Fi/LAN",
                        shared.listen_addr
                    );
                } else {
                    tracing::debug!(
                        "LAN mDNS discovery waiting for an active private LAN IPv4 adapter"
                    );
                }
                logged_no_lan_ip = true;
            }
            wait_backoff_or_signal(&shared, &mut shutdown_rx, MDNS_RETRY_BACKOFF).await;
            continue;
        };
        logged_no_lan_ip = false;
        shared.update_connect_ip_if_unspecified(lan_ip);

        let std_sock = match bind_mdns_multicast_socket(if shared.listen_addr.ip().is_unspecified() {
            None
        } else {
            Some(lan_ip)
        }) {
            Ok(s) => s,
            Err(err) => {
                if !logged_bind_failure {
                    tracing::debug!("LAN mDNS responder unavailable on {lan_ip}: {err}");
                    logged_bind_failure = true;
                }
                wait_backoff_or_signal(&shared, &mut shutdown_rx, MDNS_RETRY_BACKOFF).await;
                continue;
            }
        };
        if let Err(err) = std_sock.set_nonblocking(true) {
            if !logged_bind_failure {
                tracing::debug!("LAN mDNS set_nonblocking failed on {lan_ip}: {err}");
                logged_bind_failure = true;
            }
            wait_backoff_or_signal(&shared, &mut shutdown_rx, MDNS_RETRY_BACKOFF).await;
            continue;
        }
        let sock = match TokioUdpSocket::from_std(std_sock) {
            Ok(s) => s,
            Err(err) => {
                if !logged_bind_failure {
                    tracing::debug!("LAN mDNS Tokio socket registration failed on {lan_ip}: {err}");
                    logged_bind_failure = true;
                }
                wait_backoff_or_signal(&shared, &mut shutdown_rx, MDNS_RETRY_BACKOFF).await;
                continue;
            }
        };
        logged_bind_failure = false;

        let mut last_quic_advertised = shared.quic_active.load(Ordering::Acquire);
        let record = build_host_mdns_record(
            &shared.host_name,
            lan_ip,
            shared.listen_port,
            env!("CARGO_PKG_VERSION"),
            &shared.cert_fp,
            last_quic_advertised,
        );
        let instance_fqdn = format!("{}.{MDNS_SERVICE_TYPE}", record.instance_name);
        let Ok(mut announce_pkt) = build_mdns_service_announcement(&record, MDNS_RECORD_TTL_SECS) else {
            break;
        };
        let mut goodbye_pkt = build_mdns_service_announcement(&record, 0).ok();

        // Emit one unsolicited announcement on enable so active discovery modals see us immediately.
        let _ = sock.send_to(&announce_pkt, multicast_dest).await;
        tracing::info!(
            "LAN mDNS discovery active for {} ({}:{}, quic={})",
            record.instance_name,
            lan_ip,
            shared.listen_port,
            last_quic_advertised
        );

        let mut buf = vec![0u8; MDNS_RECV_BUF_BYTES];
        let mut last_multicast_reply: Option<Instant> = None;
        let mut last_unicast_reply: Option<Instant> = None;
        let mut last_ip_check: Option<Instant> = None;
        let mut socket_failed = false;
        let mut ip_changed = false;

        loop {
            let notified = shared.discovery_notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();

            if *shutdown_rx.borrow() || !shared.allow_discovery.load(Ordering::Acquire) {
                break;
            }
            let cur_quic = shared.quic_active.load(Ordering::Acquire);
            if cur_quic != last_quic_advertised {
                last_quic_advertised = cur_quic;
                let updated = build_host_mdns_record(
                    &shared.host_name,
                    lan_ip,
                    shared.listen_port,
                    env!("CARGO_PKG_VERSION"),
                    &shared.cert_fp,
                    cur_quic,
                );
                if let Ok(pkt) = build_mdns_service_announcement(&updated, MDNS_RECORD_TTL_SECS) {
                    announce_pkt = pkt;
                    goodbye_pkt = build_mdns_service_announcement(&updated, 0).ok();
                    let _ = sock.send_to(&announce_pkt, multicast_dest).await;
                }
            }

            tokio::select! {
                _ = shutdown_rx.changed() => {
                    if *shutdown_rx.borrow() {
                        break;
                    }
                }
                _ = &mut notified => {
                    if !shared.allow_discovery.load(Ordering::Acquire) {
                        break;
                    }
                    // Loop top checks `quic_active != last_quic_advertised` and re-announces once.
                }
                recv = sock.recv_from(&mut buf) => {
                    match recv {
                        Ok((n, src)) if n > 0 && n <= MAX_MDNS_RECV_PACKET_BYTES => {
                            // Answer `_versyxdesk._tcp.local.` PTR browse queries as well as Apple
                            // Bonjour / RFC 6762 follow-up SRV/TXT/A resolution queries for this
                            // host instance, while ignoring generic DNS-SD meta-browsing.
                            if let Some(qm) = parse_mdns_query_for_host(
                                &buf[..n],
                                Some(&instance_fqdn),
                                Some(&record.hostname_local),
                            ) && qm.wants_service_record
                            {
                                // RFC 6762 §5.4 / §5.5:
                                // - Ephemeral-port one-shot queries (`src.port() != 5353`) receive
                                //   strictly unicast replies to private LAN / loopback peers.
                                // - Port-5353 `QU=1` queries (Apple Bonjour / `mDNSResponder` initial
                                //   browse) receive BOTH a unicast reply and a rate-limited multicast
                                //   reply so strict-unicast and multicast-cache-only clients both
                                //   populate immediately.
                                let ephemeral_unicast = src.port() != MDNS_PORT;
                                let send_unicast = (qm.unicast_requested || ephemeral_unicast)
                                    && is_allowed_unicast_source(src)
                                    && last_unicast_reply.is_none_or(|t| {
                                        t.elapsed() >= MDNS_UNICAST_REPLY_MIN_INTERVAL
                                    });
                                let send_multicast = !ephemeral_unicast
                                    && last_multicast_reply.is_none_or(|t| {
                                        t.elapsed() >= MDNS_MULTICAST_REPLY_MIN_INTERVAL
                                    });
                                if !send_unicast && !send_multicast {
                                    continue;
                                }

                                // On wildcard `0.0.0.0` binds, detect DHCP / Wi-Fi IP changes
                                // passively (throttled to <= 0.5 Hz, 0 idle wakeups) and rebind.
                                if shared.listen_addr.ip().is_unspecified()
                                    && last_ip_check
                                        .is_none_or(|t| t.elapsed() >= MDNS_IP_RECHECK_MIN_INTERVAL)
                                {
                                    last_ip_check = Some(Instant::now());
                                    if let Some(fresh_ip) = detect_primary_lan_ipv4()
                                        && fresh_ip != lan_ip
                                    {
                                        tracing::info!(
                                            "LAN mDNS detected primary IP change ({lan_ip} -> {fresh_ip}); rebinding"
                                        );
                                        shared.update_connect_ip_if_unspecified(fresh_ip);
                                        ip_changed = true;
                                        break;
                                    }
                                }

                                if send_unicast {
                                    last_unicast_reply = Some(Instant::now());
                                    let _ = sock.send_to(&announce_pkt, src).await;
                                }
                                if send_multicast {
                                    last_multicast_reply = Some(Instant::now());
                                    let _ = sock.send_to(&announce_pkt, multicast_dest).await;
                                }
                            }
                        }
                        Ok(_) => {}
                        Err(err) if is_transient_udp_recv_error(&err) => continue,
                        Err(err) => {
                            tracing::debug!("LAN mDNS socket receive error on {lan_ip}: {err}");
                            socket_failed = true;
                            break;
                        }
                    }
                }
            }
        }

        // Send RFC 6762 goodbye (TTL = 0) ONLY on clean disable/shutdown (or IP change), never on
        // transient/fatal socket errors.
        let intentional_stop =
            *shutdown_rx.borrow() || !shared.allow_discovery.load(Ordering::Acquire) || ip_changed;
        if intentional_stop && let Some(ref bye) = goodbye_pkt {
            let _ = sock.send_to(bye, multicast_dest).await;
        }
        tracing::debug!("LAN mDNS discovery stopped for {}", record.instance_name);

        if socket_failed {
            wait_backoff_or_signal(&shared, &mut shutdown_rx, MDNS_RETRY_BACKOFF).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv6Addr;
    use versyxdesk_core::desktop::discovery::parse_mdns_response;

    #[test]
    fn loopback_ipv6_and_public_binds_are_never_advertised_over_mdns() {
        assert_eq!(
            resolve_advertised_lan_ipv4(SocketAddr::from((Ipv4Addr::LOCALHOST, 4685))),
            None
        );
        assert_eq!(
            resolve_advertised_lan_ipv4(SocketAddr::from((Ipv6Addr::LOCALHOST, 4685))),
            None
        );
        assert_eq!(
            resolve_advertised_lan_ipv4(SocketAddr::from((Ipv6Addr::UNSPECIFIED, 4685))),
            None
        );
        assert_eq!(
            resolve_advertised_lan_ipv4(SocketAddr::from((Ipv4Addr::new(8, 8, 8, 8), 4685))),
            None
        );
        assert_eq!(
            resolve_advertised_lan_ipv4(SocketAddr::from((Ipv4Addr::new(192, 168, 1, 25), 4685))),
            Some(Ipv4Addr::new(192, 168, 1, 25))
        );
    }

    #[test]
    fn transient_udp_errors_and_unicast_source_filtering() {
        assert!(is_transient_udp_recv_error(&std::io::Error::from(
            ErrorKind::ConnectionReset
        )));
        assert!(is_transient_udp_recv_error(&std::io::Error::from(
            ErrorKind::WouldBlock
        )));
        assert!(is_transient_udp_recv_error(&std::io::Error::from(
            ErrorKind::Interrupted
        )));
        assert!(is_transient_udp_recv_error(&std::io::Error::from_raw_os_error(
            WSAECONNRESET_RAW
        )));
        assert!(is_transient_udp_recv_error(&std::io::Error::from_raw_os_error(
            WSAEMSGSIZE_RAW
        )));
        assert!(!is_transient_udp_recv_error(&std::io::Error::from(
            ErrorKind::BrokenPipe
        )));

        assert!(is_allowed_unicast_source(SocketAddr::from((
            Ipv4Addr::new(192, 168, 1, 50),
            54321
        ))));
        assert!(is_allowed_unicast_source(SocketAddr::from((
            Ipv4Addr::LOCALHOST,
            54321
        ))));
        assert!(!is_allowed_unicast_source(SocketAddr::from((
            Ipv4Addr::new(8, 8, 8, 8),
            54321
        ))));
        assert!(!is_allowed_unicast_source(SocketAddr::from((
            Ipv6Addr::LOCALHOST,
            54321
        ))));
    }

    #[test]
    fn host_mdns_record_omits_secrets_and_roundtrips() {
        let full_fp = vec!["AB"; 32].join(":");
        let rec = build_host_mdns_record(
            "STUDIO-PC",
            Ipv4Addr::new(10, 0, 0, 42),
            4685,
            "0.1.29",
            &full_fp,
            true,
        );
        let pkt = build_mdns_service_announcement(&rec, MDNS_RECORD_TTL_SECS).unwrap();
        // Verify access token / secret strings never appear in mDNS packet
        let ascii = String::from_utf8_lossy(&pkt);
        assert!(!ascii.contains("VXD-"));
        assert!(!ascii.contains("token="));

        let parsed = parse_mdns_response(&pkt);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].name, "STUDIO-PC");
        assert_eq!(parsed[0].ip, "10.0.0.42");
        assert_eq!(parsed[0].port, 4685);
        assert_eq!(parsed[0].host_version.as_deref(), Some("0.1.29"));
        assert_eq!(parsed[0].cert_fp_prefix.as_deref(), Some("abababababababab"));
        assert!(parsed[0].quic_enabled);
    }

    #[test]
    fn spawn_host_mdns_task_skips_loopback_and_loop_parks_cleanly_when_disabled() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("test runtime");

        let loopback_shared = Arc::new(SharedHostState::new_test_fixture());
        let (_sh_tx, sh_rx) = watch::channel(false);
        assert!(
            spawn_host_mdns_task(&rt, loopback_shared, sh_rx).is_none(),
            "loopback bind must never spawn an mDNS responder"
        );

        let mut disabled_fixture = SharedHostState::new_test_fixture();
        disabled_fixture.listen_addr = SocketAddr::from((Ipv4Addr::new(192, 168, 1, 20), 14685));
        disabled_fixture
            .allow_discovery
            .store(false, Ordering::SeqCst);
        let disabled_shared = Arc::new(disabled_fixture);
        let (shutdown_tx, shutdown_rx) = watch::channel(false);

        let handle = spawn_host_mdns_task(&rt, disabled_shared, shutdown_rx)
            .expect("LAN bind spawns responder task");
        rt.block_on(async move {
            tokio::time::sleep(Duration::from_millis(25)).await;
            assert!(
                !handle.is_finished(),
                "disabled responder must park cleanly until shutdown"
            );
            let _ = shutdown_tx.send(true);
            tokio::time::timeout(Duration::from_secs(2), handle)
                .await
                .expect("responder exits promptly on shutdown")
                .expect("responder task join");
        });
    }
}
