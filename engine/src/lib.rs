//! Framework-free image logic for BurstHunter.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

#[cfg(feature = "fixtures")]
pub mod fixtures;
pub mod scan;
