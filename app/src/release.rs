//! What a release build does so that the binary works on a machine that has never run it.
//!
//! It reads no `.env` file, only the process's environment, so `APP_ENV` is `production` and `APP_DEBUG` is off
//! unless someone sets them. It also brings the database up to date before it serves or works.

use std::ffi::OsString;
use std::fs::File;
use std::io;
use std::process::{Command, Stdio};

use laravel::config::Env;

use crate::config::data::{DataDir, DataDirError};

/// Used where the environment says nothing.
const DEFAULTS: [(&str, &str); 4] = [
    ("APP_NAME", "BurstHunter"),
    ("APP_URL", "http://127.0.0.1:8000"),
    ("CACHE_STORE", "database"),
    ("SESSION_DRIVER", "database"),
];

#[derive(Debug, thiserror::Error)]
pub enum MigrateError {
    #[error(transparent)]
    DataDir(#[from] DataDirError),
    #[error("cannot update the database: {0}")]
    Io(#[from] io::Error),
    #[error("cannot update the database:\n{0}")]
    Failed(String),
}

/// A release build's environment, made of the process's variables.
pub fn environment(variables: impl IntoIterator<Item = (String, String)>) -> Env {
    let defaults = DEFAULTS.map(|(name, value)| (name.to_owned(), value.to_owned()));
    defaults.into_iter().chain(variables).collect()
}

pub fn process_environment() -> Env {
    environment(
        std::env::vars_os().filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?))),
    )
}

/// Whether the command line asks for the server or a queue worker, which need an up-to-date database.
pub fn needs_migration(arguments: &[OsString]) -> bool {
    let asks_about = |argument: &OsString| ["-h", "--help", "-V", "--version"].iter().any(|flag| argument == flag);
    let command = arguments
        .iter()
        .find(|argument| !argument.as_encoded_bytes().starts_with(b"-"));
    !arguments.iter().any(asks_about) && command.is_none_or(|command| command == "serve" || command == "queue:work")
}

/// Runs this binary's own `migrate` command. The server and a worker may start together, and `migrate` takes no
/// lock of its own.
pub fn migrate() -> Result<(), MigrateError> {
    let data = DataDir::from_env(&process_environment());
    data.prepare()?;
    let lock = File::create(data.root().join("migrate.lock"))?;
    lock.lock()?;
    let output = Command::new(std::env::current_exe()?)
        .args(["migrate", "--force", "--no-interaction"])
        .stdin(Stdio::null())
        .output()?;
    if output.status.success() {
        return Ok(());
    }
    Err(MigrateError::Failed(format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )))
}
