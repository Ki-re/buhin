//! Domain model of Buhin, an electronic component inventory shared by AI agents.

pub mod bom;
mod buhin;
pub mod catalog;
pub mod error;
pub mod home;
#[cfg(feature = "registry")]
mod http;
pub mod id;
pub mod model;
pub mod money;
pub mod normalize;
pub mod ops;
pub mod package;
pub mod params;
pub mod patch;
pub mod registry;
pub mod remote;
mod store;
#[cfg(any(test, feature = "testkit"))]
#[allow(
    clippy::expect_used,
    clippy::panic,
    reason = "test support reports a failure by panicking"
)]
pub mod testkit;
pub mod units;
pub mod validate;

pub use buhin::{Buhin, Env, Tx, call_with_stand_in, files, open};
pub use dodai::files::retry_transient;
pub use dodai::{database, op, time};
pub use error::{Error, ErrorCode, Result};
pub use store::blobs::BlobStore;
pub use store::search::hits_sql;
