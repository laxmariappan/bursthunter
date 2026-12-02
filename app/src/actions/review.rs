//! What the user decides about photos (PRD F8). Only rows change here: files move on apply.
//!
//! A decision can only be made about a photo that is in a group and has not been moved, so that apply never
//! takes anything the review did not offer. None can be made while an apply or undo is queued or running, so
//! that apply takes what the user saw when asking for it.

use laravel::db;
use laravel::model::update;

use crate::actions::take_write_lock;
use crate::models::{Decision, Group, Library, Photo};

const SAVE_ATTEMPTS: u32 = 5;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Saved {
    Yes,
    /// The photo is not up for review. Nothing changed.
    NotOffered,
    /// An apply or undo has the library. Nothing changed.
    Locked,
}

pub async fn decide(photo: &Photo, decision: Decision) -> laravel::Result<Saved> {
    db::transaction_with_attempts(SAVE_ATTEMPTS, async |_tx| {
        take_write_lock().await?;
        if is_locked(photo.library_id).await? {
            return Ok(Saved::Locked);
        }
        let reviewable = Photo::id.eq(photo.id) & Photo::group_id.is_not_null() & Photo::moved_batch_id.is_null();
        let changed = update!(Photo::query().filter(reviewable) { decision: decision }).await?;
        Ok(if changed == 1 { Saved::Yes } else { Saved::NotOffered })
    })
    .await
}

pub async fn keep_all(group: &Group) -> laravel::Result<Saved> {
    db::transaction_with_attempts(SAVE_ATTEMPTS, async |_tx| {
        take_write_lock().await?;
        if is_locked(group.library_id).await? {
            return Ok(Saved::Locked);
        }
        let unmoved = Photo::group_id.eq(group.id) & Photo::moved_batch_id.is_null();
        update!(Photo::query().filter(unmoved) { decision: Decision::Keep }).await?;
        Ok(Saved::Yes)
    })
    .await
}

/// Keeps one photo of the group and rejects the others. Without `keeper`, that is the only photo marked to
/// keep, or else the best shot. `NotOffered` if there is no such photo in the group.
pub async fn reject_others(group: &Group, keeper: Option<i64>) -> laravel::Result<Saved> {
    db::transaction_with_attempts(SAVE_ATTEMPTS, async |_tx| {
        take_write_lock().await?;
        if is_locked(group.library_id).await? {
            return Ok(Saved::Locked);
        }
        let photos = group.photos().filter(Photo::moved_batch_id.is_null()).get().await?;
        let mut kept = photos.iter().filter(|photo| photo.decision == Decision::Keep);
        let only_kept = match (kept.next(), kept.next()) {
            (Some(photo), None) => Some(photo.id),
            _ => None,
        };
        let keeper = keeper.or(only_kept).or(group.best_photo_id);
        let Some(keeper) = keeper.filter(|id| photos.iter().any(|photo| photo.id == *id)) else {
            return Ok(Saved::NotOffered);
        };
        for mut photo in photos {
            let decision = if photo.id == keeper {
                Decision::Keep
            } else {
                Decision::Reject
            };
            update!(photo { decision: decision }).await?;
        }
        Ok(Saved::Yes)
    })
    .await
}

async fn is_locked(library_id: i64) -> laravel::Result<bool> {
    Ok(Library::find_or_fail(library_id).await?.status.changes_files())
}
