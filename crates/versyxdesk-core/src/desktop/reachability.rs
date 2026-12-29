//! Lightweight, bounded TCP reachability prober for Mission Control host cards.
//!
//! Design invariants:
//! - Strictly bounded concurrency (`MAX_REACHABILITY_CONCURRENCY = 8`) and per-host timeout
//!   (`REACHABILITY_TIMEOUT_MS = 900`), capping input lists at `MAX_REACHABILITY_HOSTS = 64`.
//! - Never initiates remote desktop auth, TLS handshakes, or credential traffic; connects TCP
//!   only to verify port liveness and immediately closes the socket.
//! - Built-in `HostProtocol::Sandbox` hosts always classify as `Online` (`0 ms`) with zero
//!   network I/O.
//! - SSH-tunneled hosts probe their configured `jump_host:jump_port` rather than an unreachable
//!   private destination IP.
//! - Hosts whose TCP SYN times out AND have a valid Wake-on-LAN MAC address classify as
//!   `Sleeping` (highlighting 1-click Wake in Mission Control), while hosts that actively refuse
//!   the connection (`ConnectionRefused`) or have no WoL MAC classify as `Offline`.

use crate::desktop::power::parse_and_normalize_mac;
use crate::types::{HostConfig, HostProtocol, HostReachabilityInfo, HostReachabilityState};
use chrono::Utc;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::TcpStream;
use tokio::sync::Semaphore;

pub const REACHABILITY_TIMEOUT_MS: u64 = 900;
pub const MAX_REACHABILITY_CONCURRENCY: usize = 8;
pub const MAX_REACHABILITY_HOSTS: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProbeFailureKind {
    TimedOut,
    RefusedOrError,
}

fn strip_ipv6_brackets(raw: &str) -> &str {
    let trimmed = raw.trim();
    if let Some(inner) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        inner.trim()
    } else {
        trimmed
    }
}

/// Resolves the `(host, port)` TCP probe target for a saved host.
/// Returns `None` for Sandbox hosts, enabled SSH tunnels with an empty jump host (fail-closed),
/// or hosts with invalid empty hostnames / port 0.
pub fn probe_target_for_host(host: &HostConfig) -> Option<(String, u16)> {
    if host.protocol == HostProtocol::Sandbox {
        return None;
    }
    if let Some(ssh) = host.ssh_tunnel.as_ref().filter(|s| s.enabled) {
        let jh = strip_ipv6_brackets(&ssh.jump_host);
        if jh.is_empty() {
            return None;
        }
        let port = if ssh.jump_port == 0 {
            22
        } else {
            ssh.jump_port
        };
        return Some((jh.to_string(), port));
    }
    let h = strip_ipv6_brackets(&host.hostname);
    if h.is_empty() || host.port == 0 {
        return None;
    }
    Some((h.to_string(), host.port))
}

/// Classifies a single TCP probe outcome into a `HostReachabilityInfo` snapshot.
pub fn classify_probe_outcome(
    host: &HostConfig,
    probe_res: Result<u64, ProbeFailureKind>,
    checked_at_ms: i64,
) -> HostReachabilityInfo {
    if host.protocol == HostProtocol::Sandbox {
        return HostReachabilityInfo {
            host_id: host.id.clone(),
            state: HostReachabilityState::Online,
            latency_ms: Some(0),
            checked_at_ms,
        };
    }

    match probe_res {
        Ok(latency_ms) => HostReachabilityInfo {
            host_id: host.id.clone(),
            state: HostReachabilityState::Online,
            latency_ms: Some(latency_ms),
            checked_at_ms,
        },
        Err(ProbeFailureKind::TimedOut) => {
            let ssh_tunneled = host.ssh_tunnel.as_ref().is_some_and(|s| s.enabled);
            let has_valid_wol = !ssh_tunneled
                && host
                    .mac_address
                    .as_deref()
                    .is_some_and(|m| parse_and_normalize_mac(m).is_ok());
            HostReachabilityInfo {
                host_id: host.id.clone(),
                state: if has_valid_wol {
                    HostReachabilityState::Sleeping
                } else {
                    HostReachabilityState::Offline
                },
                latency_ms: None,
                checked_at_ms,
            }
        }
        Err(ProbeFailureKind::RefusedOrError) => HostReachabilityInfo {
            host_id: host.id.clone(),
            state: HostReachabilityState::Offline,
            latency_ms: None,
            checked_at_ms,
        },
    }
}

