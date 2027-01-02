//! The store itself.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::home;
use crate::op::{Op, OpKind, Paths};
use crate::store::check::check;
use crate::{Env, Tx};

pub use crate::store::check::{StoreCheckOutput, Violation};

/// Tells where the store is and what it holds.
pub struct StoreInfo;

/// Nothing.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StoreInfoInput {}

/// Where the store is and what it holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StoreInfoOutput {
    /// The absolute path of the store's directory.
    pub home: String,
    /// The absolute path of its database.
    pub database: String,
    /// The version of the database schema.
    pub schema_version: i64,
    /// The number of records by table.
    pub counts: BTreeMap<String, i64>,
}

/// The tables with records a caller knows, not the ones that serve the store itself.
const COUNTED: [&str; 7] = [
    "attachments",
    "bom_lines",
    "offers",
    "parts",
    "projects",
    "stock_movements",
    "suppliers",
];

impl Op<Env> for StoreInfo {
    const NAME: &'static str = "store_info";
    const DESCRIPTION: &'static str = "Tell where the inventory is stored, the version of its \
        database and how many parts, projects and other records it has.";
    const KIND: OpKind = OpKind::Read;
    const PATHS: Paths = Paths::None;
    type Input = StoreInfoInput;
    type Output = StoreInfoOutput;
    type Prepared = ();

    fn run(tx: &Tx<'_>, _: &Self::Input, (): ()) -> Result<Self::Output> {
        let mut counts = BTreeMap::new();
        for table in COUNTED {
            let count =
                tx.conn()
                    .query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
                        row.get(0)
                    })?;
            counts.insert(table.to_owned(), count);
        }
        let home = tx.env().home();
        Ok(StoreInfoOutput {
            home: home.root().display().to_string(),
            database: home::database(home).display().to_string(),
            schema_version: tx.conn().pragma_query_one(None, "user_version")?,
            counts,
        })
    }
}

/// Verifies the store.
pub struct StoreCheck;

/// How thorough the check is.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StoreCheckInput {
    /// Also read every attached file and compare its hash. Slow with many large files.
    #[serde(default)]
    pub verify_hashes: bool,
}

impl Op<Env> for StoreCheck {
    const NAME: &'static str = "store_check";
    const DESCRIPTION: &'static str = "Verify that the inventory is intact: the database, the \
        stock against its ledger, the search index and the attached files. Changes nothing. Use \
        it when results look wrong; `ok` is true when there are no violations.";
    const KIND: OpKind = OpKind::Read;
    const PATHS: Paths = Paths::None;
    type Input = StoreCheckInput;
    type Output = StoreCheckOutput;
    type Prepared = ();

    fn run(tx: &Tx<'_>, input: &Self::Input, (): ()) -> Result<Self::Output> {
        check(tx, input.verify_hashes)
    }
}
