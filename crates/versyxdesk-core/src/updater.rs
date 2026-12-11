use crate::store::config::{resolve_data_dir, restrict_path_to_owner};
use reqwest::header::{ACCEPT, ETAG, HeaderMap, HeaderName, HeaderValue, IF_NONE_MATCH, RETRY_AFTER, USER_AGENT};
use reqwest::redirect;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::cmp::Ordering;
use std::fmt;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;
use subtle::ConstantTimeEq;
use tokio::io::AsyncWriteExt as _;
use url::Url;

pub const DEFAULT_GITHUB_REPO: &str = "versyxdigital/versyxdesk";
pub const DEFAULT_RELEASES_PAGE_URL: &str = "https://github.com/versyxdigital/versyxdesk/releases";
pub const POST_UPDATE_WAIT_PID_FLAG: &str = "--post-update-wait-pid";

pub const MAX_RELEASE_BODY_BYTES: usize = 64 * 1024;
pub const MAX_CHECKSUMS_BYTES: usize = 64 * 1024;
pub const MAX_BINARY_BYTES: u64 = 256 * 1024 * 1024;

const MAX_API_RESPONSE_BYTES: usize = 1024 * 1024;
const MAX_REDIRECTS: usize = 10;
const CONNECT_TIMEOUT_SECS: u64 = 10;
const METADATA_TIMEOUT_SECS: u64 = 15;
const DOWNLOAD_TIMEOUT_SECS: u64 = 300;
const PROGRESS_REPORT_STEP_BYTES: u64 = 64 * 1024;
const CHECKSUMS_ASSET_NAME: &str = "SHA256SUMS.txt";
const ENV_UPDATE_URL: &str = "VERSYXDESK_UPDATE_URL";
const ENV_DISABLE_STARTUP_CHECK: &str = "VERSYXDESK_DISABLE_STARTUP_UPDATE_CHECK";
const HANDOFF_WAIT_TIMEOUT_MS: u32 = 10_000;
const OLD_CLEANUP_RETRY_ATTEMPTS: usize = 15;
const OLD_CLEANUP_RETRY_DELAY_MS: u64 = 100;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UpdateTarget {
    Client,
    Host,
    Server,
}

impl UpdateTarget {
    pub fn asset_name(&self) -> &'static str {
        match self {
            UpdateTarget::Client => "VersyxDesk.exe",
            UpdateTarget::Host => "VersyxDesk-Host.exe",
            UpdateTarget::Server => "VersyxDesk-Server.exe",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum PreReleaseId {
    Numeric(u64),
    AlphaNumeric(String),
}

impl Ord for PreReleaseId {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Self::Numeric(a), Self::Numeric(b)) => a.cmp(b),
            (Self::AlphaNumeric(a), Self::AlphaNumeric(b)) => a.cmp(b),
            (Self::Numeric(_), Self::AlphaNumeric(_)) => Ordering::Less,
            (Self::AlphaNumeric(_), Self::Numeric(_)) => Ordering::Greater,
        }
    }
}

impl PartialOrd for PreReleaseId {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Pure-Rust SemVer 2.0.0 version parser and comparator.
///
/// Accepts an optional leading `v`/`V` prefix, compares numeric vs. alphanumeric pre-release
/// identifiers according to SemVer 2.0.0 §11, and ignores `+build` metadata during comparison.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SemVer {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub pre: Vec<PreReleaseId>,
}

impl SemVer {
    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        let stripped = trimmed
            .strip_prefix('v')
            .or_else(|| trimmed.strip_prefix('V'))
            .unwrap_or(trimmed);
        if stripped.is_empty() || stripped.bytes().any(|b| b.is_ascii_whitespace()) {
            return None;
        }

        // Validate and discard optional `+build` metadata.
        let without_build = match stripped.split_once('+') {
            Some((before, build)) => {
                if !is_valid_build_metadata(build) {
                    return None;
                }
                before
            }
            None => stripped,
        };

        // Split optional `-prerelease` segment.
        let (core, pre_raw) = match without_build.split_once('-') {
            Some((c, p)) => (c, Some(p)),
            None => (without_build, None),
        };

        let mut core_parts = core.split('.');
        let major = parse_semver_numeric(core_parts.next()?)?;
        let minor = parse_semver_numeric(core_parts.next()?)?;
        let patch = parse_semver_numeric(core_parts.next()?)?;
        if core_parts.next().is_some() {
            return None;
        }

        let mut pre = Vec::new();
        if let Some(p) = pre_raw {
            if p.is_empty() {
                return None;
            }
            for seg in p.split('.') {
                if seg.is_empty()
                    || !seg
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                {
                    return None;
                }
                if seg.bytes().all(|b| b.is_ascii_digit()) {
                    pre.push(PreReleaseId::Numeric(parse_semver_numeric(seg)?));
                } else {
                    pre.push(PreReleaseId::AlphaNumeric(seg.to_string()));
                }
            }
        }

        Some(Self {
            major,
            minor,
            patch,
            pre,
        })
    }

    pub fn is_prerelease(&self) -> bool {
        !self.pre.is_empty()
    }
}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(|| match (self.pre.is_empty(), other.pre.is_empty()) {
                (true, true) => Ordering::Equal,
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                (false, false) => self.pre.cmp(&other.pre),
            })
    }
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for SemVer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
        if !self.pre.is_empty() {
            f.write_str("-")?;
            for (idx, id) in self.pre.iter().enumerate() {
                if idx > 0 {
                    f.write_str(".")?;
                }
                match id {
                    PreReleaseId::Numeric(n) => write!(f, "{n}")?,
                    PreReleaseId::AlphaNumeric(s) => f.write_str(s)?,
                }
            }
        }
        Ok(())
    }
}

fn parse_semver_numeric(segment: &str) -> Option<u64> {
    if segment.is_empty() || !segment.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if segment.len() > 1 && segment.starts_with('0') {
        return None;
    }
    segment.parse::<u64>().ok()
}