async fn probe_single_host(host: HostConfig, timeout_ms: u64) -> HostReachabilityInfo {
    if host.protocol == HostProtocol::Sandbox {
        return classify_probe_outcome(&host, Ok(0), Utc::now().timestamp_millis());
    }
    let Some((target_host, target_port)) = probe_target_for_host(&host) else {
        return classify_probe_outcome(
            &host,
            Err(ProbeFailureKind::RefusedOrError),
            Utc::now().timestamp_millis(),
        );
    };

    let started = Instant::now();
    let timeout = Duration::from_millis(timeout_ms.clamp(100, 3_000));
    let outcome = match tokio::time::timeout(
        timeout,
        TcpStream::connect((target_host.as_str(), target_port)),
    )
    .await
    {
        Ok(Ok(stream)) => {
            drop(stream);
            Ok(started.elapsed().as_millis().min(u64::MAX as u128) as u64)
        }
        Ok(Err(err)) => {
            if err.kind() == std::io::ErrorKind::TimedOut {
                Err(ProbeFailureKind::TimedOut)
            } else {
                Err(ProbeFailureKind::RefusedOrError)
            }
        }
        Err(_) => Err(ProbeFailureKind::TimedOut),
    };
    classify_probe_outcome(&host, outcome, Utc::now().timestamp_millis())
}

/// Probes reachability for up to `MAX_REACHABILITY_HOSTS` hosts concurrently (at most
/// `MAX_REACHABILITY_CONCURRENCY` in flight at once), preserving input order.
pub async fn probe_hosts_reachability(hosts: Vec<HostConfig>) -> Vec<HostReachabilityInfo> {
    probe_hosts_reachability_with_timeout(hosts, REACHABILITY_TIMEOUT_MS).await
}

