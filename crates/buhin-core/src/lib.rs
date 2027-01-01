//! Domain model of Buhin, an electronic component inventory shared by AI agents.

pub mod bom;
pub mod buhin;
pub mod catalog;
pub mod database;
pub mod error;
pub mod home;
#[cfg(feature = "registry")]
mod http;
pub mod id;
pub mod model;
pub mod money;
pub mod normalize;
pub mod op;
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
mod text;
pub mod time;
pub mod units;
pub mod validate;

pub use buhin::Buhin;
pub use error::{Error, ErrorCode, Result};
pub use ops::files::write_out;
pub use store::blobs::{BlobStore, retry_transient};
pub use store::search::hits_sql;