fn is_valid_build_metadata(build: &str) -> bool {
    if build.is_empty() {
        return false;
    }
    build.split('.').all(|seg| {
        !seg.is_empty()
            && seg
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateReleaseInfo {
    pub version: String,
    pub tag_name: String,
    pub name: String,
    pub body: String,
    pub html_url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub published_at: Option<String>,
    pub asset_name: String,
    pub asset_size: u64,
    pub asset_download_url: String,
    pub checksums_download_url: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateCheckOutcome {
    UpToDate {
        current_version: String,
        latest_version: Option<String>,
    },
    UpdateAvailable(UpdateReleaseInfo),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateCheckResult {
    pub outcome: UpdateCheckOutcome,
    pub etag: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DownloadStage {
    FetchingChecksums,
    DownloadingBinary,
    VerifyingChecksum,
    ReadyToInstall,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DownloadProgress {
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub stage: DownloadStage,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StagedUpdate {
    pub version: String,
    pub staged_path: PathBuf,
    pub sha256_hex: String,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallEligibility {
    Supported { exe_path: PathBuf },
    CargoCheckout { exe_path: PathBuf },
    ReadOnlyDirectory { exe_path: PathBuf },
    UnsupportedPlatform,
}

impl InstallEligibility {
    pub fn is_supported(&self) -> bool {
        matches!(self, Self::Supported { .. })
    }

    pub fn exe_path(&self) -> Option<&Path> {
        match self {
            Self::Supported { exe_path }
            | Self::CargoCheckout { exe_path }
            | Self::ReadOnlyDirectory { exe_path } => Some(exe_path.as_path()),
            Self::UnsupportedPlatform => None,
        }
    }
}

#[derive(Debug, Deserialize)]
struct GitHubReleasePayload {
    tag_name: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    html_url: Option<String>,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<GitHubAssetPayload>,
}

#[derive(Debug, Deserialize)]
struct GitHubAssetPayload {
    name: String,
    #[serde(default)]
    size: u64,
    browser_download_url: String,
}

/// Returns `true` when `VERSYXDESK_DISABLE_STARTUP_UPDATE_CHECK` is set to a truthy value
/// (`1`, `true`, `yes`, or `on`, case-insensitive).
pub fn startup_update_check_disabled() -> bool {
    std::env::var(ENV_DISABLE_STARTUP_CHECK)
        .ok()
        .is_some_and(|v| is_truthy_env_value(&v))
}

fn is_truthy_env_value(raw: &str) -> bool {
    matches!(
        raw.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

/// Validates and canonicalizes an external browser URL (`http://` or `https://` only).
///
/// Rejects raw quotes (`"`), backslashes (`\`), whitespace, control characters, empty/invalid
/// ports, userinfo (`user@host`), and missing/dot-only hosts so untrusted links in Markdown
/// or release metadata cannot inject shell arguments or invoke arbitrary protocol handlers.
pub fn sanitize_external_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.chars().any(|c| {
            c == '"' || c == '\\' || c.is_ascii_control() || c.is_control() || c.is_whitespace()
        })
    {
        return None;
    }

    // Reject empty port suffixes like `https://example.com:` or `https://[::1]:/path`
    // that WHATWG URL parsers otherwise normalize away.
    let (_, rest) = trimmed.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.ends_with(':') {
        return None;
    }

    let parsed = Url::parse(trimmed).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return None;
    }
    let host_str = parsed.host_str()?;
    if host_str.is_empty() || host_str.bytes().all(|b| b == b'.') || parsed.host().is_none() {
        return None;
    }

    let canonical = parsed.as_str();
    if canonical.chars().any(|c| {
        c == '"' || c == '\\' || c.is_ascii_control() || c.is_control() || c.is_whitespace()
    }) {
        return None;
    }
    Some(canonical.to_string())
}

/// Validates an update metadata, checksum, or binary download URL against our strict
/// HTTPS + pinned GitHub host allowlist (default port 443 only, no trailing dots, no userinfo).
/// Loopback HTTP (`127.0.0.1` / `localhost`) is permitted strictly when `allow_loopback_http`
/// is `true` (explicit `VERSYXDESK_UPDATE_URL` override or isolated tests).
pub fn is_allowed_update_url(url: &Url, allow_loopback_http: bool) -> bool {
    if !url.username().is_empty() || url.password().is_some() {
        return false;
    }

    let Some(host_raw) = url.host_str() else {
        return false;
    };
    if host_raw.is_empty() || host_raw.ends_with('.') {
        return false;
    }
    let host = host_raw.to_ascii_lowercase();

    match url.scheme() {
        "https" => url.port().is_none() && is_allowed_github_host(&host),
        "http" => allow_loopback_http && is_loopback_host(&host),
        _ => false,
    }
}

fn is_loopback_host(host: &str) -> bool {
    matches!(host, "127.0.0.1" | "localhost")
}

fn is_allowed_github_host(host: &str) -> bool {
    matches!(
        host,
        "api.github.com"
            | "github.com"
            | "objects.githubusercontent.com"
            | "release-assets.githubusercontent.com"
            | "github-releases.githubusercontent.com"
    )
}

fn is_allowed_release_html_url(url: &Url, allow_loopback_http: bool) -> bool {
    if !is_allowed_update_url(url, allow_loopback_http) {
        return false;
    }
    match url.scheme() {
        "https" => url
            .host_str()
            .is_some_and(|h| h.eq_ignore_ascii_case("github.com")),
        "http" => allow_loopback_http,
        _ => false,
    }
}

fn default_latest_release_url() -> String {
    format!("https://api.github.com/repos/{DEFAULT_GITHUB_REPO}/releases/latest")
}

fn resolve_update_endpoint_from_env() -> Result<(String, bool), String> {
    match std::env::var(ENV_UPDATE_URL) {
        Ok(raw) if !raw.trim().is_empty() => {
            let trimmed = raw.trim();
            let parsed = Url::parse(trimmed)
                .map_err(|e| format!("Invalid {ENV_UPDATE_URL}: {e}"))?;
            if !is_allowed_update_url(&parsed, true) {
                return Err(format!(
                    "{ENV_UPDATE_URL} must use HTTPS on GitHub or loopback HTTP (http://127.0.0.1 or http://localhost)"
                ));
            }
            let allow_loopback = parsed.scheme() == "http"
                && parsed
                    .host_str()
                    .is_some_and(|h| !h.ends_with('.') && is_loopback_host(&h.to_ascii_lowercase()));
            Ok((parsed.to_string(), allow_loopback))
        }
        _ => Ok((default_latest_release_url(), false)),
    }
}

fn env_allows_loopback_http() -> bool {
    resolve_update_endpoint_from_env()
        .map(|(_, allow_loopback)| allow_loopback)
        .unwrap_or(false)
}

fn validate_redirect_hop(
    previous: &[Url],
    next: &Url,
    allow_loopback_http: bool,
) -> Result<(), String> {
    if previous.len() >= MAX_REDIRECTS {
        return Err("Too many redirects while contacting update server".to_string());
    }
    if previous.iter().any(|u| u.scheme() == "https") && next.scheme() != "https" {
        return Err(format!(
            "Blocked HTTPS-to-{} redirect downgrade (host={})",
            next.scheme(),
            next.host_str().unwrap_or("<unknown>")
        ));
    }
    if !is_allowed_update_url(next, allow_loopback_http) {
        return Err(format!(
            "Blocked redirect to disallowed update URL (scheme={}, host={})",
            next.scheme(),
            next.host_str().unwrap_or("<unknown>")
        ));
    }
    Ok(())
}

fn build_http_client(allow_loopback_http: bool, timeout_secs: u64) -> Result<reqwest::Client, String> {
    let policy = redirect::Policy::custom(move |attempt| {
        match validate_redirect_hop(attempt.previous(), attempt.url(), allow_loopback_http) {
            Ok(()) => attempt.follow(),
            Err(msg) => attempt.error(msg),
        }
    });

    let mut builder = reqwest::Client::builder()
        .redirect(policy)
        .https_only(!allow_loopback_http)
        .min_tls_version(reqwest::tls::Version::TLS_1_2)
        .connect_timeout(Duration::from_secs(CONNECT_TIMEOUT_SECS))
        .timeout(Duration::from_secs(timeout_secs));

    if allow_loopback_http {
        builder = builder.no_proxy();
    }

    builder
        .build()
        .map_err(|e| format!("Failed initializing update HTTP client: {e}"))
}

fn build_user_agent(version: &str) -> String {
    let clean: String = version
        .trim()
        .chars()
        .filter(|c| c.is_ascii_graphic() && !c.is_ascii_whitespace())
        .take(48)
        .collect();
    if clean.is_empty() {
        format!("VersyxDesk/{}", env!("CARGO_PKG_VERSION"))
    } else {
        format!("VersyxDesk/{clean}")
    }
}

fn truncate_utf8_bytes(input: &str, max_bytes: usize) -> String {
    if input.len() <= max_bytes {
        return input.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !input.is_char_boundary(end) {
        end -= 1;
    }
    input[..end].to_string()
}

async fn read_capped_bytes(
    mut response: reqwest::Response,
    max_bytes: usize,
    label: &str,
) -> Result<Vec<u8>, String> {
    if let Some(len) = response.content_length()
        && len > max_bytes as u64
    {
        return Err(format!(
            "{label} exceeds maximum allowed size ({max_bytes} bytes)"
        ));
    }

    let mut buf = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|e| format!("Failed reading {label}: {e}"))?
    {
        if buf.len().saturating_add(chunk.len()) > max_bytes {
            return Err(format!(
                "{label} exceeds maximum allowed size ({max_bytes} bytes)"
            ));
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

fn format_rate_limit_error(status: reqwest::StatusCode, headers: &HeaderMap) -> String {
    let remaining_zero = headers
        .get("x-ratelimit-remaining")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.trim() == "0");
    let retry_after = headers
        .get(RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty());

    if status == reqwest::StatusCode::TOO_MANY_REQUESTS || remaining_zero || retry_after.is_some() {
        if let Some(secs) = retry_after {
            format!(
                "GitHub API rate limit reached (HTTP {}). Retry after {secs}s or open GitHub Releases manually.",
                status.as_u16()
            )
        } else {
            format!(
                "GitHub API rate limit reached (HTTP {}). Please try again later or open GitHub Releases manually.",
                status.as_u16()
            )
        }
    } else {
        format!(
            "GitHub API access denied or rate limited (HTTP {}). Please try again later or open GitHub Releases manually.",
            status.as_u16()
        )
    }
}

/// Checks GitHub Releases (or `VERSYXDESK_UPDATE_URL` when explicitly overridden to a loopback
/// test server) for a newer stable release containing both `target.asset_name()` and
/// `SHA256SUMS.txt`.
pub async fn check_for_update(
    target: UpdateTarget,
    current_version: &str,
    cached_etag: Option<&str>,
    cached_release: Option<&UpdateReleaseInfo>,
) -> Result<UpdateCheckResult, String> {
    let (endpoint, allow_loopback_http) = resolve_update_endpoint_from_env()?;
    check_for_update_with_endpoint(
        &endpoint,
        allow_loopback_http,
        target,
        current_version,
        cached_etag,
        cached_release,
    )
    .await
}

/// Explicit-endpoint variant of [`check_for_update`] that does not read process environment
/// variables, enabling race-free automated testing against local mock servers.
pub async fn check_for_update_with_endpoint(
    endpoint_url: &str,
    allow_loopback_http: bool,
    target: UpdateTarget,
    current_version: &str,
    cached_etag: Option<&str>,
    cached_release: Option<&UpdateReleaseInfo>,
) -> Result<UpdateCheckResult, String> {
    let current_ver = SemVer::parse(current_version)
        .ok_or_else(|| format!("Invalid current version: {current_version}"))?;

    let parsed_endpoint = Url::parse(endpoint_url.trim())
        .map_err(|e| format!("Invalid update endpoint URL: {e}"))?;
    if !is_allowed_update_url(&parsed_endpoint, allow_loopback_http) {
        return Err(format!(
            "Disallowed update endpoint URL: scheme={}, host={}",
            parsed_endpoint.scheme(),
            parsed_endpoint.host_str().unwrap_or("<unknown>")
        ));
    }

    let client = build_http_client(allow_loopback_http, METADATA_TIMEOUT_SECS)?;

    let mut headers = HeaderMap::new();
    headers.insert(
        USER_AGENT,
        HeaderValue::from_str(&build_user_agent(current_version))
            .unwrap_or_else(|_| HeaderValue::from_static("VersyxDesk")),
    );
    headers.insert(
        ACCEPT,
        HeaderValue::from_static("application/vnd.github+json"),
    );
    headers.insert(
        HeaderName::from_static("x-github-api-version"),
        HeaderValue::from_static("2022-11-28"),
    );
    if let Some(etag) = cached_etag.map(str::trim).filter(|s| !s.is_empty())
        && let Ok(val) = HeaderValue::from_str(etag)
    {
        headers.insert(IF_NONE_MATCH, val);
    }

    let response = client
        .get(parsed_endpoint)
        .headers(headers)
        .send()
        .await
        .map_err(|e| format!("Failed checking for updates: {e}"))?;

    let status = response.status();
    let response_etag = response
        .headers()
        .get(ETAG)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);

    if status == reqwest::StatusCode::NOT_MODIFIED {
        let preserved_etag = response_etag.or_else(|| cached_etag.map(str::to_string));
        if let Some(cached) = cached_release
            && let Some(latest_ver) = SemVer::parse(&cached.version)
        {
            if !latest_ver.is_prerelease() && latest_ver > current_ver {
                return Ok(UpdateCheckResult {
                    outcome: UpdateCheckOutcome::UpdateAvailable(cached.clone()),
                    etag: preserved_etag,
                });
            }
            return Ok(UpdateCheckResult {
                outcome: UpdateCheckOutcome::UpToDate {
                    current_version: current_ver.to_string(),
                    latest_version: Some(latest_ver.to_string()),
                },
                etag: preserved_etag,
            });
        }
        return Ok(UpdateCheckResult {
            outcome: UpdateCheckOutcome::UpToDate {
                current_version: current_ver.to_string(),
                latest_version: None,
            },
            etag: preserved_etag,
        });
    }

    if status == reqwest::StatusCode::NOT_FOUND {
        return Ok(UpdateCheckResult {
            outcome: UpdateCheckOutcome::UpToDate {
                current_version: current_ver.to_string(),
                latest_version: None,
            },
            etag: response_etag,
        });
    }

    if status == reqwest::StatusCode::FORBIDDEN
        || status == reqwest::StatusCode::TOO_MANY_REQUESTS
    {
        return Err(format_rate_limit_error(status, response.headers()));
    }

    if !status.is_success() {
        return Err(format!(
            "Update server returned HTTP {}",
            status.as_u16()
        ));
    }

    let body_bytes =
        read_capped_bytes(response, MAX_API_RESPONSE_BYTES, "GitHub release metadata").await?;
    let payload: GitHubReleasePayload = serde_json::from_slice(&body_bytes)
        .map_err(|e| format!("Failed parsing release metadata JSON: {e}"))?;

    // Never offer drafts or pre-releases.
    if payload.draft || payload.prerelease {
        return Ok(UpdateCheckResult {
            outcome: UpdateCheckOutcome::UpToDate {
                current_version: current_ver.to_string(),
                latest_version: None,
            },
            etag: response_etag,
        });
    }

    let Some(latest_ver) = SemVer::parse(&payload.tag_name) else {
        return Ok(UpdateCheckResult {
            outcome: UpdateCheckOutcome::UpToDate {
                current_version: current_ver.to_string(),
                latest_version: None,
            },
            etag: response_etag,
        });
    };

    if latest_ver.is_prerelease() {
        return Ok(UpdateCheckResult {
            outcome: UpdateCheckOutcome::UpToDate {
                current_version: current_ver.to_string(),
                latest_version: None,
            },
            etag: response_etag,
        });
    }

    if latest_ver <= current_ver {
        return Ok(UpdateCheckResult {
            outcome: UpdateCheckOutcome::UpToDate {
                current_version: current_ver.to_string(),
                latest_version: Some(latest_ver.to_string()),
            },
            etag: response_etag,
        });
    }

    let desired_asset = target.asset_name();
    let binary_asset = payload.assets.iter().find(|a| a.name == desired_asset);
    let checksums_asset = payload
        .assets
        .iter()
        .find(|a| a.name == CHECKSUMS_ASSET_NAME);

    // Require BOTH the target executable and SHA256SUMS.txt before offering an update.
    // Omit `etag` here so subsequent checks do not hit `304 Not Modified`, preserving the
    // publishing-in-progress `latest_version` notice and picking up assets as soon as they attach.
    let (Some(binary_asset), Some(checksums_asset)) = (binary_asset, checksums_asset) else {
        return Ok(UpdateCheckResult {
            outcome: UpdateCheckOutcome::UpToDate {
                current_version: current_ver.to_string(),
                latest_version: Some(latest_ver.to_string()),
            },
            etag: None,
        });
    };

    let binary_url = Url::parse(binary_asset.browser_download_url.trim())
        .map_err(|e| format!("Invalid release asset download URL: {e}"))?;
    if !is_allowed_update_url(&binary_url, allow_loopback_http) {
        return Err(format!(
            "Release binary download URL points to a disallowed host: {}",
            binary_url.host_str().unwrap_or("<unknown>")
        ));
    }

    let checksums_url = Url::parse(checksums_asset.browser_download_url.trim())
        .map_err(|e| format!("Invalid release checksums download URL: {e}"))?;
    if !is_allowed_update_url(&checksums_url, allow_loopback_http) {
        return Err(format!(
            "Release checksums URL points to a disallowed host: {}",
            checksums_url.host_str().unwrap_or("<unknown>")
        ));
    }

    let html_url = payload
        .html_url
        .as_deref()
        .map(str::trim)
        .and_then(|u| Url::parse(u).ok())
        .filter(|u| is_allowed_release_html_url(u, allow_loopback_http))
        .map(|u| u.to_string())
        .unwrap_or_else(|| DEFAULT_RELEASES_PAGE_URL.to_string());

    let display_name = payload
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(payload.tag_name.trim())
        .to_string();

    let body = truncate_utf8_bytes(
        payload.body.as_deref().unwrap_or_default(),
        MAX_RELEASE_BODY_BYTES,
    );

    Ok(UpdateCheckResult {
        outcome: UpdateCheckOutcome::UpdateAvailable(UpdateReleaseInfo {
            version: latest_ver.to_string(),
            tag_name: payload.tag_name,
            name: display_name,
            body,
            html_url,
            published_at: payload.published_at,
            asset_name: binary_asset.name.clone(),
            asset_size: binary_asset.size,
            asset_download_url: binary_url.to_string(),
            checksums_download_url: checksums_url.to_string(),
        }),
        etag: response_etag,
    })
}

/// Parses a `SHA256SUMS.txt` document (LF or CRLF, optional UTF-8 BOM, optional GNU `*` binary
/// marker) and returns the lowercase 64-character hex digest matching `target_asset`.
///
/// Returns `None` if no valid entry matches or if conflicting digests exist for `target_asset`.
pub fn parse_sha256sums(content: &str, target_asset: &str) -> Option<String> {
    let cleaned = content.strip_prefix('\u{FEFF}').unwrap_or(content);
    let mut matched: Option<String> = None;

    for raw_line in cleaned.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some(split_idx) = line.find([' ', '\t']) else {
            continue;
        };
        let hash_part = &line[..split_idx];
        if hash_part.len() != 64 || !hash_part.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        let rest = line[split_idx..].trim_start_matches([' ', '\t']);
        let filename = rest.strip_prefix('*').unwrap_or(rest).trim();
        if filename == target_asset {
            let lower = hash_part.to_ascii_lowercase();
            if let Some(prev) = &matched {
                if prev != &lower {
                    // Fail closed on conflicting checksum entries for the same file.
                    return None;
                }
            } else {
                matched = Some(lower);
            }
        }
    }

    matched
}

fn hex_to_32_bytes(hex: &str) -> Option<[u8; 32]> {
    if hex.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    let bytes = hex.as_bytes();
    for i in 0..32 {
        let hi = hex_nibble(bytes[i * 2])?;
        let lo = hex_nibble(bytes[i * 2 + 1])?;
        out[i] = (hi << 4) | lo;
    }
    Some(out)
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn bytes_to_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn is_symlink_or_reparse_point(meta: &fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return true;
        }
    }
    false
}

fn reject_symlink_or_reparse_point(path: &Path) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if is_symlink_or_reparse_point(&meta) {
                return Err(format!(
                    "Refusing to follow symlink or reparse point: {}",
                    path.display()
                ));
            }
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!(
            "Failed inspecting path metadata for {}: {e}",
            path.display()
        )),
    }
}

fn apply_owner_acl_or_warn(path: &Path) {
    if let Err(err) = restrict_path_to_owner(path) {
        tracing::warn!(
            path = %path.display(),
            "Failed restricting update path ACL to owner: {err}"
        );
    }
}

/// Owns the async `.part` file handle and deletes the incomplete `.part` file automatically on
/// error, panic, or async task cancellation/abort. Closing the file handle before `remove_file`
/// (with a bounded blocking retry fallback if an in-flight write was aborted on Windows) ensures
/// deterministic cleanup without `ERROR_SHARING_VIOLATION`.
struct PartFileGuard {
    path: PathBuf,
    file: Option<tokio::fs::File>,
    armed: bool,
}

impl PartFileGuard {
    fn create(path: PathBuf) -> Result<Self, String> {
        reject_symlink_or_reparse_point(&path)?;
        let file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|e| format!("Failed creating staging file {}: {e}", path.display()))?;
        apply_owner_acl_or_warn(&path);
        Ok(Self {
            path,
            file: Some(tokio::fs::File::from_std(file)),
            armed: true,
        })
    }

    async fn write_all(&mut self, bytes: &[u8]) -> Result<(), String> {
        let file = self
            .file
            .as_mut()
            .ok_or_else(|| "Staging file handle already closed".to_string())?;
        file.write_all(bytes)
            .await
            .map_err(|e| format!("Failed writing update staging file: {e}"))
    }

    async fn flush_and_close(&mut self) -> Result<(), String> {
        if let Some(mut file) = self.file.take() {
            file.flush()
                .await
                .map_err(|e| format!("Failed flushing update staging file: {e}"))?;
            file.sync_all()
                .await
                .map_err(|e| format!("Failed syncing update staging file: {e}"))?;
        }
        Ok(())
    }

    fn disarm(&mut self) {
        self.armed = false;
    }

    async fn cleanup_async(mut self) {
        drop(self.file.take());
        if !self.armed {
            return;
        }
        self.armed = false;
        let path = self.path.clone();
        let _ = tokio::task::spawn_blocking(move || remove_part_file_with_retry(&path)).await;
    }
}

fn remove_part_file_with_retry(path: &Path) {
    for attempt in 0..=5 {
        if fs::remove_file(path).is_ok() || fs::symlink_metadata(path).is_err() {
            break;
        }
        if attempt < 5 {
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

impl Drop for PartFileGuard {
    fn drop(&mut self) {
        drop(self.file.take());
        if !self.armed {
            return;
        }
        let path = self.path.clone();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn_blocking(move || remove_part_file_with_retry(&path));
        } else {
            remove_part_file_with_retry(&path);
        }
    }
}

/// Downloads `SHA256SUMS.txt` and the target binary into `<data_dir>/updates/v<version>/`,
/// verifies Windows PE `MZ` magic and constant-time SHA-256 checksum, and atomically promotes
/// the verified file from `.part` to `<asset_name>`.
pub async fn download_and_verify_update<F>(
    release: &UpdateReleaseInfo,
    target: UpdateTarget,
    on_progress: F,
) -> Result<StagedUpdate, String>
where
    F: Fn(DownloadProgress) + Send + Sync + 'static,
{
    let allow_loopback_http = env_allows_loopback_http();
    download_and_verify_update_to_dir(
        release,
        target,
        &resolve_data_dir(),
        allow_loopback_http,
        on_progress,
    )
    .await
}

/// Explicit-directory variant of [`download_and_verify_update`] for isolated tests.
pub async fn download_and_verify_update_to_dir<F>(
    release: &UpdateReleaseInfo,
    target: UpdateTarget,
    data_dir: &Path,
    allow_loopback_http: bool,
    on_progress: F,
) -> Result<StagedUpdate, String>
where
    F: Fn(DownloadProgress) + Send + Sync + 'static,
{
    let ver = SemVer::parse(&release.version)
        .ok_or_else(|| format!("Invalid release version: {}", release.version))?;

    let checksums_url = Url::parse(release.checksums_download_url.trim())
        .map_err(|e| format!("Invalid checksums URL: {e}"))?;
    if !is_allowed_update_url(&checksums_url, allow_loopback_http) {
        return Err(format!(
            "Blocked checksums download from disallowed host: {}",
            checksums_url.host_str().unwrap_or("<unknown>")
        ));
    }

    let binary_url = Url::parse(release.asset_download_url.trim())
        .map_err(|e| format!("Invalid binary download URL: {e}"))?;
    if !is_allowed_update_url(&binary_url, allow_loopback_http) {
        return Err(format!(
            "Blocked binary download from disallowed host: {}",
            binary_url.host_str().unwrap_or("<unknown>")
        ));
    }

    let client = build_http_client(allow_loopback_http, DOWNLOAD_TIMEOUT_SECS)?;
    let ua = HeaderValue::from_str(&build_user_agent(env!("CARGO_PKG_VERSION")))
        .unwrap_or_else(|_| HeaderValue::from_static("VersyxDesk"));

    on_progress(DownloadProgress {
        downloaded_bytes: 0,
        total_bytes: (release.asset_size > 0).then_some(release.asset_size),
        stage: DownloadStage::FetchingChecksums,
    });

    // 1. Download and parse SHA256SUMS.txt (capped at 64 KB).
    let checksums_resp = client
        .get(checksums_url)
        .header(USER_AGENT, ua.clone())
        .send()
        .await
        .map_err(|e| format!("Failed downloading {CHECKSUMS_ASSET_NAME}: {e}"))?;

    if !checksums_resp.status().is_success() {
        return Err(format!(
            "Failed downloading {CHECKSUMS_ASSET_NAME} (HTTP {})",
            checksums_resp.status().as_u16()
        ));
    }

    let checksums_bytes =
        read_capped_bytes(checksums_resp, MAX_CHECKSUMS_BYTES, CHECKSUMS_ASSET_NAME).await?;
    let checksums_text = String::from_utf8(checksums_bytes)
        .map_err(|_| format!("{CHECKSUMS_ASSET_NAME} is not valid UTF-8"))?;

    let asset_name = target.asset_name();
    let expected_hex = parse_sha256sums(&checksums_text, asset_name)
        .ok_or_else(|| format!("{CHECKSUMS_ASSET_NAME} is missing a valid SHA-256 entry for {asset_name}"))?;
    let expected_digest = hex_to_32_bytes(&expected_hex)
        .ok_or_else(|| format!("Invalid SHA-256 hex digest for {asset_name}"))?;

    // 2. Prepare owner-only staging directory off the async runtime: <data_dir>/updates/v<version>/
    let updates_root = data_dir.join("updates");
    let staging_dir = updates_root.join(format!("v{ver}"));
    let final_path = staging_dir.join(asset_name);
    let part_path = staging_dir.join(format!(
        "{asset_name}.{}.part",
        uuid::Uuid::new_v4().simple()
    ));

    let prep_updates_root = updates_root.clone();
    let prep_staging_dir = staging_dir.clone();
    let prep_final_path = final_path.clone();
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        reject_symlink_or_reparse_point(&prep_updates_root)?;
        fs::create_dir_all(&prep_updates_root).map_err(|e| {
            format!(
                "Failed creating updates directory {}: {e}",
                prep_updates_root.display()
            )
        })?;
        reject_symlink_or_reparse_point(&prep_updates_root)?;
        apply_owner_acl_or_warn(&prep_updates_root);

        reject_symlink_or_reparse_point(&prep_staging_dir)?;
        fs::create_dir_all(&prep_staging_dir).map_err(|e| {
            format!(
                "Failed creating staging directory {}: {e}",
                prep_staging_dir.display()
            )
        })?;
        reject_symlink_or_reparse_point(&prep_staging_dir)?;
        apply_owner_acl_or_warn(&prep_staging_dir);

        reject_symlink_or_reparse_point(&prep_final_path)?;
        Ok(())
    })
    .await
    .map_err(|e| format!("Failed preparing update staging directory: {e}"))??;

    // 3. Stream binary into unique `.part` file with RAII cleanup guard and 256 MB cap.
    let mut binary_resp = client
        .get(binary_url)
        .header(USER_AGENT, ua)
        .send()
        .await
        .map_err(|e| format!("Failed downloading {asset_name}: {e}"))?;

    if !binary_resp.status().is_success() {
        return Err(format!(
            "Failed downloading {asset_name} (HTTP {})",
            binary_resp.status().as_u16()
        ));
    }

    if let Some(cl) = binary_resp.content_length()
        && cl > MAX_BINARY_BYTES
    {
        return Err(format!(
            "Update binary exceeds maximum allowed size ({MAX_BINARY_BYTES} bytes)"
        ));
    }

    let total_bytes = binary_resp
        .content_length()
        .or_else(|| (release.asset_size > 0).then_some(release.asset_size));

    on_progress(DownloadProgress {
        downloaded_bytes: 0,
        total_bytes,
        stage: DownloadStage::DownloadingBinary,
    });

    let part_path_for_create = part_path.clone();
    let mut part_guard = tokio::task::spawn_blocking(move || PartFileGuard::create(part_path_for_create))
        .await
        .map_err(|e| format!("Failed creating update staging file: {e}"))??;

    let stream_and_verify_res: Result<u64, String> = async {
        let mut hasher = Sha256::new();
        let mut downloaded_bytes: u64 = 0;
        let mut last_reported_bytes: u64 = 0;
        let mut magic_buf = [0u8; 2];
        let mut magic_len: usize = 0;

        while let Some(chunk) = binary_resp
            .chunk()
            .await
            .map_err(|e| format!("Download interrupted for {asset_name}: {e}"))?
        {
            if chunk.is_empty() {
                continue;
            }
            let next_total = downloaded_bytes.saturating_add(chunk.len() as u64);
            if next_total > MAX_BINARY_BYTES {
                return Err(format!(
                    "Update binary exceeds maximum allowed size ({MAX_BINARY_BYTES} bytes)"
                ));
            }
            if magic_len < 2 {
                let take = (2 - magic_len).min(chunk.len());
                magic_buf[magic_len..magic_len + take].copy_from_slice(&chunk[..take]);
                magic_len += take;
            }
            part_guard.write_all(&chunk).await?;
            hasher.update(&chunk);
            downloaded_bytes = next_total;

            if downloaded_bytes.saturating_sub(last_reported_bytes) >= PROGRESS_REPORT_STEP_BYTES
                || total_bytes == Some(downloaded_bytes)
            {
                last_reported_bytes = downloaded_bytes;
                on_progress(DownloadProgress {
                    downloaded_bytes,
                    total_bytes,
                    stage: DownloadStage::DownloadingBinary,
                });
            }
        }

        if downloaded_bytes != last_reported_bytes {
            on_progress(DownloadProgress {
                downloaded_bytes,
                total_bytes: total_bytes.or(Some(downloaded_bytes)),
                stage: DownloadStage::DownloadingBinary,
            });
        }

        // 4. Verify PE header magic and constant-time SHA-256 digest.
        on_progress(DownloadProgress {
            downloaded_bytes,
            total_bytes: Some(downloaded_bytes),
            stage: DownloadStage::VerifyingChecksum,
        });

        if magic_len < 2 || &magic_buf != b"MZ" {
            return Err(format!(
                "Downloaded {asset_name} is not a valid Windows PE executable (missing 'MZ' header)"
            ));
        }

        let actual_digest = hasher.finalize();
        if !bool::from(actual_digest.as_slice().ct_eq(&expected_digest)) {
            let actual_hex = bytes_to_hex(actual_digest.as_slice());
            return Err(format!(
                "SHA-256 checksum mismatch for {asset_name} (expected {expected_hex}, got {actual_hex})"
            ));
        }

        // 5. Flush/close async handle before final atomic rename.
        part_guard.flush_and_close().await?;
        Ok(downloaded_bytes)
    }
    .await;

    let downloaded_bytes = match stream_and_verify_res {
        Ok(bytes) => bytes,
        Err(err) => {
            part_guard.cleanup_async().await;
            return Err(err);
        }
    };

    let finalize_part_path = part_path.clone();
    let finalize_final_path = final_path.clone();
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        reject_symlink_or_reparse_point(&finalize_part_path)?;
        reject_symlink_or_reparse_point(&finalize_final_path)?;
        fs::rename(&finalize_part_path, &finalize_final_path).map_err(|e| {
            format!(
                "Failed finalizing verified update at {}: {e}",
                finalize_final_path.display()
            )
        })?;
        part_guard.disarm();
        apply_owner_acl_or_warn(&finalize_final_path);
        Ok(())
    })
    .await
    .map_err(|e| format!("Failed finalizing verified update: {e}"))??;

    on_progress(DownloadProgress {
        downloaded_bytes,
        total_bytes: Some(downloaded_bytes),
        stage: DownloadStage::ReadyToInstall,
    });

    Ok(StagedUpdate {
        version: ver.to_string(),
        staged_path: final_path,
        sha256_hex: expected_hex,
        size_bytes: downloaded_bytes,
    })
}

/// Checks whether the executable at `exe_path` is eligible for in-place self-updating.
pub fn check_install_eligibility(exe_path: &Path) -> InstallEligibility {
    #[cfg(not(target_os = "windows"))]
    {
        let _ = exe_path;
        InstallEligibility::UnsupportedPlatform
    }

    #[cfg(target_os = "windows")]
    {
        if is_cargo_checkout_exe(exe_path) {
            return InstallEligibility::CargoCheckout {
                exe_path: exe_path.to_path_buf(),
            };
        }

        let Some(parent) = exe_path.parent() else {
            return InstallEligibility::ReadOnlyDirectory {
                exe_path: exe_path.to_path_buf(),
            };
        };

        if !probe_directory_writable(parent) {
            return InstallEligibility::ReadOnlyDirectory {
                exe_path: exe_path.to_path_buf(),
            };
        }

        InstallEligibility::Supported {
            exe_path: exe_path.to_path_buf(),
        }
    }
}

/// Convenience wrapper around [`check_install_eligibility`] for `std::env::current_exe()`.
pub fn current_install_eligibility() -> InstallEligibility {
    match std::env::current_exe() {
        Ok(exe_path) => check_install_eligibility(&exe_path),
        Err(_) => InstallEligibility::UnsupportedPlatform,
    }
}

#[cfg(any(target_os = "windows", test))]
fn is_cargo_checkout_exe(exe_path: &Path) -> bool {
    // Same workspace checkout detection as `store::config::resolve_data_dir()`.
    for ancestor in exe_path.ancestors().skip(1).take(5) {
        if ancestor.join("Cargo.toml").is_file() && ancestor.join("crates").is_dir() {
            return true;
        }
    }

    // Also catch any Cargo `target/` build directory (e.g. target/debug, target/release, target/<triple>/release).
    for ancestor in exe_path.ancestors().skip(1).take(5) {
        if ancestor
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("target"))
            && ancestor
                .parent()
                .is_some_and(|p| p.join("Cargo.toml").is_file())
        {
            return true;
        }
    }

    false
}

#[cfg(any(target_os = "windows", test))]
fn probe_directory_writable(dir: &Path) -> bool {
    if !dir.is_dir() {
        return false;
    }
    let probe_path = dir.join(format!(
        ".versyxdesk-write-probe-{}.tmp",
        uuid::Uuid::new_v4()
    ));
    match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe_path)
    {
        Ok(file) => {
            drop(file);
            let _ = fs::remove_file(&probe_path);
            true
        }
        Err(_) => false,
    }
}

