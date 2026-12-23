use crate::desktop::discovery::detect_primary_lan_ipv4;
use serde::{Deserialize, Serialize};
use socket2::{Domain, Protocol, Socket, Type};
use std::collections::HashSet;
use std::net::{Ipv4Addr, SocketAddrV4, UdpSocket};

pub const WOL_MAGIC_PACKET_BYTES: usize = 102;
pub const WOL_DEFAULT_PORTS: [u16; 2] = [9, 7];

/// Parses a MAC address in colon (`AA:BB:CC:DD:EE:FF`), hyphen (`AA-BB-CC-DD-EE-FF`),
/// Cisco dot (`AABB.CCDD.EEFF`), or bare 12-hex (`AABBCCDDEEFF`) format, returning the 6 raw bytes
/// and the canonical uppercase colon-separated string.
/// Rejects empty strings, non-hex characters, all-zero (`00:00:00:00:00:00`), broadcast
/// (`FF:FF:FF:FF:FF:FF`), and multicast MAC addresses (LSB of octet 0 set).
pub fn parse_and_normalize_mac(raw: &str) -> Result<([u8; 6], String), String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 32 {
        return Err("Invalid MAC address (expected AA:BB:CC:DD:EE:FF).".into());
    }
    let hex_str: String = if trimmed.contains(':') {
        let parts: Vec<&str> = trimmed.split(':').collect();
        if parts.len() != 6
            || parts
                .iter()
                .any(|p| p.len() != 2 || !p.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return Err(
                "Invalid colon-separated MAC address (expected AA:BB:CC:DD:EE:FF).".into(),
            );
        }
        parts.concat()
    } else if trimmed.contains('-') {
        let parts: Vec<&str> = trimmed.split('-').collect();
        if parts.len() != 6
            || parts
                .iter()
                .any(|p| p.len() != 2 || !p.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return Err(
                "Invalid hyphen-separated MAC address (expected AA-BB-CC-DD-EE-FF).".into(),
            );
        }
        parts.concat()
    } else if trimmed.contains('.') {
        let parts: Vec<&str> = trimmed.split('.').collect();
        if parts.len() != 3
            || parts
                .iter()
                .any(|p| p.len() != 4 || !p.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return Err("Invalid Cisco-format MAC address (expected AABB.CCDD.EEFF).".into());
        }
        parts.concat()
    } else {
        if trimmed.len() != 12 || !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("MAC address must be 12 hex digits (e.g. AA:BB:CC:DD:EE:FF).".into());
        }
        trimmed.to_string()
    };
    let hex = hex_str.as_bytes();
    let mut bytes = [0u8; 6];
    for (idx, pair) in hex.as_chunks::<2>().0.iter().enumerate() {
        let hi = hex_nibble(pair[0]).ok_or_else(|| "Invalid hex digit in MAC address.".to_string())?;
        let lo = hex_nibble(pair[1]).ok_or_else(|| "Invalid hex digit in MAC address.".to_string())?;
        bytes[idx] = (hi << 4) | lo;
    }
    if bytes == [0u8; 6] {
        return Err("All-zero MAC address (00:00:00:00:00:00) is not valid for Wake-on-LAN.".into());
    }
    if bytes == [0xFFu8; 6] {
        return Err("Broadcast MAC address (FF:FF:FF:FF:FF:FF) is not valid for Wake-on-LAN.".into());
    }
    if (bytes[0] & 0x01) != 0 {
        return Err("Multicast MAC addresses are not valid targets for Wake-on-LAN.".into());
    }
    let canonical = format_mac_bytes(bytes);
    Ok((bytes, canonical))
}

