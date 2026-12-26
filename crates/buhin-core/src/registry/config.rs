//! Registry list storage (`registries.json`), `SecretToken`, and environment overrides (SERVER 6.1-6.2).

use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use uuid::Uuid;

use crate::error::{Error, Result, StoreReason};
use crate::home::Home;
use crate::normalize;
use crate::store::blobs::retry_transient;
use crate::text::text_enum;
use crate::validate;

/// Maximum number of registries stored in `registries.json` (SERVER section 6.2).
pub const MAX_REGISTRIES: usize = 50;
const CONFIG_VERSION: u32 = 1;
const ENV_NAME: &str = "env";
const ENV_URL: &str = "BUHIN_REGISTRY_URL";
const ENV_TOKEN: &str = "BUHIN_REGISTRY_TOKEN";

/// A bearer token accepted on input and kept out of debug logs, errors, and schemas.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct SecretToken(String);

impl SecretToken {
    /// Creates a validated secret token.
    pub fn parse(field: &str, raw: &str) -> Result<Self> {
        if is_valid_token(raw) {
            Ok(Self(raw.to_owned()))
        } else {
            Err(Error::invalid_input(
                field,
                "token must be 1 to 200 ASCII letters, digits, `_` or `-`",
            )
            .with_hint("Use a token issued by `buhin-server token add`."))
        }
    }

    /// Exposes the raw secret solely for `Authorization: Bearer` headers and writing `registries.json`.
    pub(crate) fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for SecretToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[hidden]")
    }
}

impl<'de> Deserialize<'de> for SecretToken {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        struct TokenVisitor;

        impl Visitor<'_> for TokenVisitor {
            type Value = SecretToken;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a token of 1 to 200 ASCII letters, digits, `_` or `-`")
            }

            fn visit_str<E: de::Error>(self, value: &str) -> std::result::Result<Self::Value, E> {
                if is_valid_token(value) {
                    Ok(SecretToken(value.to_owned()))
                } else {
                    // Never echo the invalid value in serde errors.
                    Err(E::custom(
                        "must be 1 to 200 ASCII letters, digits, `_` or `-`",
                    ))
                }
            }
        }

        deserializer.deserialize_str(TokenVisitor)
    }
}

impl JsonSchema for SecretToken {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> std::borrow::Cow<'static, str> {
        std::borrow::Cow::Borrowed("SecretToken")
    }

    fn json_schema(_generator: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "type": "string",
            "minLength": 1,
            "maxLength": 200,
            "writeOnly": true,
            "description": "Bearer token for the registry. Never returned by any operation."
        })
    }
}

fn is_valid_token(raw: &str) -> bool {
    (1..=200).contains(&raw.len())
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

text_enum! {
    /// Where a registry definition came from.
    RegistrySource {
        /// Stored in `registries.json`.
        File = "file",
        /// Supplied by `BUHIN_REGISTRY_URL` / `BUHIN_REGISTRY_TOKEN`.
        Environment = "environment",
    }
}

/// A registry entry in `registries.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StoredRegistry {
    pub(crate) name: String,
    pub(crate) base_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) token: Option<SecretToken>,
}

/// On-disk structure of `registries.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct RegistryFile {
    pub(crate) version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) default: Option<String>,
    #[serde(default)]
    pub(crate) registries: Vec<StoredRegistry>,
}

impl Default for RegistryFile {
    fn default() -> Self {
        Self {
            version: CONFIG_VERSION,
            default: None,
            registries: Vec::new(),
        }
    }
}

/// Resolved registry ready for client requests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ResolvedRegistry {
    pub(crate) name: String,
    pub(crate) base_url: String,
    pub(crate) token: Option<SecretToken>,
    pub(crate) source: RegistrySource,
}

