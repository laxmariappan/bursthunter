//! The review page (PRD F8). Keep `resources/js/types/index.ts` in step.

use std::path::Path;

use laravel::inertia::{self, Page, props};
use laravel::model::Relation;
use serde::Serialize;

use crate::http::handlers::libraries::LibrarySummary;
use crate::models::{Decision, Group, GroupKind, Library, Photo};

const GROUPS_PER_PAGE: u64 = 20;

#[derive(Serialize)]
pub struct ReviewGroup {
    id: i64,
    kind: GroupKind,
    /// In the order the keys 1 to 9 pick them.
    photos: Vec<ReviewPhoto>,
}

#[derive(Serialize)]
pub struct ReviewPhoto {
    id: i64,
    name: String,
    decision: Decision,
    is_best: bool,
    score: Option<f64>,
    sharpness: f64,
    width: u32,
    height: u32,
    size_bytes: u64,
    captured_at_ms: i64,
    thumb_url: String,
    full_url: String,
}

pub async fn show(library: Library) -> laravel::Result<Page> {
    // Before the groups: a decision saved in between then makes apply refuse, never take what is not shown.
    let summary = LibrarySummary::of(library.clone()).await?;
    let groups = library
        .groups()
        .filter(Group::reviewable())
        .with(Group::photos.query(|photos| {
            photos
                .filter(Photo::moved_batch_id.is_null())
                .order_by(Photo::captured_at_ms)
                .order_by(Photo::rel_path)
                .order_by(Photo::id)
        }))
        .order_by(Group::id)
        .paginate(GROUPS_PER_PAGE)
        .await?
        // Relative links, whatever loopback name the browser used.
        .with_path(format!("/libraries/{}/review", library.id))
        .map(ReviewGroup::of);

    Ok(inertia::render("Review", props! { library => summary, groups }))
}

impl ReviewGroup {
    fn of(group: Group) -> Self {
        let photos = group
            .photos
            .iter()
            .map(|photo| ReviewPhoto::of(photo, group.best_photo_id == Some(photo.id)))
            .collect();
        Self {
            id: group.id,
            kind: group.kind,
            photos,
        }
    }
}

impl ReviewPhoto {
    fn of(photo: &Photo, is_best: bool) -> Self {
        let name = Path::new(&photo.rel_path).file_name().and_then(|name| name.to_str());
        Self {
            id: photo.id,
            name: name.unwrap_or(&photo.rel_path).to_owned(),
            decision: photo.decision,
            is_best,
            score: photo.score,
            sharpness: photo.sharpness,
            width: photo.width,
            height: photo.height,
            size_bytes: photo.size_bytes,
            captured_at_ms: photo.captured_at_ms,
            thumb_url: format!("/photos/{}/thumb", photo.id),
            full_url: format!("/photos/{}/full", photo.id),
        }
    }
}
