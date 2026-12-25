//! The SQLite store: opening it, migrations and transactions (ARCHITECTURE section 2).

use std::collections::hash_map::RandomState;
use std::fs;
use std::hash::{BuildHasher, Hasher};
use std::io;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use rusqlite::types::{Assign, FromSql, FromSqlError, FromSqlResult, ToSql, ValueRef};
use rusqlite::{Connection, Transaction, TransactionBehavior, ffi};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::error::{Error, ErrorCode, Result, StoreReason};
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
const SCHEMA_VERSION: usize = MIGRATIONS.len();
/// `BUHI`, set by the first migration.
const APPLICATION_ID: i64 = 0x4255_4849;

/// How long SQLite itself waits for a lock.
const BUSY_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a transaction may take to begin.
const BUSY_LIMIT: Duration = Duration::from_secs(30);

/// An open store. One per thread.
#[derive(Debug)]
pub(crate) struct Store {
    conn: Connection,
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
        let database = home.database();
        let conn = Connection::open(&database)
            .map_err(|error| Error::io(format!("cannot open `{}`: {error}", database.display())))?;
        conn.busy_timeout(BUSY_TIMEOUT)?;
        retry_busy(&conn, BUSY_LIMIT, || prepare(&conn))?;
        Ok(Self { conn })
    }

    /// Begins a transaction: deferred for a read, immediate for a write.
    pub(crate) fn begin(&self, behavior: TransactionBehavior) -> Result<Transaction<'_>> {
        retry_busy(&self.conn, BUSY_LIMIT, || {
            let transaction = Transaction::new_unchecked(&self.conn, behavior)?;
            if user_version(&transaction)? != SCHEMA_VERSION {
                return Err(Error::store(
                    StoreReason::Upgraded,
                    "a newer version of Buhin upgraded the store while it was open",
                )
                .with_hint("Restart this program with the newer version of Buhin."));
            }
            Ok(transaction)
        })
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

/// Everything between connecting and the first transaction. Safe to repeat.
fn prepare(conn: &Connection) -> Result<()> {
    // The table count and the id must come from one snapshot: between two, another process can
    // create the store. The snapshot has to end before the journal mode can change.
    check_owner(&*Transaction::new_unchecked(
        conn,
        TransactionBehavior::Deferred,
    )?)?;

    let mode: String =
        conn.pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get(0))?;
    if mode != "wal" {
        return Err(
            Error::io("the file system of the store does not support SQLite's WAL mode")
                .with_hint("Set BUHIN_HOME to a directory on a local disk."),
        );
    }
    conn.pragma_update(None, "synchronous", "FULL")?;
    conn.pragma_update(None, "foreign_keys", true)?;
    conn.pragma_update(None, "recursive_triggers", true)?;

    if user_version(conn)? < SCHEMA_VERSION {
        migrate(conn)?;
    }
    if user_version(conn)? > SCHEMA_VERSION {
        return Err(Error::store(
            StoreReason::TooNew,
            "a newer version of Buhin created this store",
        )
        .with_hint("Update Buhin to open it."));
    }
    Ok(())
}

fn migrate(conn: &Connection) -> Result<()> {
    let transaction = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    // Another process can have created or migrated the store before the lock was held.
    check_owner(&transaction)?;
    let version = user_version(&transaction)?;
    if version < SCHEMA_VERSION {
        for migration in MIGRATIONS.iter().skip(version) {
            transaction.execute_batch(migration)?;
        }
        transaction.execute_batch(&format!("PRAGMA user_version = {SCHEMA_VERSION}"))?;
    }
    Ok(transaction.commit()?)
}

/// Fails when the database belongs to another program.
fn check_owner(conn: &Connection) -> Result<()> {
    let foreign = || {
        Error::store(
            StoreReason::NotABuhinStore,
            "the file buhin.db in this directory is not a Buhin store",
        )
        .with_hint("Set BUHIN_HOME to another directory.")
    };
    let objects: i64 = conn
        .query_row("SELECT count(*) FROM sqlite_schema", [], |row| row.get(0))
        .map_err(|error| match failure(&error) {
            Some(ffi::ErrorCode::NotADatabase) => foreign(),
            _ => error.into(),
        })?;
    let application_id: i64 = conn.pragma_query_one(None, "application_id")?;
    if objects > 0 && application_id != APPLICATION_ID {
        return Err(foreign());
    }
    Ok(())
}

