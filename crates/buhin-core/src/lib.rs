//! Domain model of Buhin, an electronic component inventory shared by AI agents.

pub mod error;
pub mod id;
pub mod money;
pub mod patch;
mod text;
pub mod time;

pub use error::{Error, ErrorCode, Result};