/// Computes the companion `<exe>.old` path derived strictly from `exe_path`.
pub fn old_executable_path(exe_path: &Path) -> PathBuf {
    let mut os = exe_path.as_os_str().to_os_string();
    os.push(".old");
    PathBuf::from(os)
}

fn new_executable_path(exe_path: &Path) -> PathBuf {
    let mut os = exe_path.as_os_str().to_os_string();
    os.push(".new");
    PathBuf::from(os)
}

/// Re-verifies a staged update binary on disk (PE `MZ` header + constant-time SHA-256 match).
pub fn verify_staged_update(staged: &StagedUpdate) -> Result<(), String> {
    verify_file_pe_and_sha256(&staged.staged_path, &staged.sha256_hex)
}

fn verify_file_pe_and_sha256(path: &Path, expected_sha256_hex: &str) -> Result<(), String> {
    reject_symlink_or_reparse_point(path)?;
    let expected_digest = hex_to_32_bytes(expected_sha256_hex.trim())
        .ok_or_else(|| "Invalid expected SHA-256 digest".to_string())?;

    let mut file = fs::File::open(path)
        .map_err(|e| format!("Failed opening staged update {}: {e}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut total: u64 = 0;
    let mut magic_buf = [0u8; 2];
    let mut magic_len: usize = 0;

    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| format!("Failed reading staged update {}: {e}", path.display()))?;
        if n == 0 {
            break;
        }
        total = total.saturating_add(n as u64);
        if total > MAX_BINARY_BYTES {
            return Err(format!(
                "Staged update exceeds maximum allowed size ({MAX_BINARY_BYTES} bytes)"
            ));
        }
        if magic_len < 2 {
            let take = (2 - magic_len).min(n);
            magic_buf[magic_len..magic_len + take].copy_from_slice(&buf[..take]);
            magic_len += take;
        }
        hasher.update(&buf[..n]);
    }

    if magic_len < 2 || &magic_buf != b"MZ" {
        return Err("Staged update is not a valid Windows PE executable".to_string());
    }

    let actual_digest = hasher.finalize();
    if !bool::from(actual_digest.as_slice().ct_eq(&expected_digest)) {
        return Err(format!(
            "Staged update failed SHA-256 re-verification (expected {}, got {})",
            expected_sha256_hex.to_ascii_lowercase(),
            bytes_to_hex(actual_digest.as_slice())
        ));
    }

    Ok(())
}

