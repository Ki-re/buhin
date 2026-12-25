//! The SQLite store: opening it, migrations and transactions (ARCHITECTURE section 2).

use std::fs;
use std::io;
use std::path::Path;

use rusqlite::types::{Assign, FromSql, FromSqlError, FromSqlResult, ToSql, ValueRef};
use rusqlite::{Transaction, TransactionBehavior};
use serde::Serialize;
use serde::de::DeserializeOwned;

#[cfg(test)]
pub(crate) use crate::database::before_retry;
pub(crate) use crate::database::corrupt;
use crate::database::{Database, Schema};
use crate::error::{Error, Result};
use crate::home::Home;

pub(crate) mod attachments;
pub(crate) mod blobs;
pub(crate) mod check;
pub(crate) mod idempotency;
pub(crate) mod ledger;
pub(crate) mod offers;
pub(crate) mod parts;
pub(crate) mod projects;
pub(crate) mod search;

/// Each entry takes the schema from the version of its index to the next one.
const MIGRATIONS: [&str; 1] = [include_str!("../../migrations/0001_init.sql")];
/// `BUHI`, set by the first migration.
const APPLICATION_ID: i64 = 0x4255_4849;
const SCHEMA: Schema = Schema {
    application_id: APPLICATION_ID,
    migrations: &MIGRATIONS,
};

/// An open store. One per thread.
#[derive(Debug)]
pub(crate) struct Store {
    db: Database,
}

impl Store {
    /// Opens the store in `home` and creates it when there is none.
    pub(crate) fn open(home: &Home) -> Result<Self> {
        let not_created = |dir: &Path, error: io::Error| {
            Error::io(format!("cannot create `{}`: {error}", dir.display()))
        };
        create_home(home.root()).map_err(|error| not_created(home.root(), error))?;
        for dir in [home.blobs(), home.tmp()] {
            fs::create_dir_all(&dir).map_err(|error| not_created(&dir, error))?;
        }
        let db = Database::open(&home.database(), &SCHEMA)?;
        Ok(Self { db })
    }

    /// Begins a transaction: deferred for a read, immediate for a write.
    pub(crate) fn begin(&self, behavior: TransactionBehavior) -> Result<Transaction<'_>> {
        self.db.begin(behavior)
    }
}

/// Creates the directory unless it exists. On Unix a new one is closed to other users, which
/// protects everything in it.
fn create_home(root: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(root)
}

/// A value kept as JSON text in one column.
struct Json<T>(T);

impl<T: Serialize> ToSql for Json<T> {
    fn to_sql(&self, target: Assign<'_>) -> rusqlite::Result<()> {
        let Self(value) = self;
        serde_json::to_string(value)
            .map_err(|error| rusqlite::Error::ToSqlConversionFailure(error.into()))?
            .to_sql(target)
    }
}

impl<T: DeserializeOwned> FromSql for Json<T> {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        serde_json::from_str(value.as_str()?)
            .map(Self)
            .map_err(|error| FromSqlError::Other(error.into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{TestHome, assert_store_consistent};

    #[test]
    fn the_migration_is_the_documented_schema() {
        let architecture = include_str!("../../../../docs/ARCHITECTURE.md");
        let (_, rest) = architecture.split_once("```sql\n").unwrap();
        let (schema, _) = rest.split_once("```").unwrap();
        assert_eq!(MIGRATIONS[0], schema);
    }

    fn columns_of_parts() -> Vec<String> {
        let home = TestHome::new();
        let store = Store::open(home.home()).unwrap();
        let mut columns = Vec::new();
        store
            .db
            .connection()
            .pragma(None, "table_info", "parts", |row| {
                columns.push(row.get::<_, String>("name")?);
                Ok(())
            })
            .unwrap();
        columns
    }

    #[test]
    fn the_long_columns_of_parts_come_last() {
        const LONG: [&str; 5] = ["tags", "dimensions", "description", "notes", "extra"];
        let columns = columns_of_parts();
        let (_, last) = columns.split_at(columns.len() - LONG.len());
        assert_eq!(last, LONG);
    }

    #[test]
    fn the_columns_of_the_match_by_value_come_before_the_name() {
        let first = ["seq", "id", "category", "package_key", "name"];
        assert_eq!(columns_of_parts()[..first.len()], first);
    }

    #[test]
    fn a_connection_has_the_documented_settings() {
        let home = TestHome::new();
        let store = Store::open(home.home()).unwrap();
        let transaction = store.begin(TransactionBehavior::Deferred).unwrap();
        let number = |pragma: &str| -> i64 { transaction.pragma_query_one(None, pragma).unwrap() };
        assert_eq!(number("busy_timeout"), 10_000);
        assert_eq!(number("synchronous"), 2);
        assert_eq!(number("foreign_keys"), 1);
        assert_eq!(number("recursive_triggers"), 1);
        assert_eq!(number("application_id"), APPLICATION_ID);
        assert_eq!(number("user_version"), 1);
        let mode: String = transaction.pragma_query_one(None, "journal_mode").unwrap();
        assert_eq!(mode, "wal");
        drop(transaction);
        assert_store_consistent(home.home());
    }
}
