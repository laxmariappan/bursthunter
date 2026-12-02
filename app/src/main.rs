#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use std::ffi::OsString;
use std::process::ExitCode;

use app::{command_line, release, worker};
use laravel::config::Env;

// mimalloc handles a server's many small, short-lived allocations across threads faster than the system allocator...
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() -> ExitCode {
    let arguments: Vec<OsString> = std::env::args_os().skip(1).collect();
    if let Some(host) = command_line::refused_host(&arguments) {
        eprintln!(
            "BurstHunter only listens on this computer: refusing `--host {host}`. Leave the option out to use 127.0.0.1."
        );
        return ExitCode::FAILURE;
    }
    // A server's own worker starts after the server has brought the database up to date.
    let linked = worker::follow_server();
    if !cfg!(debug_assertions)
        && !linked
        && release::needs_migration(&arguments)
        && let Err(error) = release::migrate()
    {
        eprintln!("{error}");
        return ExitCode::FAILURE;
    }

    let env = if cfg!(debug_assertions) {
        Env::from_process()
    } else {
        release::process_environment()
    };
    let _worker = match worker::is_wanted(&arguments, &env).then(worker::Worker::start) {
        Some(Ok(worker)) => Some(worker),
        Some(Err(error)) => {
            eprintln!("cannot start the queue worker, so scans will wait: {error}");
            None
        }
        None => None,
    };

    app::configure().run()
}