pub async fn probe_hosts_reachability_with_timeout(
    hosts: Vec<HostConfig>,
    timeout_ms: u64,
) -> Vec<HostReachabilityInfo> {
    let sem = Arc::new(Semaphore::new(MAX_REACHABILITY_CONCURRENCY));
    let mut handles = Vec::with_capacity(hosts.len().min(MAX_REACHABILITY_HOSTS));
    for host in hosts.into_iter().take(MAX_REACHABILITY_HOSTS) {
        let sem_c = sem.clone();
        handles.push(tokio::spawn(async move {
            let _permit = sem_c.acquire_owned().await.ok();
            probe_single_host(host, timeout_ms).await
        }));
    }

    let mut out = Vec::with_capacity(handles.len());
    for h in handles {
        if let Ok(info) = h.await {
            out.push(info);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{SshAuthMethod, SshTunnelConfig};
    use tokio::net::TcpListener;

    fn sample_host(id: &str, proto: HostProtocol, host: &str, port: u16) -> HostConfig {
        HostConfig {
            id: id.into(),
            name: id.into(),
            description: None,
            protocol: proto,
            hostname: host.into(),
            port,
            username: None,
            password: None,
            domain: None,
            security: None,
            ignore_cert: None,
            pinned_cert_sha256: None,
            mac_address: None,
            wol_broadcast: None,
            ssh_tunnel: None,
            transport_mode: None,
            rdp_monitor_layout: None,
            rdp_drive_redirection: None,
            rdp_shared_dir: None,
            rdp_drive_read_only: None,
            width: None,
            height: None,
            dpi: None,
            resize_method: None,
            monitor_preset: None,
            enable_wallpaper: None,
            enable_font_smoothing: None,
            enable_desktop_composition: None,
            enable_audio: None,
            color_depth: None,
            saved_regions: None,
            guardrails: None,
            key_deck: None,
            tags: None,
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    #[test]
    fn probe_target_routes_ssh_tunnel_to_jump_host_and_skips_sandbox() {
        let sb = sample_host("sandbox-win11", HostProtocol::Sandbox, "localhost", 3389);
        assert_eq!(probe_target_for_host(&sb), None);

        let direct = sample_host("h1", HostProtocol::Native, "192.0.2.10", 4685);
        assert_eq!(
            probe_target_for_host(&direct),
            Some(("192.0.2.10".to_string(), 4685))
        );

        let mut tunneled = sample_host("h2", HostProtocol::Rdp, "198.51.100.20", 3389);
        tunneled.ssh_tunnel = Some(SshTunnelConfig {
            enabled: true,
            jump_host: "203.0.113.5".into(),
            jump_port: 2222,
            username: "ops".into(),
            auth_method: SshAuthMethod::PrivateKey,
            private_key_path: None,
            private_key_pem: None,
            key_passphrase: None,
            password: None,
            pinned_host_key_sha256: None,
            use_known_hosts: true,
        });
        assert_eq!(
            probe_target_for_host(&tunneled),
            Some(("203.0.113.5".to_string(), 2222))
        );

        // Bracketed IPv6 literals are unbracketed cleanly for TcpStream::connect
        let ipv6 = sample_host("h3", HostProtocol::Native, "[2001:db8::1]", 4685);
        assert_eq!(
            probe_target_for_host(&ipv6),
            Some(("2001:db8::1".to_string(), 4685))
        );

        // Enabled SSH tunnel with empty jump_host fails closed (never falls through to private host IP)
        let mut empty_ssh = sample_host("h4", HostProtocol::Rdp, "198.51.100.30", 3389);
        empty_ssh.ssh_tunnel = Some(SshTunnelConfig {
            enabled: true,
            jump_host: "   ".into(),
            jump_port: 22,
            username: "ops".into(),
            auth_method: SshAuthMethod::PrivateKey,
            private_key_path: None,
            private_key_pem: None,
            key_passphrase: None,
            password: None,
            pinned_host_key_sha256: None,
            use_known_hosts: true,
        });
        assert_eq!(probe_target_for_host(&empty_ssh), None);
    }

    #[test]
    fn classify_probe_outcome_distinguishes_online_sleeping_offline_and_sandbox() {
        let sb = sample_host("sandbox-win11", HostProtocol::Sandbox, "localhost", 3389);
        let sb_res = classify_probe_outcome(&sb, Err(ProbeFailureKind::TimedOut), 100);
        assert_eq!(sb_res.state, HostReachabilityState::Online);
        assert_eq!(sb_res.latency_ms, Some(0));

        let mut wol_host = sample_host("h-wol", HostProtocol::Native, "192.0.2.20", 4685);
        wol_host.mac_address = Some("AA:BB:CC:DD:EE:FF".into());
        assert_eq!(
            classify_probe_outcome(&wol_host, Ok(12), 100).state,
            HostReachabilityState::Online
        );
        assert_eq!(
            classify_probe_outcome(&wol_host, Err(ProbeFailureKind::TimedOut), 100).state,
            HostReachabilityState::Sleeping
        );
        assert_eq!(
            classify_probe_outcome(&wol_host, Err(ProbeFailureKind::RefusedOrError), 100).state,
            HostReachabilityState::Offline
        );

        let no_wol = sample_host("h-plain", HostProtocol::Native, "192.0.2.21", 4685);
        assert_eq!(
            classify_probe_outcome(&no_wol, Err(ProbeFailureKind::TimedOut), 100).state,
            HostReachabilityState::Offline
        );

        // SSH-tunneled timeout classifies as Offline (not Sleeping) even if MAC is configured
        let mut ssh_wol = sample_host("h-ssh-wol", HostProtocol::Native, "192.0.2.22", 4685);
        ssh_wol.mac_address = Some("AA:BB:CC:DD:EE:FF".into());
        ssh_wol.ssh_tunnel = Some(SshTunnelConfig {
            enabled: true,
            jump_host: "203.0.113.9".into(),
            jump_port: 22,
            username: "ops".into(),
            auth_method: SshAuthMethod::PrivateKey,
            private_key_path: None,
            private_key_pem: None,
            key_passphrase: None,
            password: None,
            pinned_host_key_sha256: None,
            use_known_hosts: true,
        });
        assert_eq!(
            classify_probe_outcome(&ssh_wol, Err(ProbeFailureKind::TimedOut), 100).state,
            HostReachabilityState::Offline
        );
    }

    #[tokio::test]
    async fn live_loopback_reachability_probe_reports_online_and_offline_in_order() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let open_port = listener.local_addr().unwrap().port();
        let closed_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let closed_port = closed_listener.local_addr().unwrap().port();
        drop(closed_listener);

        let accept_task = tokio::spawn(async move {
            let _ = listener.accept().await;
        });

        let hosts = vec![
            sample_host("sandbox-win11", HostProtocol::Sandbox, "localhost", 3389),
            sample_host("live-loopback", HostProtocol::Native, "127.0.0.1", open_port),
            sample_host(
                "closed-loopback",
                HostProtocol::Native,
                "127.0.0.1",
                closed_port,
            ),
        ];

        let results = probe_hosts_reachability_with_timeout(hosts, 400).await;
        assert_eq!(results.len(), 3);
        assert_eq!(results[0].host_id, "sandbox-win11");
        assert_eq!(results[0].state, HostReachabilityState::Online);
        assert_eq!(results[1].host_id, "live-loopback");
        assert_eq!(results[1].state, HostReachabilityState::Online);
        assert!(results[1].latency_ms.is_some());
        assert_eq!(results[2].host_id, "closed-loopback");
        assert_eq!(results[2].state, HostReachabilityState::Offline);

        let _ = accept_task.await;
    }
}
