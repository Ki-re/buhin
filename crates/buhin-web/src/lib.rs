//! Web view and HTTP API of Buhin (optional).

mod api;
mod app;
mod assets;
pub mod download;
pub mod format;
mod guard;
mod login;
pub mod page;
pub mod pages;
pub mod problem;
mod server;
pub mod temp;
pub mod ui;
pub mod upload;

pub use app::{App, Config, protect, router};
pub use server::serve;
