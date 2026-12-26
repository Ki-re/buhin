//! Tokens, constant-time hash verification and scopes (SERVER sections 4.8 and 5.1).

use buhin_core::error::{Error, Result, UnauthorizedReason};
use buhin_core::registry::Scope;
use rusqlite::OptionalExtension;
use sha2::{Digest, Sha256};

use crate::db::ServerDb;

const TOKEN_PREFIX: &str = "buhin_";
const SECRET_BYTES: usize = 32;
const SECRET_HEX_LEN: usize = SECRET_BYTES * 2;

/// An authenticated caller verified from an `Authorization: Bearer` header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Authenticated {
    /// Database row id of the token.
    pub token_id: i64,
    /// Database row id of the account.
    pub account_id: i64,
    /// Account name (publisher).
    pub account_name: String,
    /// Scope of the token.
    pub scope: Scope,
}

/// Generates a 256-bit random secret (as 64 lowercase hex chars) and its SHA-256 hash hex.
pub fn generate_secret() -> Result<(String, String)> {
    let mut bytes = [0u8; SECRET_BYTES];
    getrandom::fill(&mut bytes)
        .map_err(|error| Error::internal(format!("cannot generate random token: {error}")))?;
    let secret = encode_hex(&bytes);
    let hash = encode_hex(&hash_secret(&secret));
    Ok((secret, hash))
}

/// Formats a token string from its database id and 64-char hex secret.
pub fn format_token(token_id: i64, secret: &str) -> String {
    format!("{TOKEN_PREFIX}{token_id}_{secret}")
}

/// Parses `buhin_<id>_<secret>` strictly and hashes `<secret>` with SHA-256.
pub fn parse_token(raw: &str) -> Option<(i64, [u8; 32])> {
    let rest = raw.strip_prefix(TOKEN_PREFIX)?;
    let (id_str, secret) = rest.split_once('_')?;
    if id_str.is_empty() || id_str.starts_with('0') || !id_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let id: i64 = id_str.parse().ok()?;
    if id < 1 {
        return None;
    }
    if secret.len() != SECRET_HEX_LEN || !secret.bytes().all(is_lower_hex) {
        return None;
    }
    Some((id, hash_secret(secret)))
}

struct TokenLookup {
    account_id: i64,
    account_name: String,
    hash_hex: String,
    scope_str: String,
    revoked_at: Option<String>,
    removed_at: Option<String>,
}

/// Verifies a raw token string against the database using constant-time comparison.
///
/// Never reveals whether the id was unknown, the secret differed, or the token was revoked.
pub fn verify_token(db: &ServerDb, raw: &str) -> Result<Authenticated> {
    let Some((token_id, candidate_hash)) = parse_token(raw) else {
        // Still run a dummy constant-time compare so malformed tokens follow the same path.
        let _ = constant_time_eq(&[0u8; 32], &[1u8; 32]);
        return Err(unauthorized_token());
    };
    let tx = db.begin_read()?;
    let row = tx
        .prepare_cached(
            "SELECT t.account_id, a.name, t.secret_hash, t.scope, t.revoked_at, a.removed_at
               FROM tokens t
               JOIN accounts a ON a.id = t.account_id
              WHERE t.id = ?1",
        )?
        .query_row([token_id], |row| {
            Ok(TokenLookup {
                account_id: row.get(0)?,
                account_name: row.get(1)?,
                hash_hex: row.get(2)?,
                scope_str: row.get(3)?,
                revoked_at: row.get(4)?,
                removed_at: row.get(5)?,
            })
        })
        .optional()?;

    let (stored_hash, details) = match row {
        Some(found) => {
            let stored = decode_hex_32(&found.hash_hex).unwrap_or([0u8; 32]);
            (stored, Some(found))
        }
        // Unknown id is compared with a hash of zeros (SERVER section 4.8).
        None => ([0u8; 32], None),
    };

    let matches = constant_time_eq(&candidate_hash, &stored_hash);
    if !matches {
        return Err(unauthorized_token());
    }
    let Some(found) = details else {
        return Err(unauthorized_token());
    };
    if found.revoked_at.is_some() || found.removed_at.is_some() {
        return Err(unauthorized_token());
    }
    let scope = Scope::from_name(&found.scope_str)
        .ok_or_else(|| Error::internal(format!("unknown scope stored for token {token_id}")))?;
    Ok(Authenticated {
        token_id,
        account_id: found.account_id,
        account_name: found.account_name,
        scope,
    })
}

