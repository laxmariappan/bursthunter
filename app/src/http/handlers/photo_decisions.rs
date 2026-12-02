use laravel::prelude::*;
use laravel::validation::invalid;
use serde::{Deserialize, Serialize};

use crate::actions::review;
use crate::models::{Decision, Photo};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum Choice {
    Keep,
    Reject,
}

#[laravel::input]
#[validate(anyone)]
pub struct PhotoDecision {
    decision: Choice,
}

pub async fn store(photo: Photo, Valid(input): Valid<PhotoDecision>) -> laravel::Result<Redirect> {
    let decision = match input.decision {
        Choice::Keep => Decision::Keep,
        Choice::Reject => Decision::Reject,
    };
    if !review::decide(photo.id, decision).await? {
        invalid!(decision => "This photo is not up for review.");
    }

    Ok(Redirect::back())
}
