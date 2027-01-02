//! Accounts and tokens in `buhin-server.db` (SERVER sections 4.3, 4.8 and 4.9).

use buhin_core::error::{ConflictReason, Error, Result};
use buhin_core::normalize;
use buhin_core::registry::Scope;
use buhin_core::time::Timestamp;
use rusqlite::{OptionalExtension, Transaction, params};
use serde::Serialize;

use crate::auth::{format_token, generate_secret};
use crate::db::ServerDb;
use crate::db::packages::{WithdrawActor, withdraw_package};
use crate::home::ServerHome;

/// An account row for CLI output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AccountRow {
    /// Account name (publisher).
    pub name: String,
    /// When the account was created.
    pub created_at: Timestamp,
    /// When the account was removed, if removed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub removed_at: Option<Timestamp>,
    /// Count of visible packages owned by this account.
    pub packages: u64,
    /// Bytes of visible packages owned by this account (`size + manifest_size`).
    pub bytes: u64,
}

/// Output of `account add`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AddedAccount {
    /// Account name.
    pub name: String,
    /// Creation timestamp.
    pub created_at: Timestamp,
}

/// Output of `token add` (the only place a raw token is ever printed).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CreatedToken {
    /// Token row id.
    pub token_id: i64,
    /// Account name.
    pub account: String,
    /// Token scope.
    pub scope: Scope,
    /// Full bearer token (`buhin_<id>_<secret>`).
    pub token: String,
}

/// A token row for CLI `token list` (never contains the secret or hash).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TokenRow {
    /// Token row id.
    pub token_id: i64,
    /// Account name.
    pub account: String,
    /// Token scope.
    pub scope: Scope,
    /// Creation timestamp.
    pub created_at: Timestamp,
    /// Revocation timestamp, if revoked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revoked_at: Option<Timestamp>,
}

/// Output of `token revoke`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RevokedToken {
    /// Token row id.
    pub token_id: i64,
    /// Account name.
    pub account: String,
    /// Revocation timestamp.
    pub revoked_at: Timestamp,
}

/// Stored account identity row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountRecord {
    /// Database row id.
    pub id: i64,
    /// Account name.
    pub name: String,
    /// Creation timestamp.
    pub created_at: Timestamp,
    /// Removal timestamp, if removed.
    pub removed_at: Option<Timestamp>,
}

/// Validates an account name: 1..=64 chars equal to its own `normalize::slug`.
pub fn validate_account_name(name: &str) -> Result<()> {
    if !name.is_empty() && name.len() <= 64 && normalize::slug(name) == name {
        return Ok(());
    }
    Err(Error::invalid_input(
        "name",
        "`name` must be 1 to 64 lowercase ASCII letters, digits, and single hyphens",
    )
    .with_hint("Use a slug such as `workshop` or `team-alpha`."))
}

/// Creates a new account. Fails with `conflict`/`unique_key` if the name already exists.
pub fn add_account(db: &ServerDb, name: &str) -> Result<AddedAccount> {
    validate_account_name(name)?;
    let tx = db.begin_write()?;
    let exists: Option<i64> = tx
        .prepare_cached("SELECT id FROM accounts WHERE name = ?1")?
        .query_row([name], |row| row.get(0))
        .optional()?;
    if exists.is_some() {
        return Err(Error::conflict(
            ConflictReason::UniqueKey.as_str(),
            format!("an account named `{name}` already exists"),
        )
        .with_hint("Choose another account name; removed account names are not reused."));
    }
    let created_at = Timestamp::now();
    tx.prepare_cached("INSERT INTO accounts (name, created_at) VALUES (?1, ?2)")?
        .execute(params![name, created_at])?;
    tx.commit()?;
    Ok(AddedAccount {
        name: name.to_owned(),
        created_at,
    })
}

