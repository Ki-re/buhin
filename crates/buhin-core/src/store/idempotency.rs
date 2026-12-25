//! The remembered response of each keyed write. Only the registry uses this.

use rusqlite::{OptionalExtension, params};
use serde_json::Value;

use super::Json;
use crate::error::{Error, Result};
use crate::op::Tx;

/// The response stored under the key; an error when the key belongs to another request.
pub(crate) fn lookup(
    tx: &Tx<'_>,
    op: &str,
    key: &str,
    request_hash: &str,
) -> Result<Option<Value>> {
    let stored: Option<(String, Json<Value>)> = tx
        .conn()
        .prepare_cached(
            "SELECT request_hash, response FROM idempotency WHERE op = ?1 AND key = ?2",
        )?
        .query_row([op, key], |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()?;
    match stored {
        None => Ok(None),
        Some((hash, Json(response))) if hash == request_hash => Ok(Some(response)),
        Some(_) => Err(Error::idempotency_conflict()),
    }
}

/// Remembers the response to a request.
pub(crate) fn store(
    tx: &Tx<'_>,
    op: &str,
    key: &str,
    request_hash: &str,
    response: &Value,
) -> Result<()> {
    tx.conn()
        .prepare_cached(
            "INSERT INTO idempotency (op, key, request_hash, response, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
        )?
        .execute(params![op, key, request_hash, Json(response), tx.now()])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::error::ErrorCode;
    use crate::testkit::{TestHome, assert_store_consistent, with_tx};

    #[test]
    fn a_key_belongs_to_one_request_of_one_operation() {
        let home = TestHome::new();
        with_tx(&home.open(), |tx| {
            assert_eq!(lookup(tx, "a", "k", "h").unwrap(), None);
            let response = json!({"n": 1});
            store(tx, "a", "k", "h", &response).unwrap();
            assert_eq!(lookup(tx, "a", "k", "h").unwrap(), Some(response));
            let error = lookup(tx, "a", "k", "other").unwrap_err();
            assert_eq!(error.code(), ErrorCode::IdempotencyConflict);
            assert_eq!(lookup(tx, "b", "k", "other").unwrap(), None);
        });
        assert_store_consistent(home.home());
    }
}
