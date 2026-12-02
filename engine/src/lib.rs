//! BurstHunter's image engine: all image logic lives here, behind a framework-free API.
//!
//! This crate must not depend on Laravel, so that other front ends can reuse it.

// A panic partway through handling the user's files is not acceptable outside tests.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

#[cfg(test)]
mod tests {
    #[test]
    fn the_crate_has_the_expected_name() {
        assert_eq!(env!("CARGO_PKG_NAME"), "bursthunter-engine");
    }
}
