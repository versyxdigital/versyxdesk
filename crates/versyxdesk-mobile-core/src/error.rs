use versyxdesk_core::companion::CompanionClientError;

/// Unified cross-FFI error type mapped to Swift `Error` and Kotlin `Exception`.
///
/// Field name intentionally uses `detail` (never `message`) so UniFFI 0.29.x Kotlin bindings do
/// not collide with `kotlin.Exception`'s inherited `override val message: String`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum MobileError {
    #[error("Invalid argument: {detail}")]
    InvalidArgument { detail: String },
    #[error("Network error: {detail}")]
    Network { detail: String },
    #[error("TLS certificate pin mismatch: {detail}")]
    TlsCertPinMismatch { detail: String },
    #[error("Authentication failed: {detail}")]
    AuthFailed { detail: String },
    #[error("Desktop Security Vault is locked: {detail}")]
    VaultLocked { detail: String },
    #[error("Rate limited (retry after {retry_after_secs}s): {detail}")]
    RateLimited {
        retry_after_secs: u64,
        detail: String,
    },
    #[error("Unsupported by remote host: {detail}")]
    UnsupportedByHost { detail: String },
    #[error("Permission denied: {detail}")]
    PermissionDenied { detail: String },
    #[error("Not found: {detail}")]
    NotFound { detail: String },
    #[error("Conflict: {detail}")]
    Conflict { detail: String },
    #[error("Timed out: {detail}")]
    Timeout { detail: String },
    #[error("Session disconnected: {detail}")]
    Disconnected { detail: String },
    #[error("Codec error: {detail}")]
    Codec { detail: String },
    #[error("Backup error: {detail}")]
    Backup { detail: String },
    #[error("Internal error: {detail}")]
    Internal { detail: String },
}

impl MobileError {
    pub fn invalid(msg: impl Into<String>) -> Self {
        Self::InvalidArgument { detail: msg.into() }
    }

    pub fn disconnected(msg: impl Into<String>) -> Self {
        Self::Disconnected { detail: msg.into() }
    }

    pub fn from_native_err(msg: String) -> Self {
        let lower = msg.to_ascii_lowercase();
        if lower.contains("does not support") || lower.contains("upgrade versyxdesk") {
            Self::UnsupportedByHost { detail: msg }
        } else if lower.contains("closed") || lower.contains("disconnected") {
            Self::Disconnected { detail: msg }
        } else if lower.contains("timed out") {
            Self::Timeout { detail: msg }
        } else if lower.contains("denied") || lower.contains("owner token") {
            Self::PermissionDenied { detail: msg }
        } else {
            Self::InvalidArgument { detail: msg }
        }
    }
}

impl From<CompanionClientError> for MobileError {
    fn from(err: CompanionClientError) -> Self {
        match err {
            CompanionClientError::CertPinMismatch(detail) => Self::TlsCertPinMismatch { detail },
            CompanionClientError::VaultLocked(detail) => Self::VaultLocked { detail },
            CompanionClientError::Unauthorized(detail) => Self::AuthFailed { detail },
            CompanionClientError::RateLimited {
                retry_after_secs,
                message: detail,
            } => Self::RateLimited {
                retry_after_secs,
                detail,
            },
            CompanionClientError::Forbidden(detail) => Self::PermissionDenied { detail },
            CompanionClientError::NotFound(detail) => Self::NotFound { detail },
            CompanionClientError::Conflict(detail) => Self::Conflict { detail },
            CompanionClientError::BadRequest(detail) => Self::InvalidArgument { detail },
            CompanionClientError::Network(detail) => Self::Network { detail },
            CompanionClientError::Protocol(detail) => Self::Internal { detail },
            CompanionClientError::ServerError { status, message } => Self::Internal {
                detail: format!("HTTP {status}: {message}"),
            },
        }
    }
}
