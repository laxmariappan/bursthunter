//! Framework-free image logic for BurstHunter.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

pub mod analyze;
pub mod apply;
pub mod convert;
#[cfg(feature = "fixtures")]
pub mod fixtures;
pub mod group;
pub mod hash;
pub mod meta;
mod paths;
pub mod photos_albums;
pub mod photos_source;
pub mod scan;
pub mod serve;
pub mod source;
pub mod thumbs;
mod time;
