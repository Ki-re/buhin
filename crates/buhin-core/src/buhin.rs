//! An open store: the engine with the schema, the files and the operations of Buhin.

use std::fs;
use std::path::PathBuf;

use dodai::Engine;
use dodai::database::Database;
use dodai::files::Files;
use serde_json::Value;

use crate::error::{Error, Result};
use crate::home::{self, Home};
use crate::op::{CallMeta, Paths};
use crate::ops;
use crate::store::SCHEMA;
use crate::store::blobs::BlobStore;

/// An open store. Open one per thread.
///
/// In a typed call a number that is not finite has no JSON form and reaches the operation as null:
/// an optional measure is then absent, and a patch clears it. Check numbers before the call, as the
/// web form reader does.
pub type Buhin = Engine<Env>;

/// The transaction an operation runs in.
pub type Tx<'a> = dodai::Tx<'a, Env>;

/// What operations need besides the database: the files of the store and those of the caller.
#[derive(Debug, Clone)]
pub struct Env {
    pub(crate) files: Files,
    blobs: BlobStore,
}

impl Env {
    pub(crate) fn new(home: &Home) -> Self {
        Self {
            files: files(home.clone()),
            blobs: BlobStore::new(home),
        }
    }

    /// The same for one call of an operation with a path, which then uses the file `stand_in`
    /// instead of the path of its input. See `Files::stand_in` for what such a file has to be.
    pub fn with_stand_in(&self, stand_in: PathBuf) -> Self {
        let mut env = self.clone();
        env.files.stand_in = Some(stand_in);
        env
    }

    /// The home of the store.
    pub fn home(&self) -> &Home {
        &self.files.home
    }

    /// The attachment contents.
    pub fn blobs(&self) -> &BlobStore {
        &self.blobs
    }
}

/// The rules for the paths of a caller beside the store in `home`.
pub fn files(home: Home) -> Files {
    Files {
        home,
        database: home::DATABASE,
        temporary: ".buhin-",
        stand_in: None,
    }
}

/// Opens the store in `home` and creates it when there is none.
pub fn open(home: &Home) -> Result<Buhin> {
    home.create()?;
    for dir in [home::blobs(home), home::tmp(home)] {
        fs::create_dir_all(&dir)
            .map_err(|error| Error::io(format!("cannot create `{}`: {error}", dir.display())))?;
    }
    let database = Database::open(&home::database(home), &SCHEMA)?;
    Ok(Engine::new(database, Env::new(home), ops::registry()))
}

/// Calls the operation named `op` with the file that came with the call, if any. An operation
/// without a path refuses one.
pub fn call_with_stand_in(
    buhin: &Buhin,
    op: &str,
    input: Value,
    meta: &CallMeta,
    stand_in: Option<PathBuf>,
) -> Result<Value> {
    let Some(stand_in) = stand_in else {
        return buhin.call(op, input, meta);
    };
    if let Some(operation) = buhin.registry().get(op)
        && operation.paths == Paths::None
    {
        return Err(Error::invalid_input(
            "file",
            format!("`{}` takes no file, but the call has one", operation.name),
        )
        .with_hint("Send the call without a file."));
    }
    buhin.call_in(&buhin.env().with_stand_in(stand_in), op, input, meta)
}