/// Validates a registry name (`slug`, 1..=64 chars, not `env`).
pub(crate) fn validate_name(field: &str, name: &str) -> Result<()> {
    if name == ENV_NAME {
        return Err(Error::invalid_input(
            field,
            "`env` is reserved for BUHIN_REGISTRY_URL and cannot be stored in registries.json",
        )
        .with_hint("Choose another name for this registry."));
    }
    if !name.is_empty() && name.len() <= 64 && normalize::slug(name) == name {
        return Ok(());
    }
    Err(Error::invalid_input(
        field,
        "`name` must be 1 to 64 lowercase ASCII letters, digits, and single hyphens",
    )
    .with_hint("Use a slug such as `workshop` or `team-parts`."))
}

/// Validates and normalizes a registry base URL (SERVER section 6.1).
///
/// Requires `https` (or `http` only for `localhost`, `127.0.0.1`, `[::1]`), forbids query and
/// fragment, and strips trailing slashes.
pub(crate) fn validate_base_url(field: &str, raw: &str) -> Result<String> {
    validate::url(field, raw)?;
    if raw.contains('?') || raw.contains('#') {
        return Err(Error::invalid_input(
            field,
            "a registry base_url must not contain a query string or fragment",
        )
        .with_hint("Pass the base URL of the registry, such as `https://parts.example.com`."));
    }
    let (scheme, rest) = raw.split_once("://").ok_or_else(|| {
        Error::invalid_input(field, "base_url must start with http:// or https://")
    })?;
    let host = extract_host(rest)
        .ok_or_else(|| Error::invalid_input(field, "base_url must include a host"))?;
    if scheme.eq_ignore_ascii_case("http") && !is_loopback_host(host) {
        return Err(Error::invalid_input(
            field,
            "plain http:// is allowed only for loopback hosts (localhost, 127.0.0.1, [::1])",
        )
        .with_hint("Use https:// and place a TLS proxy in front of the registry."));
    }
    let prefix_len = scheme.len() + 3;
    let mut normalized = raw.to_owned();
    while normalized.len() > prefix_len && normalized.ends_with('/') {
        normalized.pop();
    }
    Ok(normalized)
}

/// Returns true when `base_url` targets a loopback host (`localhost`, `127.0.0.1`, `[::1]`).
pub(crate) fn is_loopback_base_url(base_url: &str) -> bool {
    base_url
        .split_once("://")
        .and_then(|(_, rest)| extract_host(rest))
        .is_some_and(is_loopback_host)
}

fn extract_host(after_scheme: &str) -> Option<&str> {
    let authority = after_scheme.split('/').next()?;
    if authority.is_empty() {
        return None;
    }
    if let Some(rest) = authority.strip_prefix('[') {
        let end = rest.find(']')?;
        authority.get(..=end + 1)
    } else {
        Some(authority.split(':').next().unwrap_or(authority))
    }
}

fn is_loopback_host(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1" || host == "[::1]"
}

/// Reads `BUHIN_REGISTRY_URL` and `BUHIN_REGISTRY_TOKEN` if configured.
pub(crate) fn env_registry() -> Result<Option<ResolvedRegistry>> {
    env_registry_from(
        std::env::var(ENV_URL).ok().as_deref(),
        std::env::var(ENV_TOKEN).ok().as_deref(),
    )
}

fn env_registry_from(url: Option<&str>, token: Option<&str>) -> Result<Option<ResolvedRegistry>> {
    let url = url.filter(|s| !s.is_empty());
    let token = token.filter(|s| !s.is_empty());
    match (url, token) {
        (None, None) => Ok(None),
        (None, Some(_)) => Err(Error::invalid_input(
            "registry",
            "BUHIN_REGISTRY_TOKEN is set without BUHIN_REGISTRY_URL",
        )
        .with_hint("Set BUHIN_REGISTRY_URL or unset BUHIN_REGISTRY_TOKEN.")),
        (Some(raw_url), raw_token) => {
            let base_url = validate_base_url("registry", raw_url)?;
            let parsed_token = match raw_token {
                Some(raw) => Some(SecretToken::parse("registry", raw)?),
                None => None,
            };
            Ok(Some(ResolvedRegistry {
                name: ENV_NAME.to_owned(),
                base_url,
                token: parsed_token,
                source: RegistrySource::Environment,
            }))
        }
    }
}

