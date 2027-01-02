//! The catalog.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::catalog::{CatalogDescription, describe};
use crate::error::Result;
use crate::op::{Op, OpKind, Paths};
use crate::{Env, Tx};

/// Returns the catalog.
pub struct CatalogDescribe;

/// Nothing.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CatalogDescribeInput {}

impl Op<Env> for CatalogDescribe {
    const NAME: &'static str = "catalog_describe";
    const DESCRIPTION: &'static str = "List the part categories, the stock units and the \
        parameter keys with their aliases. Read it before the first part_create of a session, \
        so that every part uses the same names.";
    const KIND: OpKind = OpKind::Read;
    const PATHS: Paths = Paths::None;
    type Input = CatalogDescribeInput;
    type Output = CatalogDescription;
    type Prepared = ();

    fn run(_: &Tx<'_>, _: &Self::Input, (): ()) -> Result<Self::Output> {
        Ok(describe())
    }
}