fn copy_and_sync_file(
    src: &Path,
    dst: &Path,
    expected_sha256_hex: Option<&str>,
) -> Result<(), String> {
    reject_symlink_or_reparse_point(src)?;
    reject_symlink_or_reparse_point(dst)?;

    let expected_digest = match expected_sha256_hex {
        Some(hex) => Some(
            hex_to_32_bytes(hex.trim())
                .ok_or_else(|| "Invalid expected SHA-256 digest".to_string())?,
        ),
        None => None,
    };

    match fs::symlink_metadata(dst) {
        Ok(meta) => {
            if is_symlink_or_reparse_point(&meta) {
                return Err(format!(
                    "Refusing to overwrite symlink or reparse point: {}",
                    dst.display()
                ));
            }
            if !meta.is_file() {
                return Err(format!(
                    "Replacement path is not a regular file: {}",
                    dst.display()
                ));
            }
            fs::remove_file(dst).map_err(|e| {
                format!("Failed removing stale replacement file {}: {e}", dst.display())
            })?;
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            return Err(format!(
                "Failed inspecting replacement path {}: {e}",
                dst.display()
            ));
        }
    }

    let copy_res = (|| -> Result<(), String> {
        let mut reader = fs::File::open(src)
            .map_err(|e| format!("Failed opening staged binary {}: {e}", src.display()))?;
        let mut writer = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(dst)
            .map_err(|e| format!("Failed creating replacement file {}: {e}", dst.display()))?;

        let mut hasher = Sha256::new();
        let mut buf = [0u8; 64 * 1024];
        let mut total: u64 = 0;
        let mut magic_buf = [0u8; 2];
        let mut magic_len: usize = 0;

        loop {
            let n = reader
                .read(&mut buf)
                .map_err(|e| format!("Failed reading staged binary: {e}"))?;
            if n == 0 {
                break;
            }
            total = total.saturating_add(n as u64);
            if total > MAX_BINARY_BYTES {
                return Err(format!(
                    "Staged binary exceeds maximum allowed size ({MAX_BINARY_BYTES} bytes)"
                ));
            }
            if magic_len < 2 {
                let take = (2 - magic_len).min(n);
                magic_buf[magic_len..magic_len + take].copy_from_slice(&buf[..take]);
                magic_len += take;
            }
            writer
                .write_all(&buf[..n])
                .map_err(|e| format!("Failed writing replacement file: {e}"))?;
            if expected_digest.is_some() {
                hasher.update(&buf[..n]);
            }
        }

        if let Some(expected) = expected_digest {
            if magic_len < 2 || &magic_buf != b"MZ" {
                return Err("Copied update binary is missing PE 'MZ' header".to_string());
            }
            let actual = hasher.finalize();
            if !bool::from(actual.as_slice().ct_eq(&expected)) {
                return Err(
                    "Copied update binary failed SHA-256 verification before swap".to_string(),
                );
            }
        }

        writer
            .flush()
            .map_err(|e| format!("Failed flushing replacement file: {e}"))?;
        writer
            .sync_all()
            .map_err(|e| format!("Failed syncing replacement file: {e}"))?;
        Ok(())
    })();

    if let Err(err) = copy_res {
        let _ = fs::remove_file(dst);
        return Err(err);
    }

    Ok(())
}

