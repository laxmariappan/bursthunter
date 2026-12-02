use laravel::prelude::*;
use laravel::validation::invalid;

use crate::actions::scanning;
use crate::models::Library;

#[laravel::input]
#[validate(anyone)]
pub struct LibrarySettings {
    #[validate(required, max_value(3600))]
    burst_gap_secs: u32,
    /// Differing hash bits, out of 64.
    #[validate(required, max_value(64))]
    similar_threshold: u32,
}

/// Saves the settings and queues a regroup (PRD S3).
pub async fn update(mut library: Library, Valid(input): Valid<LibrarySettings>) -> laravel::Result<Redirect> {
    if !scanning::change_settings(&mut library, input.burst_gap_secs, input.similar_threshold).await? {
        invalid!(library => "This library is being worked on. Try again when it has finished.");
    }

    Ok(Redirect::back())
}
