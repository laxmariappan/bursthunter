use laravel::prelude::*;
use laravel::validation::invalid;

use crate::actions::batches;
use crate::models::Library;

#[laravel::input]
#[validate(anyone)]
pub struct NewBatch {
    /// `library.stats.rejects_fingerprint` of the page on which the user confirmed.
    #[validate(required, max_length(64))]
    rejects_fingerprint: String,
}

/// Apply (PRD F9 and P5). Only queues it.
pub async fn store(mut library: Library, Valid(input): Valid<NewBatch>) -> laravel::Result<Redirect> {
    if let Err(refusal) = batches::start_apply(&mut library, &input.rejects_fingerprint).await? {
        invalid!(apply => refusal.to_string());
    }

    Ok(Redirect::back())
}