/// Atomically saves a verified staged update binary to a user-selected destination path.
///
/// Guards against self-truncation (`dest_path == staged.staged_path`), refuses symlinks/reparse
/// points, re-verifies the PE header and SHA-256 digest while writing to a sibling temp file,
/// fsyncs, and atomically renames into `dest_path` (removing the temp file on any error).
pub fn copy_verified_update_to_destination(
    staged: &StagedUpdate,
    dest_path: &Path,
) -> Result<(), String> {
    let same_file = match (
        fs::canonicalize(&staged.staged_path),
        fs::canonicalize(dest_path),
    ) {
        (Ok(src), Ok(dst)) => src == dst,
        _ => staged.staged_path == dest_path,
    };
    if same_file {
        return Err(
            "Choose a destination path different from the internal staged update file".to_string(),
        );
    }

    if let Some(parent) = dest_path.parent()
        && !parent.as_os_str().is_empty()
    {
        reject_symlink_or_reparse_point(parent)?;
    }
    reject_symlink_or_reparse_point(dest_path)?;

    verify_staged_update(staged)?;

    let file_name = dest_path
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("VersyxDesk.exe");
    let tmp_path = dest_path.with_file_name(format!(
        "{file_name}.versyxtmp.{}",
        uuid::Uuid::new_v4().simple()
    ));

    copy_and_sync_file(&staged.staged_path, &tmp_path, Some(&staged.sha256_hex))?;
    if let Err(err) = fs::rename(&tmp_path, dest_path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!(
            "Failed saving verified update to {}: {err}",
            dest_path.display()
        ));
    }

    Ok(())
}

