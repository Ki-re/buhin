//! The entry point of the crate.

use serde_json::Value;

use crate::error::{Error, Result};
use crate::home::Home;
use crate::op::{CallMeta, Env, Op, Registry, Reply, invoke, to_json};
use crate::ops;
use crate::store::Store;

/// An open store. Open one per thread.
#[derive(Debug)]
pub struct Buhin {
    store: Store,
    env: Env,
}

impl Buhin {
    /// Opens the store in `home` and creates it when there is none.
    pub fn open(home: &Home) -> Result<Self> {
        Ok(Self {
            store: Store::open(home)?,
            env: Env::new(home),
        })
    }

    /// Every operation, with its schemas.
    pub fn registry() -> &'static Registry {
        ops::registry()
    }

    /// Calls the operation named `op` with a JSON input.
    pub fn call(&self, op: &str, input: Value, meta: &CallMeta) -> Result<Value> {
        Self::registry()
            .get(op)
            .ok_or_else(|| Error::unknown_op(op))?
            .call(self, input, meta)
    }

    /// Calls the operation `O` with a typed input. The same rules apply as in `call`.
    ///
    /// A number that is not finite has no JSON form and reaches the operation as null: an optional
    /// measure is then absent, and a patch clears it. Check numbers before the call, as the web
    /// form reader does.
    pub fn run<O: Op>(&self, input: O::Input, meta: &CallMeta) -> Result<Reply<O::Output>> {
        invoke::<O>(self, to_json(&input)?, meta)
    }

    pub(crate) fn store(&self) -> &Store {
        &self.store
    }

    pub(crate) fn env(&self) -> &Env {
        &self.env
    }
}
