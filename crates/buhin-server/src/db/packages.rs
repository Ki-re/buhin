//! Package rows: insert, load by digest, page of parts, list (SERVER sections 4.3, 5.6, 5.10).

use std::collections::HashSet;
use std::fs;
use std::io;

use buhin_core::error::{self, Error, Result, UnauthorizedReason};
use buhin_core::id::PartId;
use buhin_core::model::PartSummary;
use buhin_core::registry::{
    NOTICE, PackageRef, PartPage, PublishedPackage, PublisherPackages, Withdrawn,
};
use buhin_core::time::Timestamp;
use buhin_core::validate;
use rusqlite::{OptionalExtension, Transaction, params};
use serde::Serialize;

use crate::db::ServerDb;
use crate::db::accounts::find_account_by_name;
use crate::home::ServerHome;

/// One indexed part to insert with a package.
#[derive(Debug, Clone)]
pub struct IndexedPart {
    /// Part UUID from the manifest.
    pub part_id: PartId,
    /// Part category.
    pub category: String,
    /// Normalized manufacturer key (`""` if absent or placeholder).
    pub mfr_key: String,
    /// Normalized MPN key (`None` if absent or placeholder).
    pub mpn_key: Option<String>,
    /// Normalized `name_key` of every tag, serialized as JSON array.
    pub tag_keys_json: String,
    /// Serialized `PartSummary` JSON (already checked <= 64 KiB).
    pub summary_json: String,
    /// Resolved parameters: `(canonical_key, display_text, optional_si_num)`.
    pub params: Vec<(String, String, Option<f64>)>,
    /// Full-text search body from `package::listing`.
    pub fts_body: String,
}

/// Package metadata and parts ready to insert in a write transaction.
#[derive(Debug, Clone)]
pub struct NewPackage {
    /// SHA-256 hex digest of `manifest.json`.
    pub digest: String,
    /// Owner account id.
    pub account_id: i64,
    /// Size of the `.buhin` file in bytes.
    pub size: u64,
    /// Size of uncompressed `manifest.json` in bytes.
    pub manifest_size: u64,
    /// Manifest package name.
    pub name: String,
    /// Manifest package description.
    pub description: String,
    /// Manifest package author.
    pub author: String,
    /// Manifest package generator.
    pub generator: String,
    /// Manifest `created_at`.
    pub created_at: Timestamp,
    /// Indexed parts in manifest order.
    pub parts: Vec<IndexedPart>,
}

/// A stored row from `packages` joined with its publisher name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageRecord {
    /// Publication order sequence number.
    pub seq: i64,
    /// SHA-256 digest.
    pub digest: String,
    /// Owner account id.
    pub account_id: i64,
    /// Owner account name.
    pub publisher: String,
    /// File size in bytes.
    pub size: u64,
    /// Unpacked `manifest.json` size in bytes.
    pub manifest_size: u64,
    /// Number of parts in the package.
    pub part_count: u64,
    /// Package name (empty when withdrawn).
    pub name: String,
    /// Package description (empty when withdrawn).
    pub description: String,
    /// Package author (empty when withdrawn).
    pub author: String,
    /// Package generator (empty when withdrawn).
    pub generator: String,
    /// Manifest creation timestamp.
    pub created_at: Timestamp,
    /// Server publication timestamp.
    pub published_at: Timestamp,
    /// Withdrawal timestamp, if withdrawn.
    pub withdrawn_at: Option<Timestamp>,
    /// Who withdrew it (`publisher` or `operator`), if withdrawn.
    pub withdrawn_by: Option<String>,
}

impl PackageRecord {
    /// Builds the wire `PackageRef` for this record.
    pub fn as_ref(&self) -> PackageRef {
        PackageRef {
            digest: self.digest.clone(),
            name: self.name.clone(),
            publisher: self.publisher.clone(),
            published_at: self.published_at,
        }
    }
}

