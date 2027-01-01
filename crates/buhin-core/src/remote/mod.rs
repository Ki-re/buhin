//! The remote store: what a client and `buhin serve` send each other (ARCHITECTURE section 7),
//! and the client.

/// The one address of the calls.
pub const CALL_PATH: &str = "/api/v1/call";
/// The type of a call and of the output of one. A page of another site cannot send it unasked.
pub const CALL_MEDIA_TYPE: &str = "application/vnd.buhin.call";
/// The version of the form of a call.
pub const PROTOCOL: u32 = 1;
/// The longest line of a call in bytes, without its line feed.
pub const MAX_CALL_LINE: usize = 8 * 1024 * 1024;

#[cfg(feature = "registry")]
mod client;
#[cfg(feature = "registry")]
pub use client::Remote;
