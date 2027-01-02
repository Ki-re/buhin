//! The consistency check of a store.

use std::collections::HashSet;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::Path;

use rusqlite::OptionalExtension;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::blobs::BlobStore;
use super::parts::load_part;
use super::search::body;
use crate::Tx;
use crate::error::{Error, Result};
use crate::home;
use crate::id::PartId;

/// What `store_check` found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StoreCheckOutput {
    /// Whether there are no violations.
    pub ok: bool,
    /// What is wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub violations: Vec<Violation>,
    /// Stored files no attachment refers to. They are expected and harmless.
    pub orphan_blobs: i64,
}

/// A broken invariant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Violation {
    /// The invariant: `database`, `foreign_key`, `stock`, `part_data`, `search_index` or `blob`.
    pub check: String,
    /// The record and what is wrong with it.
    pub message: String,
}

/// Verifies every invariant of the store. `verify_hashes` also reads every stored file.
pub(crate) fn check(tx: &Tx<'_>, verify_hashes: bool) -> Result<StoreCheckOutput> {
    let mut violations = Vec::new();
    check_database(tx, &mut violations)?;
    check_stock(tx, &mut violations)?;
    check_parts(tx, &mut violations)?;
    let orphan_blobs = check_blobs(tx, verify_hashes, &mut violations)?;
    Ok(StoreCheckOutput {
        ok: violations.is_empty(),
        violations,
        orphan_blobs,
    })
}

fn violation(check: &str, message: impl Into<String>) -> Violation {
    Violation {
        check: check.to_owned(),
        message: message.into(),
    }
}

fn check_database(tx: &Tx<'_>, violations: &mut Vec<Violation>) -> Result<()> {
    tx.conn().pragma_query(None, "integrity_check", |row| {
        let message: String = row.get(0)?;
        if message != "ok" {
            violations.push(violation("database", message));
        }
        Ok(())
    })?;
    tx.conn().pragma_query(None, "foreign_key_check", |row| {
        let (table, parent): (String, String) = (row.get(0)?, row.get(2)?);
        violations.push(violation(
            "foreign_key",
            format!("a row of {table} refers to a missing row of {parent}"),
        ));
        Ok(())
    })?;
    Ok(())
}

fn check_stock(tx: &Tx<'_>, violations: &mut Vec<Violation>) -> Result<()> {
    let mut statement = tx.conn().prepare(
        "SELECT id, on_hand, coalesce(total, 0), wrong
         FROM parts LEFT JOIN (
           SELECT part_id, sum(delta) AS total,
             min(seq) FILTER (WHERE balance_after <> running) AS wrong
           FROM (SELECT seq, part_id, delta, balance_after,
                   sum(delta) OVER (PARTITION BY part_id ORDER BY seq) AS running
                 FROM stock_movements)
           GROUP BY part_id) ON part_id = id
         WHERE coalesce(total, 0) <> on_hand OR wrong IS NOT NULL
         ORDER BY parts.seq",
    )?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        let (id, on_hand, total, wrong): (PartId, i64, i64, Option<i64>) =
            (row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?);
        let mut problems = Vec::new();
        if total != on_hand {
            problems.push(format!(
                "it has {on_hand} on hand, but its movements add up to {total}"
            ));
        }
        if let Some(seq) = wrong {
            problems.push(format!(
                "the balance after movement {seq} is not the sum of the movements up to it"
            ));
        }
        violations.push(violation(
            "stock",
            format!("the stock of part {id} is wrong: {}", problems.join("; ")),
        ));
    }
    Ok(())
}

/// Every part can be read, and the search index has exactly its text.
fn check_parts(tx: &Tx<'_>, violations: &mut Vec<Violation>) -> Result<()> {
    let ids: Vec<(i64, PartId)> = tx
        .conn()
        .prepare("SELECT seq, id FROM parts ORDER BY seq")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut indexed = tx
        .conn()
        .prepare("SELECT body FROM parts_fts WHERE rowid = ?1")?;
    for (seq, id) in ids {
        let part = match load_part(tx, id) {
            Ok(part) => part,
            Err(error) => {
                violations.push(violation(
                    "part_data",
                    format!("part {id} cannot be read: {error}"),
                ));
                continue;
            }
        };
        let text: Option<String> = indexed.query_row([seq], |row| row.get(0)).optional()?;
        if text != Some(body(&part)) {
            violations.push(violation(
                "search_index",
                format!("the search text of part {id} is out of date"),
            ));
        }
    }
    let strays: i64 = tx.conn().query_row(
        "SELECT count(*) FROM parts_fts WHERE rowid NOT IN (SELECT seq FROM parts)",
        [],
        |row| row.get(0),
    )?;
    if strays > 0 {
        violations.push(violation(
            "search_index",
            format!("the search index has {strays} entries without a part"),
        ));
    }
    Ok(())
}

/// Every attachment has its content. Returns the number of files without an attachment.
fn check_blobs(tx: &Tx<'_>, verify_hashes: bool, violations: &mut Vec<Violation>) -> Result<i64> {
    let expected: Vec<(String, i64)> = tx
        .conn()
        .prepare("SELECT DISTINCT sha256, size FROM attachments ORDER BY sha256, size")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut referenced: HashSet<OsString> = HashSet::new();
    for (sha256, size) in expected {
        // One bad file must not hide what else is wrong.
        let problem = blob_problem(tx.env().blobs(), &sha256, size, verify_hashes)
            .unwrap_or_else(|error| Some(format!("the content {sha256} cannot be read: {error}")));
        if let Some(message) = problem {
            violations.push(violation("blob", message));
        }
        referenced.insert(sha256.into());
    }
    count_orphans(&home::blobs(tx.env().home()), &referenced)
        .map_err(|error| Error::io(format!("cannot list the stored files: {error}")))
}

fn blob_problem(
    blobs: &BlobStore,
    sha256: &str,
    size: i64,
    verify_hashes: bool,
) -> Result<Option<String>> {
    let actual = blobs.size(sha256)?;
    if i64::try_from(actual) != Ok(size) {
        return Ok(Some(format!(
            "the content {sha256} has {actual} bytes instead of {size}"
        )));
    }
    if verify_hashes {
        let actual = blobs.rehash(sha256)?;
        if actual != sha256 {
            return Ok(Some(format!(
                "the content {sha256} changed: its hash is {actual}"
            )));
        }
    }
    Ok(None)
}

fn count_orphans(blobs: &Path, referenced: &HashSet<OsString>) -> io::Result<i64> {
    let mut orphans = 0;
    for fan_out in fs::read_dir(blobs)? {
        let fan_out = fan_out?.path();
        // File managers leave files such as `.DS_Store` here.
        if !fan_out.is_dir() {
            continue;
        }
        for blob in fs::read_dir(fan_out)? {
            if !referenced.contains(&blob?.file_name()) {
                orphans += 1;
            }
        }
    }
    Ok(orphans)
}
