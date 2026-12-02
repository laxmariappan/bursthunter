//! Adding libraries, and how a library is described to the pages. Keep `resources/js/types/index.ts` in step.

use laravel::prelude::*;
use laravel::validation::invalid;
use serde::Serialize;

use crate::actions::libraries::{self, Refusal};
use crate::actions::scanning;
use crate::http::handlers::home;
use crate::models::{Decision, Group, Library, LibraryError, LibraryKind, LibraryStatus, Photo};

#[laravel::input]
#[validate(anyone)]
pub struct NewLibrary {
    kind: LibraryKind,
    #[validate(required, max_length(4096))]
    path: String,
}

/// A refused path is an error on `path`. If the system denied access, `permission_denied` is set too, for the
/// help screen with a retry (PRD P4).
pub async fn store(Valid(input): Valid<NewLibrary>) -> laravel::Result<Redirect> {
    match libraries::add(input.kind, &input.path).await? {
        Ok(_) => Ok(redirect!(home::index)),
        Err(refusal @ Refusal::PermissionDenied(_)) => {
            let message = refusal.to_string();
            invalid!(path => message.clone(), permission_denied => message)
        }
        Err(refusal) => invalid!(path => refusal.to_string()),
    }
}

/// What changes while a library is worked on.
#[derive(Serialize)]
pub struct LibraryProgress {
    id: i64,
    status: LibraryStatus,
    progress_done: u64,
    progress_total: u64,
    error: Option<String>,
    error_kind: Option<LibraryError>,
    /// Busy, but the work seems lost: offer to start it again.
    stalled: bool,
    not_downloaded_count: u64,
    hidden_count: u64,
    unsupported_count: u64,
    problem_count: u64,
}

impl LibraryProgress {
    pub fn of(library: &Library) -> laravel::Result<Self> {
        Ok(Self {
            id: library.id,
            status: library.status,
            progress_done: library.progress_done,
            progress_total: library.progress_total,
            error: library.error.clone(),
            error_kind: library.error_kind,
            stalled: scanning::is_stalled(library)?,
            not_downloaded_count: library.not_downloaded_count,
            hidden_count: library.hidden_count,
            unsupported_count: library.unsupported_count,
            problem_count: library.problem_count,
        })
    }
}

/// PRD S4. Moved photos are not counted.
#[derive(Serialize)]
pub struct LibraryStats {
    photos: u64,
    /// Groups there is something to review in.
    groups: u64,
    rejects_pending: u64,
    reclaimable_bytes: u64,
}

#[derive(Serialize)]
pub struct LibrarySummary {
    #[serde(flatten)]
    progress: LibraryProgress,
    kind: LibraryKind,
    name: String,
    path: String,
    burst_gap_secs: u32,
    similar_threshold: u32,
    stats: LibraryStats,
}

impl LibrarySummary {
    pub async fn of(library: Library) -> laravel::Result<Self> {
        let unmoved = || library.photos().filter(Photo::moved_batch_id.is_null());
        let rejects = || unmoved().filter(Photo::decision.eq(Decision::Reject));
        let reclaimable: Option<i64> = rejects().sum(Photo::size_bytes).await?;
        let stats = LibraryStats {
            photos: unmoved().count().await?,
            groups: library.groups().filter(Group::reviewable()).count().await?,
            rejects_pending: rejects().count().await?,
            reclaimable_bytes: u64::try_from(reclaimable.unwrap_or(0))?,
        };

        Ok(Self {
            progress: LibraryProgress::of(&library)?,
            kind: library.kind,
            burst_gap_secs: library.burst_gap_secs,
            similar_threshold: library.similar_threshold,
            name: library.name,
            path: library.path,
            stats,
        })
    }
}
