use laravel::config::database::{ConnectionConfig, Database};
use laravel::config::{self, Env};

/// The repository root's data directory, relative to the application's base path.
pub const DATA_DIR: &str = "../.bursthunter-data";

const DEFAULT_URL: &str = "sqlite://../.bursthunter-data/bursthunter.sqlite?mode=rwc";

#[config::section]
fn database(env: &Env) -> Database {
    let mut database = Database {
        default: env.get("DB_CONNECTION").unwrap_or_else(|| "sqlite".to_owned()),
        ..Database::default()
    };

    // The web server and the queue worker share one file: WAL lets reads carry on during a write, and a
    // second writer waits its turn instead of failing.
    let sqlite = ConnectionConfig::new(DEFAULT_URL)
        .initialize("PRAGMA busy_timeout = 15000")
        .initialize("PRAGMA journal_mode = WAL");

    database.add_connection("sqlite", sqlite).apply_env(env);

    database
}