fn rollback_executable_swap(current_exe: &Path, old_path: &Path) -> String {
    let Ok(old_meta) = fs::symlink_metadata(old_path) else {
        return String::new();
    };
    if is_symlink_or_reparse_point(&old_meta) || !old_meta.is_file() {
        return " (WARNING: automatic rollback skipped because backup path is not a regular file)"
            .to_string();
    }
    let current_is_regular_file = match fs::symlink_metadata(current_exe) {
        Ok(cur_meta) => {
            if is_symlink_or_reparse_point(&cur_meta) || !cur_meta.is_file() {
                return " (WARNING: automatic rollback skipped because target path is not a regular file)"
                    .to_string();
            }
            true
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(_) => {
            return " (WARNING: automatic rollback skipped because target path could not be inspected)"
                .to_string();
        }
    };
    if fs::rename(old_path, current_exe).is_ok() {
        return " (rolled back previous executable)".to_string();
    }
    if current_is_regular_file {
        let _ = fs::remove_file(current_exe);
    }
    if fs::rename(old_path, current_exe).is_ok() {
        return " (rolled back previous executable)".to_string();
    }
    format!(
        " (WARNING: automatic rollback failed; previous executable remains at {})",
        old_path.display()
    )
}

fn swap_executable_files_internal<R>(
    current_exe: &Path,
    staged_exe: &Path,
    expected_sha256_hex: Option<&str>,
    promote_new_to_current: R,
) -> Result<PathBuf, String>
where
    R: FnOnce(&Path, &Path) -> std::io::Result<()>,
{
    if current_exe == staged_exe {
        return Err("Current executable and staged executable paths must differ".to_string());
    }
    reject_symlink_or_reparse_point(current_exe)?;
    reject_symlink_or_reparse_point(staged_exe)?;
    if !current_exe.is_file() {
        return Err(format!(
            "Current executable does not exist: {}",
            current_exe.display()
        ));
    }
    if !staged_exe.is_file() {
        return Err(format!(
            "Staged executable does not exist: {}",
            staged_exe.display()
        ));
    }

    let new_path = new_executable_path(current_exe);
    let old_path = old_executable_path(current_exe);
    reject_symlink_or_reparse_point(&new_path)?;
    reject_symlink_or_reparse_point(&old_path)?;

    // 1. Copy staged binary onto the same volume as `<exe>.new` and flush to disk.
    copy_and_sync_file(staged_exe, &new_path, expected_sha256_hex)?;

    // 2. Remove any stale regular `<exe>.old` before moving the active executable aside.
    match fs::symlink_metadata(&old_path) {
        Ok(meta) => {
            if is_symlink_or_reparse_point(&meta) {
                let _ = fs::remove_file(&new_path);
                return Err(format!(
                    "Refusing to remove symlink or reparse point at backup path {}",
                    old_path.display()
                ));
            }
            if let Err(e) = fs::remove_file(&old_path) {
                let _ = fs::remove_file(&new_path);
                return Err(format!(
                    "Failed removing stale backup executable {}: {e}",
                    old_path.display()
                ));
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            let _ = fs::remove_file(&new_path);
            return Err(format!(
                "Failed inspecting backup executable {}: {e}",
                old_path.display()
            ));
        }
    }

    // 3. Rename running `<exe>` -> `<exe>.old`.
    if let Err(e) = fs::rename(current_exe, &old_path) {
        let _ = fs::remove_file(&new_path);
        return Err(format!(
            "Failed moving current executable {} aside: {e}",
            current_exe.display()
        ));
    }

    // 4. Rename `<exe>.new` -> `<exe>`, rolling back `<exe>.old` -> `<exe>` immediately on failure.
    if let Err(e) = promote_new_to_current(&new_path, current_exe) {
        let rollback_note = rollback_executable_swap(current_exe, &old_path);
        let _ = fs::remove_file(&new_path);
        return Err(format!(
            "Failed promoting staged executable into {}: {e}{rollback_note}",
            current_exe.display()
        ));
    }

    Ok(old_path)
}

/// Atomically swaps `staged_exe` into `current_exe` on the same volume via `<exe>.new` and
/// `<exe>.old`, rolling back immediately if promotion fails. Returns the path to `<exe>.old`.
pub fn swap_executable_files(current_exe: &Path, staged_exe: &Path) -> Result<PathBuf, String> {
    swap_executable_files_internal(current_exe, staged_exe, None, |src, dst| {
        fs::rename(src, dst)
    })
}

/// Verifies that the current executable is eligible for in-place replacement and that `staged`
/// still exists on disk with valid PE `MZ` magic and matching SHA-256 digest.
///
/// Call this off the UI thread before tearing down active sessions or AI runs so pre-flight
/// failures (e.g., quarantined staged binary or read-only install directory) preserve live work.
pub fn preflight_staged_update(staged: &StagedUpdate) -> Result<PathBuf, String> {
    let exe_path = match current_install_eligibility() {
        InstallEligibility::Supported { exe_path } => exe_path,
        InstallEligibility::CargoCheckout { exe_path } => {
            return Err(format!(
                "In-place updates are disabled inside a Cargo development checkout ({})",
                exe_path.display()
            ));
        }
        InstallEligibility::ReadOnlyDirectory { exe_path } => {
            return Err(format!(
                "Cannot update in place because the installation directory is read-only ({})",
                exe_path.display()
            ));
        }
        InstallEligibility::UnsupportedPlatform => {
            return Err("In-place executable self-update is only supported on Windows".to_string());
        }
    };

    verify_staged_update(staged)?;
    Ok(exe_path)
}

/// Re-verifies `staged`, swaps it into the currently running executable, and launches the new
/// executable directly with `--post-update-wait-pid <current_pid>`.
///
/// On launch failure, immediately rolls back `<exe>.old` -> `<exe>` so the installation is never
/// left broken.
pub fn apply_staged_update_and_relaunch(staged: &StagedUpdate) -> Result<(), String> {
    // TOCTOU defense #1: re-verify install eligibility and staged file before touching the target directory.
    let exe_path = preflight_staged_update(staged)?;

    // TOCTOU defense #2: re-verify the exact bytes copied into `<exe>.new` before renaming.
    let old_path = swap_executable_files_internal(
        &exe_path,
        &staged.staged_path,
        Some(&staged.sha256_hex),
        |src, dst| fs::rename(src, dst),
    )?;

    // Spawn the newly swapped executable directly (zero shell / PowerShell / batch scripts).
    let current_pid = std::process::id().to_string();
    let mut cmd = Command::new(&exe_path);
    cmd.arg(POST_UPDATE_WAIT_PID_FLAG)
        .arg(&current_pid)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    if let Err(err) = cmd.spawn() {
        let rollback_note = rollback_executable_swap(&exe_path, &old_path);
        return Err(format!(
            "Failed launching updated executable {}: {err}{rollback_note}",
            exe_path.display()
        ));
    }

    Ok(())
}

fn parse_post_update_wait_pid<I, S>(args: I) -> Option<u32>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut iter = args.into_iter();
    let _program = iter.next();
    while let Some(arg) = iter.next() {
        let s = arg.as_ref();
        if s == POST_UPDATE_WAIT_PID_FLAG {
            let pid = iter.next()?.as_ref().trim().parse::<u32>().ok()?;
            return (pid != 0).then_some(pid);
        }
        if let Some(rest) = s.strip_prefix(POST_UPDATE_WAIT_PID_FLAG)
            && let Some(val) = rest.strip_prefix('=')
        {
            let pid = val.trim().parse::<u32>().ok()?;
            return (pid != 0).then_some(pid);
        }
    }
    None
}

#[cfg(target_os = "windows")]
fn wait_for_process_exit(pid: u32, timeout_ms: u32) {
    use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject};

    if pid == 0 || pid == std::process::id() {
        return;
    }

    unsafe {
        if let Ok(handle) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            let res = WaitForSingleObject(handle, timeout_ms);
            let _ = CloseHandle(handle);
            if res != WAIT_OBJECT_0 {
                tracing::warn!(
                    "Waiting for previous VersyxDesk process (PID {pid}) returned {res:?}"
                );
            }
        }
    }
}