pub fn format_mac_bytes(mac: [u8; 6]) -> String {
    format!(
        "{:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}",
        mac[0], mac[1], mac[2], mac[3], mac[4], mac[5]
    )
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Validates an optional Wake-on-LAN IPv4 broadcast address override (e.g. `192.0.2.255` or
/// `255.255.255.255`). Rejects unspecified (`0.0.0.0`), loopback (`127.0.0.0/8`), and multicast
/// (`224.0.0.0/4`) addresses.
pub fn validate_wol_broadcast(raw: &str) -> Result<Ipv4Addr, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 32 {
        return Err("Invalid Wake-on-LAN broadcast IPv4 address.".into());
    }
    let ip: Ipv4Addr = trimmed
        .parse()
        .map_err(|_| "Wake-on-LAN broadcast override must be a valid IPv4 address (e.g. 192.0.2.255).".to_string())?;
    if ip.is_unspecified() || ip.is_loopback() || ip.is_multicast() {
        return Err("Wake-on-LAN broadcast address cannot be 0.0.0.0, loopback, or multicast.".into());
    }
    Ok(ip)
}

/// Constructs the standard 102-byte IEEE 802.3 Wake-on-LAN Magic Packet:
/// `6 × 0xFF` synchronization stream followed by `16` repetitions of the 6-byte target MAC.
pub fn build_wol_magic_packet(mac: [u8; 6]) -> [u8; WOL_MAGIC_PACKET_BYTES] {
    let mut pkt = [0u8; WOL_MAGIC_PACKET_BYTES];
    pkt[0..6].fill(0xFF);
    for i in 0..16 {
        let off = 6 + i * 6;
        pkt[off..off + 6].copy_from_slice(&mac);
    }
    pkt
}

/// Local active non-loopback IPv4 adapter metadata used for multi-NIC WoL broadcasting and
/// post-auth primary LAN MAC detection on `versyxdesk-host`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalIpv4Adapter {
    pub ipv4: Ipv4Addr,
    pub broadcast: Ipv4Addr,
    pub mac: Option<[u8; 6]>,
    pub is_virtual: bool,
}

pub fn ipv4_subnet_broadcast(ip: Ipv4Addr, prefix_len: u8) -> Ipv4Addr {
    if prefix_len == 0 {
        return Ipv4Addr::BROADCAST;
    }
    if prefix_len >= 32 {
        return ip;
    }
    let mask = !0u32 << (32 - prefix_len);
    Ipv4Addr::from(u32::from(ip) | !mask)
}

#[cfg(target_os = "windows")]
fn adapter_looks_virtual(description: &str, friendly_name: &str, if_type: u32) -> bool {
    // IF_TYPE_TUNNEL = 131, IF_TYPE_PROP_VIRTUAL = 53
    if matches!(if_type, 53 | 131) {
        return true;
    }
    let combined = format!(
        "{} {}",
        description.to_ascii_lowercase(),
        friendly_name.to_ascii_lowercase()
    );
    [
        "tailscale",
        "wireguard",
        "wintun",
        "hyper-v",
        "vethernet",
        "wsl",
        "vmware",
        "virtualbox",
        "vbox",
        "zerotier",
        "tap-windows",
        "openvpn",
        "loopback",
        "pseudo",
        "bluetooth",
    ]
    .iter()
    .any(|kw| combined.contains(kw))
}

