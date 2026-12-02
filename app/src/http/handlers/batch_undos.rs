use laravel::prelude::*;
use laravel::validation::invalid;

use crate::actions::batches;
use crate::models::Batch;

/// Undo (PRD F10 and P6). Only queues it.
pub async fn store(batch: Batch) -> laravel::Result<Redirect> {
    if let Err(refusal) = batches::start_undo(&batch).await? {
        invalid!(undo => refusal.to_string());
    }

    Ok(Redirect::back())
}
