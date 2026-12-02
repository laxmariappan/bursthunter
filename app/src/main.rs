#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use std::ffi::OsString;
use std::process::ExitCode;

// mimalloc handles a server's many small, short-lived allocations across threads faster than the system allocator...
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() -> ExitCode {
    let arguments: Vec<OsString> = std::env::args_os().skip(1).collect();
    if !cfg!(debug_assertions)
        && app::release::needs_migration(&arguments)
        && let Err(error) = app::release::migrate()
    {
        eprintln!("{error}");
        return ExitCode::FAILURE;
    }

    app::configure().run()
}
