//! The long work on a library. The worker keeps a running job reserved, so its length does not get it run twice.
//! A job whose worker died is taken up again after about a minute.

use laravel::prelude::*;
use laravel::queue::{Attempt, Queueable, job};

use crate::actions::scanning::{self, LibraryLock};
use crate::models::Library;

/// Matches `tries` on the jobs, which only takes a literal.
const TRIES: u32 = 3;

#[derive(Queueable)]
pub struct ScanLibrary {
    pub library: Library,
}

// The default timeout of a minute would end any real scan.
#[job(name = "libraries.scan", tries = 3, backoff = 10.seconds(), timeout = 24.hours())]
impl ScanLibrary {
    async fn handle(self, attempt: &Attempt) -> laravel::Result<()> {
        let mut library = self.library;
        match LibraryLock::try_acquire(library.id)? {
            Some(lock) if !is_taken(&mut library).await? => scanning::scan(&mut library, lock).await,
            Some(_) => {
                attempt.delete();
                Ok(())
            }
            None => {
                try_later(attempt);
                Ok(())
            }
        }
    }

    async fn failed(self, _error: &laravel::Error) -> laravel::Result<()> {
        scanning::give_up(self.library.id).await
    }
}

#[derive(Queueable)]
pub struct RegroupLibrary {
    pub library: Library,
}

#[job(name = "libraries.regroup", tries = 3, backoff = 10.seconds(), timeout = 1.hours())]
impl RegroupLibrary {
    async fn handle(self, attempt: &Attempt) -> laravel::Result<()> {
        let mut library = self.library;
        match LibraryLock::try_acquire(library.id)? {
            Some(lock) if !is_taken(&mut library).await? => scanning::regroup(&mut library, lock).await,
            Some(_) => {
                attempt.delete();
                Ok(())
            }
            None => {
                try_later(attempt);
                Ok(())
            }
        }
    }

    async fn failed(self, _error: &laravel::Error) -> laravel::Result<()> {
        scanning::give_up(self.library.id).await
    }
}

/// Whether an apply or undo has the library. A scan job that finds it so is a left-over duplicate: running it
/// would cancel what the user asked for since.
async fn is_taken(library: &mut Library) -> laravel::Result<bool> {
    library.refresh().await?;
    Ok(library.status.changes_files())
}

/// Someone else is working on the library. A job that keeps finding it so is a duplicate.
pub(super) fn try_later(attempt: &Attempt) {
    if attempt.number() < TRIES {
        attempt.release(30.seconds());
    } else {
        attempt.delete();
    }
}