#[cfg(not(target_os = "windows"))]
fn wait_for_process_exit(_pid: u32, _timeout_ms: u32) {}

/// Best-effort deletion of `<exe_path>.old` derived strictly from `exe_path`.
/// Returns `true` if the `.old` file existed and was deleted.
pub fn cleanup_old_executable(exe_path: &Path, retry: bool) -> bool {
    let old_path = old_executable_path(exe_path);
    let Ok(meta) = fs::symlink_metadata(&old_path) else {
        return false;
    };
    if is_symlink_or_reparse_point(&meta) || !meta.is_file() {
        tracing::warn!(
            path = %old_path.display(),
            "Skipping cleanup of non-regular or symlinked .old path"
        );
        return false;
    }

    let attempts = if retry { OLD_CLEANUP_RETRY_ATTEMPTS } else { 1 };
    for attempt in 0..attempts {
        match fs::remove_file(&old_path) {
            Ok(()) => return true,
            Err(_) if attempt + 1 < attempts => {
                std::thread::sleep(Duration::from_millis(OLD_CLEANUP_RETRY_DELAY_MS));
            }
            Err(_) => return false,
        }
    }
    false
}

/// Removes stale version staging folders under `<data_dir>/updates/`.
///
/// When `prune_all` is `true` (post-update handoff), removes all staged version directories.
/// Otherwise removes directories whose SemVer is `<= current_version` as well as leftover `.part`
/// files inside `<data_dir>/updates/` and inside retained `updates/v*/` subdirectories.
pub fn prune_stale_staging_dirs(data_dir: &Path, prune_all: bool, current_version: &str) {
    let updates_root = data_dir.join("updates");
    let Ok(root_meta) = fs::symlink_metadata(&updates_root) else {
        return;
    };
    if is_symlink_or_reparse_point(&root_meta) || !root_meta.is_dir() {
        return;
    }
    let Ok(entries) = fs::read_dir(&updates_root) else {
        return;
    };
    let current_ver = SemVer::parse(current_version);

    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if is_symlink_or_reparse_point(&meta) {
            continue;
        }
        let name = entry.file_name();
        let name_str = name.to_string_lossy();

        if meta.is_dir() {
            let should_remove = if prune_all {
                true
            } else if let (Some(curr), Some(folder_ver)) = (&current_ver, SemVer::parse(&name_str)) {
                &folder_ver <= curr
            } else {
                false
            };

            if should_remove {
                let _ = fs::remove_dir_all(&path);
            } else if let Ok(sub_entries) = fs::read_dir(&path) {
                // Prune any crashed/orphaned `.part` files inside retained version staging folders.
                for sub in sub_entries.flatten() {
                    let sub_path = sub.path();
                    let sub_name = sub.file_name();
                    if sub_name.to_string_lossy().ends_with(".part")
                        && let Ok(sub_meta) = fs::symlink_metadata(&sub_path)
                        && !is_symlink_or_reparse_point(&sub_meta)
                        && sub_meta.is_file()
                    {
                        let _ = fs::remove_file(&sub_path);
                    }
                }
            }
        } else if meta.is_file() && name_str.ends_with(".part") {
            let _ = fs::remove_file(&path);
        }
    }
}