/// CLI `package list` output row (SERVER section 4.9).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PackageListRow {
    /// Package digest.
    pub digest: String,
    /// Package name (empty when withdrawn).
    pub name: String,
    /// Publisher account name.
    pub publisher: String,
    /// File size in bytes.
    pub size: u64,
    /// Unpacked manifest size in bytes.
    pub manifest_size: u64,
    /// Number of parts.
    pub part_count: u64,
    /// Publication timestamp.
    pub published_at: Timestamp,
    /// Withdrawal timestamp, if withdrawn.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub withdrawn_at: Option<Timestamp>,
    /// Who withdrew it (`publisher` or `operator`), if withdrawn.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub withdrawn_by: Option<String>,
}

/// Inserts a package and all its parts, parameters, and FTS rows. Returns `packages.seq`.
pub fn insert_package(
    tx: &Transaction<'_>,
    pkg: &NewPackage,
    published_at: Timestamp,
) -> Result<i64> {
    let size = i64::try_from(pkg.size)
        .map_err(|_| Error::internal("package size overflows SQLite integer"))?;
    let manifest_size = i64::try_from(pkg.manifest_size)
        .map_err(|_| Error::internal("manifest size overflows SQLite integer"))?;
    let part_count = i64::try_from(pkg.parts.len())
        .map_err(|_| Error::internal("part count overflows SQLite integer"))?;

    tx.prepare_cached(
        "INSERT INTO packages (
            digest, account_id, size, manifest_size, part_count,
            name, description, author, generator, created_at, published_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
    )?
    .execute(params![
        pkg.digest,
        pkg.account_id,
        size,
        manifest_size,
        part_count,
        pkg.name,
        pkg.description,
        pkg.author,
        pkg.generator,
        pkg.created_at,
        published_at,
    ])?;
    let package_seq = tx.last_insert_rowid();

    let mut insert_part = tx.prepare_cached(
        "INSERT INTO parts (
            package_seq, account_id, part_id, category, mfr_key, mpn_key, tag_keys, summary
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
    )?;
    let mut insert_param = tx.prepare_cached(
        "INSERT INTO part_params (part_seq, key, text, num) VALUES (?1, ?2, ?3, ?4)",
    )?;
    let mut insert_fts =
        tx.prepare_cached("INSERT INTO parts_fts (rowid, body) VALUES (?1, ?2)")?;

    for part in &pkg.parts {
        insert_part.execute(params![
            package_seq,
            pkg.account_id,
            part.part_id,
            part.category,
            part.mfr_key,
            part.mpn_key,
            part.tag_keys_json,
            part.summary_json,
        ])?;
        let part_seq = tx.last_insert_rowid();
        for (key, text, num) in &part.params {
            insert_param.execute(params![part_seq, key, text, num])?;
        }
        insert_fts.execute(params![part_seq, part.fts_body])?;
    }
    Ok(package_seq)
}

/// Returns the digests of all currently visible packages.
pub fn visible_digests(tx: &Transaction<'_>) -> Result<HashSet<String>> {
    let mut stmt = tx.prepare_cached("SELECT digest FROM packages WHERE withdrawn_at IS NULL")?;
    let rows = stmt
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<HashSet<_>>>()?;
    Ok(rows)
}

/// Loads a package row by digest, visible or withdrawn.
pub fn load_package_by_digest(tx: &Transaction<'_>, digest: &str) -> Result<Option<PackageRecord>> {
    let row = tx
        .prepare_cached(
            "SELECT p.seq, p.digest, p.account_id, a.name, p.size, p.manifest_size, p.part_count,
                    p.name, p.description, p.author, p.generator, p.created_at, p.published_at,
                    p.withdrawn_at, p.withdrawn_by
               FROM packages p
               JOIN accounts a ON a.id = p.account_id
              WHERE p.digest = ?1",
        )?
        .query_row([digest], map_package_record)
        .optional()?;
    Ok(row)
}