fn user_version(conn: &Connection) -> Result<usize> {
    let version: i64 = conn.pragma_query_one(None, "user_version")?;
    Ok(usize::try_from(version).unwrap_or(0))
}

/// Repeats `attempt` while the store is locked, until `limit` has passed.
fn retry_busy<T>(
    conn: &Connection,
    limit: Duration,
    mut attempt: impl FnMut() -> Result<T>,
) -> Result<T> {
    let deadline = Instant::now() + limit;
    let mut longest_pause_ms = 10;
    loop {
        // SQLite must not wait past the deadline either.
        let left = deadline.saturating_duration_since(Instant::now());
        let result = if left < BUSY_TIMEOUT {
            conn.busy_timeout(left)?;
            let result = attempt();
            conn.busy_timeout(BUSY_TIMEOUT)?;
            result
        } else {
            attempt()
        };
        match result {
            Err(error) if error.code() == ErrorCode::Busy && Instant::now() < deadline => {
                #[cfg(test)]
                before_retry::run();
                // The hasher is seeded at random, so waiting processes spread out.
                let random = RandomState::new().build_hasher().finish();
                thread::sleep(Duration::from_millis(1 + random % longest_pause_ms));
                longest_pause_ms = (longest_pause_ms * 2).min(500);
            }
            result => return result,
        }
    }
}

fn failure(error: &rusqlite::Error) -> Option<ffi::ErrorCode> {
    match error {
        rusqlite::Error::SqliteFailure(error, _) | rusqlite::Error::SqlInputError { error, .. } => {
            Some(error.code)
        }
        _ => None,
    }
}

impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        use rusqlite::Error as Sql;

        let unreadable = matches!(
            error,
            Sql::FromSqlConversionFailure(..)
                | Sql::IntegralValueOutOfRange(..)
                | Sql::InvalidColumnType(..)
                | Sql::Utf8Error(..)
        );
        match failure(&error) {
            // The locking protocol fails when processes race to start using the WAL.
            Some(
                ffi::ErrorCode::DatabaseBusy
                | ffi::ErrorCode::DatabaseLocked
                | ffi::ErrorCode::FileLockingProtocolFailed,
            ) => Self::busy(),
            Some(
                ffi::ErrorCode::ReadOnly
                | ffi::ErrorCode::DiskFull
                | ffi::ErrorCode::SystemIoFailure
                | ffi::ErrorCode::CannotOpen,
            ) => Self::io(format!("cannot read or write the store: {error}")).with_hint(
                "Check that the disk of the store has free space and that its directory and files \
                 are writable, then send the same call again.",
            ),
            Some(ffi::ErrorCode::DatabaseCorrupt | ffi::ErrorCode::NotADatabase) => corrupt(&error),
            None if unreadable => corrupt(&error),
            _ => Self::internal(format!("the store failed: {error}")),
        }
    }
}

