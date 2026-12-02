pub mod batches;
pub mod grouping;
pub mod images;
pub mod libraries;
pub mod review;
pub mod scanning;

use laravel::db;

/// Call first in every transaction. SQLite waits `busy_timeout` for another process's write only when a
/// transaction's first statement is a write. A transaction that has read fails at once instead, and so do
/// all of its attempts, so this takes the write lock before anything is read.
async fn take_write_lock() -> laravel::Result<()> {
    db::query!("UPDATE libraries SET id = id WHERE 0").update().await?;
    Ok(())
}
