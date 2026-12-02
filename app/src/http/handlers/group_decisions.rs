use laravel::prelude::*;
use laravel::validation::invalid;
use serde::{Deserialize, Serialize};

use crate::actions::review;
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
        GroupAction::KeepAll => review::keep_all(&group).await?,
        GroupAction::RejectOthers => {
            if !review::reject_others(&group, input.keeper_id).await? {
                invalid!(keeper_id => "Choose a photo of this group to keep.");
            }
        }
    }

    Ok(Redirect::back())
}
