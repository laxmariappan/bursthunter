#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

// Linked ahead of its first caller, so Cargo does not report the dependency as unused.
use bursthunter_engine as _;

mod app;
pub mod config;
mod console;
pub mod events;
pub mod http;
pub mod listeners;
pub mod routes;
pub mod testing;

pub use app::{configure, create};
