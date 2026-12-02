use laravel::prelude::*;
use laravel::validation::invalid;
use serde::{Deserialize, Serialize};

use crate::actions::review::{self, Saved};
use crate::models::{Decision, Photo};

pub(super) const LOCKED: &str = "This library's rejects are being applied or undone. Try again when that has finished.";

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
    match review::decide(&photo, decision).await? {
        Saved::Yes => Ok(Redirect::back()),
        Saved::NotOffered => invalid!(decision => "This photo is not up for review."),
        Saved::Locked => invalid!(decision => LOCKED),
    }
}