/// Lists all accounts with their visible package counts and byte usage.
pub fn list_accounts(db: &ServerDb) -> Result<Vec<AccountRow>> {
    let tx = db.begin_read()?;
    let mut stmt = tx.prepare_cached(
        "SELECT a.name, a.created_at, a.removed_at,
                COUNT(p.seq) AS packages,
                COALESCE(SUM(p.size + p.manifest_size), 0) AS bytes
           FROM accounts a
           LEFT JOIN packages p ON p.account_id = a.id AND p.withdrawn_at IS NULL
          GROUP BY a.id
          ORDER BY a.id",
    )?;
    let rows = stmt
        .query_map([], |row| {
            let packages: i64 = row.get(3)?;
            let bytes: i64 = row.get(4)?;
            Ok(AccountRow {
                name: row.get(0)?,
                created_at: row.get(1)?,
                removed_at: row.get(2)?,
                packages: u64::try_from(packages).unwrap_or(0),
                bytes: u64::try_from(bytes).unwrap_or(0),
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Raw token row for constant-time authentication in `auth.rs`.
#[derive(Debug, Clone)]
pub struct TokenLookup {
    /// Owner account id.
    pub account_id: i64,
    /// Owner account name.
    pub account_name: String,
    /// Hex SHA-256 of the token secret.
    pub hash_hex: String,
    /// Scope string (`read` or `publish`).
    pub scope_str: String,
    /// Revocation timestamp if revoked.
    pub revoked_at: Option<String>,
    /// Removal timestamp if owner account was removed.
    pub removed_at: Option<String>,
}

/// Loads a token and its owner account by token id inside an existing transaction.
pub fn lookup_token(tx: &Transaction<'_>, token_id: i64) -> Result<Option<TokenLookup>> {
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
    Ok(row)
}

/// Returns true iff the token exists, is not revoked, and its owner account is not removed.
pub fn is_token_active(tx: &Transaction<'_>, token_id: i64) -> Result<bool> {
    let active: Option<(Option<String>, Option<String>)> = tx
        .prepare_cached(
            "SELECT t.revoked_at, a.removed_at
               FROM tokens t
               JOIN accounts a ON a.id = t.account_id
              WHERE t.id = ?1",
        )?
        .query_row([token_id], |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()?;
    Ok(matches!(active, Some((None, None))))
}

/// Looks up an account by name inside an existing transaction.
pub fn find_account_by_name(tx: &Transaction<'_>, name: &str) -> Result<Option<AccountRecord>> {
    let row = tx
        .prepare_cached("SELECT id, name, created_at, removed_at FROM accounts WHERE name = ?1")?
        .query_row([name], |row| {
            Ok(AccountRecord {
                id: row.get(0)?,
                name: row.get(1)?,
                created_at: row.get(2)?,
                removed_at: row.get(3)?,
            })
        })
        .optional()?;
    Ok(row)
}

/// Visible package count and total bytes (`size + manifest_size`) for one account.
pub fn account_usage(tx: &Transaction<'_>, account_id: i64) -> Result<(u64, u64)> {
    let (packages, bytes): (i64, i64) = tx
        .prepare_cached(
            "SELECT COUNT(seq), COALESCE(SUM(size + manifest_size), 0)
           FROM packages
          WHERE account_id = ?1 AND withdrawn_at IS NULL",
        )?
        .query_row([account_id], |row| Ok((row.get(0)?, row.get(1)?)))?;
    Ok((
        u64::try_from(packages).unwrap_or(0),
        u64::try_from(bytes).unwrap_or(0),
    ))
}

/// Creates a new token for an active account and returns the secret once.
pub fn add_token(db: &ServerDb, account_name: &str, scope: Scope) -> Result<CreatedToken> {
    let (secret, secret_hash) = generate_secret()?;
    let tx = db.begin_write()?;
    let Some(account) = find_account_by_name(&tx, account_name)? else {
        return Err(Error::not_found("account", account_name));
    };
    if account.removed_at.is_some() {
        return Err(Error::not_found("account", account_name));
    }
    let created_at = Timestamp::now();
    tx.prepare_cached(
        "INSERT INTO tokens (account_id, secret_hash, scope, created_at)
         VALUES (?1, ?2, ?3, ?4)",
    )?
    .execute(params![account.id, secret_hash, scope.as_str(), created_at])?;
    let token_id = tx.last_insert_rowid();
    tx.commit()?;
    Ok(CreatedToken {
        token_id,
        account: account.name,
        scope,
        token: format_token(token_id, &secret),
    })
}

/// Lists tokens, optionally filtered to one account.
pub fn list_tokens(db: &ServerDb, account_name: Option<&str>) -> Result<Vec<TokenRow>> {
    let tx = db.begin_read()?;
    if let Some(name) = account_name {
        let Some(account) = find_account_by_name(&tx, name)? else {
            return Err(Error::not_found("account", name));
        };
        let mut stmt = tx.prepare_cached(
            "SELECT t.id, a.name, t.scope, t.created_at, t.revoked_at
               FROM tokens t
               JOIN accounts a ON a.id = t.account_id
              WHERE t.account_id = ?1
              ORDER BY t.id",
        )?;
        let rows = stmt
            .query_map([account.id], map_token_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        return Ok(rows);
    }
    let mut stmt = tx.prepare_cached(
        "SELECT t.id, a.name, t.scope, t.created_at, t.revoked_at
           FROM tokens t
           JOIN accounts a ON a.id = t.account_id
          ORDER BY t.id",
    )?;
    let rows = stmt
        .query_map([], map_token_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

fn map_token_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<TokenRow> {
    let scope_str: String = row.get(2)?;
    let scope = Scope::from_name(&scope_str).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            2,
            rusqlite::types::Type::Text,
            format!("invalid scope `{scope_str}`").into(),
        )
    })?;
    Ok(TokenRow {
        token_id: row.get(0)?,
        account: row.get(1)?,
        scope,
        created_at: row.get(3)?,
        revoked_at: row.get(4)?,
    })
}

/// Output of `account remove`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RemovedAccount {
    /// Account name.
    pub name: String,
    /// When the account was marked removed.
    pub removed_at: Timestamp,
    /// Number of visible packages withdrawn during this call.
    pub packages_withdrawn: usize,
}

/// Revokes a token by id. Repeating it returns the original revocation timestamp.
pub fn revoke_token(db: &ServerDb, token_id: i64) -> Result<RevokedToken> {
    let tx = db.begin_write()?;
    let existing: Option<(String, Option<Timestamp>)> = tx
        .prepare_cached(
            "SELECT a.name, t.revoked_at
               FROM tokens t
               JOIN accounts a ON a.id = t.account_id
              WHERE t.id = ?1",
        )?
        .query_row([token_id], |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()?;
    let Some((account, existing_revoked)) = existing else {
        return Err(Error::not_found("token", token_id));
    };
    let revoked_at = match existing_revoked {
        Some(at) => at,
        None => {
            let now = Timestamp::now();
            tx.prepare_cached("UPDATE tokens SET revoked_at = ?1 WHERE id = ?2")?
                .execute(params![now, token_id])?;
            now
        }
    };
    tx.commit()?;
    Ok(RevokedToken {
        token_id,
        account,
        revoked_at,
    })
}

/// Removes an account: tx 1 marks `removed_at` and revokes all tokens, then each visible package
/// is withdrawn as `operator` in its own transaction (SERVER section 4.6). Repeatable.
pub fn remove_account(db: &ServerDb, home: &ServerHome, name: &str) -> Result<RemovedAccount> {
    let tx = db.begin_write()?;
    let Some(account) = find_account_by_name(&tx, name)? else {
        return Err(Error::not_found("account", name));
    };
    let now = Timestamp::now();
    let removed_at = match account.removed_at {
        Some(existing) => existing,
        None => {
            tx.prepare_cached("UPDATE accounts SET removed_at = ?1 WHERE id = ?2")?
                .execute(params![now, account.id])?;
            now
        }
    };
    tx.prepare_cached(
        "UPDATE tokens SET revoked_at = COALESCE(revoked_at, ?1) WHERE account_id = ?2",
    )?
    .execute(params![now, account.id])?;

    let digests: Vec<String> = {
        let mut stmt = tx.prepare_cached(
            "SELECT digest FROM packages
              WHERE account_id = ?1 AND withdrawn_at IS NULL
              ORDER BY seq",
        )?;
        stmt.query_map([account.id], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    tx.commit()?;

    let mut withdrawn_count = 0;
    for digest in digests {
        withdraw_package(db, home, &digest, WithdrawActor::Operator)?;
        withdrawn_count += 1;
    }

    Ok(RemovedAccount {
        name: account.name,
        removed_at,
        packages_withdrawn: withdrawn_count,
    })
}