/// Enumerates active non-loopback local IPv4 adapters on Windows via `GetAdaptersAddresses` so
/// multi-homed machines (with WSL, Hyper-V, Tailscale, or WireGuard virtual NICs) emit Wake-on-LAN
/// broadcasts on every real Ethernet/Wi-Fi adapter and detect the physical LAN MAC accurately.
pub fn enumerate_local_ipv4_adapters() -> Vec<LocalIpv4Adapter> {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, ERROR_SUCCESS};
        use windows::Win32::NetworkManagement::IpHelper::{
            GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST,
            GetAdaptersAddresses, IP_ADAPTER_ADDRESSES_LH,
        };
        use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
        use windows::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN};

        let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
        // Allocate an aligned `Vec<u64>` backing store (never `Vec<u8>`) so casting to
        // `*const IP_ADAPTER_ADDRESSES_LH` satisfies Rust's alignment requirement without UB.
        const _: () = assert!(
            core::mem::align_of::<IP_ADAPTER_ADDRESSES_LH>() <= core::mem::align_of::<u64>()
        );
        let mut buf_len: u32 = 16 * 1024;
        let mut buf: Vec<u64> = vec![0u64; (buf_len as usize).div_ceil(8)];
        let mut status = ERROR_BUFFER_OVERFLOW.0;

        for _ in 0..3 {
            status = unsafe {
                GetAdaptersAddresses(
                    AF_INET.0 as u32,
                    flags,
                    None,
                    Some(buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH),
                    &mut buf_len,
                )
            };
            if status != ERROR_BUFFER_OVERFLOW.0 {
                break;
            }
            let capped = (buf_len as usize).clamp(16 * 1024, 2 * 1024 * 1024);
            let words = capped.div_ceil(8);
            buf.resize(words, 0);
            buf_len = (words * 8) as u32;
        }
        if status != ERROR_SUCCESS.0
            || (buf_len as usize) < core::mem::size_of::<IP_ADAPTER_ADDRESSES_LH>()
        {
            return Vec::new();
        }

        let mut adapters = Vec::new();
        let mut cur = buf.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
        while !cur.is_null() {
            let a = unsafe { &*cur };
            // IF_TYPE_SOFTWARE_LOOPBACK = 24
            if a.OperStatus == IfOperStatusUp && a.IfType != 24 {
                let desc = unsafe { a.Description.to_string().unwrap_or_default() };
                let friendly = unsafe { a.FriendlyName.to_string().unwrap_or_default() };
                let is_virtual = adapter_looks_virtual(&desc, &friendly, a.IfType);
                let mac = if a.PhysicalAddressLength == 6 {
                    let mut m = [0u8; 6];
                    m.copy_from_slice(&a.PhysicalAddress[..6]);
                    if m != [0u8; 6] && m != [0xFFu8; 6] && (m[0] & 0x01) == 0 {
                        Some(m)
                    } else {
                        None
                    }
                } else {
                    None
                };

                let mut uni = a.FirstUnicastAddress;
                while !uni.is_null() {
                    let u = unsafe { &*uni };
                    let sa = u.Address.lpSockaddr;
                    if !sa.is_null()
                        && usize::try_from(u.Address.iSockaddrLength)
                            .is_ok_and(|len| len >= core::mem::size_of::<SOCKADDR_IN>())
                        && unsafe { (*sa).sa_family } == AF_INET
                    {
                        let sin = unsafe { &*(sa as *const SOCKADDR_IN) };
                        let raw_ip = u32::from_be(unsafe { sin.sin_addr.S_un.S_addr });
                        let ip = Ipv4Addr::from(raw_ip);
                        if !ip.is_loopback() && !ip.is_unspecified() && !ip.is_link_local() {
                            let bcast = ipv4_subnet_broadcast(ip, u.OnLinkPrefixLength);
                            adapters.push(LocalIpv4Adapter {
                                ipv4: ip,
                                broadcast: bcast,
                                mac,
                                is_virtual,
                            });
                        }
                    }
                    uni = u.Next;
                }
            }
            cur = a.Next;
        }
        adapters
    }
    #[cfg(not(target_os = "windows"))]
    {
        Vec::new()
    }
}

