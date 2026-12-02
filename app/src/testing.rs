use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};

use laravel::Application;
use laravel::foundation::ApplicationBuilder;

/// Create a fresh application for tests, reading `.env.testing` or `.env` with the overrides below.
pub fn create() -> Application {
    configure().create()
}

pub fn configure() -> ApplicationBuilder {
    // In memory, so each test has a database that nothing else can still be holding. With a file,
    // `refresh_database` lends numbered copies to one test after another and can hand a copy on before the
    // last test's connection has closed, which fails the next one as "the SQLite database is locked".
    base(&data_dir())
        .with_env("DATABASE_URL", "sqlite::memory:")
        .refresh_database()
}

/// An application on a new SQLite file of its own, opened as the real one is: no test transaction, and other
/// connections can be made to it, as the queue worker's is. The database is empty until the test runs
/// `migrate`.
pub fn create_on_a_database_file() -> Application {
    let data = data_dir();
    let file = format!("{data}.sqlite");
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(&file);
    if let Some(parent) = path.parent() {
        // If this fails, so does the first query, which says why.
        let _ = fs::create_dir_all(parent);
    }
    // Left by an earlier run that had the same process ID.
    for suffix in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(format!("{}{suffix}", path.display()));
    }
    base(&data)
        .with_env("DATABASE_URL", format!("sqlite://{file}?mode=rwc"))
        .create()
}

/// A data directory that no other test application uses, relative to the application's base path.
fn data_dir() -> String {
    static APPLICATIONS: AtomicU32 = AtomicU32::new(0);
    format!(
        "storage/app/.bursthunter-data/{}-{}",
        std::process::id(),
        APPLICATIONS.fetch_add(1, Ordering::Relaxed)
    )
}

fn base(data: &str) -> ApplicationBuilder {
    crate::configure().for_testing(env!("CARGO_MANIFEST_DIR")).with_envs([
        ("APP_ENV", "testing"),
        ("APP_DEBUG", "true"),
        ("BCRYPT_ROUNDS", "4"),
        ("BROADCAST_CONNECTION", "discard"),
        ("BURSTHUNTER_PHOTOS_AUTOMATION", "false"),
        ("BURSTHUNTER_DATA_DIR", data),
        ("CACHE_STORE", "memory"),
        ("DB_CONNECTION", "sqlite"),
        ("FEATURE_STORE", "memory"),
        ("INERTIA_SSR", "false"),
        ("MAIL_MAILER", "log"),
        ("OTEL_SDK_DISABLED", "true"),
        ("QUEUE_CONNECTION", "sync"),
        ("SEARCH_ENGINE", "database"),
        ("SESSION_DRIVER", "memory"),
        ("SMS_SENDER", "log"),
        ("WORKFLOW_STORE", "memory"),
    ])
}
