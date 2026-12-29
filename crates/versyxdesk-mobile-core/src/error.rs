use versyxdesk_core::companion::CompanionClientError;

/// Unified cross-FFI error type mapped to Swift `Error` and Kotlin `Exception`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum MobileError {
    #[error("Invalid argument: {message}")]
    InvalidArgument { message: String },
    #[error("Network error: {message}")]
    Network { message: String },
    #[error("TLS certificate pin mismatch: {message}")]
    TlsCertPinMismatch { message: String },
    #[error("Authentication failed: {message}")]
    AuthFailed { message: String },
    #[error("Desktop Security Vault is locked: {message}")]
    VaultLocked { message: String },
    #[error("Rate limited (retry after {retry_after_secs}s): {message}")]
    RateLimited {
        retry_after_secs: u64,
        message: String,
    },
    #[error("Unsupported by remote host: {message}")]
    UnsupportedByHost { message: String },
    #[error("Permission denied: {message}")]
    PermissionDenied { message: String },
    #[error("Not found: {message}")]
    NotFound { message: String },
    #[error("Conflict: {message}")]
    Conflict { message: String },
    #[error("Timed out: {message}")]
    Timeout { message: String },
    #[error("Session disconnected: {message}")]
    Disconnected { message: String },
    #[error("Codec error: {message}")]
    Codec { message: String },
    #[error("Backup error: {message}")]
    Backup { message: String },
    #[error("Internal error: {message}")]
    Internal { message: String },
}

impl MobileError {
    pub fn invalid(msg: impl Into<String>) -> Self {
        Self::InvalidArgument {
            message: msg.into(),
        }
    }

    pub fn disconnected(msg: impl Into<String>) -> Self {
        Self::Disconnected {
            message: msg.into(),
        }
    }

    pub fn from_native_err(msg: String) -> Self {
        let lower = msg.to_ascii_lowercase();
        if lower.contains("does not support") || lower.contains("upgrade versyxdesk") {
            Self::UnsupportedByHost { message: msg }
        } else if lower.contains("closed") || lower.contains("disconnected") {
            Self::Disconnected { message: msg }
        } else if lower.contains("timed out") {
            Self::Timeout { message: msg }
        } else if lower.contains("denied") || lower.contains("owner token") {
            Self::PermissionDenied { message: msg }
        } else {
            Self::InvalidArgument { message: msg }
        }
    }
}

impl From<CompanionClientError> for MobileError {
    fn from(err: CompanionClientError) -> Self {
        match err {
            CompanionClientError::CertPinMismatch(message) => {
                Self::TlsCertPinMismatch { message }
            }
            CompanionClientError::VaultLocked(message) => Self::VaultLocked { message },
            CompanionClientError::Unauthorized(message) => Self::AuthFailed { message },
            CompanionClientError::RateLimited {
                retry_after_secs,
                message,
            } => Self::RateLimited {
                retry_after_secs,
                message,
            },
            CompanionClientError::Forbidden(message) => Self::PermissionDenied { message },
            CompanionClientError::NotFound(message) => Self::NotFound { message },
            CompanionClientError::Conflict(message) => Self::Conflict { message },
            CompanionClientError::BadRequest(message) => Self::InvalidArgument { message },
            CompanionClientError::Network(message) => Self::Network { message },
            CompanionClientError::Protocol(message) => Self::Internal { message },
            CompanionClientError::ServerError { status, message } => Self::Internal {
                message: format!("HTTP {status}: {message}"),
            },
        }
    }
}