/// Loads `registries.json`, returning an empty config when the file does not exist.
///
/// Any syntax or validation error fails with `store` / `corrupt` without quoting file content.
pub(crate) fn load_file(home: &Home) -> Result<RegistryFile> {
    let path = home.registries();
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(RegistryFile::default()),
        Err(error) => {
            return Err(Error::io(format!(
                "cannot read `{}`: {error}",
                path.display()
            )));
        }
    };
    let corrupt = || {
        Error::store(
            StoreReason::Corrupt,
            "registries.json cannot be parsed or contains an invalid entry",
        )
        .with_hint("Repair or remove registries.json and re-add registries with registry_set.")
    };
    let mut parsed: RegistryFile = serde_json::from_slice(&bytes).map_err(|_| corrupt())?;
    if parsed.version != CONFIG_VERSION || parsed.registries.len() > MAX_REGISTRIES {
        return Err(corrupt());
    }
    let mut seen = std::collections::HashSet::new();
    for entry in &mut parsed.registries {
        if validate_name("name", &entry.name).is_err() || !seen.insert(entry.name.clone()) {
            return Err(corrupt());
        }
        entry.base_url = validate_base_url("base_url", &entry.base_url).map_err(|_| corrupt())?;
    }
    if let Some(default_name) = &parsed.default
        && !seen.contains(default_name)
    {
        return Err(corrupt());
    }
    Ok(parsed)
}

/// Atomically writes `registries.json` via `tmp/`, mode `0600` on Unix, `fsync`, and rename.
///
/// Must be called while the store's `BEGIN IMMEDIATE` write lock is held.
pub(crate) fn save_file(home: &Home, config: &RegistryFile) -> Result<()> {
    let payload = serde_json::to_vec_pretty(config)
        .map_err(|error| Error::internal(format!("cannot encode registries.json: {error}")))?;
    let tmp_path = home
        .tmp()
        .join(format!("registries-{}.tmp", Uuid::now_v7()));
    let write_result = write_private_temp(&tmp_path, &payload);
    if let Err(error) = write_result {
        let _ = fs::remove_file(&tmp_path);
        return Err(error);
    }
    let dest = home.registries();
    if let Err(error) = retry_transient(|| fs::rename(&tmp_path, &dest)) {
        let _ = fs::remove_file(&tmp_path);
        return Err(Error::io(format!(
            "cannot save `{}`: {error}",
            dest.display()
        )));
    }
    #[cfg(unix)]
    if let Ok(dir) = fs::File::open(home.root()) {
        let _ = dir.sync_all();
    }
    Ok(())
}

fn write_private_temp(path: &std::path::Path, bytes: &[u8]) -> Result<()> {
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    let mut file = opts
        .open(path)
        .map_err(|error| Error::io(format!("cannot stage registries.json: {error}")))?;
    file.write_all(bytes)
        .and_then(|()| file.sync_all())
        .map_err(|error| Error::io(format!("cannot write registries.json: {error}")))
}

/// Computes which registry name is used when no `registry` argument is passed.
pub(crate) fn effective_default_name(
    env: Option<&ResolvedRegistry>,
    file: &RegistryFile,
) -> Option<String> {
    if let Some(env_reg) = env {
        return Some(env_reg.name.clone());
    }
    if let Some(default_name) = &file.default {
        return Some(default_name.clone());
    }
    if file.registries.len() == 1 {
        return file.registries.first().map(|r| r.name.clone());
    }
    None
}

