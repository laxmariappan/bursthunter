use laravel::config::database::{ConnectionConfig, Database};
use laravel::config::{self, Env};
use laravel::db::sqlx::sqlite::SqliteConnectOptions;

use super::data::DataDir;

#[config::section]
fn database(env: &Env) -> Database {
    let mut database = Database {
        default: env.get("DB_CONNECTION").unwrap_or_else(|| "sqlite".to_owned()),
        ..Database::default()
    };

    // A path, not a URL: the data directory may contain spaces or `?`.
    let file = SqliteConnectOptions::new()
        .filename(DataDir::from_env(env).database())
        .create_if_missing(true);
    // The web server and the queue worker share one file: WAL lets reads carry on during a write, and a
    // second writer waits its turn instead of failing.
    let sqlite = ConnectionConfig::sqlite(file)
        .initialize("PRAGMA busy_timeout = 15000")
        .initialize("PRAGMA journal_mode = WAL");

    database.add_connection("sqlite", sqlite).apply_env(env);

    database
}
