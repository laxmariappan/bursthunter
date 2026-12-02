//! What the user decides about photos (PRD F8). Only rows change here: files move on apply.
//!
//! A decision can only be made about a photo that is in a group and has not been moved, so that apply never
//! takes anything the review did not offer.

use laravel::db;
use laravel::model::update;

use crate::models::{Decision, Group, Photo};

const SAVE_ATTEMPTS: u32 = 5;

/// `false` if the photo is not up for review.
pub async fn decide(photo_id: i64, decision: Decision) -> laravel::Result<bool> {
    let reviewable = Photo::id.eq(photo_id) & Photo::group_id.is_not_null() & Photo::moved_batch_id.is_null();
    let changed = update!(Photo::query().filter(reviewable) { decision: decision }).await?;
    Ok(changed == 1)
}

pub async fn keep_all(group: &Group) -> laravel::Result<()> {
    let unmoved = Photo::group_id.eq(group.id) & Photo::moved_batch_id.is_null();
    update!(Photo::query().filter(unmoved) { decision: Decision::Keep }).await?;
    Ok(())
}

/// Keeps one photo of the group and rejects the others. Without `keeper`, that is the only photo marked to
/// keep, or else the best shot. `false`, and nothing changes, if there is no such photo in the group.
pub async fn reject_others(group: &Group, keeper: Option<i64>) -> laravel::Result<bool> {
    db::transaction_with_attempts(SAVE_ATTEMPTS, async |_tx| {
        let photos = group.photos().filter(Photo::moved_batch_id.is_null()).get().await?;
        let mut kept = photos.iter().filter(|photo| photo.decision == Decision::Keep);
        let only_kept = match (kept.next(), kept.next()) {
            (Some(photo), None) => Some(photo.id),
            _ => None,
        };
        let keeper = keeper.or(only_kept).or(group.best_photo_id);
        let Some(keeper) = keeper.filter(|id| photos.iter().any(|photo| photo.id == *id)) else {
            return Ok(false);
        };
        for mut photo in photos {
            let decision = if photo.id == keeper {
                Decision::Keep
            } else {
                Decision::Reject
            };
            update!(photo { decision: decision }).await?;
        }
        Ok(true)
    })
    .await
}
