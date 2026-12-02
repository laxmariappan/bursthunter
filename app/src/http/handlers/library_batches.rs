use laravel::prelude::*;
use laravel::validation::invalid;

use crate::actions::batches;
use crate::models::Library;

/// Apply (PRD F9 and P5). Only queues it.
pub async fn store(mut library: Library) -> laravel::Result<Redirect> {
    if let Err(refusal) = batches::start_apply(&mut library).await? {
        invalid!(apply => refusal.to_string());
    }

    Ok(Redirect::back())
}
