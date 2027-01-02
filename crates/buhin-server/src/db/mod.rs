//! Server SQLite database wrapper built on `buhin_core::database` (SERVER section 4.2-4.3).

use buhin_core::database::{Database, Schema};
use buhin_core::error::Result;
use rusqlite::{Connection, Transaction, TransactionBehavior};

use crate::home::ServerHome;

pub mod accounts;
pub mod packages;
pub mod search;

/// `BUHS`, set by the first migration of the server schema.
pub const APPLICATION_ID: i32 = 0x4255_4853;
const MIGRATIONS: [&str; 1] = [include_str!("schema.sql")];
const SCHEMA: Schema = Schema {
    product: "Buhin",
    foreign_reason: "not_a_buhin_store",
    application_id: APPLICATION_ID,
    migrations: &MIGRATIONS,
};

/// An open server database handle. One per request or command.
#[derive(Debug)]
pub struct ServerDb {
    db: Database,
}

impl ServerDb {
    /// Checks for a lost database, creates directories, and opens/migrates `buhin-server.db`.
    pub fn open(home: &ServerHome) -> Result<Self> {
        home.check_not_lost_db()?;
        home.create_dirs()?;
        let db = Database::open(&home.database(), &SCHEMA)?;
        Ok(Self { db })
    }

    /// Begins a deferred read transaction.
    pub fn begin_read(&self) -> Result<Transaction<'_>> {
        self.db.begin(TransactionBehavior::Deferred)
    }

    /// Begins an immediate write transaction.
    pub fn begin_write(&self) -> Result<Transaction<'_>> {
        self.db.begin(TransactionBehavior::Immediate)
    }

    /// Exposes the underlying SQLite connection.
    pub fn connection(&self) -> &Connection {
        self.db.connection()
    }

    /// Exposes the underlying SQLite connection mutably (e.g. for progress handlers).
    pub fn connection_mut(&mut self) -> &mut Connection {
        self.db.connection_mut()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_schema_matches_server_md() {
        let doc = include_str!("../../../../docs/SERVER.md");
        let (_, rest) = doc
            .split_once("### 4.3 Schema (version 1)\n\n```sql\n")
            .unwrap();
        let (schema, _) = rest.split_once("```").unwrap();
        assert_eq!(MIGRATIONS[0], schema);
    }

    #[test]
    fn opens_and_migrates_a_fresh_server_db() {
        let dir = tempfile::tempdir().unwrap();
        let home = ServerHome::resolve(Some(dir.path().to_path_buf())).unwrap();
        let db = ServerDb::open(&home).unwrap();
        let app_id: i32 = db
            .connection()
            .pragma_query_one(None, "application_id")
            .unwrap();
        assert_eq!(app_id, APPLICATION_ID);
        let version: i64 = db
            .connection()
            .pragma_query_one(None, "user_version")
            .unwrap();
        assert_eq!(version, 1);
    }
}
