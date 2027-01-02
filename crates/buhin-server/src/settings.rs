//! Settings for `buhin-server serve` (SERVER section 4.10).

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;

use buhin_core::error::{Error, Result};
use buhin_core::registry::{DEFAULT_PAGE_SIZE, ServerLimits};
use clap::Args;

const MIB: u64 = 1024 * 1024;
/// Fixed idle pause timeout for uploads and responses (SERVER sections 4.5, 5.7, 8).
pub const DEFAULT_TRANSFER_PAUSE: Duration = Duration::from_secs(30);
/// Fixed total timeout for one upload or one response (SERVER sections 4.5, 5.7, 8).
pub const DEFAULT_TRANSFER_TOTAL: Duration = Duration::from_secs(10 * 60);

/// Raw command-line / environment arguments for `buhin-server serve`.
#[derive(Debug, Clone, Args)]
pub struct ServeArgs {
    /// Address and port to listen on.
    #[arg(long, env = "BUHIN_SERVER_BIND", default_value = "127.0.0.1:8780")]
    pub bind: SocketAddr,
    /// Allow reading routes without a token.
    #[arg(long, env = "BUHIN_SERVER_ANONYMOUS_READ", default_value_t = false)]
    pub anonymous_read: bool,
    /// Trust the last entry of the last X-Forwarded-For header for rate limiting and logging.
    #[arg(long, env = "BUHIN_SERVER_TRUST_PROXY", default_value_t = false)]
    pub trust_proxy: bool,
    /// Maximum package file size in MiB (1 to 1024).
    #[arg(long, env = "BUHIN_SERVER_MAX_PACKAGE_MIB", default_value_t = 128)]
    pub max_package_mib: u64,
    /// Maximum unpacked manifest.json size in MiB (1 to 4).
    #[arg(long, env = "BUHIN_SERVER_MAX_MANIFEST_MIB", default_value_t = 2)]
    pub max_manifest_mib: u64,
    /// Maximum parts in one package (1 to 10000).
    #[arg(long, env = "BUHIN_SERVER_MAX_PACKAGE_PARTS", default_value_t = 2000)]
    pub max_package_parts: u64,
    /// Maximum visible packages per account (1 or more).
    #[arg(
        long,
        env = "BUHIN_SERVER_MAX_ACCOUNT_PACKAGES",
        default_value_t = 1000
    )]
    pub max_account_packages: u64,
    /// Maximum bytes (files plus unpacked manifests) of visible packages per account, in MiB.
    #[arg(long, env = "BUHIN_SERVER_MAX_ACCOUNT_MIB", default_value_t = 5120)]
    pub max_account_mib: u64,
    /// Maximum concurrent uploads for the whole server (1 to 64).
    #[arg(long, env = "BUHIN_SERVER_MAX_UPLOADS", default_value_t = 4)]
    pub max_uploads: u64,
    /// Maximum concurrent searches for the whole server (1 to 64).
    #[arg(long, env = "BUHIN_SERVER_MAX_SEARCHES", default_value_t = 4)]
    pub max_searches: u64,
    /// Maximum database seconds for one search (1 to 20).
    #[arg(long, env = "BUHIN_SERVER_SEARCH_SECONDS", default_value_t = 5)]
    pub search_seconds: u64,
    /// Requests per minute per token (1 or more).
    #[arg(long, env = "BUHIN_SERVER_RATE_PER_TOKEN", default_value_t = 120)]
    pub rate_per_token: u64,
    /// Requests per minute per client address (1 or more).
    #[arg(long, env = "BUHIN_SERVER_RATE_PER_ADDRESS", default_value_t = 300)]
    pub rate_per_address: u64,
    /// Largest page size allowed for list and search routes (20 to 100).
    #[arg(long, env = "BUHIN_SERVER_MAX_PAGE_SIZE", default_value_t = 100)]
    pub max_page_size: u32,
}

