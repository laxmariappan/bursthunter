//! Apply and undo, which may take long: every reject is read, and Photos is slow.

use laravel::container::Inject;
use laravel::queue::{Attempt, Queueable, job};

use super::libraries::try_later;
use crate::actions::batches;
use crate::actions::scanning::LibraryLock;
use crate::models::Batch;
use crate::services::photos_automation::PhotosAutomation;

#[derive(Queueable)]
pub struct ApplyBatch {
    pub batch: Batch,
}

// A job that is taken up again never moves anything more: it records what the cut-short run did.
#[job(name = "batches.apply", tries = 3, backoff = 10.seconds(), timeout = 24.hours())]
impl ApplyBatch {
    async fn handle(self, attempt: &Attempt, photos: Inject<PhotosAutomation>) -> laravel::Result<()> {
        match LibraryLock::try_acquire(self.batch.library_id)? {
            Some(lock) => batches::apply(self.batch, lock, &photos).await,
            None => {
                try_later(attempt);
                Ok(())
            }
        }
    }

    async fn failed(self, _error: &laravel::Error) -> laravel::Result<()> {
        batches::give_up_apply(self.batch.id).await
    }
}

#[derive(Queueable)]
pub struct UndoBatch {
    pub batch: Batch,
}

#[job(name = "batches.undo", tries = 3, backoff = 10.seconds(), timeout = 24.hours())]
impl UndoBatch {
    async fn handle(self, attempt: &Attempt, photos: Inject<PhotosAutomation>) -> laravel::Result<()> {
        match LibraryLock::try_acquire(self.batch.library_id)? {
            Some(lock) => batches::undo(self.batch, lock, &photos).await,
            None => {
                try_later(attempt);
                Ok(())
            }
        }
    }

    async fn failed(self, _error: &laravel::Error) -> laravel::Result<()> {
        batches::give_up_undo(self.batch.id).await
    }
}