/// Checks whether an authenticated caller has the `publish` scope.
pub fn require_publish(auth: &Authenticated) -> Result<()> {
    if auth.scope == Scope::Publish {
        Ok(())
    } else {
        Err(Error::unauthorized(
            UnauthorizedReason::Scope,
            "this token does not have the `publish` scope",
        )
        .with_hint("Use a token created with `--scope publish`."))
    }
}

/// Builds the uniform `unauthorized` / `token` error without leaking which check failed.
pub fn unauthorized_token() -> Error {
    Error::unauthorized(
        UnauthorizedReason::Token,
        "a valid bearer token is required",
    )
    .with_hint("Send a valid token in the `Authorization: Bearer` header.")
}

/// Extracts the bearer token from an `Authorization` header value.
pub fn parse_bearer_header(value: &str) -> Option<&str> {
    let token = value.strip_prefix("Bearer ")?;
    if token.is_empty() || token.bytes().any(|b| b.is_ascii_whitespace()) {
        return None;
    }
    Some(token)
}

fn hash_secret(secret: &str) -> [u8; 32] {
    let digest = Sha256::digest(secret.as_bytes());
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

/// Compares all 32 bytes without an early exit.
pub fn constant_time_eq(a: &[u8; 32], b: &[u8; 32]) -> bool {
    let mut diff = 0u8;
    for (left, right) in a.iter().zip(b.iter()) {
        diff |= left ^ right;
    }
    std::hint::black_box(diff) == 0
}

fn is_lower_hex(byte: u8) -> bool {
    matches!(byte, b'0'..=b'9' | b'a'..=b'f')
}

fn encode_hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        let hi = usize::from(byte >> 4);
        let lo = usize::from(byte & 0x0f);
        if let (Some(&h), Some(&l)) = (DIGITS.get(hi), DIGITS.get(lo)) {
            out.push(char::from(h));
            out.push(char::from(l));
        }
    }
    out
}

fn decode_hex_32(hex: &str) -> Option<[u8; 32]> {
    if hex.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    let bytes = hex.as_bytes();
    let (pairs, _) = bytes.as_chunks::<2>();
    for (slot, &[hi_b, lo_b]) in out.iter_mut().zip(pairs) {
        let hi = hex_nibble(hi_b)?;
        let lo = hex_nibble(lo_b)?;
        *slot = (hi << 4) | lo;
    }
    Some(out)
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_strict_token_format() {
        let (secret, hash) = generate_secret().unwrap();
        assert_eq!(secret.len(), 64);
        assert_eq!(hash.len(), 64);
        let token = format_token(7, &secret);
        let (id, parsed_hash) = parse_token(&token).unwrap();
        assert_eq!(id, 7);
        assert_eq!(encode_hex(&parsed_hash), hash);

        for bad in [
            "",
            "buhin_0_0000000000000000000000000000000000000000000000000000000000000000",
            "buhin_01_0000000000000000000000000000000000000000000000000000000000000000",
            "buhin_-1_0000000000000000000000000000000000000000000000000000000000000000",
            "buhin_1_short",
            &format!("buhin_1_{}", "A".repeat(64)),
            &format!("other_1_{secret}"),
            &format!("buhin_1_{secret}_extra"),
        ] {
            assert!(parse_token(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn constant_time_compare_works() {
        let a = [0x5au8; 32];
        let mut b = a;
        assert!(constant_time_eq(&a, &b));
        b[31] ^= 1;
        assert!(!constant_time_eq(&a, &b));
    }

    #[test]
    fn bearer_header_parsing_is_strict() {
        assert_eq!(parse_bearer_header("Bearer abc"), Some("abc"));
        assert_eq!(parse_bearer_header("bearer abc"), None);
        assert_eq!(parse_bearer_header("Bearer "), None);
        assert_eq!(parse_bearer_header("Bearer  abc"), None);
        assert_eq!(parse_bearer_header("Bearer a b"), None);
        assert_eq!(parse_bearer_header("Basic abc"), None);
    }
}