/// Loads one page of parts of a visible package, ordered as in the manifest (`parts.seq`).
pub fn load_package_parts_page(
    tx: &Transaction<'_>,
    package_seq: i64,
    limit: u32,
    offset: u32,
) -> Result<PartPage> {
    let total: i64 = tx
        .prepare_cached("SELECT COUNT(*) FROM parts WHERE package_seq = ?1")?
        .query_row([package_seq], |row| row.get(0))?;
    let mut stmt = tx.prepare_cached(
        "SELECT summary FROM parts WHERE package_seq = ?1 ORDER BY seq LIMIT ?2 OFFSET ?3",
    )?;
    let rows = stmt
        .query_map(
            params![package_seq, i64::from(limit), i64::from(offset)],
            |row| row.get::<_, String>(0),
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut items = Vec::with_capacity(rows.len());
    for raw in rows {
        let summary: PartSummary = serde_json::from_str(&raw)
            .map_err(|error| Error::internal(format!("cannot decode stored summary: {error}")))?;
        items.push(summary);
    }
    Ok(PartPage { items, total })
}

/// Lists all packages (visible and withdrawn), optionally filtered to one account, newest first.
pub fn list_packages(db: &ServerDb, account_name: Option<&str>) -> Result<Vec<PackageListRow>> {
    let tx = db.begin_read()?;
    if let Some(name) = account_name {
        let Some(account) = find_account_by_name(&tx, name)? else {
            return Err(Error::not_found("account", name));
        };
        let mut stmt = tx.prepare_cached(
            "SELECT p.digest, p.name, a.name, p.size, p.manifest_size, p.part_count,
                    p.published_at, p.withdrawn_at, p.withdrawn_by
               FROM packages p
               JOIN accounts a ON a.id = p.account_id
              WHERE p.account_id = ?1
              ORDER BY p.seq DESC",
        )?;
        let rows = stmt
            .query_map([account.id], map_package_list_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        return Ok(rows);
    }
    let mut stmt = tx.prepare_cached(
        "SELECT p.digest, p.name, a.name, p.size, p.manifest_size, p.part_count,
                p.published_at, p.withdrawn_at, p.withdrawn_by
           FROM packages p
           JOIN accounts a ON a.id = p.account_id
          ORDER BY p.seq DESC",
    )?;
    let rows = stmt
        .query_map([], map_package_list_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Lists visible packages of an active publisher, newest first (SERVER section 5.10).
pub fn list_publisher_packages(
    tx: &Transaction<'_>,
    publisher_name: &str,
    limit: u32,
    offset: u32,
) -> Result<PublisherPackages> {
    let Some(account) = find_account_by_name(tx, publisher_name)? else {
        return Err(Error::not_found("publisher", publisher_name));
    };
    if account.removed_at.is_some() {
        return Err(Error::not_found("publisher", publisher_name));
    }
    let total: i64 = tx
        .prepare_cached(
            "SELECT COUNT(*) FROM packages WHERE account_id = ?1 AND withdrawn_at IS NULL",
        )?
        .query_row([account.id], |row| row.get(0))?;
    let mut stmt = tx.prepare_cached(
        "SELECT digest, name, description, size, part_count, published_at
           FROM packages
          WHERE account_id = ?1 AND withdrawn_at IS NULL
          ORDER BY seq DESC
          LIMIT ?2 OFFSET ?3",
    )?;
    let items = stmt
        .query_map(
            params![account.id, i64::from(limit), i64::from(offset)],
            |row| {
                let size: i64 = row.get(3)?;
                let part_count: i64 = row.get(4)?;
                Ok(PublishedPackage {
                    package: PackageRef {
                        digest: row.get(0)?,
                        name: row.get(1)?,
                        publisher: account.name.clone(),
                        published_at: row.get(5)?,
                    },
                    description: row.get(2)?,
                    size: u64::try_from(size).unwrap_or(0),
                    part_count: u64::try_from(part_count).unwrap_or(0),
                })
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(PublisherPackages {
        notice: NOTICE.to_owned(),
        items,
        total,
    })
}

/// Who is requesting a package withdrawal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WithdrawActor {
    /// A publisher withdrawing one of their own packages over HTTP.
    Publisher {
        /// Account id of the authenticated token.
        account_id: i64,
    },
    /// The operator withdrawing any package from the command line or during account removal.
    Operator,
}

/// Withdraws a package in one `BEGIN IMMEDIATE` transaction, then removes its file (SERVER 4.6).
///
/// Idempotent: repeating a withdrawal returns the original `withdrawn_at`.
pub fn withdraw_package(
    db: &ServerDb,
    home: &ServerHome,
    digest: &str,
    actor: WithdrawActor,
) -> Result<Withdrawn> {
    validate::sha256("digest", digest)?;
    let tx = db.begin_write()?;
    let Some(pkg) = load_package_by_digest(&tx, digest)? else {
        return Err(Error::not_found("package", digest));
    };
    if let WithdrawActor::Publisher { account_id } = actor
        && pkg.account_id != account_id
    {
        if pkg.withdrawn_at.is_some() {
            return Err(Error::not_found("package", digest));
        }
        return Err(error::unauthorized(
            UnauthorizedReason::Owner,
            "this package belongs to another account",
        )
        .with_hint("Only the account that published a package can withdraw it."));
    }

    let withdrawn_at = match pkg.withdrawn_at {
        Some(existing) => existing,
        None => {
            let now = Timestamp::now();
            let by = match actor {
                WithdrawActor::Publisher { .. } => "publisher",
                WithdrawActor::Operator => "operator",
            };
            tx.prepare_cached(
                "DELETE FROM parts_fts WHERE rowid IN (SELECT seq FROM parts WHERE package_seq = ?1)",
            )?
            .execute([pkg.seq])?;
            tx.prepare_cached(
                "DELETE FROM part_params WHERE part_seq IN (SELECT seq FROM parts WHERE package_seq = ?1)",
            )?
            .execute([pkg.seq])?;
            tx.prepare_cached("DELETE FROM parts WHERE package_seq = ?1")?
                .execute([pkg.seq])?;
            tx.prepare_cached(
                "UPDATE packages
                    SET name = '', description = '', author = '', generator = '',
                        withdrawn_at = ?2, withdrawn_by = ?3
                  WHERE seq = ?1",
            )?
            .execute(params![pkg.seq, now, by])?;
            now
        }
    };
    tx.commit()?;

    // Best-effort file removal after commit; start-up clean-up handles any leftover file.
    if let Ok(path) = home.package(digest) {
        match fs::remove_file(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(_) => {}
        }
    }

    Ok(Withdrawn {
        digest: pkg.digest,
        publisher: pkg.publisher,
        withdrawn_at,
    })
}

fn map_package_record(row: &rusqlite::Row<'_>) -> rusqlite::Result<PackageRecord> {
    let size: i64 = row.get(4)?;
    let manifest_size: i64 = row.get(5)?;
    let part_count: i64 = row.get(6)?;
    Ok(PackageRecord {
        seq: row.get(0)?,
        digest: row.get(1)?,
        account_id: row.get(2)?,
        publisher: row.get(3)?,
        size: u64::try_from(size).unwrap_or(0),
        manifest_size: u64::try_from(manifest_size).unwrap_or(0),
        part_count: u64::try_from(part_count).unwrap_or(0),
        name: row.get(7)?,
        description: row.get(8)?,
        author: row.get(9)?,
        generator: row.get(10)?,
        created_at: row.get(11)?,
        published_at: row.get(12)?,
        withdrawn_at: row.get(13)?,
        withdrawn_by: row.get(14)?,
    })
}

fn map_package_list_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<PackageListRow> {
    let size: i64 = row.get(3)?;
    let manifest_size: i64 = row.get(4)?;
    let part_count: i64 = row.get(5)?;
    Ok(PackageListRow {
        digest: row.get(0)?,
        name: row.get(1)?,
        publisher: row.get(2)?,
        size: u64::try_from(size).unwrap_or(0),
        manifest_size: u64::try_from(manifest_size).unwrap_or(0),
        part_count: u64::try_from(part_count).unwrap_or(0),
        published_at: row.get(6)?,
        withdrawn_at: row.get(7)?,
        withdrawn_by: row.get(8)?,
    })
}
