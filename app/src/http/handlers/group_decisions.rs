use laravel::prelude::*;
use laravel::validation::invalid;
use serde::{Deserialize, Serialize};

use crate::actions::review::{self, Saved};
use crate::http::handlers::photo_decisions::LOCKED;
use crate::models::Group;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum GroupAction {
    KeepAll,
    RejectOthers,
}

#[laravel::input]
#[validate(anyone)]
pub struct GroupDecision {
    action: GroupAction,
    /// For `reject_others`: the photo to keep (keys 1 to 9).
    keeper_id: Option<i64>,
}

pub async fn store(group: Group, Valid(input): Valid<GroupDecision>) -> laravel::Result<Redirect> {
    match input.action {
        GroupAction::KeepAll => match review::keep_all(&group).await? {
            Saved::Locked => invalid!(action => LOCKED),
            _ => Ok(Redirect::back()),
        },
        GroupAction::RejectOthers => match review::reject_others(&group, input.keeper_id).await? {
            Saved::Yes => Ok(Redirect::back()),
            Saved::NotOffered => invalid!(keeper_id => "Choose a photo of this group to keep."),
            Saved::Locked => invalid!(action => LOCKED),
        },
    }
}
