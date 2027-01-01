//! The tests of single calls, `batch` and `mcp` once more, with the store behind a real
//! `buhin serve` (SPEC R45). `common::is_remote` is true here.
#![cfg(test)]
#![cfg(feature = "web")]
#![allow(
    clippy::duplicate_mod,
    reason = "each file brings the helpers it also uses on its own"
)]

#[path = "batch.rs"]
mod batch;
#[path = "cli.rs"]
mod cli;
#[path = "mcp.rs"]
mod mcp;
