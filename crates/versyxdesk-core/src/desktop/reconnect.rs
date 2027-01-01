//! Pure-Rust exponential-backoff reconnect schedule and terminal disconnect error classifier
//! shared across `session_manager`, `direct_native`, `discovery`, and `versyxdesk-mobile-core`.

/// Maximum exponential-backoff auto-reconnect attempts (~5 minutes total retry window:
/// 1s + 2s + 4s + 8s + 18 × 15s = 285s) so sessions recover automatically across Windows reboots.
pub const AUTO_RECONNECT_MAX_ATTEMPTS: u32 = 22;

/// Computes exponential backoff delay (ms) with ±15% jitter (`jitter_unit` in `0.0..=1.0`).
/// Schedule: 1s → 2s → 4s → 8s → 15s (capped at 15s).
pub fn compute_reconnect_backoff_ms(attempt: u32, jitter_unit: f64) -> u64 {
    let base_ms: u64 = match attempt {
        0 | 1 => 1_000,
        2 => 2_000,
        3 => 4_000,
        4 => 8_000,
        _ => 15_000,
    };
    let clamped_jitter = if jitter_unit.is_finite() {
        jitter_unit.clamp(0.0, 1.0)
    } else {
        0.5
    };
    let factor = 0.85 + 0.30 * clamped_jitter;
    ((base_ms as f64) * factor).round().clamp(500.0, 18_000.0) as u64
}

/// Classifies terminal auth/security/configuration disconnect errors that MUST NOT auto-reconnect
/// (prevents triggering host IP brute-force lockouts or bypassing MITM certificate warnings).
pub fn is_non_recoverable_disconnect_error(err: &str) -> bool {
    let lower = err.to_ascii_lowercase();
    [
        "invalid versyxdesk host access token",
        "invalid access token",
        "access token expired",
        "guest access token expired",
        "token has expired",
        "usage limit reached",
        "access token revoked",
        "token has been revoked",
        "was rotated",
        "rotated or revoked",
        "rotated, revoked, or expired",
        "authentication rejected",
        "authentication failed",
        "authentication failure",
        "too many authentication failures",
        "check access token",
        "temporarily locked out",
        "locked out",
        "too many failed",
        "blacklisted",
        "mutual tls certificate authentication",
        "presented no tls certificate",
        "possible mitm",
        "certificate mismatch",
        "fingerprint mismatch",
        "invalid pinned tls certificate",
        "quic (udp) transport cannot be used over an ssh jump host",
        "invalid peer certificate",
        "certificate verify",
        "certificate chain",
        "not trusted",
        "target principal",
        "certificate has expired",
        "cn name",
        "cert_e_",
        "sec_e_",
        "rdp authentication/finalization failed",
        "incompatible versyxdesk native protocol version",
        "mutual auth required",
        "access token / password is required",
        "password is required",
        "wrong password",
        "wrong_password",
        "invalid password",
        "bad password",
        "invalid credentials",
        "invalid_credentials",
        "password expired",
        "password_expired",
        "logon failure",
        "logon_failure",
        "status_logon_failure",
        "sec_e_logon_denied",
        "credssp",
        "legacy standard rdp security",
        "access denied",
        "account_locked",
        "status_account_locked_out",
        "account disabled",
        "account_expired",
        "account_restriction",
        "vnc auth",
        "vncauth",
        "security type",
        "securitytype::none",
        "refusing silent downgrade",
        "refusing unauthenticated fallback",
        "unsupported tight auth",
        "reached maximum of",
        "max authenticated clients",
        "disconnected by host",
        "connection denied by host",
        "approval timed out",
        "requires interactive approval",
        "approval queue is full",
        "already pending approval",
        "ssh host key mismatch",
        "unknown ssh host key",
        "ssh host key verification failed",
        "ssh authentication failed",
        "ssh private key",
        "invalid ssh",
        "invalid ssh host key pin",
        "marked @revoked in ~/.ssh/known_hosts",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_schedule_clamps_and_handles_non_finite_jitter() {
        assert_eq!(compute_reconnect_backoff_ms(1, 0.5), 1_000);
        assert_eq!(compute_reconnect_backoff_ms(2, 0.5), 2_000);
        assert_eq!(compute_reconnect_backoff_ms(3, 0.5), 4_000);
        assert_eq!(compute_reconnect_backoff_ms(4, 0.5), 8_000);
        assert_eq!(compute_reconnect_backoff_ms(5, 0.5), 15_000);
        assert_eq!(compute_reconnect_backoff_ms(22, 0.5), 15_000);
        assert_eq!(compute_reconnect_backoff_ms(1, f64::NAN), 1_000);
        assert_eq!(compute_reconnect_backoff_ms(1, 0.0), 850);
        assert_eq!(compute_reconnect_backoff_ms(1, 1.0), 1_150);
    }

    #[test]
    fn non_recoverable_classifier_distinguishes_auth_and_mitm_from_transient_network() {
        assert!(is_non_recoverable_disconnect_error(
            "TLS certificate fingerprint mismatch (possible MITM)"
        ));
        assert!(is_non_recoverable_disconnect_error(
            "Authentication rejected: invalid access token"
        ));
        assert!(is_non_recoverable_disconnect_error(
            "SSH host key mismatch for 192.0.2.10:22"
        ));
        assert!(!is_non_recoverable_disconnect_error(
            "Connection timed out (host stopped responding to keepalive)."
        ));
        assert!(!is_non_recoverable_disconnect_error(
            "connection reset by peer"
        ));
    }
}
