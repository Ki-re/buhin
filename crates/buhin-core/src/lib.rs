//! Domain model of Buhin, an electronic component inventory shared by AI agents.

pub mod error;
pub mod id;
mod text;
pub mod time;

pub use error::{Error, ErrorCode, Result};