/// Resolves which registry an operation should contact (SERVER section 6.1).
#[allow(dead_code)]
pub(crate) fn resolve_registry(home: &Home, requested: Option<&str>) -> Result<ResolvedRegistry> {
    let env = env_registry()?;
    let file = load_file(home)?;
    match requested {
        Some(ENV_NAME) => env.ok_or_else(|| Error::not_found("registry", ENV_NAME)),
        Some(name) => file
            .registries
            .into_iter()
            .find(|r| r.name == name)
            .map(|r| ResolvedRegistry {
                name: r.name,
                base_url: r.base_url,
                token: r.token,
                source: RegistrySource::File,
            })
            .ok_or_else(|| Error::not_found("registry", name)),
        None => {
            if let Some(env_reg) = env {
                return Ok(env_reg);
            }
            if let Some(default_name) = &file.default
                && let Some(entry) = file.registries.iter().find(|r| &r.name == default_name)
            {
                return Ok(ResolvedRegistry {
                    name: entry.name.clone(),
                    base_url: entry.base_url.clone(),
                    token: entry.token.clone(),
                    source: RegistrySource::File,
                });
            }
            if file.registries.len() == 1
                && let Some(entry) = file.registries.first()
            {
                return Ok(ResolvedRegistry {
                    name: entry.name.clone(),
                    base_url: entry.base_url.clone(),
                    token: entry.token.clone(),
                    source: RegistrySource::File,
                });
            }
            let hint = if file.registries.is_empty() {
                "Configure a registry first with `registry_set`, or set BUHIN_REGISTRY_URL."
                    .to_owned()
            } else {
                let names: Vec<&str> = file.registries.iter().map(|r| r.name.as_str()).collect();
                format!(
                    "Pass `registry` with one of: {}, or mark one as default with `registry_set`.",
                    names.join(", ")
                )
            };
            Err(
                Error::invalid_input("registry", "no default registry is configured")
                    .with_hint(hint),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ErrorCode;

    #[test]
    fn secret_token_hides_value_in_debug_and_errors() {
        let tok = SecretToken::parse("token", "buhin_1_abcd").unwrap();
        assert_eq!(format!("{tok:?}"), "[hidden]");

        let bad = "super_secret_!@#_value";
        let err = serde_json::from_value::<SecretToken>(serde_json::json!(bad)).unwrap_err();
        assert!(!err.to_string().contains("super_secret"));
    }

    #[test]
    fn base_url_enforces_https_or_loopback_and_strips_slashes() {
        assert_eq!(
            validate_base_url("base_url", "https://parts.example.com///").unwrap(),
            "https://parts.example.com"
        );
        assert_eq!(
            validate_base_url("base_url", "https://parts.example.com/sub/").unwrap(),
            "https://parts.example.com/sub"
        );
        for ok in [
            "http://localhost:8780/",
            "http://127.0.0.1:8780",
            "http://[::1]:8780",
        ] {
            assert!(validate_base_url("base_url", ok).is_ok(), "{ok}");
            assert!(is_loopback_base_url(ok), "{ok}");
        }
        assert!(!is_loopback_base_url("https://parts.example.com"));

        for bad in [
            "http://parts.example.com",
            "http://192.168.1.5:8780",
            "https://parts.example.com?a=1",
            "https://parts.example.com#frag",
            "ftp://parts.example.com",
        ] {
            let err = validate_base_url("base_url", bad).unwrap_err();
            assert_eq!(err.code(), ErrorCode::InvalidInput, "{bad}");
        }
    }

    #[test]
    fn env_token_without_url_is_invalid_input() {
        let err = env_registry_from(None, Some("buhin_1_abc")).unwrap_err();
        assert_eq!(err.code(), ErrorCode::InvalidInput);
        let reg = env_registry_from(Some("http://127.0.0.1:8780/"), Some("buhin_1_abc"))
            .unwrap()
            .unwrap();
        assert_eq!(reg.name, "env");
        assert_eq!(reg.base_url, "http://127.0.0.1:8780");
        assert!(reg.token.is_some());
    }

    #[test]
    fn corrupt_registries_file_does_not_quote_content() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::resolve(Some(dir.path().to_path_buf())).unwrap();
        fs::write(home.registries(), "SECRET_LEAK_TOKEN_TEXT {{not json").unwrap();
        let err = load_file(&home).unwrap_err();
        assert_eq!(err.code(), ErrorCode::Store);
        assert_eq!(err.details()["reason"], "corrupt");
        assert!(!err.message().contains("SECRET_LEAK"));
    }
}
