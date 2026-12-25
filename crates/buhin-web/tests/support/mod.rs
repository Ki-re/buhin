//! What the integration tests of the web view share. Each test file uses only some of it.
#![allow(dead_code, reason = "compiled once per test file")]

#[cfg(test)]
pub mod busy;
pub mod check;
#[cfg(test)]
pub mod forms;
#[cfg(test)]
pub mod http;
#[cfg(test)]
pub mod projects;
