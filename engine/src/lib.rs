//! Framework-free image logic for BurstHunter.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

pub mod analyze;
#[cfg(feature = "fixtures")]
pub mod fixtures;
pub mod group;
pub mod hash;
pub mod meta;
pub mod scan;
mod time;