impl Default for ServeArgs {
    fn default() -> Self {
        Self {
            bind: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 8780),
            anonymous_read: false,
            trust_proxy: false,
            max_package_mib: 128,
            max_manifest_mib: 2,
            max_package_parts: 2000,
            max_account_packages: 1000,
            max_account_mib: 5120,
            max_uploads: 4,
            max_searches: 4,
            search_seconds: 5,
            rate_per_token: 120,
            rate_per_address: 300,
            max_page_size: 100,
        }
    }
}

/// Validated settings of a running server.
#[derive(Debug, Clone)]
pub struct Settings {
    /// Listen socket address.
    pub bind: SocketAddr,
    /// Whether read routes work without a token.
    pub anonymous_read: bool,
    /// Whether `X-Forwarded-For` is used for client IP.
    pub trust_proxy: bool,
    /// Maximum package file size in bytes.
    pub max_package_bytes: u64,
    /// Maximum unpacked manifest size in bytes.
    pub max_manifest_bytes: u64,
    /// Maximum parts per package.
    pub max_package_parts: u64,
    /// Maximum visible packages per account.
    pub max_account_packages: u64,
    /// Maximum account storage in bytes (files + unpacked manifests).
    pub max_account_bytes: u64,
    /// Maximum simultaneous uploads.
    pub max_uploads: u64,
    /// Maximum simultaneous searches.
    pub max_searches: u64,
    /// Maximum database time for one search, in seconds.
    pub search_seconds: u64,
    /// Token bucket refill rate per minute per token.
    pub rate_per_token: u64,
    /// Token bucket refill rate per minute per client address.
    pub rate_per_address: u64,
    /// Largest allowed page `limit`.
    pub max_page_size: u32,
    /// Idle pause limit while reading an upload body.
    pub upload_pause: Duration,
    /// Total time limit for an upload.
    pub upload_total: Duration,
    /// Idle pause limit while writing a response to the socket.
    pub response_pause: Duration,
    /// Total time limit for writing one response to the socket.
    pub response_total: Duration,
}

impl Settings {
    /// Validates `args` against every range in SERVER section 4.10.
    pub fn from_args(args: ServeArgs) -> Result<Self> {
        check_range("max_package_mib", args.max_package_mib, 1, 1024)?;
        check_range("max_manifest_mib", args.max_manifest_mib, 1, 4)?;
        check_range("max_package_parts", args.max_package_parts, 1, 10_000)?;
        check_min("max_account_packages", args.max_account_packages, 1)?;
        check_min("max_account_mib", args.max_account_mib, 1)?;
        let max_account_bytes = args.max_account_mib.checked_mul(MIB).ok_or_else(|| {
            Error::invalid_input("max_account_mib", "`max_account_mib` is too large")
        })?;
        check_range("max_uploads", args.max_uploads, 1, 64)?;
        check_range("max_searches", args.max_searches, 1, 64)?;
        check_range("search_seconds", args.search_seconds, 1, 20)?;
        check_min("rate_per_token", args.rate_per_token, 1)?;
        check_min("rate_per_address", args.rate_per_address, 1)?;
        check_range("max_page_size", u64::from(args.max_page_size), 20, 100)?;

        Ok(Self {
            bind: args.bind,
            anonymous_read: args.anonymous_read,
            trust_proxy: args.trust_proxy,
            max_package_bytes: args.max_package_mib * MIB,
            max_manifest_bytes: args.max_manifest_mib * MIB,
            max_package_parts: args.max_package_parts,
            max_account_packages: args.max_account_packages,
            max_account_bytes,
            max_uploads: args.max_uploads,
            max_searches: args.max_searches,
            search_seconds: args.search_seconds,
            rate_per_token: args.rate_per_token,
            rate_per_address: args.rate_per_address,
            max_page_size: args.max_page_size,
            upload_pause: DEFAULT_TRANSFER_PAUSE,
            upload_total: DEFAULT_TRANSFER_TOTAL,
            response_pause: DEFAULT_TRANSFER_PAUSE,
            response_total: DEFAULT_TRANSFER_TOTAL,
        })
    }