/// The stored data cannot be what Buhin wrote.
fn corrupt(cause: impl std::fmt::Display) -> Error {
    Error::store(
        StoreReason::Corrupt,
        format!("the store is damaged: {cause}"),
    )
    .with_hint("Restore the store from a backup.")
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

/// Lets a test end what an attempt failed on before the next attempt, without a second thread.
#[cfg(test)]
pub(crate) mod before_retry {
    use std::cell::RefCell;

    thread_local! {
        static ACTION: RefCell<Option<Box<dyn FnOnce()>>> = const { RefCell::new(None) };
    }

    /// Calls `work` and runs `action` before its first retry, which there has to be.
    pub(crate) fn call<T>(action: impl FnOnce() + 'static, work: impl FnOnce() -> T) -> T {
        ACTION.set(Some(Box::new(action)));
        let result = work();
        // Taken, so that what the action owns is dropped here and not when the thread ends.
        assert!(ACTION.take().is_none(), "nothing was retried");
        result
    }

    pub(super) fn run() {
        if let Some(action) = ACTION.take() {
            action();
        }
    }
}

#[cfg(test)]
mod tests {
    use rusqlite::types::Type;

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
            .conn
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

    #[test]
    fn a_lock_is_waited_for_and_then_busy() {
        let home = TestHome::new();
        let holder = Store::open(home.home()).unwrap();
        let waiter = Store::open(home.home()).unwrap();
        waiter.conn.busy_timeout(Duration::ZERO).unwrap();
        let lock = holder.begin(TransactionBehavior::Immediate).unwrap();
        let error = retry_busy(&waiter.conn, Duration::from_millis(50), || {
            Ok(Transaction::new_unchecked(
                &waiter.conn,
                TransactionBehavior::Immediate,
            )?)
        })
        .unwrap_err();
        assert_eq!(error.code(), ErrorCode::Busy);
        assert!(error.retryable());

        drop(lock);

        // Without a wait inside SQLite, only the retry in `begin` can get the lock.
        waiter.conn.busy_timeout(Duration::ZERO).unwrap();
        holder.conn.execute_batch("BEGIN IMMEDIATE").unwrap();
        before_retry::call(
            move || holder.conn.execute_batch("ROLLBACK").unwrap(),
            || waiter.begin(TransactionBehavior::Immediate),
        )
        .unwrap();
        assert_store_consistent(home.home());
    }

    #[test]
    fn sqlite_does_not_wait_past_the_limit() {
        let home = TestHome::new();
        let holder = Store::open(home.home()).unwrap();
        let waiter = Store::open(home.home()).unwrap();
        let lock = holder.begin(TransactionBehavior::Immediate).unwrap();
        let limit = Duration::from_millis(200);
        let sqlite_waits =
            || -> i64 { waiter.conn.pragma_query_one(None, "busy_timeout").unwrap() };
        // Counted from the first attempt, so never before the deadline of `retry_busy`.
        let mut end = None;
        let mut is_last = false;
        let error = retry_busy(&waiter.conn, limit, || {
            assert!(!is_last, "retried after the limit");
            let now = Instant::now();
            is_last = now >= *end.get_or_insert(now + limit);
            assert!(u128::try_from(sqlite_waits()).unwrap() <= limit.as_millis());
            Ok(Transaction::new_unchecked(
                &waiter.conn,
                TransactionBehavior::Immediate,
            )?)
        })
        .unwrap_err();
        assert_eq!(error.code(), ErrorCode::Busy);
        assert_eq!(sqlite_waits(), 10_000);
        drop(lock);
        assert_store_consistent(home.home());
    }

    #[test]
    fn sqlite_errors_map_to_their_codes() {
        let sqlite =
            |code| Error::from(rusqlite::Error::SqliteFailure(ffi::Error::new(code), None));
        for code in [
            ffi::SQLITE_BUSY,
            ffi::SQLITE_BUSY_SNAPSHOT,
            ffi::SQLITE_LOCKED,
            ffi::SQLITE_PROTOCOL,
        ] {
            assert_eq!(sqlite(code).code(), ErrorCode::Busy);
        }
        for code in [
            ffi::SQLITE_READONLY,
            ffi::SQLITE_FULL,
            ffi::SQLITE_IOERR_WRITE,
            ffi::SQLITE_CANTOPEN,
        ] {
            let error = sqlite(code);
            assert_eq!(error.code(), ErrorCode::Io);
            assert!(error.hint().is_some());
        }
        let unreadable =
            rusqlite::Error::InvalidColumnType(0, "currency".to_owned(), Type::Integer);
        for error in [
            sqlite(ffi::SQLITE_CORRUPT),
            sqlite(ffi::SQLITE_NOTADB),
            unreadable.into(),
        ] {
            assert_eq!(error.code(), ErrorCode::Store);
            assert_eq!(error.details()["reason"], "corrupt");
        }
        for error in [
            sqlite(ffi::SQLITE_CONSTRAINT),
            rusqlite::Error::QueryReturnedNoRows.into(),
        ] {
            assert_eq!(error.code(), ErrorCode::Internal);
        }
    }
}