/// Performs post-update handoff and cleanup at application startup (call before binding local
/// server ports):
///
/// 1. If `--post-update-wait-pid <pid>` was passed, waits up to 10s for the previous process to
///    exit cleanly so port `4680` and `<current_exe>.old` locks release.
/// 2. Deletes **only** `<current_exe>.old` derived strictly from `std::env::current_exe()` (never
///    accepting an arbitrary deletion path from CLI flags).
/// 3. Prunes stale staging folders in `<data_dir>/updates/`.
///
/// Returns `true` when this launch was triggered by an in-place update relaunch
/// (`--post-update-wait-pid` was supplied).
pub fn handle_startup_update_handoff() -> bool {
    let wait_pid = parse_post_update_wait_pid(std::env::args());
    let is_post_update = wait_pid.is_some();

    if let Some(pid) = wait_pid {
        wait_for_process_exit(pid, HANDOFF_WAIT_TIMEOUT_MS);
    }

    if let Ok(exe_path) = std::env::current_exe() {
        let _ = cleanup_old_executable(&exe_path, is_post_update);
    }

    prune_stale_staging_dirs(
        &resolve_data_dir(),
        is_post_update,
        env!("CARGO_PKG_VERSION"),
    );

    is_post_update
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_wait_pid_flag_variants() {
        assert_eq!(
            parse_post_update_wait_pid(["VersyxDesk.exe", "--post-update-wait-pid", "4242"]),
            Some(4242)
        );
        assert_eq!(
            parse_post_update_wait_pid(["VersyxDesk.exe", "--post-update-wait-pid=9001"]),
            Some(9001)
        );
        assert_eq!(
            parse_post_update_wait_pid(["VersyxDesk.exe", "--post-update-wait-pid", "0"]),
            None
        );
        assert_eq!(
            parse_post_update_wait_pid(["VersyxDesk.exe", "--post-update-wait-pid", "not-a-pid"]),
            None
        );
        assert_eq!(parse_post_update_wait_pid(["VersyxDesk.exe"]), None);
    }

    #[test]
    fn truthy_env_value_parsing() {
        assert!(is_truthy_env_value("1"));
        assert!(is_truthy_env_value("true"));
        assert!(is_truthy_env_value("TRUE"));
        assert!(is_truthy_env_value(" yes "));
        assert!(is_truthy_env_value("On"));
        assert!(!is_truthy_env_value("0"));
        assert!(!is_truthy_env_value("false"));
        assert!(!is_truthy_env_value(""));
    }

    #[test]
    fn swap_rollback_restores_original_exe_on_promote_failure() {
        let tmp = std::env::temp_dir().join(format!(
            "versyxdesk-swap-rollback-{}",
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&tmp).unwrap();
        let current_exe = tmp.join("VersyxDesk.exe");
        let staged_exe = tmp.join("staged.exe");
        fs::write(&current_exe, b"MZ-original-binary").unwrap();
        fs::write(&staged_exe, b"MZ-new-binary").unwrap();

        let err = swap_executable_files_internal(&current_exe, &staged_exe, None, |_new, _cur| {
            Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "simulated rename failure",
            ))
        })
        .unwrap_err();

        assert!(err.contains("rolled back"), "unexpected error: {err}");
        assert_eq!(fs::read(&current_exe).unwrap(), b"MZ-original-binary");
        assert!(!old_executable_path(&current_exe).exists());
        assert!(!new_executable_path(&current_exe).exists());

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn cargo_checkout_detection_matches_workspace_and_target() {
        let tmp = std::env::temp_dir().join(format!(
            "versyxdesk-cargo-detect-{}",
            uuid::Uuid::new_v4()
        ));
        let workspace_exe = tmp
            .join("repo")
            .join("target")
            .join("debug")
            .join("versyxdesk.exe");
        fs::create_dir_all(workspace_exe.parent().unwrap()).unwrap();
        fs::create_dir_all(tmp.join("repo").join("crates")).unwrap();
        fs::write(tmp.join("repo").join("Cargo.toml"), "[workspace]\n").unwrap();
        fs::write(&workspace_exe, b"MZ").unwrap();

        assert!(is_cargo_checkout_exe(&workspace_exe));

        let standalone_exe = tmp.join("installed").join("VersyxDesk.exe");
        fs::create_dir_all(standalone_exe.parent().unwrap()).unwrap();
        fs::write(&standalone_exe, b"MZ").unwrap();
        assert!(!is_cargo_checkout_exe(&standalone_exe));

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn truncate_utf8_bytes_respects_multibyte_char_boundaries() {
        // 'é' (2 bytes), '—' (3 bytes), '🚀' (4 bytes)
        let s = "aé—🚀z";
        assert_eq!(s.len(), 1 + 2 + 3 + 4 + 1);
        assert_eq!(truncate_utf8_bytes(s, 0), "");
        assert_eq!(truncate_utf8_bytes(s, 1), "a");
        assert_eq!(truncate_utf8_bytes(s, 2), "a"); // mid-'é'
        assert_eq!(truncate_utf8_bytes(s, 3), "aé");
        assert_eq!(truncate_utf8_bytes(s, 5), "aé"); // mid-'—'
        assert_eq!(truncate_utf8_bytes(s, 6), "aé—");
        assert_eq!(truncate_utf8_bytes(s, 9), "aé—"); // mid-'🚀'
        assert_eq!(truncate_utf8_bytes(s, 10), "aé—🚀");
        assert_eq!(truncate_utf8_bytes(s, 64), s);
    }

    #[test]
    fn validate_redirect_hop_blocks_https_to_http_downgrade_even_in_loopback_mode() {
        let https_prev = vec![Url::parse("https://api.github.com/repos/versyxdigital/versyxdesk/releases/latest").unwrap()];
        let http_loopback = Url::parse("http://127.0.0.1:4680/VersyxDesk.exe").unwrap();
        let err = validate_redirect_hop(&https_prev, &http_loopback, true).unwrap_err();
        assert!(
            err.contains("downgrade"),
            "expected HTTPS-to-HTTP downgrade error, got: {err}"
        );

        let https_cdn = Url::parse("https://objects.githubusercontent.com/asset/VersyxDesk.exe").unwrap();
        assert!(validate_redirect_hop(&https_prev, &https_cdn, false).is_ok());

        let https_raw = Url::parse("https://raw.githubusercontent.com/user/repo/main/a.exe").unwrap();
        assert!(validate_redirect_hop(&https_prev, &https_raw, false).is_err());

        let https_non443 = Url::parse("https://objects.githubusercontent.com:8443/asset.exe").unwrap();
        assert!(validate_redirect_hop(&https_prev, &https_non443, false).is_err());
    }

    #[test]
    fn sanitize_external_url_rejects_injection_and_canonicalizes_valid_urls() {
        assert_eq!(
            sanitize_external_url("  HTTPS://GitHub.com/versyxdigital/versyxdesk/releases  ").as_deref(),
            Some("https://github.com/versyxdigital/versyxdesk/releases")
        );
        assert_eq!(
            sanitize_external_url("http://127.0.0.1:4680/api/health").as_deref(),
            Some("http://127.0.0.1:4680/api/health")
        );
        assert_eq!(
            sanitize_external_url("https://[::1]:8443/status").as_deref(),
            Some("https://[::1]:8443/status")
        );

        for bad in [
            "",
            "https://example.com/\"--flag",
            "https://example.com/a\\b",
            "https://github.com@evil.com/releases",
            "https://user:pass@github.com/",
            "https://example.com:",
            "https://example.com:/path",
            "https://[::1]:",
            "https://[::1]:/path",
            "https://example.com:99999/path",
            "https://[not-ipv6]/path",
            "https://.../path",
            "file:///C:/Windows/win.ini",
            "javascript:alert(1)",
            "ms-msdt:/id%20PCWDiagnostic",
        ] {
            assert!(
                sanitize_external_url(bad).is_none(),
                "expected sanitize_external_url to reject: {bad:?}"
            );
        }
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn reparse_point_junction_is_rejected_by_updater_guards() {
        use std::os::windows::process::CommandExt;

        let tmp = std::env::temp_dir().join(format!(
            "versyxdesk-reparse-test-{}",
            uuid::Uuid::new_v4()
        ));
        let real_dir = tmp.join("real");
        let junction_dir = tmp.join("junction");
        fs::create_dir_all(&real_dir).unwrap();

        let status = Command::new("cmd")
            .args([
                "/C",
                "mklink",
                "/J",
                &junction_dir.to_string_lossy(),
                &real_dir.to_string_lossy(),
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(status.success(), "mklink /J should succeed on Windows without admin");

        let err = reject_symlink_or_reparse_point(&junction_dir).unwrap_err();
        assert!(
            err.to_ascii_lowercase().contains("reparse") || err.to_ascii_lowercase().contains("symlink"),
            "unexpected error for junction: {err}"
        );
        assert!(reject_symlink_or_reparse_point(&real_dir).is_ok());

        // Rollback must also refuse to overwrite a reparse point at `current_exe`.
        let old_backup = tmp.join("VersyxDesk.exe.old");
        fs::write(&old_backup, b"MZ-original-backup").unwrap();
        let note = rollback_executable_swap(&junction_dir, &old_backup);
        assert!(
            note.contains("skipped") && note.contains("target path"),
            "expected rollback to skip reparse-point target, got: {note}"
        );
        assert_eq!(fs::read(&old_backup).unwrap(), b"MZ-original-backup");

        let _ = fs::remove_dir(&junction_dir);
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn copy_verified_update_to_destination_is_atomic_and_safe() {
        let tmp = std::env::temp_dir().join(format!(
            "versyxdesk-save-as-test-{}",
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&tmp).unwrap();

        let staged_path = tmp.join("staged-VersyxDesk.exe");
        let payload = b"MZ\x90\x00verified-update-payload-bytes";
        fs::write(&staged_path, payload).unwrap();
        let sha256_hex = bytes_to_hex(Sha256::digest(payload).as_slice());

        let staged = StagedUpdate {
            version: "0.2.0".to_string(),
            staged_path: staged_path.clone(),
            sha256_hex,
            size_bytes: payload.len() as u64,
        };

        // 1. Self-overwrite rejected without truncating staged file.
        let self_err = copy_verified_update_to_destination(&staged, &staged_path).unwrap_err();
        assert!(self_err.contains("different"), "unexpected error: {self_err}");
        assert_eq!(fs::read(&staged_path).unwrap(), payload);

        // 2. Atomic write to new file and atomic overwrite of existing file leave no temp files.
        let dest = tmp.join("VersyxDesk-v0.2.0.exe");
        copy_verified_update_to_destination(&staged, &dest).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), payload);

        fs::write(&dest, b"MZ-stale-version").unwrap();
        copy_verified_update_to_destination(&staged, &dest).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), payload);

        let leftover_temps: Vec<_> = fs::read_dir(&tmp)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().contains(".versyxtmp."))
            .collect();
        assert!(leftover_temps.is_empty(), "found leftover temp files: {leftover_temps:?}");

        // 3. Tampered staged file fails verification and leaves existing destination intact.
        fs::write(&staged_path, b"MZ\x90\x00tampered-bytes").unwrap();
        assert!(copy_verified_update_to_destination(&staged, &dest).is_err());
        assert_eq!(fs::read(&dest).unwrap(), payload);

        let _ = fs::remove_dir_all(&tmp);
    }
}