/// Detects the primary non-virtual LAN adapter's canonical MAC address (`AA:BB:CC:DD:EE:FF`) for
/// post-auth `AuthResultPayload::host_mac_address` hints (never leaked in pre-auth `ServerHello`).
pub fn detect_primary_lan_mac() -> Option<String> {
    let adapters = enumerate_local_ipv4_adapters();
    let primary_ip = detect_primary_lan_ipv4();
    if let Some(ip) = primary_ip
        && let Some(found) = adapters
            .iter()
            .find(|a| a.ipv4 == ip && !a.is_virtual && a.mac.is_some())
            .or_else(|| adapters.iter().find(|a| a.ipv4 == ip && a.mac.is_some()))
        && let Some(mac) = found.mac
    {
        return Some(format_mac_bytes(mac));
    }
    adapters
        .iter()
        .find(|a| !a.is_virtual && a.mac.is_some())
        .and_then(|a| a.mac)
        .map(format_mac_bytes)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WolSendReport {
    pub mac_address: String,
    pub packets_sent: usize,
    pub targets: Vec<String>,
}

/// Sends a single 102-byte WoL magic packet to an explicit UDP destination (used by unit tests
/// and directed broadcast helpers).
pub fn send_wol_magic_packet_to_addr(
    mac: [u8; 6],
    bind_ip: Ipv4Addr,
    dest: SocketAddrV4,
) -> Result<(), String> {
    let packet = build_wol_magic_packet(mac);
    let sock = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))
        .map_err(|e| format!("Failed creating WoL UDP socket: {e}"))?;
    sock.set_broadcast(true)
        .map_err(|e| format!("Failed enabling SO_BROADCAST on WoL socket: {e}"))?;
    sock.bind(&SocketAddrV4::new(bind_ip, 0).into())
        .map_err(|e| format!("Failed binding WoL UDP socket to {bind_ip}: {e}"))?;
    let udp: UdpSocket = sock.into();
    let sent = udp
        .send_to(&packet, dest)
        .map_err(|e| format!("Failed sending WoL magic packet to {dest}: {e}"))?;
    if sent != WOL_MAGIC_PACKET_BYTES {
        return Err(format!("Short WoL UDP send ({sent}/{WOL_MAGIC_PACKET_BYTES} bytes)."));
    }
    Ok(())
}

/// Selects active IPv4 adapters eligible for Wake-on-LAN broadcast:
/// - All non-virtual physical adapters, PLUS
/// - Always includes the adapter matching `primary_lan_ip` (handles Hyper-V External Switch
///   `vEthernet` / VMware / VirtualBox bridged NICs carrying the host's real physical LAN!), PLUS
/// - If zero adapters matched above, falls back to RFC-1918 private LAN adapters with a real
///   directed subnet broadcast (excluding point-to-point `/32` VPN tunnels).
pub fn select_wol_adapters(
    adapters: &[LocalIpv4Adapter],
    primary_lan_ip: Option<Ipv4Addr>,
) -> Vec<LocalIpv4Adapter> {
    let mut out: Vec<LocalIpv4Adapter> = Vec::new();
    let mut seen: HashSet<Ipv4Addr> = HashSet::new();
    for a in adapters {
        let is_primary = primary_lan_ip == Some(a.ipv4);
        if (!a.is_virtual || is_primary) && seen.insert(a.ipv4) {
            out.push(a.clone());
        }
    }
    if out.is_empty() {
        for a in adapters {
            if a.ipv4.is_private()
                && a.broadcast != a.ipv4
                && seen.insert(a.ipv4)
            {
                out.push(a.clone());
            }
        }
    }
    out
}

