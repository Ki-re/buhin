//! Domain model of Buhin, an electronic component inventory shared by AI agents.

pub mod bom;
pub mod catalog;
pub mod error;
pub mod home;
pub mod id;
pub mod model;
pub mod money;
pub mod normalize;
pub mod package;
pub mod params;
pub mod patch;
mod text;
pub mod time;
pub mod units;
pub mod validate;

pub use error::{Error, ErrorCode, Result};