    /// Limits as reported by `GET /api/v1/server`.
    pub fn server_limits(&self) -> ServerLimits {
        ServerLimits {
            max_package_bytes: self.max_package_bytes,
            max_manifest_bytes: self.max_manifest_bytes,
            max_package_parts: self.max_package_parts,
            max_account_packages: self.max_account_packages,
            max_account_bytes: self.max_account_bytes,
            max_uploads: self.max_uploads,
            max_searches: self.max_searches,
            search_seconds: self.search_seconds,
            requests_per_minute_token: self.rate_per_token,
            requests_per_minute_address: self.rate_per_address,
            default_page_size: DEFAULT_PAGE_SIZE,
            max_page_size: self.max_page_size,
        }
    }

    /// True when the server listens on loopback only.
    pub fn is_loopback(&self) -> bool {
        self.bind.ip().is_loopback()
    }
}

fn check_range(field: &str, value: u64, min: u64, max: u64) -> Result<()> {
    if (min..=max).contains(&value) {
        return Ok(());
    }
    Err(Error::invalid_input(
        field,
        format!("`{field}` must be from {min} to {max}"),
    ))
}

fn check_min(field: &str, value: u64, min: u64) -> Result<()> {
    if value >= min {
        return Ok(());
    }
    Err(Error::invalid_input(
        field,
        format!("`{field}` must be at least {min}"),
    ))
}

#[cfg(test)]
mod tests {
    use buhin_core::ErrorCode;

    use super::*;

    #[test]
    fn defaults_are_valid_and_match_spec() {
        let settings = Settings::from_args(ServeArgs::default()).unwrap();
        assert!(settings.is_loopback());
        let limits = settings.server_limits();
        assert_eq!(limits.max_package_bytes, 128 * MIB);
        assert_eq!(limits.max_manifest_bytes, 2 * MIB);
        assert_eq!(limits.max_package_parts, 2000);
        assert_eq!(limits.max_account_packages, 1000);
        assert_eq!(limits.max_account_bytes, 5120 * MIB);
        assert_eq!(limits.max_uploads, 4);
        assert_eq!(limits.max_searches, 4);
        assert_eq!(limits.search_seconds, 5);
        assert_eq!(limits.requests_per_minute_token, 120);
        assert_eq!(limits.requests_per_minute_address, 300);
        assert_eq!(limits.default_page_size, 20);
        assert_eq!(limits.max_page_size, 100);
    }

    #[test]
    fn out_of_range_values_fail_with_invalid_input() {
        let check_bad = |mutate: fn(&mut ServeArgs), expected_field: &str| {
            let mut args = ServeArgs::default();
            mutate(&mut args);
            let error = Settings::from_args(args).unwrap_err();
            assert_eq!(error.code(), ErrorCode::INVALID_INPUT);
            assert_eq!(error.details()["field"], expected_field);
        };
        check_bad(|a| a.max_package_mib = 0, "max_package_mib");
        check_bad(|a| a.max_package_mib = 1025, "max_package_mib");
        check_bad(|a| a.max_manifest_mib = 0, "max_manifest_mib");
        check_bad(|a| a.max_manifest_mib = 5, "max_manifest_mib");
        check_bad(|a| a.max_package_parts = 0, "max_package_parts");
        check_bad(|a| a.max_package_parts = 10_001, "max_package_parts");
        check_bad(|a| a.max_account_packages = 0, "max_account_packages");
        check_bad(|a| a.max_account_mib = 0, "max_account_mib");
        check_bad(|a| a.max_uploads = 0, "max_uploads");
        check_bad(|a| a.max_uploads = 65, "max_uploads");
        check_bad(|a| a.max_searches = 0, "max_searches");
        check_bad(|a| a.max_searches = 65, "max_searches");
        check_bad(|a| a.search_seconds = 0, "search_seconds");
        check_bad(|a| a.search_seconds = 21, "search_seconds");
        check_bad(|a| a.rate_per_token = 0, "rate_per_token");
        check_bad(|a| a.rate_per_address = 0, "rate_per_address");
        check_bad(|a| a.max_page_size = 19, "max_page_size");
        check_bad(|a| a.max_page_size = 101, "max_page_size");
    }
}