/// Broadcasts Wake-on-LAN Magic Packets for `raw_mac` across active local IPv4 adapters (plus
/// `0.0.0.0` fallback) to ports 9 and 7. When `broadcast_override` is provided, sends directly to
/// that IPv4 address; otherwise emits to each adapter's directed subnet broadcast + `255.255.255.255`.
pub fn send_wol_magic_packet(
    raw_mac: &str,
    broadcast_override: Option<&str>,
) -> Result<WolSendReport, String> {
    let (mac_bytes, canonical_mac) = parse_and_normalize_mac(raw_mac)?;
    let override_ip = match broadcast_override.map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => Some(validate_wol_broadcast(raw)?),
        None => None,
    };

    let adapters = enumerate_local_ipv4_adapters();
    let primary_lan_ip = detect_primary_lan_ipv4();
    let selected_adapters = select_wol_adapters(&adapters, primary_lan_ip);

    let mut sent_count = 0usize;
    let mut targets_seen: HashSet<SocketAddrV4> = HashSet::new();
    let mut targets_out: Vec<String> = Vec::new();
    let mut last_err: Option<String> = None;

    let mut try_send = |bind_ip: Ipv4Addr, dest_ip: Ipv4Addr| {
        for port in WOL_DEFAULT_PORTS {
            let dest = SocketAddrV4::new(dest_ip, port);
            match send_wol_magic_packet_to_addr(mac_bytes, bind_ip, dest) {
                Ok(()) => {
                    sent_count += 1;
                    if targets_seen.insert(dest) {
                        targets_out.push(dest.to_string());
                    }
                }
                Err(err) => {
                    last_err = Some(err);
                }
            }
        }
    };

    if let Some(target_ip) = override_ip {
        let mut bound_ips: HashSet<Ipv4Addr> = HashSet::new();
        for adapter in &selected_adapters {
            if bound_ips.insert(adapter.ipv4) {
                try_send(adapter.ipv4, target_ip);
            }
        }
        try_send(Ipv4Addr::UNSPECIFIED, target_ip);
    } else {
        let mut bound_ips: HashSet<Ipv4Addr> = HashSet::new();
        for adapter in &selected_adapters {
            if !bound_ips.insert(adapter.ipv4) {
                continue;
            }
            if adapter.broadcast != Ipv4Addr::BROADCAST && adapter.broadcast != adapter.ipv4 {
                try_send(adapter.ipv4, adapter.broadcast);
            }
            try_send(adapter.ipv4, Ipv4Addr::BROADCAST);
        }
        // Always include the default OS route fallback (`0.0.0.0` -> `255.255.255.255`) so
        // non-Windows or single-adapter environments always transmit cleanly.
        try_send(Ipv4Addr::UNSPECIFIED, Ipv4Addr::BROADCAST);
    }

    if sent_count == 0 {
        return Err(last_err.unwrap_or_else(|| "Failed to broadcast Wake-on-LAN packet.".into()));
    }

    Ok(WolSendReport {
        mac_address: canonical_mac,
        packets_sent: sent_count,
        targets: targets_out,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mac_parser_normalizes_valid_formats_and_rejects_invalid() {
        let (b1, s1) = parse_and_normalize_mac("aa:bb:cc:dd:ee:ff").unwrap();
        assert_eq!(b1, [0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF]);
        assert_eq!(s1, "AA:BB:CC:DD:EE:FF");

        let (b2, s2) = parse_and_normalize_mac("10-22-33-44-55-66").unwrap();
        assert_eq!(b2, [0x10, 0x22, 0x33, 0x44, 0x55, 0x66]);
        assert_eq!(s2, "10:22:33:44:55:66");

        let (b3, s3) = parse_and_normalize_mac("0011.2233.4455").unwrap();
        assert_eq!(b3, [0x00, 0x11, 0x22, 0x33, 0x44, 0x55]);
        assert_eq!(s3, "00:11:22:33:44:55");

        let (b4, s4) = parse_and_normalize_mac("02aabbccdde0").unwrap();
        assert_eq!(b4, [0x02, 0xAA, 0xBB, 0xCC, 0xDD, 0xE0]);
        assert_eq!(s4, "02:AA:BB:CC:DD:E0");

        // Reject all-zero, broadcast, multicast, short, non-hex
        assert!(parse_and_normalize_mac("").is_err());
        assert!(parse_and_normalize_mac("00:00:00:00:00:00").is_err());
        assert!(parse_and_normalize_mac("FF:FF:FF:FF:FF:FF").is_err());
        assert!(parse_and_normalize_mac("01:00:5E:00:00:01").is_err());
        assert!(parse_and_normalize_mac("AA:BB:CC:DD:EE").is_err());
        assert!(parse_and_normalize_mac("GG:BB:CC:DD:EE:FF").is_err());
        // Reject malformed separator layouts
        assert!(parse_and_normalize_mac("::::aabbccddeeff::::").is_err());
        assert!(parse_and_normalize_mac("a:b-c.d:e:f:0:1:2:3:4:5").is_err());
        assert!(parse_and_normalize_mac("aa:bb-cc:dd:ee:ff").is_err());
        assert!(parse_and_normalize_mac("aabb.ccdd.ee").is_err());
    }

    #[test]
    fn wol_magic_packet_has_exact_102_byte_structure_and_loopback_udp_delivery() {
        let mac = [0x00, 0x1A, 0x2B, 0x3C, 0x4D, 0x5E];
        let pkt = build_wol_magic_packet(mac);
        assert_eq!(pkt.len(), 102);
        assert_eq!(&pkt[0..6], &[0xFF; 6]);
        for i in 0..16 {
            assert_eq!(&pkt[6 + i * 6..6 + (i + 1) * 6], &mac);
        }

        // Loopback UDP send/receive verification
        let rx = UdpSocket::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)).unwrap();
        rx.set_read_timeout(Some(std::time::Duration::from_secs(2)))
            .unwrap();
        let rx_addr = match rx.local_addr().unwrap() {
            std::net::SocketAddr::V4(v4) => v4,
            _ => unreachable!(),
        };
        send_wol_magic_packet_to_addr(mac, Ipv4Addr::LOCALHOST, rx_addr).unwrap();
        let mut buf = [0u8; 256];
        let (n, _) = rx.recv_from(&mut buf).unwrap();
        assert_eq!(n, 102);
        assert_eq!(&buf[..n], &pkt);
    }

    #[test]
    fn wol_broadcast_validator_and_subnet_math() {
        assert_eq!(
            validate_wol_broadcast("192.0.2.255").unwrap(),
            Ipv4Addr::new(192, 0, 2, 255)
        );
        assert_eq!(
            validate_wol_broadcast("255.255.255.255").unwrap(),
            Ipv4Addr::BROADCAST
        );
        assert!(validate_wol_broadcast("0.0.0.0").is_err());
        assert!(validate_wol_broadcast("127.0.0.1").is_err());
        assert!(validate_wol_broadcast("224.0.0.251").is_err());
        assert!(validate_wol_broadcast("not-an-ip").is_err());

        assert_eq!(
            ipv4_subnet_broadcast(Ipv4Addr::new(192, 0, 2, 42), 24),
            Ipv4Addr::new(192, 0, 2, 255)
        );
        assert_eq!(
            ipv4_subnet_broadcast(Ipv4Addr::new(198, 51, 100, 10), 16),
            Ipv4Addr::new(198, 51, 255, 255)
        );
    }

    #[test]
    fn select_wol_adapters_keeps_primary_lan_vethernet_and_falls_back_to_private_lan() {
        let bridged_veth = LocalIpv4Adapter {
            ipv4: Ipv4Addr::new(192, 168, 1, 50),
            broadcast: Ipv4Addr::new(192, 168, 1, 255),
            mac: Some([0x00, 0x15, 0x5D, 0x01, 0x02, 0x03]),
            is_virtual: true,
        };
        let wsl_virtual = LocalIpv4Adapter {
            ipv4: Ipv4Addr::new(172, 24, 0, 1),
            broadcast: Ipv4Addr::new(172, 24, 15, 255),
            mac: None,
            is_virtual: true,
        };
        let tailscale_cgnat = LocalIpv4Adapter {
            ipv4: Ipv4Addr::new(100, 64, 0, 12),
            broadcast: Ipv4Addr::new(100, 64, 0, 12),
            mac: None,
            is_virtual: true,
        };
        let physical_lan = LocalIpv4Adapter {
            ipv4: Ipv4Addr::new(10, 0, 0, 20),
            broadcast: Ipv4Addr::new(10, 0, 0, 255),
            mac: Some([0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF]),
            is_virtual: false,
        };

        // Primary LAN IP on a bridged Hyper-V vEthernet MUST be included alongside physical NICs,
        // while unrelated WSL/Tailscale virtual interfaces stay excluded.
        let selected = select_wol_adapters(
            &[
                bridged_veth.clone(),
                wsl_virtual.clone(),
                tailscale_cgnat.clone(),
                physical_lan.clone(),
            ],
            Some(bridged_veth.ipv4),
        );
        assert_eq!(selected.len(), 2);
        assert!(selected.contains(&bridged_veth));
        assert!(selected.contains(&physical_lan));

        // When all adapters appear virtual and primary_lan_ip is None, private LAN broadcast
        // adapters are selected via fallback while /32 point-to-point Tailscale is still skipped.
        let fallback = select_wol_adapters(&[bridged_veth.clone(), tailscale_cgnat], None);
        assert_eq!(fallback, vec![bridged_veth]);
    }
}
