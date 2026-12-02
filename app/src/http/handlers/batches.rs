use laravel::prelude::*;
use laravel::validation::invalid;

use crate::actions::batches;
use crate::models::Batch;

/// Forgets a batch that can no longer be undone, because the user threw away its folder or albums. Changes no file.
pub async fn destroy(batch: Batch) -> laravel::Result<Redirect> {
    if let Err(refusal) = batches::forget(&batch).await? {
        invalid!(forget => refusal.to_string());
    }

    Ok(Redirect::back())
}
